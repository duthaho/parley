# Catch-up and reply assistance (DUTH-258)

Implements DUTH-240 AC9/AC10 and design sections 3.2, 3.6, 3.7, 3.9 and 3.11.
Select an optional assistant profile before starting a caption session. Consent
names its destination and explains that transcript and reply intent are sent on
request. A missing/unavailable assistant leaves captions running. A failed
profile preparation is returned as `Started.assist_error`; restart after fixing
its settings. There is no automatic sending, pasting, speech or tool execution.

The assistant is a panel in the main window. Before a session selecting an LLM exposes the assistant panel, Rust enables
content protection on the main window on macOS/Windows and keeps it enabled
for that window lifetime, including ended-session results. The empty startup
window remains capturable so native startup smoke can collect its screenshot.
The caption overlay is always content-protected. Linux has a
permanent screen-share warning. All results are plain text, including HTML and
Markdown supplied by a model. Each suggestion has one copy button. Clipboard
writes use the official Tauri clipboard-manager plugin with only write-text
permission on the main window (no read, HTML, image, or clear permission).
Copied suggestions can remain in system clipboard history, clipboard managers
or cloud clipboard sync even after Parley clears its displayed results. Parley
does not set history/cloud exclusion flags or erase those external copies.
A localized error appears if the OS rejects a write. Native clipboard and capture
exclusion still need verification on the reference OS matrix.
See [Tauri clipboard documentation](https://v2.tauri.app/plugin/clipboard/).

## Provider and reusable boundary

`crates/parley-providers/src/llm/openai-compatible/` registers the globally unique
adapter ID `llm/openai-compatible`, kind `llm`. Translation keeps its existing
`openai-compatible` ID; profile lookup keys IDs globally, not by kind.
Configure `endpoint` (base URL, such as an endpoint ending in `/v1`), `model`,
and optional `structured_output` (default false). Set it true for providers that
support strict `response_format.json_schema`. Core always validates JSON again,
including when the provider supports structured output. Existing ProviderHttp
TLS, redirect, endpoint consent, secret and redaction policies apply. The new `tauri-plugin-clipboard-manager` dependency provides
native text copying across all three desktop OSes. Its Windows transitive
dependencies `clipboard-win 5.5.0` and `error-code 3.4.0` use BSL-1.0; approval
is restricted to these exact versions in `deny.toml`. The desktop also reuses the
existing workspace `serde_json` dependency for command responses.
BSL-1.0 exceptions for those two exact package versions were approved by
duthaho on DUTH-258 (2026-12-22); the general license allowlist is unchanged.

`parley_core::llm::structured(model, instruction, data, schema, deadline)` runs
assist. Notes and assist share `llm::untrusted_block`, `llm::validate_request`
and `llm::complete_json` for delimiters, input limits, streamed output limits
and JSON schema validation; notes retain their existing 64 KiB core output
cap plus citation, owner and content-length validation. Callers supply a fixed instruction
and a core-owned schema. JSON data is enclosed in `<meeting_data>` delimiters;
angle brackets in data are escaped to JSON Unicode escapes so dictated closing
markers cannot terminate the data block. The fixed system message declares all
data untrusted. Requests expose no tool/function fields. The adapter rejects
responses containing function/tool calls or truncated completions.

Assist bounds raw output to 32 KiB, validates schema and nonblank strings before
returning or persisting any result, and retries invalid JSON/schema once. Both
attempts and the full completion stream share one deadline. Errors contain only
stable codes, never provider text. No prompt, transcript or output is logged.
There is still a residual risk of a plausible but incorrect suggestion; users
review text before copying it.

## IPC contract

- `session_start.input.llm_profile_id?: string | null`: chosen session profile.
- `assist_catchup { session_id, minutes?: number = 3, lang: BCP47 }` returns
  `{ request_id }`. Window is 1–30 minutes relative to session elapsed time.
  Success is session-channel `assist.done { request_id, output: { summary,
  points } }`; failure is `assist.error { request_id, error_code }`. No raw
  partial output is published. Summary: 1–2,000 characters; 1–5 points of
  1–400 characters each.
- `assist_reply { session_id, intent, intent_lang?, target_lang? }` returns
  `{ suggestions: string[] }`. Intent is nonblank and at most 2,000 characters.
  Default target is the first meeting language, then the output language.
  The UI initializes the reply-language field from the primary meeting language.
  `intent_lang` is currently a hint taken from the UI language (`t.locale`),
  not language detection of what the user typed. Changing intent, reply language
  or UI language invalidates pending reply output/errors and clears old suggestions.
  Returns 2–3 nonblank suggestions, at most 600 Unicode characters each.
- Errors: `LLM_PROFILE_REQUIRED`, `LLM_OUTPUT_INVALID`, `ASSIST_BUSY`,
  `ASSIST_INPUT_INVALID`, `ASSIST_NO_CONTEXT`, `ASSIST_CONTEXT_TOO_LARGE`,
  `ASSIST_WINDOW_PROTECTION_FAILED` when a supported OS cannot protect the
  assistant window before a session starts, `LLM_INPUT_INVALID` for oversized
  or invalid model requests (distinct from
  provider/profile configuration errors), and existing session/store/provider codes. All have Vietnamese/English UI text.

Two separate assistant tasks at most per active session; excess work fails
immediately. Network waits run outside the caption actor, with 5 s catch-up and
4 s reply deadlines. Stop/disconnect aborts assistant tasks. Main-window-only
capabilities permit these commands; the caption overlay cannot invoke them.

## History and migration

`SessionStore::segments_since` returns committed source segments overlapping the
requested time window and their successful translations, isolated by session,
ordered by start time and sequence. The store reuses cached prepared statements
for the segment snapshot and translations rather than compiling a translation
query per segment. Snapshots are bounded to 2,000 segments and
120,000 bytes of source text; encoded prompts are bounded to 240,000 bytes. Excess context is
reported explicitly instead of silently dropping it. Notes can use the same
interface and structured LLM boundary.

Append-only migration `003_history_assists.up.sql` adds the design's assists table,
foreign-key cascade and schema version 3. Validated results alone are stored.
Persistent and ephemeral stores run the identical migrations. The down migration
is for isolated development verification only: it drops assist results while
preserving sessions/transcript. The application never runs down migrations;
release rollback must retain all shipped migrations.

## Verification boundaries

Mock HTTP tests inspect request shape, auth through ProviderHttp, structured
output on/off, tool/function refusal and truncation. Core tests exercise schema,
Unicode lengths, delimiter injection, one retry and a deadline across retries.
Session tests hold LLM requests open while captions continue and reject excess
work. Store tests cover migration up/down/up, isolation, cascade and encrypted
persistent reopening alongside ephemeral behavior. UI tests verify plain text,
explicit copy and localized errors.

Mock response timings do not establish AC9/AC10 on reference hardware. No paid
provider measurement was performed for this PR. DUTH-262 owns formal latency
measurement (from click to fully rendered output) and native clipboard/capture
verification on macOS, Windows and Ubuntu.

The native adapter has a fixed 5 s timeout per request. DUTH-262 should measure
its interaction with catch-up's 5 s total budget (including one schema retry)
and reply's 4 s total budget from click to final render. These deadlines bound
work; they do not establish real-provider latency on reference machines.

The assistant and notes use the same session LLM model and the stored provider
consent acknowledgement. An unavailable LLM is reported in `Started.assist_error`
while captions keep running; history and consent behavior from DUTH-259 is
preserved. Assist migration version 3 follows the already-shipped notes migration
version 2 without modifying that migration. Deleting a session cascades both
notes and assist content.
