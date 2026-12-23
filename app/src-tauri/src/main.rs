#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use parley_core::{MetadataEvent, log_metadata};
use tauri::Manager;
mod history;
mod session;
mod settings;

fn main() -> std::process::ExitCode {
    parley_providers::link_adapters();
    log_metadata(MetadataEvent::AppStarted);
    let result = tauri::Builder::default()
        // Used from Rust only for the export save dialog; no dialog permission is granted to any window.
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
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
            session::assist_catchup,
            session::assist_reply,
            session::session_stop,
            session::session_set_output_lang,
            session::session_switch_provider,
            settings::consent_status,
            settings::consent_ack,
            history::session_list,
            history::session_get,
            history::session_delete,
            history::notes_get,
            history::notes_regenerate,
            history::notes_export_markdown,
        ])
        .on_window_event(|window, event| {
            if window.label() == "main" && matches!(event, tauri::WindowEvent::Destroyed) {
                window.app_handle().exit(0);
            }
        })
        .setup(|app| {
            settings::initialize(app)?;
            app.manage(session::SessionState::default());
            app.manage(history::HistoryState::default());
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
        .build(tauri::generate_context!())
        .map(|app| {
            app.run(|handle, event| {
                if matches!(event, tauri::RunEvent::Exit)
                    && let Some(models) = handle.try_state::<parley_provider_api::ModelStore>()
                    && tauri::async_runtime::block_on(models.cancel_all()).is_err()
                {
                    log_metadata(MetadataEvent::AppRuntimeFailed);
                }
            })
        });
    if result.is_err() {
        log_metadata(MetadataEvent::AppRuntimeFailed);
        return std::process::ExitCode::FAILURE;
    }
    log_metadata(MetadataEvent::AppStopped);
    std::process::ExitCode::SUCCESS
}
