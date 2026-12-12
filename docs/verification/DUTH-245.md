# DUTH-245 local verification

Tested product source: `8a02f5d326b4aec71acf591b9b8f5928fa2a5d90` (2026-12-12 UTC). This report and the smoke helper's usage clarification add no product code changes.

## Automated checks

| Command | Observed result |
|---|---|
| `cargo fmt --all -- --check` | Pass |
| `cargo test -p parley-provider-api -p parley-core -p parley-providers` | 13 pass: 1 policy unit test, 2 contract tests, 10 transport tests |
| `cargo clippy --workspace --all-targets -- -D warnings` | Pass, includes desktop and all test targets |
| `npm run lint` | Pass; Svelte check reports zero errors/warnings |
| `npm run ui:build` | Pass |
| `npm audit --audit-level=high` | Zero vulnerabilities |
| `npm run app:build` | Pass; optimized ARM64 Linux executable, no bundle/signing |
| `dbus-run-session -- python3 tools/smoke-desktop.py target/release/parley-desktop` | Pass: mapped window, startup-ready event, screenshot, no app-tree TCP/UDP listener |

Tests use only fake providers and local listeners. No API key, meeting audio, provider traffic, database, schema migration or shared service is used.

## Window evidence and limits

Environment: Ubuntu 24.04.4 LTS, aarch64 headless VM, Xvfb X11 display and private D-Bus session. Rust 1.99.1, Node 22.22.2, GTK 3.24.41, WebKitGTK 2.52.6. No WebKit sandbox or TLS verification bypass was enabled. EGL reports unavailable GPU/DRI access in this environment; the window still maps and paints.

Observed `xwininfo`: window title `Parley`, size `960×640`, depth 24, `Map State: IsViewable`. With no window manager on Xvfb there are no desktop decorations; the remaining black region in the root screenshot is outside the window.

![Parley blank window on Xvfb, not native desktop QA](DUTH-245-linux-xvfb.png)

Application-owned startup events:

```text
event=app_started
event=main_window_ready
```

`ss -lntup`, filtered to the app PID and descendants: `No TCP/UDP listener owned by the app process tree.` The harness stopped the app and Xvfb and the private bus exited after capture. No service is handed off.

The first smoke invocation using the inherited runtime D-Bus session timed out before `main_window_ready`; the same binary passed with the private session command above. This is an environment-specific observation, not evidence of behavior on a normal desktop session. Native library accessibility/portal/EGL warnings are outside the app's fixed metadata logger.

| Required native environment | Evidence in this PR |
|---|---|
| macOS 13+ (including M1 reference machine) | Not available; no native launch claim |
| Windows 10 22H2 / Windows 11 | Not available; no native launch claim |
| Ubuntu 22.04 / 24.04 desktop, reference x86-64 | Not available; ARM64 Xvfb smoke is supplementary only |

Diễm-QA still needs those native machines for the original three-OS launch criterion. No emulated OS, cross-compile or virtual display result is counted as that acceptance evidence. CI matrix is DUTH-246 and is not added here. No review/QA gate is skipped.
