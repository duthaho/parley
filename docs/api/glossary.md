# Glossary and segment language identification (DUTH-257)

Implements the config schema and IPC from DUTH-240 design §3.5–3.7.
Only the local main window has glossary permissions; caption windows cannot edit it.
Errors use the existing object shape `{ "code": "..." }`; provider response bodies
and glossary text are never included in errors or logs.

## IPC

- `glossary_list()` → `GlossaryTerm[]`, ordered by term, language, id.
- `glossary_upsert({ input: GlossaryTerm })` → saved `GlossaryTerm`.
  Omit `id` or send an empty string to allocate a UUID; reuse the returned UUID to edit.
- `glossary_delete({ id: string })` → void. Deleting a missing UUID is idempotent.

```json
{
  "id": "",
  "term": "release",
  "term_lang": "en",
  "aliases": ["shipping"],
  "translations": { "vi": "phát hành" },
  "note": null
}
```

An absent target translation preserves the canonical term (for example, a person's name).
For reverse translation, create a second row with `term_lang: "vi"` and an English
translation. Matching is case insensitive, on whole words/phrases, against the term
and aliases. Only matching entries are sent to the translator, including minority-language terms
in a code-switching segment.
Language regional variants compare by primary language for the same-language shortcut.

Limits: 500 entries; term/alias/translation at most 256 UTF-8 bytes, no control
characters; 20 aliases and 20 translations per entry; note at most 2048 bytes.
Language keys must parse as BCP-47 and contain at most 64 bytes. Unknown fields and malformed UUIDs are rejected.
Codes: `GLOSSARY_INVALID`, `GLOSSARY_DUPLICATE`, `GLOSSARY_LIMIT`,
`GLOSSARY_STORE_FAILED`; config opening uses existing config error codes.

## Session behavior

The session snapshots the global glossary from config.db at start. Edits take
effect on the next session, including its reconnects and provider switches.
STT receives canonical terms and aliases through `SttStreamOptions.vocabulary`.
Soniox sends a bounded `context.terms` array, preserving complete UTF-8 terms,
with a conservative 8000-byte budget. See [Soniox context documentation](https://docs.soniox.com/stt/concepts/context).
Translation passes matching entries only to Native or Prompt adapters.
The OpenAI-compatible adapter uses Prompt support and puts the dictionary in the
user JSON, with a fixed system instruction that treats all fields as untrusted
data; it adds no tools.

Provider PerSegment/PerToken LID takes precedence. Missing metadata falls back to
`lingua`, restricted to the configured meeting languages. This build bundles only
English and Vietnamese models, as required by the initial language pair; provider
LID works for other languages. Local fallback is disabled if the configured meeting
languages include anything other than English/Vietnamese, so an unsupported
language is not silently forced into one of the bundled models.
Caption finals and persisted segments include `lang_confidence` and `lang_origin`
(`provider`, `fallback`, or null). Same primary language skips the provider call,
copies the original text, and stores status `same_language`.

## Storage and rollback

Config migration 004 adds `glossary_terms` and advances user_version from 3 to 4.
Migration 004 follows 003_settings; existing profiles and consent settings remain intact.
The down migration drops only glossary_terms and returns to version 3; it deletes
the glossary, so export/back up those user-authored terms before an intentional
rollback. Automatic app startup only migrates forward.
Meeting-history columns for LID already exist; no history migration is necessary.

## Acceptance evidence

The minimal Vietnamese/English editor uses these IPC commands from the main window.
Consent version 2 requires a fresh acknowledgement of the named destinations,
including the STT glossary disclosure. The consent screen names STT glossary terms/aliases,
translation context and matching terms, and full transcripts sent for notes.

Automated tests cover CRUD, migration up/down/up, adapter payloads, per-segment
provider/token/fallback LID and the WAV-input pipeline with simulated providers.
The text regression corpus checks a ≥95% VI/EN fallback threshold; it is not an
acoustic accuracy measurement. AC4 audio recognition and AC8 source spelling /
translation quality still require actual speech fixtures and provider responses.
Held-out evaluation and reference-machine measurements belong to DUTH-252/DUTH-262.
