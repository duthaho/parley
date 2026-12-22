#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use parley_core::{MetadataEvent, log_metadata};
use tauri::Manager;
mod session;
mod settings;

fn main() -> std::process::ExitCode {
    parley_providers::link_adapters();
    log_metadata(MetadataEvent::AppStarted);
    let result = tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            settings::provider_adapters,
            settings::glossary_list,
            settings::glossary_upsert,
            settings::glossary_delete,
            settings::provider_profile_save,
            settings::provider_profile_get,
            settings::provider_profile_list,
            settings::provider_profile_test,
            session::session_start,
            session::session_stop,
            session::session_set_output_lang,
            session::session_switch_provider,
        ])
        .on_window_event(|window, event| {
            if window.label() == "main" && matches!(event, tauri::WindowEvent::Destroyed) {
                window.app_handle().exit(0);
            }
        })
        .setup(|app| {
            settings::initialize(app)?;
            app.manage(session::SessionState::default());
            for window in &app.config().app.windows {
                tauri::WebviewWindowBuilder::from_config(app, window)?
                    .on_navigation(|url| {
                        let local_origin = match url.scheme() {
                            "tauri" => url.host_str() == Some("localhost"),
                            "http" | "https" => url.host_str() == Some("tauri.localhost"),
                            _ => false,
                        };
                        local_origin
                            && url.port().is_none()
                            && url.username().is_empty()
                            && url.password().is_none()
                    })
                    .build()?;
            }
            log_metadata(MetadataEvent::MainWindowReady);
            Ok(())
        })
        .run(tauri::generate_context!());
    if result.is_err() {
        log_metadata(MetadataEvent::AppRuntimeFailed);
        return std::process::ExitCode::FAILURE;
    }
    log_metadata(MetadataEvent::AppStopped);
    std::process::ExitCode::SUCCESS
}
