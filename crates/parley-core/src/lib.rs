//! Session orchestration is implemented in DUTH-254; no capture starts on open.
pub mod notes;
pub mod session;
pub mod settings;
use parley_provider_api::{ProviderDescriptor, ProviderError, ProviderHttp};

pub fn adapters() -> impl Iterator<Item = &'static ProviderDescriptor> {
    parley_provider_api::inventory::iter::<ProviderDescriptor>.into_iter()
}

/// Boundary used before returning any adapter error through future IPC.
pub fn sanitize_provider_error(http: &ProviderHttp, error: ProviderError) -> ProviderError {
    http.redact_error(error)
}

/// Typed metadata only. Do not add arbitrary string fields or content payloads.
#[derive(Clone, Copy)]
pub enum MetadataEvent {
    AppStarted,
    MainWindowReady,
    AppStopped,
    AppRuntimeFailed,
}
pub fn log_metadata(event: MetadataEvent) {
    let event = match event {
        MetadataEvent::AppStarted => "app_started",
        MetadataEvent::MainWindowReady => "main_window_ready",
        MetadataEvent::AppStopped => "app_stopped",
        MetadataEvent::AppRuntimeFailed => "app_runtime_failed",
    };
    eprintln!("event={event}");
}

pub mod glossary;
pub mod language;

pub mod llm;
