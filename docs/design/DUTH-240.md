# DUTH-240: Technical design — Parley MVP

Spec: `docs/specs/DUTH-240.md` (approved, PR #1). This document answers the plan-step design input: shell, pipeline, adapter contracts, audio capture per OS, local storage schema, reference providers with license check, and stage-1 spikes. Test plan (Diễm-QA) and threat model (Hoàng-Security) are separate inputs; where they own a decision this doc says so.

## 1. Goals and non-goals of this design

Goals
- Pick the shell and process architecture that can meet AC1–AC17 on macOS, Windows and Ubuntu.
- Fix the contracts the Build Team codes against: provider adapter traits (AC12), core ↔ UI IPC, error codes, SQLite schema (AC16).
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
    parley-store/           SQLite, migrations, export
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
  SEG --> DB[(SQLite)]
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
- **Assist** (catch-up, reply) and **notes** use a third adapter kind, `llm` (chat completion), reading committed segments from SQLite. They run on the same runtime but on a separate bounded task pool so they never block captions.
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

**Rule:** adding a provider changes only `crates/parley-providers/src/<kind>/<adapter-id>/**`, plus new third-party dependency lines in `crates/parley-providers/Cargo.toml` and `Cargo.lock`. Nothing in core, app, UI or store.

How this holds:
1. **Self-registration.** Each adapter submits a `ProviderDescriptor` with `inventory::submit!`. Core enumerates descriptors at startup; there is no central list.
2. **Module discovery.** `parley-providers/build.rs` scans `src/{stt,translate,llm}/*/mod.rs` and generates the `mod` declarations, so no hand-edited `mod` list.
3. **Settings UI is generated** from each descriptor's JSON Schema (`config_schema`) and `secret_fields`, with localized labels carried inside the descriptor (vi/en). The UI has no per-provider code.
4. **Generic adapters** make many providers config-only: `openai-compatible` (translate + llm: OpenAI, Groq, OpenRouter, Ollama, vLLM, LM Studio…) and `whisper-http` (STT: whisper.cpp server `/inference`, faster-whisper-server `/v1/audio/transcriptions`).
5. **CI guard:** a check that a PR labeled `provider` touches only the allowed paths. This is the automated test for AC12.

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
    pub http: HttpClient,                 // shared client: timeouts, proxy, redacted logging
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
pub struct ProviderError { pub kind: ProviderErrorKind, pub retryable: bool, pub message: String /* no secrets, no transcript */ }
pub enum ProviderErrorKind { Auth, RateLimited { retry_after_ms: Option<u64> }, Timeout, Network,
                             UnsupportedLanguage, InvalidConfig, QuotaExceeded, Provider }
```

Session supervisor (core, AC14): on a retryable error it reopens the stream with backoff 0.5 s → 1 s → 2 s → 4 s (max 4 tries). On a non-retryable error or exhausted retries it emits `provider.status{state:"failed"}`, keeps capture running, marks a gap, and waits. `session_switch_provider` swaps the instance in place; the transcript and session id are unchanged. Translation failures leave the original line visible with `translation_error` set.

**MVP adapter set** (AC12): STT `soniox`, `azure-speech` (cloud, see §6), `whisper-local` (whisper.cpp embedded via `whisper-rs`, models downloaded on demand), `whisper-http`; translate `openai-compatible`, `deepl`; llm `openai-compatible`.

### 3.5 Language detection (AC4)

Order of precedence per committed segment:
1. Provider LID (`PerToken` → majority language by characters; `PerSegment` → as given).
2. Fallback: `lingua` (Apache-2.0) restricted to the session's meeting languages, run on the final text. Vietnamese is easy to separate from English on text thanks to diacritics; mixed segments take the majority language and keep the minority-language spans in `tokens` for display.

The session's "meeting languages" (default `[vi, en]`) are hints, not a fixed pair (G2).

### 3.6 Core ↔ UI contract (Tauri IPC)

Commands (all return `Result<T, AppError>`):

| Command | Request | Response |
|---|---|---|
| `consent_status` / `consent_ack` | `{ version }` | `{ acked_version }` (AC15) |
| `session_start` | `{ title?, meeting_langs: [tag], output_lang, stt_profile_id, translate_profile_id, llm_profile_id?, capture: { remote: bool, mic: bool }, channel }` | `{ session_id }` — fails `CONSENT_REQUIRED` if not acked |
| `session_stop` | `{ session_id }` | `{ ended_at }`; triggers notes |
| `session_set_output_lang` | `{ session_id, lang }` | `()` (AC6) |
| `session_switch_provider` | `{ session_id, kind, profile_id }` | `()` (AC14) |
| `assist_catchup` | `{ session_id, minutes = 3, lang }` | `{ request_id }`, result streamed as `assist.*` (AC9) |
| `assist_reply` | `{ session_id, intent, intent_lang?, target_lang? }` | `{ suggestions: [string; 2..=3] }` (AC10) |
| `notes_get` / `notes_regenerate` | `{ session_id }` | `Notes` (3.7) (AC11) |
| `notes_export_markdown` | `{ session_id, path }` | `{ path }` |
| `session_list` / `session_get` / `session_delete` | | (AC16) |
| `glossary_list` / `glossary_upsert` / `glossary_delete` | `GlossaryTerm` | (AC8) |
| `provider_adapters` | | descriptors (schema, secret fields, labels) |
| `provider_profile_save` | `{ id?, adapter_id, name, config, secrets? }` | `{ id }` — secrets go to keychain only (AC13) |
| `provider_profile_test` | `{ id }` | `{ ok, latency_ms }` |

Channel events (session-scoped): `capture.status`, `caption.partial {segment_tmp_id, source, text}`, `caption.final {segment_id, source, seq, start_ms, end_ms, lang, text}`, `translation.delta {segment_id, lang, delta}`, `translation.final {segment_id, lang, text}`, `translation.error`, `provider.status {kind, state: ok|retrying|failed, error_code}`, `session.gap {source, from_ms, to_ms}`, `assist.delta/assist.done`, `notes.ready`.

`AppError { code, message_key, detail? }` codes: `CONSENT_REQUIRED`, `CAPTURE_PERMISSION_DENIED`, `CAPTURE_DEVICE_UNAVAILABLE`, `CAPTURE_UNSUPPORTED`, `KEYCHAIN_UNAVAILABLE`, `KEYCHAIN_LOCKED`, `PROVIDER_AUTH`, `PROVIDER_RATE_LIMITED`, `PROVIDER_TIMEOUT`, `PROVIDER_NETWORK`, `PROVIDER_QUOTA`, `PROVIDER_UNSUPPORTED_LANGUAGE`, `PROVIDER_CONFIG_INVALID`, `PROVIDER_ERROR`, `LLM_OUTPUT_INVALID`, `SESSION_NOT_FOUND`, `SESSION_ACTIVE`, `STORE_ERROR`, `STORE_MIGRATION_FAILED`. `message_key` maps to vi/en UI strings.

### 3.7 Local storage (AC16)

SQLite via `rusqlite` (bundled SQLite), in the OS app-data dir (`app_data_dir()`), WAL mode, `PRAGMA foreign_keys=ON`, `PRAGMA secure_delete=ON` so deleted rows are overwritten. Migrations: `rusqlite_migration`, forward-only, version in `PRAGMA user_version`; on startup the app refuses to open a DB with a higher version than it knows (`STORE_MIGRATION_FAILED`, data untouched) — this is what makes updater rollback safe. A backup copy is taken before each migration and removed after success.

Schema v1:

```sql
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
  profile_id      TEXT,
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
  has_secret      INTEGER NOT NULL DEFAULT 0, -- secret lives in keychain under service "app.parley.desktop", account = id
  updated_at      INTEGER NOT NULL
);

CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL); -- JSON values, incl. consent.acked_version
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

Per-session delete (AC16): `DELETE FROM sessions WHERE id = ?` (cascade), then `PRAGMA wal_checkpoint(TRUNCATE)`. Whether the DB is also encrypted at rest (SQLCipher with key in keychain) is Hoàng-Security's call in the threat model; the schema does not change either way. Logs never contain transcript text, prompts, or secrets — only ids, error codes and timings.

### 3.8 Secrets (AC13)

`keyring` crate (MIT OR Apache-2.0) with only the native backends: macOS Keychain, Windows Credential Manager, Linux Secret Service over D-Bus. The mock and kernel-keyutils backends are not compiled in, so there is no file or in-memory fallback by construction. On Linux, `parley-secrets` probes `org.freedesktop.secrets` on the session bus: missing → `KEYCHAIN_UNAVAILABLE`, collection locked and unlock refused → `KEYCHAIN_LOCKED`; the profile is saved without the secret and the UI shows how to enable gnome-keyring / KWallet. Secrets are read into `zeroize` buffers only when a provider is instantiated.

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
- **Screen-share leak:** the caption and assist windows are excluded from screen capture by default (`set_content_protected(true)` → `NSWindow.sharingType = .none` on macOS, `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` on Windows 10 2004+). On Linux there is no equivalent; the UI warns before the user shares their screen. Not an AC, but showing the user's private translation to the whole meeting is a privacy defect; flagged for the threat model.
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
| rusqlite 0.44 (bundled SQLite) | storage | MIT / public domain | ✅ |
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

