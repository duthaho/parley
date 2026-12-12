# Spike S4: caption window

Throwaway Tauri v2 prototype for DUTH-250. It does not depend on the app skeleton. Report and results: `docs/spikes/S4.md`.

It opens one frameless `captions` window. On macOS, Windows and Linux X11 the window stays on top. A Rust thread sends a bilingual (vi/en) caption 10 times a second through Tauri events. A small HUD in the corner shows updates per second, p95 event-to-frame latency and the slowest frame in the last second.

## Build

Prerequisites: Rust stable. On Ubuntu, also the [Tauri Linux packages](https://v2.tauri.app/start/prerequisites/#linux) (`libwebkit2gtk-4.1-dev`, `build-essential`, `libxdo-dev`, `libayatana-appindicator3-dev`, `librsvg2-dev`).

```sh
cd spikes/s4-caption-window
cargo build --release
./target/release/s4-caption-window      # Windows: .\target\release\s4-caption-window.exe
```

Tests: `cargo test` (Linux mode decision) and `node --test ui/stats.test.mjs` (bench statistics).

## Environment switches

| Variable | Effect |
|---|---|
| `PARLEY_S4_HZ=5` | Updates per second (default 10) |
| `PARLEY_S4_BENCH_SECS=60` | Record for N seconds after a 2 s warmup, write the report, then exit |
| `PARLEY_S4_BENCH_OUT=report.json` | Where the bench report goes (default: stdout) |
| `PARLEY_S4_NO_PROTECT=1` | Turn content protection off, to compare screen-share behaviour |
| `PARLEY_S4_MAC_ACCESSORY=1` | macOS: run as an accessory app (no Dock icon) |
| `PARLEY_FORCE_NATIVE_WAYLAND=1` | Linux Wayland: skip XWayland, run as a normal window and show the notice |

On Linux, `./bench-linux.sh <out-dir> [secs] [hz]` runs a bench and also records CPU use of the app process tree, `_NET_WM_STATE` and a screenshot.

The manual checklist for real machines is in `docs/spikes/S4.md`.
