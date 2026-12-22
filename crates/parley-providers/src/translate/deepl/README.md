# DeepL

`deepl` registers a translator. Configuration for DeepL API Free:

```json
{"endpoint":"https://api-free.deepl.com/v2"}
```

For API Pro use `https://api.deepl.com/v2`. The endpoint is a base URL;
queries and fragments are rejected before appending `/translate` or `/usage`.
Store the API key in the separate
`api_key` secret field. The adapter submits JSON to `POST /translate` and uses
`Authorization: DeepL-Auth-Key <secret>` through `ProviderHttp`'s opaque secret
reference. [Protocol reference](https://developers.deepl.com/api-reference/translate/request-translation).

One input text produces one final `TranslateChunk::Done`, preserving plain text.
Context is sent separately as DeepL's `context` field; no prompt/tool execution
is involved. Text and combined context each have a 32 KiB limit (at most 32
context lines). BCP-47 tags map to primary uppercase language codes, preserving
EN-US/EN-GB and PT-BR/PT-PT target variants. DeepL validates supported languages;
this adapter does not claim measured Vietnamese quality. Glossary provisioning
is not implemented and capabilities declare no glossary support. Nonempty
glossary requests fail explicitly.

Health check calls `GET /usage`, validates the usage counters, and sends no
meeting text. All HTTP calls use the shared transport, its TLS/redirect/LAN
policy, response limit, error classification and redaction, with a 15 s timeout.
Raw provider error bodies are never returned to callers. No new dependency.

Run `cargo test -p parley-providers -p parley-provider-api --locked` for fake-server
contract tests and the common contracts/transport suite. Real-key language quality,
latency and provider terms evaluation remain in DUTH-251/DUTH-262.