## 8. Proposed split into sub-issues

Sliced by user-visible behavior; Phương-CTO routes.

Stage 1 (`todo`, parallel)
1. Repo skeleton: Tauri v2 workspace per 3.1, `parley-provider-api` traits exactly as 3.4, CI build on macOS/Windows/Ubuntu, `cargo deny` + npm license gate. — foundation for every later PR.
2. Spikes S1 + S2 + S3 (one per OS — three issues, can go to different runners/machines).
3. Spike S4 caption window.
4. Spike S5 + S7 benchmark harness and provider/model selection (with Diễm-QA's pilot set).
5. Spike S6 echo.

Stage 2 (`backlog`)
6. Live bilingual captions end to end on all 3 OS: capture → VAD → one cloud STT → `openai-compatible` translation → caption window, SQLite store, output language switch. (AC1, AC2, AC3, AC5, AC6, AC16 storage part)
7. Provider settings and keychain: generated settings UI, profiles, keychain incl. no-keychain path, test connection, mid-session switch and failure handling. (AC12 mechanism + CI path guard, AC13, AC14)

Stage 3 (`backlog`, parallel)
8. Remaining adapters: second cloud STT, `whisper-local`, `whisper-http`, DeepL. (AC12)
9. Glossary + code-switching language ID. (AC4, AC8)
10. Catch-up and reply assist. (AC9, AC10)
11. Notes + Markdown export + session history/delete + first-run consent. (AC11, AC15, AC16)

Stage 4 (`backlog`)
12. Release: signing/notarization, installers, signed update feed, vi/en UI localization. (AC17) — needs duthaho's certificates and feed hosting decision.
13. Final evaluation run and recorded benchmarks on all reference machines. (AC2, AC7, AC8)

Security review (Hoàng-Security decides the final list): 7, 10, 11, 12 and adapter PRs in 8 handle keys, outbound transcript data, LLM prompts, local data or the update channel.

## 9. Risks and open questions

| # | Item | Owner | Blocks |
|---|---|---|---|
| Q1 | Update feed hosting: the repo is private, so GitHub Releases of this repo cannot serve the updater anonymously. Options: a public releases-only repo (free) or an object bucket (e.g. Cloudflare R2/S3, paid). Recommend a public releases-only repo for the MVP. | duthaho | Stage 4 only |
| Q2 | Apple Developer + Windows code-signing certificates (already in spec). | duthaho | Stage 4 only |
| Q3 | Encrypt the local DB at rest (SQLCipher, key in keychain) or rely on OS disk encryption. | Hoàng-Security | No — schema unaffected |
| Q4 | Final reference STT pair and translation model; AC4 X, AC7 thresholds. | Đông-SA + Diễm-QA, from S5 | Stage 2 benchmarks, not stage 1 |
| Q5 | Do we measure latency on Windows 10 as well as 11 (Trung-PM's nit)? Design proposal: capture must work on Win10 (S2), latency is measured on Win11 only plus one smoke run on Win10. | Diễm-QA | No |
| R1 | macOS 13–14.1 needs Screen Recording permission, which scares users and needs an app restart. Accept for MVP; most M1 users are on 14.2+. | — | — |
| R2 | WebKitGTK performance for fast-updating captions on Ubuntu. Covered by S4; fallback is throttling updates to 5/s. | — | — |
| R3 | `ort` 2.0 is still a release candidate. Pin the exact version; Silero VAD can also run through a pure-Rust ONNX runtime (`tract`) if needed. | — | — |

None of the open questions blocks stage 1.
