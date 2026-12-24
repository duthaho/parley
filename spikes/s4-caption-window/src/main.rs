#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod feed;
#[allow(dead_code)]
mod mode;

use mode::WindowMode;
use serde::Serialize;
use std::time::Duration;
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct WindowInfo {
    os: &'static str,
    mode: WindowMode,
    content_protected: bool,
    bench_secs: Option<u64>,
    update_hz: u32,
}

#[tauri::command]
fn window_info(info: tauri::State<WindowInfo>) -> WindowInfo {
    info.inner().clone()
}

#[tauri::command]
fn report_bench(app: tauri::AppHandle, report: serde_json::Value) -> Result<(), String> {
    let line = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
    match std::env::var("PARLEY_S4_BENCH_OUT") {
        Ok(path) => std::fs::write(&path, line).map_err(|e| e.to_string())?,
        Err(_) => println!("{line}"),
    }
    app.exit(0);
    Ok(())
}

fn env_flag(name: &str) -> bool {
    std::env::var(name).is_ok_and(|v| v == "1")
}

#[cfg(target_os = "linux")]
fn prepare_platform() -> WindowMode {
    use mode::{plan_linux, LinuxEnv, LinuxPlan};
    let session_type = std::env::var("XDG_SESSION_TYPE").ok();
    let wayland_display = std::env::var("WAYLAND_DISPLAY").ok();
    let display = std::env::var("DISPLAY").ok();
    let env = LinuxEnv {
        session_type: session_type.as_deref(),
        wayland_display: wayland_display.as_deref(),
        display: display.as_deref(),
        force_native_wayland: env_flag("PARLEY_FORCE_NATIVE_WAYLAND"),
    };
    match plan_linux(&env) {
        LinuxPlan::ViaXwayland => {
            // Must happen before GTK initialises, i.e. before the Tauri builder runs.
            std::env::set_var("GDK_BACKEND", "x11");
            WindowMode::X11Above
        }
        LinuxPlan::Native(m) => {
            if m == WindowMode::WaylandNormal {
                std::env::set_var("GDK_BACKEND", "wayland");
            }
            m
        }
    }
}

#[cfg(target_os = "macos")]
fn prepare_platform() -> WindowMode {
    WindowMode::MacosFloating
}

#[cfg(target_os = "windows")]
fn prepare_platform() -> WindowMode {
    WindowMode::WindowsTopmost
}

#[cfg(target_os = "macos")]
fn float_over_fullscreen(window: &tauri::WebviewWindow) -> tauri::Result<()> {
    use objc2_app_kit::{NSStatusWindowLevel, NSWindow, NSWindowCollectionBehavior};
    let ptr = window.ns_window()? as *mut NSWindow;
    // SAFETY: Tauri returns the live NSWindow of this webview window; setup runs on the main thread.
    let ns = unsafe { &*ptr };
    ns.setCollectionBehavior(
        ns.collectionBehavior()
            | NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::FullScreenAuxiliary,
    );
    ns.setLevel(NSStatusWindowLevel);
    Ok(())
}

#[cfg(target_os = "linux")]
fn apply_type_hint(window: &tauri::WebviewWindow, kind: &str) -> tauri::Result<()> {
    use gtk::gdk::WindowTypeHint;
    use gtk::prelude::GtkWindowExt;
    let hint = match kind {
        "notification" => WindowTypeHint::Notification,
        "dock" => WindowTypeHint::Dock,
        "utility" => WindowTypeHint::Utility,
        "splash" => WindowTypeHint::Splashscreen,
        "tooltip" => WindowTypeHint::Tooltip,
        _ => WindowTypeHint::Normal,
    };
    window.gtk_window()?.set_type_hint(hint);
    Ok(())
}

fn main() {
    let mode = prepare_platform();
    let bench_secs = std::env::var("PARLEY_S4_BENCH_SECS")
        .ok()
        .and_then(|v| v.parse().ok());
    let update_hz: u32 = std::env::var("PARLEY_S4_HZ")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(10);
    let protect = !env_flag("PARLEY_S4_NO_PROTECT");

    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![window_info, report_bench])
        .setup(move |app| {
            #[cfg(target_os = "macos")]
            if env_flag("PARLEY_S4_MAC_ACCESSORY") {
                app.set_activation_policy(tauri::ActivationPolicy::Accessory);
            }

            let on_top = mode != WindowMode::WaylandNormal;
            let window =
                WebviewWindowBuilder::new(app, "captions", WebviewUrl::App("index.html".into()))
                    .title("Parley captions")
                    .inner_size(820.0, 168.0)
                    .min_inner_size(360.0, 120.0)
                    .decorations(false)
                    .resizable(true)
                    .always_on_top(on_top)
                    .visible_on_all_workspaces(on_top)
                    .skip_taskbar(on_top)
                    .content_protected(protect)
                    .visible(false)
                    .build()?;

            #[cfg(target_os = "macos")]
            float_over_fullscreen(&window)?;

            #[cfg(target_os = "linux")]
            if let Ok(kind) = std::env::var("PARLEY_S4_X11_TYPE") {
                apply_type_hint(&window, &kind)?;
            }

            window.show()?;

            if let Some(monitor) = window.current_monitor()? {
                let size = monitor.size();
                let win = window.outer_size()?;
                let x = (size.width.saturating_sub(win.width)) / 2;
                let y = size.height.saturating_sub(win.height + size.height / 12);
                window.set_position(tauri::PhysicalPosition::new(x, y))?;
            }

            app.manage(WindowInfo {
                os: std::env::consts::OS,
                mode,
                content_protected: protect && cfg!(any(target_os = "macos", target_os = "windows")),
                bench_secs,
                update_hz,
            });

            let period = Duration::from_micros(1_000_000 / u64::from(update_hz.max(1)));
            feed::spawn(app.handle().clone(), period);
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("failed to run S4 spike");
}
