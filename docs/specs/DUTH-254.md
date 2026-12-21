# DUTH-254: Live caption backend and IPC

Implements the Rust part of DUTH-240 §3.2–3.7 and the 19 December ordering
decision: Linux capture plus portable WAV replay; native macOS/Windows capture
and latency acceptance remain in the final hardware stage. This document is the
contract for the caption UI handoff. **The caption window is not implemented by
this backend PR; DUTH-254 is not yet accepted end to end.**

## Start and stop

`session_start({input, channel})` takes a Tauri `Channel` for the local main window.
No remote webview or shell/filesystem/network plugin gets session permissions.

```json
{
  "meeting_langs": ["en", "vi"],
  "output_lang": "vi",
  "stt_profile_id": "<saved profile UUID>",
  "translate_profile_id": "<saved profile UUID>",
  "capture": [
    {"type": "pulse", "source": "remote", "device": null},
    {"type": "pulse", "source": "mic", "device": null}
  ],
  "consent_acked": true
}
```

Alternatively use `{type:"wav", source:"remote"|"mic", path:"<absolute path>"}`
on any OS. The UI must obtain that path from an explicit user file selection.
Only mono PCM16 WAV at 16 kHz is accepted; it is read, never overwritten, and
paced at 20 ms/frame. Each source may appear once; at least one is required.
Meeting languages accept up to two BCP-47 tags. `consent_acked` must only become
true after the user has acknowledged sending audio and text to the displayed
provider endpoints. This backend guards each start; persistent/versioned consent
and its final UI are owned by DUTH-259.

Response: `{session_id, history:"persistent"|"ephemeral", history_reason:null|code}`.
There is one active session per app instance. No capture starts on app launch.

| Command | Arguments | Result |
| --- | --- | --- |
| `session_stop` | `{sessionId}` | `null`; `session.ended` contains `ended_at` |
| `session_set_output_lang` | `{sessionId, lang}` | `null`; applies to subsequent finals |
| `session_switch_provider` | `{sessionId, kind:"stt"|"translate", profileId}` | `null` |

Argument names outside `input` use Tauri's default camelCase conversion. Errors
are `{code}` only, matching DUTH-255. `SESSION_ACTIVE`, `SESSION_NOT_FOUND`,
`SESSION_STOPPING`, `SESSION_CONFIG_INVALID`, `CONSENT_REQUIRED`, capture/store
codes and the shared provider codes never include provider bodies or credentials.

Stop drains final recognition and pending translations, bounded by 20 seconds,
then joins/aborts owned workers before clearing session-only keys. A stop timeout
is explicit. Stopping does not generate notes yet (DUTH-259).

## Channel events and UI requirements

Every event has `type`:

| Type | Fields |
| --- | --- |
| `caption.partial` | `segment_tmp_id, source, text` |
| `caption.final` | `segment_tmp_id, segment_id, session_id, source, seq, start_ms, end_ms, lang, text` |
| `translation.final` | `segment_id, lang, text, same_language` |
| `translation.error` | `segment_id, lang, error_code` |
| `provider.status` | `kind, state:"ok"|"retrying"|"failed", error_code` |
| `capture.status` | `source, state:"running"|"stopped"|"failed", error_code` |
| `session.gap` | `source, from_ms, to_ms, error_code` |
| `session.error` | `error_code` |
| `session.ended` | `ended_at` (Unix milliseconds) |

Replace a partial using `segment_tmp_id`, then key final rows and translations
by `segment_id`. `seq` is commit order across both sources. Source timestamps
are session-relative; each source is structurally labeled. Text is untrusted:
**use text nodes/Svelte interpolation, never HTML or Markdown rendering**. Keep
the original visible when translation fails. Show the target/provider change,
the gap/error, and a persistent unsaved-history badge when ephemeral. Same-source
duplicate finals are ignored. The backend suppresses retired STT generations and
marks retired translation work `PROVIDER_REPLACED` rather than overwriting output.

## Audio, providers and recovery

Linux uses `pactl` and `parec` from `pulseaudio-utils`, compatible with PulseAudio
and PipeWire's Pulse server. Default remote = default sink's monitor; default mic
= default source. Explicit device names are single process arguments, never shell
text. Capture starts lazily after the session is prepared. Queues cap at 1,500
20 ms frames (30 s/source); overflow is visible and stops that source. Audio
never has a write path in the application. Existing WAV inputs are test/user
sources, not recordings made by Parley.

Silero v5.1.2 is embedded with its MIT license and checksum; CPU ONNX Runtime
1.22 is statically linked. Inference uses 512 samples plus recurrent context,
100 ms pre-roll and 300 ms hangover. Gated silence becomes zeros so provider
timestamps and endpoint detection retain the capture clock. No model/runtime
downloads happen in the running app.

