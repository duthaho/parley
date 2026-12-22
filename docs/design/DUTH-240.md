# DUTH-240: Technical design — Parley MVP

Spec: `docs/specs/DUTH-240.md` (approved, PR #1). This document answers the plan-step design input: shell, pipeline, adapter contracts, audio capture per OS, local storage schema, reference providers with license check, and stage-1 spikes. Test plan (Diễm-QA) and threat model (Hoàng-Security) are separate inputs; where they own a decision this doc says so.

## 1. Goals and non-goals of this design

Goals
- Pick the shell and process architecture that can meet AC1–AC17 on macOS, Windows and Ubuntu.
- Fix the contracts the Build Team codes against: provider adapter traits (AC12), core ↔ UI IPC, error codes, local store schemas and key lifecycle (AC13, AC16, D1).
- Name what must be proven by spikes before UI work starts.

Non-goals
- Prompt wording for assist and notes (implementation detail, owned by the assist sub-issue; injection controls come from the threat model).
- Evaluation dataset and thresholds (Diễm-QA).
- Phase-2 TTS / virtual microphone. The adapter registry reserves a `tts` kind so phase 2 adds no new mechanism, but no trait is defined now.

## 2. Shell decision

| Option | For | Against |
|---|---|---|
| **Tauri v2** (Rust core + system webview) | ~10–20 MB installer, low idle RAM; Rust is where audio capture, VAD and local whisper live anyway; first-party updater with signed feed, bundler for dmg/NSIS/AppImage/deb (AC17); `keyring` and `windows`/`screencapturekit` crates are Rust-native; Apache-2.0 OR MIT | Three different webviews (WKWebView, WebView2, WebKitGTK) — CSS/feature drift, WebKitGTK is the weakest; smaller ecosystem than Electron |
| Electron | One Chromium everywhere, huge ecosystem | 150 MB+ installers, ~300 MB RAM next to a meeting app that already uses a lot; audio capture still needs native addons per OS, so we write native code anyway |
| Native per OS (Swift / C# / GTK) | Best OS integration | Three UIs to build and keep in sync; not viable for the team size |
| Flutter desktop | One renderer | Audio capture still native per OS via plugins; weaker desktop window control (always-on-top, content protection) |

**Decision: Tauri v2**, as the spec proposes. Rust workspace for everything below the UI; the UI is a thin TypeScript + Svelte 5 + Vite app (free, MIT) that only renders and sends commands. No business logic in the webview, so webview drift only affects rendering.

WebKitGTK risk is covered by spike S4 (caption window on Ubuntu 22.04 and 24.04).

## 3. Architecture

### 3.1 Process and crate layout

Single process. The Rust core runs on a Tokio runtime inside the Tauri app; the UI talks to it only through Tauri commands and a per-session `Channel`.

```
parley/
  app/                      Tauri v2 app (src-tauri) — wiring only
  ui/                       Svelte + TS, i18n catalogs vi/en (AC17)
  crates/
    parley-audio/           capture per OS, resample, ring buffers
    parley-core/            session, pipeline, segmenter, assist, notes, event bus
    parley-provider-api/    traits, descriptor, errors — the ONLY crate adapters depend on
    parley-providers/       all adapters, one directory each (see 3.4)
    parley-store/           config store (SQLite) + history store (SQLCipher / in-memory), migrations, export
    parley-secrets/         keyring wrapper (AC13)
  tools/bench/              CLI: replay WAV in real time through adapters (S5, AC2/AC7)
```

### 3.2 Pipeline

```mermaid
flowchart LR
  subgraph capture[parley-audio]
    SYS[System output loopback<br/>source=remote] --> RS1[Resample 16 kHz mono]
    MIC[Microphone<br/>source=mic] --> RS2[Resample 16 kHz mono]
  end
  RS1 --> VAD1[Silero VAD]
  RS2 --> VAD2[Silero VAD]
  VAD1 --> STT1[STT stream remote]
  VAD2 --> STT2[STT stream mic]
  STT1 --> SEG[Segmenter<br/>partial/final, lang ID]
  STT2 --> SEG
  SEG -->|partial| UI[Caption window]
  SEG -->|final| TR[Translator<br/>+context +glossary]
  TR -->|delta/final| UI
  SEG --> DB[(Session store<br/>SQLCipher or in-memory)]
  TR --> DB
  DB --> AS[Assist: catch-up, reply]
  DB --> NOTES[Notes after session]
  AS --> UI
  NOTES --> UI
```

- **Two independent chains**, one per source (`remote`, `mic`). Each has its own STT stream, so the source label in AC3 is structural, not guessed.
- **Audio** never touches disk (AC16): fixed-size in-memory ring buffers (30 s per source), frames of 20 ms `f32` mono 16 kHz.
- **VAD** (Silero VAD v5 via ONNX Runtime, `ort` crate) runs before STT: it drops silence (cost, privacy) and provides segment boundaries for providers that are not streaming (local whisper). Cloud streaming providers still do their own endpointing; VAD only gates audio.
- **Segmenter** turns `SttEvent`s into caption segments: shows partials immediately (original text), commits a segment on `Final`, assigns `seq`, attaches language (provider LID or fallback, 3.5).
- **Translation** runs per committed segment, streaming tokens to the UI. Context = the previous 6 committed segments of the session (both sources) + glossary entries whose term or alias appears in the segment. If segment language == output language, no call is made and the line shows the original only, marked `same_language`.
- **Output language change** (AC6): the session holds the target language in a `watch` channel; segments committed after the change use the new value. No restart.
- **Assist** (catch-up, reply) and **notes** use a third adapter kind, `llm` (chat completion), reading committed segments through the `SessionStore` trait (3.7.2), so they work the same whether history is persisted or ephemeral. They run on the same runtime but on a separate bounded task pool so they never block captions.
- **Notes** (AC11) start when the session ends. A 60-minute meeting is ~9–12k words (~15–20k tokens): a single call when the model's context allows, otherwise map-reduce over 15-minute chunks run in parallel. Output is JSON validated against the schema in 3.7; one retry on invalid JSON, then `LLM_OUTPUT_INVALID`.

### 3.3 Latency budget (AC2: ≤ 2.0 s p50 / ≤ 3.5 s p90 from end of phrase)

| Stage | p50 budget | p90 budget | Note |
|---|---|---|---|
| Capture + resample + VAD | 60 ms | 100 ms | 20 ms frames |
| STT endpoint → final | 700 ms | 1 300 ms | provider endpointing; decided by S5 |
| Translation (full line) | 900 ms | 1 700 ms | streaming; small fast model |
| Store + IPC + render | 50 ms | 100 ms | |
| **Total** | **1 710 ms** | **3 200 ms** | ~300 ms headroom |

Measurement: `t0` = end of phrase in the replayed WAV (ground-truth timestamp in the eval set), `t1` = UI reports the translated line fully rendered (UI sends an ack event with the segment id; the bench harness can also stop at the core's `translation.final` and add a measured constant for render). Results go to `docs/bench/` with machine, OS and providers (spec rule).

If S5 shows translation of a full line cannot fit, fallback (decided at S5, not now): translate stable prefixes speculatively and replace on final.

### 3.4 Provider adapters (AC12)

**Rule:** adding a provider changes only `crates/parley-providers/src/<kind>/<adapter-id>/**`, plus new third-party dependency lines in `crates/parley-providers/Cargo.toml` and `Cargo.lock`. Nothing in core, app, UI or store. Adapters reach the network only through `ProviderInit.http` (3.4.1).

How this holds:
1. **Self-registration.** Each adapter submits a `ProviderDescriptor` with `inventory::submit!`. Core enumerates descriptors at startup; there is no central list.
2. **Module discovery.** `parley-providers/build.rs` scans `src/{stt,translate,llm}/*/mod.rs` and generates the `mod` declarations, so no hand-edited `mod` list.
3. **Settings UI is generated** from each descriptor's JSON Schema (`config_schema`) and `secret_fields`, with localized labels carried inside the descriptor (vi/en). The UI has no per-provider code.
4. **Generic adapters** make many providers config-only: `openai-compatible` (translate + llm: OpenAI, Groq, OpenRouter, Ollama, vLLM, LM Studio…) and `whisper-http` (STT: whisper.cpp server `/inference`, faster-whisper-server `/v1/audio/transcriptions`).
5. **CI guard:** a check that a PR labeled `provider` touches only `crates/parley-providers/src/<kind>/<id>/**`, `crates/parley-providers/Cargo.toml` and `Cargo.lock`. Changes to the two manifest files are limited to dependency lines (the check diffs `[dependencies]` only). This is the automated test for AC12.

Contract (`parley-provider-api`):

```rust
pub enum ProviderKind { Stt, Translate, Llm /* Tts reserved, phase 2 */ }

pub struct ProviderDescriptor {
    pub id: &'static str,                 // "soniox", "openai-compatible", "deepl"
    pub kind: ProviderKind,
    pub display_name: LocalizedText,      // { en, vi }
    pub config_schema: fn() -> serde_json::Value, // JSON Schema, non-secret fields
    pub secret_fields: &'static [SecretField],    // e.g. api_key; stored in keychain only
    pub locality: Locality,               // Cloud | Local (shown in UI and consent text)
    pub factory: fn(ProviderInit) -> Result<ProviderInstance, ProviderError>,
}
inventory::collect!(ProviderDescriptor);

pub struct ProviderInit {
    pub config: serde_json::Value,        // validated against config_schema by core
    pub secrets: SecretMap,               // resolved from keychain by core, zeroized on drop
    pub http: ProviderHttp,               // the only network path, see 3.4.1
}

pub enum ProviderInstance { Stt(Box<dyn SttProvider>), Translate(Box<dyn Translator>), Llm(Box<dyn ChatModel>) }

// ---- STT ----
#[async_trait]
pub trait SttProvider: Send + Sync {
    fn capabilities(&self) -> SttCapabilities;
    async fn open_stream(&self, opts: SttStreamOptions) -> Result<Box<dyn SttStream>, ProviderError>;
    async fn health_check(&self) -> Result<(), ProviderError>;   // "Test connection" button
}

pub struct SttCapabilities {
    pub mode: SttMode,                    // Streaming | Segmented (core feeds VAD segments)
    pub partials: bool,
    pub language_id: LanguageIdSupport,   // None | PerSegment | PerToken
    pub max_language_hints: u8,           // 0 = auto only
    pub custom_vocabulary: VocabularySupport, // None | Boost { max_terms } | Prompt { max_chars }
    pub languages: LanguageSet,           // BCP-47 list or Any
}

pub struct SttStreamOptions {
    pub source: AudioSource,              // Remote | Mic
    pub sample_rate_hz: u32,              // always 16_000 in MVP
    pub language_hints: Vec<LanguageTag>, // session "meeting languages", e.g. [vi, en]
    pub vocabulary: Vec<String>,          // glossary terms + aliases, adapter truncates to its limit
}

#[async_trait]
pub trait SttStream: Send {
    async fn send(&mut self, frame: AudioFrame) -> Result<(), ProviderError>; // 20 ms f32 mono
    async fn next_event(&mut self) -> Option<Result<SttEvent, ProviderError>>;
    async fn close(self: Box<Self>) -> Result<(), ProviderError>;              // flush finals
}

pub enum SttEvent {
    Partial { utterance_id: u64, text: String },
    Final {
        utterance_id: u64, text: String,
        start_ms: u64, end_ms: u64,                      // relative to stream start
        language: Option<LanguageTag>, language_confidence: Option<f32>,
        tokens: Option<Vec<SttToken>>,                   // with per-token language if PerToken
    },
}

// ---- Translation ----
#[async_trait]
pub trait Translator: Send + Sync {
    fn capabilities(&self) -> TranslateCapabilities;     // streaming, glossary: Native|Prompt|None, context: bool, languages
    async fn translate(&self, req: TranslateRequest) -> Result<TranslateStream, ProviderError>;
    async fn health_check(&self) -> Result<(), ProviderError>;
}

pub struct TranslateRequest {
    pub text: String,
    pub source: Option<LanguageTag>,
    pub target: LanguageTag,
    pub context: Vec<ContextLine>,        // previous segments, original text + source label
    pub glossary: Vec<GlossaryEntry>,     // only entries matched in `text`
}
pub type TranslateStream = BoxStream<'static, Result<TranslateChunk, ProviderError>>;
pub enum TranslateChunk { Delta(String), Done { text: String } }

// ---- LLM (assist, notes, translation via openai-compatible) ----
#[async_trait]
pub trait ChatModel: Send + Sync {
    async fn complete(&self, req: ChatRequest) -> Result<ChatStream, ProviderError>; // messages, max_tokens, json_schema: Option
    async fn health_check(&self) -> Result<(), ProviderError>;
}

// ---- Errors (one type for all adapters) ----
pub struct ProviderError { pub kind: ProviderErrorKind, pub retryable: bool, pub message: String /* redacted again by core, see 3.4.1 */ }
pub enum ProviderErrorKind { Auth, RateLimited { retry_after_ms: Option<u64> }, Timeout, Network,
                             UnsupportedLanguage, InvalidConfig, QuotaExceeded, Provider }
```

Session supervisor (core, AC14): on a retryable error it reopens the stream with backoff 0.5 s → 1 s → 2 s → 4 s (max 4 tries). On a non-retryable error or exhausted retries it emits `provider.status{state:"failed"}`, keeps capture running, marks a gap, and waits. `session_switch_provider` swaps the instance in place; the transcript and session id are unchanged. Translation failures leave the original line visible with `translation_error` set.

**MVP adapter set** (AC12): STT `soniox`, `azure-speech` (cloud, see §6), `whisper-local` (whisper.cpp embedded via `whisper-rs`, models downloaded on demand, SHA-256 pinned, see 3.4.1), `whisper-http`; translate `openai-compatible`, `deepl`; llm `openai-compatible`.

#### 3.4.1 Shared network client (security contract)

Adapters reach the network **only** through `ProviderInit.http` (`ProviderHttp`, implemented in `parley-provider-api`). It is the single enforcement point for the threat model's network controls (T1.2, T2.4, T2.5, T5.1, T5.2):

```rust
pub struct ProviderHttp { /* opaque; built by core per profile */ }
impl ProviderHttp {
    pub async fn request(&self, req: HttpRequest) -> Result<HttpResponse, ProviderError>;   // body size-limited
    pub async fn websocket(&self, req: WsRequest) -> Result<WsConnection, ProviderError>;    // for Soniox, Azure, etc.
    pub fn secret(&self, field: &str) -> SecretRef;   // placeholder resolved inside the client, so adapters never format secrets into strings
}
```

| Rule | Value |
|---|---|
| TLS | `rustls` with the platform certificate verifier. No option to accept invalid certificates exists in the API. |
| Schemes | `https` / `wss` always. `http` / `ws` only when the resolved host is loopback (`127.0.0.0/8`, `::1`). Any other host over plain HTTP needs `allow_insecure_network = true` on that profile, set by the user behind a warning; even then **no secret is attached** — requests that reference a `SecretRef` fail with `PROVIDER_CONFIG_INVALID`. |
| Redirects | Same-origin only, max 3. A cross-origin redirect is an error (auth headers are never forwarded). |
| Limits | Connect timeout 10 s, request timeout 60 s (overridable down, not up, by the adapter), response body ≤ 16 MiB, WebSocket message ≤ 1 MiB. |
| Redaction | Done in the client and again in core before anything reaches logs or the UI: headers `Authorization`, `x-api-key`, `api-key`, `Ocp-Apim-Subscription-Key`, `xi-api-key`; query params `key`, `token`, `api_key`, `access_token`; every secret value of the profile wherever it appears (URL, error body, `ProviderError.message`). Error bodies are truncated to 512 bytes after redaction. |
| Proxy | System proxy honored; no per-adapter override. |

Bypass is blocked mechanically: `cargo deny` `bans` forbids `parley-providers` from depending directly on `reqwest`, `hyper`, `hyper-util`, `tokio-tungstenite`, `tungstenite`, `ureq`, `isahc`, `surf`, `curl` (only `parley-provider-api` may). The CI path guard of rule 5 keeps adapters from editing that deny list.

**Local model downloads** (`whisper-local`, T6.5; DUTH-294 delta v1+v2, security approved): use a separate credential-free `ModelStore`, never `ProviderHttp::request`. Core owns one registry for the process, rooted at `<app_data_dir>/models`, and passes a namespace `<adapter-id>/` through `ProviderInit.models`. Constructing/scoping the store and querying state perform no filesystem or ACL work. Directory creation and tightening to `0700` happen only on model use (`open`, or the background task started by `ensure`), including pre-existing directories. Windows uses `SetNamedSecurityInfoW` with a fresh protected DACL granting only the current user, through `windows-sys`; no PowerShell or child process is required. Directory/ACL failure returns `PROVIDER_ERROR` at that model boundary and cannot break settings startup or preparation of a cloud adapter. Adapters receive only verified read paths. Part files use `create_new` and Unix mode `0600` from creation; Windows files inherit the protected directory ACL.

`ModelSpec { id, url, sha256, size }` is static adapter source data. `validate()` runs before filesystem/socket access in `ensure` and `open`: id matches `[a-z0-9][a-z0-9._-]{0,63}` without `..`, exact size is in `1..=MAX_MODEL_BYTES` (constant **2 GiB**). `MODEL_SOURCES` is a constant allowlist of `(huggingface.co, ggerganov/whisper.cpp)`. The complete raw initial URL must match `https://<host>/<repo>/resolve/<40 lowercase hex commit>/<filename>`; filename matches `[A-Za-z0-9_-][A-Za-z0-9._-]{0,127}` without `..`. No percent encoding, empty segments, subdirectories, query, fragment, userinfo or explicit port. Parsing must preserve the exact raw string. Adding models in the same repo needs only an adapter change; adding sources needs provider-api and security review. Runtime URLs/custom models are not supported; use `whisper-http` instead.

The separate rustls/platform-verifier client uses system proxy settings, manual redirects (at most **5**), no cookies, Referer, Authorization or adapter headers, and `Accept-Encoding: identity` with decompression disabled. Every hop requires HTTPS/443, no userinfo/fragment, and a domain host equal to `huggingface.co` or ending at the DNS-label boundary in `.hf.co` / `.huggingface.co`. IP literals, trailing dots, IDN/punycode labels and apex `hf.co` are rejected; host comparison is ASCII case insensitive. Signed CDN queries are preserved. No release-build HTTP/loopback exception exists; the loopback override exists only in `cfg(test)` unit tests.

Connect timeout is **10 s**; headers at each hop and inactivity between body chunks are limited to **30 s**. There is no overall timeout and no resume. A mismatched Content-Length fails before body access; streaming stops immediately above exact size, and rejects a short body. Bytes are hashed while writing `<id>.<random>.part` in the same directory, then `sync_all` and atomic rename publish `<id>.bin` only after size/SHA-256 match. A drop guard closes and removes the part on every failure/cancellation. Stale parts for that model are cleaned on the next attempt. `open()` verifies size and SHA-256 before **every** load; corruption deletes the file where possible and returns `PROVIDER_CONFIG_INVALID` even if Windows prevents deletion. The same-user hash-to-load TOCTOU risk is accepted under §3.7.1.

`state()` returns `Absent` for a valid spec not yet requested/verified, without inspecting files. `ensure(&'static ModelSpec)` returns immediately with `Ready`, `Downloading { bytes_done, bytes_total }` or `Failed { code }`, starting one shared task per `(adapter, model id)` when needed. Existing cache verification also happens in that task. Tasks retain only the store registry via `Arc`, never the caller/provider instance. Caller future/instance drop leaves the download running. A failure stores only its stable code, with a **30 s** monotonic retry cooldown. At application exit core awaits `cancel_all()` (abort signal plus joins, bounded to **5 s**) so guards remove parts before shutdown. This async completion deliberately clarifies the originally synchronous delta sketch to satisfy security L2. Abrupt process kill may leave a part for next-start cleanup.

`ModelNotReady` maps to retryable `PROVIDER_MODEL_DOWNLOADING`. PR 2 will make `whisper-local` health checks and `open_stream` call `ensure`: return this code promptly while downloading, otherwise `open` then load. Core retains its 10 s health-check and 15 s stream-opening timeouts and existing supervisor retry behavior. Source/redirect/size/hash failures use `PROVIDER_CONFIG_INVALID`; timeout/network errors are retryable `PROVIDER_TIMEOUT`/`PROVIDER_NETWORK`; IO and HTTP status failures use nonretryable `PROVIDER_ERROR`. Messages are fixed, without URLs, paths or remote bodies.

Policy constants have exact-value unit assertions and `models.rs` is covered by CODEOWNERS. Branch protection must require code-owner reviews for that file to enforce ownership; when unavailable/disabled, the constant assertion test is the primary policy-change guard.

### 3.5 Language detection (AC4)

Order of precedence per committed segment:
1. Provider LID (`PerToken` → majority language by characters; `PerSegment` → as given).
2. Fallback: `lingua` (Apache-2.0) restricted to the session's meeting languages, run on the final text. Vietnamese is easy to separate from English on text thanks to diacritics; mixed segments take the majority language and keep the minority-language spans in `tokens` for display.

The session's "meeting languages" (default `[vi, en]`) are hints, not a fixed pair (G2).

### 3.6 Core ↔ UI contract (Tauri IPC)

Commands (all return `Result<T, AppError>`):

| Command | Request | Response |
|---|---|---|
| `consent_status` / `consent_ack` | `{ profile_ids }` / `{ version, profile_ids }` | `{ version, acked, providers }` (AC15). The consent text names the enabled providers and says that meeting audio, transcripts, context lines and matching glossary terms are sent to them (T1.3). An ack is stored per destination (profile, adapter, endpoint) in `settings.consent.acked_version`; a new destination asks again. `session_start` and `notes_regenerate` check it in core. |
| `session_start` | `{ title?, meeting_langs: [tag], output_lang, stt_profile_id, translate_profile_id, llm_profile_id?, capture: { remote: bool, mic: bool }, channel }` | `{ session_id, history: "persistent" \| "ephemeral", history_reason? }` — fails `CONSENT_REQUIRED` if not acked |
| `session_stop` | `{ session_id }` | `{ ended_at }`; triggers notes |
| `session_set_output_lang` | `{ session_id, lang }` | `()` (AC6) |
| `session_switch_provider` | `{ session_id, kind, profile_id }` | `()` (AC14) |
| `assist_catchup` | `{ session_id, minutes = 3, lang }` | `{ request_id }`, result streamed as `assist.*` (AC9) |
| `assist_reply` | `{ session_id, intent, intent_lang?, target_lang? }` | `{ suggestions: [string; 2..=3] }` (AC10) |
| `notes_get` / `notes_regenerate` | `{ session_id }` / `{ session_id, llm_profile_id }` | `{ status: none \| generating \| ready \| failed, notes?: Notes (3.7), error_code? }` (AC11) |
| `notes_export_markdown` | `{ session_id, locale }` | `{ saved: bool }` — core opens the native save dialog and writes the file; the webview never passes a path. Content is HTML-escaped (T4.5). |
| `session_list` / `session_get` / `session_delete` | | (AC16) |
| `glossary_list` / `glossary_upsert` / `glossary_delete` | `GlossaryTerm` | (AC8) |
| `provider_adapters` | | descriptors (schema, secret fields, labels) |
| `provider_profile_save` | `{ id?, adapter_id, name, config, secrets? }` | `{ id }` — secrets go to keychain only (AC13); with no keychain the request can set `session_only: true` (3.8) |
| `provider_profile_get` / `provider_profile_list` | | profiles with `has_secret` and a masked hint only — never the secret |
| `provider_profile_test` | `{ id }` | `{ ok, latency_ms }` |
| `history_status` | | `{ mode: "persistent" \| "ephemeral", reason? }` (3.7.3) |
| `history_reset` | `{ confirm: "RESET" }` | `{ mode }` — only allowed in `STORE_KEY_MISSING` / `STORE_KEY_MISMATCH` |

Channel events (session-scoped): `capture.status`, `caption.partial {segment_tmp_id, source, text}`, `caption.final {segment_id, source, seq, start_ms, end_ms, lang, text}`, `translation.delta {segment_id, lang, delta}`, `translation.final {segment_id, lang, text}`, `translation.error`, `provider.status {kind, state: ok|retrying|failed, error_code}`, `session.gap {source, from_ms, to_ms}`, `assist.delta/assist.done`, `notes.ready`.

`AppError { code, message_key, detail? }` codes: `CONSENT_REQUIRED`, `CAPTURE_PERMISSION_DENIED`, `CAPTURE_DEVICE_UNAVAILABLE`, `CAPTURE_UNSUPPORTED`, `KEYCHAIN_UNAVAILABLE`, `KEYCHAIN_LOCKED`, `PROVIDER_AUTH`, `PROVIDER_RATE_LIMITED`, `PROVIDER_TIMEOUT`, `PROVIDER_NETWORK`, `PROVIDER_QUOTA`, `PROVIDER_UNSUPPORTED_LANGUAGE`, `PROVIDER_CONFIG_INVALID`, `PROVIDER_ERROR`, `LLM_OUTPUT_INVALID`, `SESSION_NOT_FOUND`, `SESSION_ACTIVE`, `STORE_ERROR`, `STORE_MIGRATION_FAILED`, `STORE_KEY_MISSING`, `STORE_KEY_MISMATCH`, `PROVIDER_MODEL_DOWNLOADING`. `message_key` maps to vi/en UI strings.

`PROVIDER_MODEL_DOWNLOADING` is append-only and retryable. Its `message_key` is the same stable code, as used by the vi/en error dictionaries: English “Downloading the speech recognition model. Try again in a few minutes.”; Vietnamese “Đang tải model nhận dạng giọng nói, thử lại sau ít phút.” No download URL, local path or provider error body crosses IPC.

### 3.7 Local storage (AC16, D1)

D1 (duthaho, 2026-12-12): meeting content is encrypted at rest with SQLCipher, key in the OS keychain; without a keychain captions still work but history is not stored. To keep that promise without losing settings or assist, storage is split by what it holds.

#### 3.7.1 Two stores

| Store | File | Holds | Encryption | Without keychain |
|---|---|---|---|---|
| **Config store** | `config.db` | `provider_profiles` (non-secret config), `glossary_terms`, `settings` (incl. `consent.acked_version`) | none — holds no meeting content and no secrets | works normally |
| **History store** | `history.db` | `sessions`, `session_providers`, `segments`, `translations`, `gaps`, `assists`, `notes` | SQLCipher 4, 256-bit raw key | not opened; sessions run on an ephemeral store |

Both files live in the OS app-data dir (`app_data_dir()`): directory `0700`, files `0600` on macOS and Linux, user-only ACL on Windows (T3.1). Both are opened through `rusqlite` with feature `bundled-sqlcipher-vendored-openssl` (one SQLite build; `config.db` is opened without a key). On the history store the first statement after open is `PRAGMA key`; then, on every connection: `journal_mode=WAL`, `foreign_keys=ON`, `secure_delete=ON`, `temp_store=MEMORY` (sort/index temp data never hits disk).

The glossary stays in the config store on purpose: it is user-written, needed by every session, and losing it on a machine without a keychain would break AC8 there. It can contain names; the consent text says glossary terms are sent to STT and translation providers (T1.3), and the file is protected by permissions, not encryption.

#### 3.7.2 Session store abstraction

Everything that reads or writes meeting content — segmenter, translation, assist, notes, export — goes through one trait, so the pipeline does not know which mode it runs in:

```rust
pub trait SessionStore: Send + Sync {
    fn mode(&self) -> HistoryMode;                       // Persistent | Ephemeral
    fn begin_session(&self, s: NewSession) -> Result<SessionId, StoreError>;
    fn append_segment(&self, seg: Segment) -> Result<(), StoreError>;
    fn upsert_translation(&self, t: Translation) -> Result<(), StoreError>;
    fn segments_since(&self, id: SessionId, from_ms: u64) -> Result<Vec<SegmentWithTranslations>, StoreError>; // catch-up
    fn segments_all(&self, id: SessionId) -> Result<Vec<SegmentWithTranslations>, StoreError>;               // notes
    fn record_assist(&self, a: Assist) -> Result<(), StoreError>;
    fn put_notes(&self, n: Notes) -> Result<(), StoreError>;
    fn end_session(&self, id: SessionId, status: SessionStatus) -> Result<(), StoreError>;
    fn delete_session(&self, id: SessionId) -> Result<(), StoreError>;
}
```

- **Persistent:** `history.db`, encrypted.
- **Ephemeral:** a SQLCipher `:memory:` database keyed with a random per-session key held only in RAM, same history schema (same migrations), one per session. **A plain unencrypted history DB is never created on disk.** Parley writes it to no file, so assist (AC9, AC10) and notes (AC11) work exactly as in persistent mode. It is dropped when the user closes that session's view, starts another session, or quits; until then notes can be read and exported. The UI shows a permanent "History is not saved on this machine" badge with the reason code.
- **Accepted MVP risk:** the OS can still page the ephemeral store's memory (and the session key) out to swap or a hibernation file. Parley does not lock these pages in RAM in the MVP; OS disk encryption (FileVault, BitLocker, LUKS) is the mitigation.

`session_start` returns `history: "persistent" | "ephemeral"` and, when ephemeral, the reason (`KEYCHAIN_UNAVAILABLE`, `KEYCHAIN_LOCKED`, `STORE_KEY_MISSING`, `STORE_KEY_MISMATCH`).

#### 3.7.3 History key lifecycle

Key: 32 random bytes from the OS CSPRNG, stored in the keychain under service `app.parley.desktop`, account `db-key`, applied as a raw key (`PRAGMA key = "x'<64 hex>'"`, no passphrase KDF). The key is held in a `zeroize` buffer and never crosses IPC.

The history store is opened lazily at app start and retried at each `session_start` while not open:

| Keychain | Key in keychain | `history.db` exists | Result |
|---|---|---|---|
| unavailable / locked | — | any | Ephemeral, `KEYCHAIN_UNAVAILABLE` / `KEYCHAIN_LOCKED`. `history.db` untouched. |
| available | no | no | **First run:** generate key → write to keychain → read back and compare → create `history.db` with it. If DB creation fails, delete the key. A DB never exists before its key is safely stored. |
| available | yes | yes | Open, then `SELECT count(*) FROM sqlite_master`. Success → Persistent. Decrypt failure → `STORE_KEY_MISMATCH`, Ephemeral. |
| available | no | yes | `STORE_KEY_MISSING` (new machine, keychain reset, profile restore). Ephemeral. **Never** generate a new key while the old DB exists. |
| available | yes | no | DB was deleted outside the app: create a new DB with the existing key. |

For `STORE_KEY_MISSING` / `STORE_KEY_MISMATCH` the UI offers two actions:
- **Keep and retry** (default): nothing changes; the user can restore the keychain entry (e.g. from a keychain backup) and reopen.
- **Reset history:** `history_reset { confirm: "RESET" }` deletes `history.db`, `-wal`, `-shm` and any migration backup, deletes the old key entry if present, then runs the first-run path. Irreversible; the dialog says so and states that exported Markdown files are not affected.

Config store and keychain loss: provider profiles survive (config is in `config.db`), only their secrets are gone; the profile shows "key missing" and asks for it again.

#### 3.7.4 Migrations and rollback

- `rusqlite_migration`, forward-only, one migration list per store, version in `PRAGMA user_version`. A `meta` table in each store records `min_reader_version`.
- **Migrations are additive only:** new tables, new indexes, new columns that are nullable or have a default. No rename, drop or type change in place. A breaking change is done expand/contract over two releases, and the contract step ships only once the release before the expand step can no longer be a rollback target. An additive migration does not raise `min_reader_version`.
- **Opening a newer DB:** the app opens a store whose `user_version` is higher than its own as long as `min_reader_version <= its own version`; it ignores unknown tables and columns. Only when `min_reader_version` is higher does it stop with `STORE_MIGRATION_FAILED` (data untouched; history goes ephemeral, config falls back to defaults in memory without writing).
- **Rollback builds (T6.2):** a rollback rebuilds old code under a higher version number. It must carry every migration already shipped — migrations are append-only and never reverted; only code rolls back. CI check on the release job: the migrations directory of the build being released contains every migration of the previous release tag, byte-identical (same ids, same SQL hash).
- Backup before a migration: file copy in the same directory with the same permissions (the history backup stays encrypted), deleted after success (T3.4).

#### 3.7.5 Schemas v1

Config store (`config.db`, plain):

```sql
CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);   -- min_reader_version
CREATE TABLE glossary_terms (                 -- global, not per session (MVP)
  id              TEXT PRIMARY KEY,
  term            TEXT NOT NULL,
  term_lang       TEXT NOT NULL,
  aliases         TEXT NOT NULL DEFAULT '[]', -- JSON array: spoken variants / misspellings
  translations    TEXT NOT NULL DEFAULT '{}', -- JSON { "<lang>": "<text>" }; empty = keep as is
  note            TEXT,
  updated_at      INTEGER NOT NULL,
  UNIQUE (term, term_lang)
);

CREATE TABLE provider_profiles (
  id              TEXT PRIMARY KEY,
  adapter_id      TEXT NOT NULL,
  kind            TEXT NOT NULL,
  name            TEXT NOT NULL,
  config          TEXT NOT NULL,              -- JSON, non-secret only
  has_secret      INTEGER NOT NULL DEFAULT 0, -- secret lives in keychain, service "app.parley.desktop", account "profile:<id>"
  updated_at      INTEGER NOT NULL
);

CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL); -- JSON values, incl. consent.acked_version
```

History store (`history.db`, SQLCipher; same schema for the ephemeral in-memory store):

```sql
CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);   -- min_reader_version

CREATE TABLE sessions (
  id              TEXT PRIMARY KEY,           -- UUIDv7
  title           TEXT,
  started_at      INTEGER NOT NULL,           -- unix ms
  ended_at        INTEGER,
  status          TEXT NOT NULL CHECK (status IN ('active','ended','interrupted')),
  meeting_langs   TEXT NOT NULL,              -- JSON array of BCP-47
  output_lang     TEXT NOT NULL,              -- latest value
  app_version     TEXT NOT NULL
);

CREATE TABLE session_providers (              -- history, supports mid-session switch (AC14)
  session_id      TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
  kind            TEXT NOT NULL CHECK (kind IN ('stt','translate','llm')),
  adapter_id      TEXT NOT NULL,
  profile_id      TEXT,                       -- refers to config.db; no FK across files
  from_ms         INTEGER NOT NULL,
  PRIMARY KEY (session_id, kind, from_ms)
);

CREATE TABLE segments (
  id              TEXT PRIMARY KEY,           -- UUIDv7
  session_id      TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
  source          TEXT NOT NULL CHECK (source IN ('remote','mic')),
  seq             INTEGER NOT NULL,           -- per session, both sources, commit order
  start_ms        INTEGER NOT NULL,           -- relative to session start
  end_ms          INTEGER NOT NULL,
  lang            TEXT,
  lang_confidence REAL,
  lang_origin     TEXT CHECK (lang_origin IN ('provider','fallback')),
  text            TEXT NOT NULL,
  UNIQUE (session_id, seq)
);
CREATE INDEX segments_session_time ON segments(session_id, start_ms);

CREATE TABLE translations (
  segment_id      TEXT NOT NULL REFERENCES segments(id) ON DELETE CASCADE,
  target_lang     TEXT NOT NULL,
  text            TEXT,                       -- NULL when failed
  status          TEXT NOT NULL CHECK (status IN ('ok','same_language','failed')),
  adapter_id      TEXT NOT NULL,
  created_at      INTEGER NOT NULL,
  PRIMARY KEY (segment_id, target_lang)
);

CREATE TABLE gaps (
  session_id      TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
  source          TEXT NOT NULL,
  from_ms         INTEGER NOT NULL,
  to_ms           INTEGER NOT NULL,
  reason          TEXT NOT NULL               -- error code
);

CREATE TABLE assists (
  id              TEXT PRIMARY KEY,
  session_id      TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
  kind            TEXT NOT NULL CHECK (kind IN ('catchup','reply')),
  input           TEXT,                       -- user intent (reply) or minutes (catchup)
  output          TEXT NOT NULL,              -- JSON
  created_at      INTEGER NOT NULL
);

CREATE TABLE notes (
  session_id      TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,
  schema_version  INTEGER NOT NULL,           -- version of the JSON below
  content         TEXT NOT NULL,              -- JSON, see below
  adapter_id      TEXT NOT NULL,
  created_at      INTEGER NOT NULL
);
```

Notes JSON (`schema_version = 1`):

```json
{
  "languages": ["en", "vi"],
  "summary": { "en": "…", "vi": "…" },
  "decisions": [{ "en": "…", "vi": "…", "segment_ids": ["…"] }],
  "action_items": [{ "text": { "en": "…", "vi": "…" }, "owner": "Lan" , "due": null, "segment_ids": ["…"] }]
}
```

#### 3.7.6 Delete and logs

Per-session delete (AC16): `DELETE FROM sessions WHERE id = ?` (cascade), then `PRAGMA wal_checkpoint(TRUNCATE)`; with `secure_delete=ON` the freed pages are overwritten. Verified by the marker-search test from the threat model (T3.3) on the decrypted DB and on the raw `history.db`/WAL files. Ephemeral sessions need no delete: dropping the connection frees the memory. Logging rules are in 3.11.

### 3.8 Secrets (AC13)

`keyring` crate (MIT OR Apache-2.0) with only the native backends: macOS Keychain, Windows Credential Manager, Linux Secret Service over D-Bus. The mock and kernel-keyutils backends are not compiled in, so there is no file fallback by construction. On Linux, `parley-secrets` probes `org.freedesktop.secrets` on the session bus: missing → `KEYCHAIN_UNAVAILABLE`, collection locked and unlock refused → `KEYCHAIN_LOCKED`; the profile is saved without the secret and the UI shows how to enable gnome-keyring / KWallet.

Without a keychain the user can still run captions (D1): the settings form offers "use this key for this session only". That key lives only in core memory (`zeroize`), is never written to `config.db`, logs or IPC responses, and is dropped when the session ends (T2.2). Keychain entries used by Parley: `profile:<id>` per provider profile and `db-key` (3.7.3). Secrets are read into `zeroize` buffers only when a provider is instantiated or the history store is opened.

### 3.9 Tauri shell and IPC security

Part of the skeleton (DUTH-245) from the first commit:

- **Capabilities (Tauri v2), per window, minimal:** `main` and `captions` windows get only Parley's own commands plus `core:event` / `core:window` defaults they need. No `shell` plugin, no `fs` plugin (all file I/O is in core), no `http` plugin, `withGlobalTauri = false`, no remote URLs loaded in any window, `dangerousDisableAssetCspModification` off.
- **CSP:** `default-src 'self'; script-src 'self'; connect-src ipc: http://ipc.localhost; img-src 'self' data:; style-src 'self' 'unsafe-inline'; object-src 'none'; frame-src 'none'; base-uri 'none'`. The webview never talks to a provider directly.
- **Rendering rule:** every string that originates from STT, an LLM, a provider or a provider error (captions, translations, suggestions, notes, error details) is rendered as plain text. No `{@html}`, no Markdown → HTML, no auto-linking (T4.2). Enforced by a lint rule banning `{@html}` in `ui/`.
- **Secret invariant:** no command or event returns a secret value. Profile reads return `has_secret` and a masked hint (`sk-…9f2c`) at most (T2.3). Session-only keys (3.8) are write-only from the UI's side.
- **File writes:** the webview never passes a filesystem path. Export opens the native save dialog from core (`tauri-plugin-dialog` used from Rust only) and writes where the user chose (T4.5).
- **No listening port** in release builds (T5.4); the dev server exists only in `tauri dev`.

### 3.10 Updater

`tauri-plugin-updater` with a minisign/ed25519 signed feed over HTTPS (T6.1). The public key is compiled into the app; the private key and its passphrase exist only as CI secrets of the release job, which runs only on protected tags. The app never installs a version lower than or equal to the running one (T6.2); rollback ships the old code under a higher version and carries every migration already shipped (3.7.4). Feed hosting is decision D2.

### 3.11 Logs and telemetry

Logs hold metadata only: event name, ids, provider adapter id, error code, timings. Never audio, transcript text, prompts, LLM responses or secrets (T6.6). Files are rotated (5 × 5 MiB), live under the same `0700` directory, file mode `0600`. Content-level debug logging is an explicit per-session opt-in with a warning; it switches off when the session ends and its file is deleted with the session. No crash reporter and no telemetry in the MVP (T1.1).

## 4. System audio capture per OS (AC1)

All backends implement one trait in `parley-audio`:

```rust
pub trait CaptureBackend {
    fn check_permission(&self) -> PermissionState;            // Granted | Denied | NotDetermined | NotRequired
    fn request_permission(&self) -> PermissionState;
    fn start(&self, which: CaptureSource, tx: FrameSender) -> Result<CaptureHandle, CaptureError>; // Remote | Mic
}
```

| OS | System output (`remote`) | Microphone (`mic`) | Permission |
|---|---|---|---|
| macOS 14.2+ | Core Audio process tap (`AudioHardwareCreateProcessTap`) on all processes except Parley, aggregate device | Core Audio / `cpal` | "System Audio Recording" prompt (`NSAudioCaptureUsageDescription`); mic prompt |
| macOS 13.0–14.1 | ScreenCaptureKit `SCStream` with `capturesAudio`, `excludesCurrentProcessAudio`, minimal video (2×2 px, 1 fps, discarded) — `screencapturekit` crate | same | Screen Recording permission (requires app restart after grant — UX must say so) |
| Windows 10 2004+ / 11 | WASAPI process loopback (`ActivateAudioInterfaceAsync` + `PROCESS_LOOPBACK`, exclude Parley's PID) — `windows` crate | WASAPI capture via `cpal` | Mic privacy setting only; loopback needs none |
| Windows 10 older than 2004 | WASAPI endpoint loopback on the default render device (`cpal` input stream on output device) | same | — |
| Ubuntu 22.04 (PulseAudio) / 24.04 (PipeWire via pipewire-pulse) | PulseAudio API: record from `<default sink>.monitor` — `libpulse-binding`, libpulse loaded dynamically from the system (LGPL, not bundled) | PulseAudio default source | none (Flatpak not in MVP) |

Common rules:
- Follow default-device changes (headset plugged in mid-meeting): each backend listens for device-change notifications and restarts its stream within 1 s, emitting `capture.status`.
- Resample with `rubato` to 16 kHz mono; drift between sources is irrelevant because each source has its own STT stream.
- **Echo / double captions:** without headphones the mic hears the speakers, producing the same speech on both sources. MVP rule: recommend headphones in onboarding; in core, drop a `mic` segment whose text is ≥ 0.8 similar (normalized) to a `remote` segment within ±2 s. S6 decides whether WebRTC AEC (`webrtc-audio-processing`, BSD-3 upstream) is needed.
- Parley's own audio is excluded where the OS allows (macOS tap/SCK, Windows process loopback). Parley plays no audio in the MVP anyway.

## 5. Caption window (AC5)

- Separate Tauri window `captions`: frameless, resizable, `always_on_top`, visible on all workspaces.
- macOS: window level floating + collection behavior `canJoinAllSpaces | fullScreenAuxiliary` so it stays over a full-screen Zoom/Meet; set via `objc2` on the `NSWindow` (Tauri exposes the raw handle).
- Windows: `HWND_TOPMOST` via Tauri `set_always_on_top`.
- **Screen-share leak:** the caption and assist windows are excluded from screen capture by default (`set_content_protected(true)` → `NSWindow.sharingType = .none` on macOS, `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` on Windows 10 2004+). On Linux there is no equivalent and Parley cannot tell when a meeting app starts sharing, so the caption window shows a fixed label on Linux: "This window may be visible when you share your screen". Not an AC, but showing the user's private translation to the whole meeting is a privacy defect; flagged for the threat model.
- **Linux X11:** `_NET_WM_STATE_ABOVE` via GTK — works on GNOME/KDE.
- **Linux Wayland:** no portable protocol lets a client keep itself on top (GNOME Mutter ignores it; `wlr-layer-shell` is not implemented by Mutter). Approach in order:
  1. If XWayland is available (default on Ubuntu 22.04/24.04), start the app with `GDK_BACKEND=x11`; Mutter honors "above" for X11 windows. Text rendering is slightly blurrier on fractional scaling — acceptable for captions; S4 verifies.
  2. Otherwise (no XWayland, or the user disables it in settings), run native Wayland as a normal window and show the AC5 notice, including the manual workaround (GNOME: Alt+Space → "Always on Top").
  The app reports which mode it runs in (`window.mode = x11-above | wayland-normal`) so QA can assert AC5.

## 6. Reference providers and license check

### 6.1 What Parley redistributes (must allow commercial use and redistribution)

Checked on 2026-12-11 against crates.io metadata, GitHub repo license and Hugging Face model cards:

| Component | Use | License | OK |
|---|---|---|---|
| Tauri 2.x, tauri-plugin-updater | shell, updater | Apache-2.0 OR MIT | ✅ |
| cpal 0.18 | mic / WASAPI | Apache-2.0 | ✅ |
| windows 0.101 | WASAPI process loopback, display affinity | MIT OR Apache-2.0 | ✅ |
| screencapturekit 12 | macOS 13–14.1 capture | MIT OR Apache-2.0 | ✅ |
| libpulse-binding 2.30 | Linux capture | MIT OR Apache-2.0; system libpulse is LGPL-2.1, dynamically linked, not shipped | ✅ |
| pipewire 0.10 (only if S3 needs it) | Linux capture | MIT | ✅ |
| rubato 5 | resampling | MIT OR Apache-2.0 | ✅ |
| ort 2.0 (rc) + ONNX Runtime | VAD inference | MIT OR Apache-2.0 / MIT | ✅ (ort is still RC — pin) |
| Silero VAD v5 model | VAD | MIT | ✅ bundled (~2 MB) |
| whisper-rs 0.16 + whisper.cpp | local STT | Unlicense / MIT | ✅ |
| Whisper ggml weights | local STT model | MIT | ✅ downloaded on demand, not bundled |
| PhoWhisper (VinAI) | optional Vietnamese local model | BSD-3-Clause | ✅ attribution required in About/NOTICE |
| faster-whisper / CTranslate2 | only via user-run server (`whisper-http`) | MIT | ✅ not shipped |
| lingua 1.8 | fallback language ID | Apache-2.0 | ✅ |
| rusqlite 0.44, feature `bundled-sqlcipher-vendored-openssl` | storage | MIT | ✅ |
| SQLCipher 4 (compiled in via rusqlite) | history encryption (D1) | BSD-3-Clause | ✅ attribution in NOTICE |
| OpenSSL 3 via `openssl-src` (vendored, static) | SQLCipher crypto backend | Apache-2.0 (crate MIT/Apache-2.0) | ✅ |
| rusqlite_migration 2.9 | migrations | Apache-2.0 | ✅ |
| keyring 4.x | secrets | MIT OR Apache-2.0 | ✅ |
| inventory 0.3 | adapter registration | MIT OR Apache-2.0 | ✅ |
| webrtc-audio-processing (only if S6 needs AEC) | echo cancel | crate metadata "non-standard"; upstream repo BSD-3-Clause | ⚠️ verify bundled WebRTC sources in S6 |
| Ollama, Qwen2.5-7B-Instruct | user-installed local LLM | MIT / Apache-2.0 | ✅ not shipped; Parley only calls the endpoint |

Policy enforced in CI from the first PR: `cargo deny check licenses` with an allowlist (MIT, Apache-2.0, BSD-2/3-Clause, ISC, Zlib, Unicode-3.0, Unlicense, CC0-1.0, MPL-2.0) and the same for npm (`license-checker --onlyAllow`). GPL/AGPL and statically linked LGPL are rejected. A `THIRD_PARTY_NOTICES` file is generated at build time.

### 6.2 Cloud providers (BYOK)

The user holds the contract with the provider; Parley ships no keys and runs no backend. What we must check per provider is that (a) its terms allow use from a third-party client with the customer's own key, (b) data retention / training on API data, (c) Vietnamese streaming support. (a) is true for all candidates below as standard API usage; (b) and (c) are verified in S5 from current docs and recorded in `docs/bench/providers.md`, then handed to Hoàng-Security.

**STT candidates for the S5 benchmark:**

| Provider | Why | Concern |
|---|---|---|
| **Soniox** (real-time API) | Single multilingual stream with per-token language ID — fits code-switching (AC4) without a fixed pair; vocabulary context | Smaller vendor |
| **Azure AI Speech** | `vi-VN` streaming, continuous language ID across candidate languages, phrase lists (AC8), clear enterprise data terms | Continuous LID limits candidate count; Azure account setup is heavier for individuals |
| Speechmatics | `vi` real-time, custom dictionary | Code-switching for vi–en unclear |
| Google Cloud STT v2 (Chirp) | `vi-VN` quality | Streaming support differs by model; check in S5 |
| Deepgram | Low latency | Its multilingual code-switching mode does not list Vietnamese as of this writing — monolingual `vi` only; check in S5 |

**Provisional reference pair: Soniox + Azure AI Speech.** Both cover AC12's "2 cloud streaming STT". Final reference = the 2 best on the S5 latency (AC2) and WER/LID (AC4, AC7) run over Diễm-QA's set; if the ranking changes, the adapter list changes, not the design.

**Translation / LLM reference:** `openai-compatible` adapter pointed at a small fast model (GPT-4.1-mini or Gemini Flash class, via each vendor's OpenAI-compatible endpoint), chosen in S5 by latency of a full caption line and quality on the eval set. DeepL is shipped for AC12; whether DeepL serves Vietnamese well enough to be a vi–en reference is measured in S5, not assumed. Local reference for the "local works" check: Ollama + Qwen2.5-7B-Instruct, whisper.cpp `small`/PhoWhisper-small — not held to AC2.

## 7. Stage-1 spikes (before any UI work)

Each spike is throwaway code in `spikes/<id>/`, output = a short report in `docs/spikes/<id>.md` with numbers. Exit criteria are pass/fail.

| ID | Spike | Exit criteria | Blocks |
|---|---|---|---|
| S1 | macOS capture: process tap (14.2+) and ScreenCaptureKit (13.x), mic at the same time, permission flow | Both sources 16 kHz mono for 30 min, no dropouts > 100 ms, CPU < 5% on M1; permission denied → clean `CAPTURE_PERMISSION_DENIED`; works with Zoom and Meet-in-Chrome | AC1 |
| S2 | Windows capture: process loopback (Win11, Win10 22H2) + endpoint fallback, mic, headset hot-plug | Same as S1 on i5-1135G7 class; reconnect ≤ 1 s after device change; Teams and Zoom | AC1 |
| S3 | Linux capture: monitor source on 22.04 (PulseAudio) and 24.04 (PipeWire), X11 and Wayland sessions | Same as S1; default sink change handled | AC1 |
| S4 | Caption window in Tauri on all 3 OS: always-on-top over full-screen meeting, content protection, Wayland via XWayland on GNOME 42/46, WebKitGTK rendering of live-updating text at 10 updates/s | Stays on top / correct fallback notice; excluded from Zoom/Teams screen share on macOS & Windows; no visible jank | AC5 |
| S5 | Provider benchmark harness (`tools/bench`): replay eval WAVs in real time through STT + translation adapters, record latency and outputs; provider terms review (retention, training, vi support) | AC2 latency per provider pair on reference machines; WER + LID accuracy on code-switching set; picks the 2 reference STT and the translation model; feeds thresholds to Diễm-QA | AC2, AC4, AC7, AC12 |
| S6 | Echo/duplicate without headphones: measure duplicate captions with laptop speakers; text dedupe vs WebRTC AEC | Duplicate rate < 5% of `mic` segments with chosen approach; AEC license verified if used | AC3 quality |
| S7 | Local STT: whisper.cpp via `whisper-rs` with VAD segments on M1 8 GB and i5; `small` vs PhoWhisper-small Vietnamese | Real-time factor < 0.5 on both; WER recorded; decides default local model | AC12 local |

S5 depends on a pilot slice of Diễm-QA's eval set (≥ 30 min with code-switching); it can start on a public pilot set and be rerun when the full set lands.

## 8. Split into sub-issues

The delivery split is owned by the spec: `docs/specs/DUTH-240.md` › `## Plan` › `Sub-issues` (18 issues, DUTH-245 to DUTH-262). This document is the technical reference those issues link to; it does not keep its own list.

Go through `security_review` (Hoàng-Security's list): DUTH-245 (Tauri config/CSP/capabilities, `ProviderHttp`, `parley-secrets`, `parley-store` + SQLCipher), DUTH-246 (CI, signing secrets, `cargo deny`), DUTH-254 (audio pipeline, store, caption rendering), DUTH-255 (settings + keychain), every adapter PR in stage 3, assist, notes/consent/delete, and DUTH-261 (release/updater).

## 9. Risks and open questions

| # | Item | Owner | Blocks |
|---|---|---|---|
| Q1 | Update feed hosting while the repo is private — tracked as **D2** in the spec plan. Recommendation unchanged: a public releases-only repo. | duthaho | Stage 4 (DUTH-261) |
| Q2 | Apple Developer + Windows code-signing accounts — tracked as **D3**. | duthaho | Stage 4 (DUTH-261) |
| Q3 | ~~Encrypt the local DB at rest?~~ **Resolved — D1 (2026-12-12): SQLCipher**, key in the keychain. Designed in 3.7. | — | — |
| Q4 | Final reference STT pair and translation model. Thresholds are proposed in the spec plan (AC4 ≥ 95%, AC7 WER/translation) and locked at the end of S5 on the dev split. | Quốc-BE + Diễm-QA, DUTH-251 | Stage 2 |
| Q5 | ~~Latency on Windows 10?~~ **Resolved in the plan: yes**, latency is measured on Windows 10 22H2 with the same targets as Windows 11. | — | — |
| R1 | macOS 13–14.1 needs Screen Recording permission, which scares users and needs an app restart. Accept for MVP; most M1 users are on 14.2+. | — | — |
| R2 | WebKitGTK performance for fast-updating captions on Ubuntu. Covered by S4; fallback is throttling updates to 5/s. | — | — |
| R3 | `ort` 2.0 is still a release candidate. Pin the exact version; Silero VAD can also run through a pure-Rust ONNX runtime (`tract`) if needed. | — | — |
| R4 | OpenSSL is vendored and statically linked for SQLCipher, so an OpenSSL advisory needs a Parley release. `cargo audit` in CI (DUTH-246) flags it; SQLCipher only uses its crypto primitives, not TLS. | — | — |
| R5 | Losing the keychain entry makes `history.db` unreadable by design (3.7.3). Mitigation: Markdown export, and "Keep and retry" never destroys data. | — | — |

None of the open questions blocks stage 1.
