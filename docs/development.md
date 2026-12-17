# Development skeleton (DUTH-245)

Contract reference: [DUTH-240 design, approved revision 2598dcc](https://github.com/duthaho/parley/blob/2598dccadf9781c897d8b796d979250e7f2aa541/docs/design/DUTH-240.md), §3.1, §3.4/3.4.1, §3.9 and §3.11. Implementation starts from `main`; this PR does not copy unmerged design/spec documents.

## Run and check

Use Rust 1.99.1 (pinned in `rust-toolchain.toml`, edition 2024), Node 22.22.2 and npm. Install the [Tauri v2 platform prerequisites](https://v2.tauri.app/start/prerequisites/) for your machine: Xcode command line tools on macOS; MSVC and WebView2 on Windows; GTK3, WebKitGTK 4.1 and build tools on Ubuntu. The committed Cargo/npm lockfiles pin the resolved dependencies.

```sh
npm ci
npm run lint
npm run ui:build
cargo fmt --all -- --check
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
npm run app:dev
npm run app:build
```

`app:dev` builds the frontend once and loads the static assets through Tauri's custom protocol; it does not start a Vite HTTP server. Rebuild/restart after UI changes. `app:build` builds a release binary without packaging/signing. Packaging and CI matrix belong to DUTH-246/DUTH-261. Cargo tests/builds involving the app require `npm run ui:build` first. Backend-only checks can use `cargo test` / `cargo clippy --all-targets -- -D warnings` without webview system libraries. The temporary desktop icon is generated from `app/icon.svg` using `npm exec tauri icon -- app/icon.svg --output output/icons`; copy `icon.png`, `icon.ico` and `icon.icns` into `app/src-tauri/icons` after regeneration.

## Boundaries

CI jobs, pinned tool versions, provider boundaries and native smoke evidence
are described in [CI and supply-chain gates](ci.md).

| Path | Responsibility now |
|---|---|
| `app/src-tauri` | Tauri wiring, one empty main window, deny external navigation |
| `ui` | Empty Svelte 5 + TypeScript frontend, no API/key inputs or content rendering |
| `crates/parley-provider-api` | Object-safe STT, translation and chat traits; inventory descriptors; validated BCP-47/audio types; shared HTTP/WebSocket transport and opaque secret references |
| `crates/parley-providers` | Automatic discovery of `src/{stt,translate,llm}/*/mod.rs`; no real adapters yet |
| `crates/parley-core` | Descriptor enumeration, second-pass error sanitization and typed startup metadata events |
| `crates/parley-audio` | Reserved for capture spikes / DUTH-254 |
| `crates/parley-secrets` | Reserved for native keychain / DUTH-255; no secret persistence yet |
| `crates/parley-store` | Reserved for approved SQLCipher/SessionStore design; no DB or migrations yet |
| `tools/bench` | Reserved for DUTH-251; does not run benchmarks yet |

The placeholder crates expose no pretend storage, keychain or capture implementations. SQLCipher key lifecycle, migration compatibility and persistent/ephemeral sessions remain governed by design §3.7 when storage is added. No schema or public IPC endpoint is introduced here.

## Provider API

Adapters depend on `parley-provider-api`, use its `async_trait` re-export, and submit `ProviderDescriptor` with `inventory::submit!`. The `(kind, id)` identifies an adapter. Core must validate non-secret configuration against `config_schema`, resolve keychain/session-only secrets, and construct `ProviderInit`. No production factory is invoked at startup. The integration test `tests/contracts.rs` demonstrates factories and dynamic dispatch across all four traits.

`AudioFrame` is 320 finite normalized mono samples (20 ms at 16 kHz). `SttStreamOptions::validate()` rejects other sample rates; adapters must call it before opening a stream. `LanguageTag` validates BCP-47 on construction and deserialization. Content types have no `Debug` or IPC serialization. Chat requests have no tools/function calling fields.

`ProviderHttp` is built once per profile by core with a write-only `SecretMap` and the user's `allow_insecure_network` opt-in. `RequestValue::Secret { reference: http.secret("api_key"), prefix: "Bearer ".into() }` attaches auth without adapters reading key strings. Headers and query parameters support these bindings. `WsConnection::send_secret_json` also binds credentials inside JSON auth messages for streaming providers. Secret buffers in the map and intermediate value resolution are zeroized on drop; HTTP/WebSocket libraries necessarily own transport copies during requests.

Transport policy:

- Reqwest 0.13 rustls uses the platform verifier. There is no adapter TLS override. HTTP and WebSocket upgrades share this client, including system proxy settings. Loopback bypasses proxies to keep local credentials on the machine.
- Plain HTTP/WS resolves all addresses, requires all of them to be loopback or a prior user opt-in, then pins those addresses. Opt-in never allows secret bindings on a non-loopback connection. Unknown/empty secret references, raw auth headers/query values, URL userinfo and Host overrides are rejected.
- HTTP follows at most three same-origin redirects; cross-origin redirects fail before sending to the new origin. WebSocket redirects fail closed. Credentials embedded in redirect URLs are rejected.
- Connect timeout is 10 seconds; request timeout 60 seconds, adjustable downward only. HTTP bodies are limited to 16 MiB even without Content-Length; WebSocket frames/messages to 1 MiB. Each WebSocket send/read has a bounded operation timeout. Dropping a stream/connection cancels ownership.
- Raw transport error strings and non-success response bodies are discarded. `ProviderError` Debug/Display expose only stable codes. `ProviderHttp::redact_error` / `parley_core::sanitize_provider_error` sanitize known secrets and credential fields and truncate messages to 512 UTF-8 bytes before future IPC. Content error messages must never be logged, even after redaction.

Adapter code review must prevent raw sockets / SDK network bypass. The dependency bans, including transitive `wrappers`, are owned by DUTH-246; this PR changes no CI or deny configuration.

## Shell and logging

Only the local `main` window exists. Its capability has zero permissions, no remote origins, and no shell/fs/http plugins. `withGlobalTauri` is false and the CSP permits only app assets and IPC. No commands or IPC events return content or secrets. Future windows must receive their own scoped capabilities; future content is plain text. ESLint rejects Svelte `{@html}`.

Startup logs on stderr consist only of fixed event names. No general-purpose logger, files, telemetry or crash reporter is installed. Persistent rotating logs (5 × 5 MiB, 0700/0600 or user ACL) and session debug opt-in must be added with actual session functionality per §3.11; no content logging is available in this skeleton. The release app starts no listening socket or provider traffic. Tests are the only code here that opens loopback listeners.

## Manual window evidence

Window verification must record OS/architecture, commit, debug/release build, startup logs and a screenshot. Opening a window on macOS/Windows/Ubuntu requires each native machine; cross-compilation or virtual display checks do not establish that evidence. Current results and missing machines are recorded in the PR and `docs/verification/DUTH-245.md`.

For the supplementary headless Linux smoke, run `dbus-run-session -- python3 tools/smoke-desktop.py target/release/parley-desktop` after the release build. The private session bus avoids inheriting an incomplete desktop bus from the agent runtime. The helper starts a unique Xvfb display, requires a mapped window and startup-ready event, captures a screenshot and checks the app process tree for listening TCP/UDP sockets; it then stops the app and display. This is a blank-window smoke, not desktop or compositor QA.