The descriptor registry discovers `soniox` and `openai-compatible` automatically.
Both configure `endpoint`, `model`, and a required `api_key` via DUTH-255 settings.
Soniox sends PCM16 WebSocket audio, accumulates final tokens until endpoint/EOF,
and emits stable partial/final utterance IDs. Authentication uses transport-bound
Authorization, not an API key in JSON. Translation uses buffered Chat Completions
(`stream:false`, capability `streaming:false`) with the last six committed lines
as context. It supplies no tools, separates untrusted dialogue in JSON, bounds
output and rejects truncation/tool calls. This adapter emits final lines rather
than token deltas. Provider/model selection and latency quality remain for S5.

All network IO uses `ProviderHttp`: TLS, LAN/loopback policy, redirects, limits
and stable errors remain enforced. STT retryable failures reconnect with backoff
0.5/1/2/4 seconds, then fail and wait for user switching. Capture continues and
gaps are recorded. Switching calls `Settings::prepare` and
`PreparedProvider::test`, opens replacement streams before swapping, and leaves
the old providers/session/transcript intact if preparation fails.

Protocol references checked during implementation: [Soniox WebSocket API](https://docs.soniox.com/api-reference/stt/websocket-api)
and [OpenAI Chat Completions](https://platform.openai.com/docs/api-reference/chat/create).

## History and migration

`history.db` uses SQLCipher through the same `rusqlite` build as non-secret
`config.db`. The first statement installs a random 32-byte raw key; only the native
keychain stores it (`app.parley.desktop`, `db-key`). Writes are read back before
creating the DB. `history.lock` serializes startup/key creation across processes.
Missing/unavailable/locked vault or wrong/missing key for an existing DB selects
the identical schema in RAM, without replacing the existing DB/key. OS swap is
the accepted MVP residual risk from the design.

History and profile opens share a process-wide SQLCipher bootstrap gate. The
bundled build uses `SQLITE_EXTRA_INIT`, whose hook runs after SQLite publishes
its initialized state. A `OnceLock` completes one empty in-memory open and
checks `cipher_version` before any store-owned connection can proceed. Bootstrap
failure is cached and fails closed; callers do not retry. Subsequent connections
and session work remain concurrent. A fresh-process test covers concurrent and
staggered first-use arrivals, including working RAM schema initialization.

The store sets WAL, foreign keys, secure deletion, and memory temp storage. Unix
directory/file permissions are 0700/0600, including existing history files;
Windows uses the user app-data directory's inherited ACLs, to be verified on real
Windows. Schema v1 includes sessions, provider history, segments, translations
and gaps. Assists/notes/deletion APIs are for DUTH-258/259. Readers reject a
`min_reader_version` above 1 before schema writes; additive newer versions remain
readable. `001_history.up.sql` is transactional; `.down.sql` is destructive and
only for isolated developer tests. No shared/production database is migrated.

## Validation and remaining work

Automated tests cover the embedded Silero model, WAV pipeline, source identity,
partial/final deduplication, retry generations, target changes, provider switching
and failures, late translations, consent guarding, no output audio files,
SQLCipher reopen/marker checks, vault failures, and migration up/down/up. Adapter
tests exercise token parsing and real loopback HTTP requests. The Linux smoke
uses a private PulseAudio daemon/null sink and stops its owned processes:

```sh
cargo build -p parley-audio --example pulse_smoke --locked
python3 tools/smoke-audio.py
```

## Caption UI

The main window's "Live captions" view owns the session: profile, meeting/output
language and source selection, the consent acknowledgement naming both provider
endpoints, start/stop, live provider/output-language switching, provider/capture
status, gaps/errors, the unsaved-history badge and the full transcript. It keeps
the session channel; the `captions` window never gets session commands.

`captions` is created hidden by the Rust shell with the same navigation guard:
frameless, `alwaysOnTop`, `visibleOnAllWorkspaces`, `contentProtected`. The main
window shows/hides it and `emitTo("captions")` the latest four lines after every
change; the overlay asks for a snapshot when it starts listening and reports when
it hides itself. Its capability only allows event listen/emit-to, hide and drag.
On Linux it shows the fixed screen-share notice. Closing the main window exits.

WAV paths are typed by the user as absolute paths (no dialog plugin is added).
Native macOS/Windows sources are not offered yet; those platforms see WAV only.

Not claimed: live cloud smoke with real keys, native macOS/Windows capture,
keychain/ACL checks, window level over full-screen apps on macOS, Wayland mode
selection (`GDK_BACKEND=x11`/notice, S4) and measured latency.

Dependencies added: `hound` reads WAV; `ort` runs the pinned Silero model;
SQLCipher's bundled build encrypts history; `getrandom` obtains OS randomness.
Existing Tokio/serde/futures are used for worker channels, IPC and provider JSON.
`ureq` is allowed only under `ort-sys` for its build-time archive downloader;
adapter runtime networking remains behind the shared transport.

**Supply-chain blocker:** `cargo deny` rejects the bundled `sqlcipher-src` versions
421/422 because their combined license expression includes `blessing` and
`WTFPL`, absent from the repository allowlist. No license exception was added.
duthaho must approve the license treatment or an alternative before this can
leave draft; security review must also assess the runtime/model distribution.
