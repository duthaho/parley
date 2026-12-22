use crate::settings::{SettingsState, run};
use parley_audio::Capture;
use parley_core::session::{
    self, Event, ProviderSelection, SessionConfig, SessionError, SessionHandle, Source,
};
use parley_provider_api::{AudioSource, LanguageTag, ProviderKind};
use parley_secrets::NativeKeychain;
use parley_store::history::HistoryStore;
use serde::{Deserialize, Serialize};
use std::{path::PathBuf, sync::Arc};
use tauri::{Manager, State, ipc::Channel};

#[derive(Default)]
pub struct SessionState(tokio::sync::Mutex<Option<SessionHandle>>);
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum CaptureInput {
    Wav {
        source: AudioSource,
        path: PathBuf,
    },
    Pulse {
        source: AudioSource,
        device: Option<String>,
    },
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StartInput {
    meeting_langs: Vec<LanguageTag>,
    output_lang: LanguageTag,
    stt_profile_id: String,
    translate_profile_id: String,
    capture: Vec<CaptureInput>,
    consent_acked: bool,
}
#[derive(Serialize)]
pub struct Started {
    session_id: String,
    history: &'static str,
    history_reason: Option<&'static str>,
}
fn error(code: &'static str) -> SessionError {
    SessionError { code }
}
async fn prepare(
    settings: &State<'_, SettingsState>,
    id: String,
) -> Result<ProviderSelection, SessionError> {
    run(settings, move |s| {
        let profile = s.get(&id)?;
        Ok(ProviderSelection {
            prepared: s.prepare(&id)?,
            adapter_id: profile.adapter_id,
            profile_id: id,
        })
    })
    .await
    .map_err(|e| error(e.code))
}
#[tauri::command]
pub async fn session_start(
    app: tauri::AppHandle,
    state: State<'_, SessionState>,
    settings: State<'_, SettingsState>,
    input: StartInput,
    channel: Channel<Event>,
) -> Result<Started, SessionError> {
    if !input.consent_acked {
        return Err(error("CONSENT_REQUIRED"));
    }
    if input.capture.is_empty() || input.capture.len() > 2 || input.meeting_langs.len() > 2 {
        return Err(error("SESSION_CONFIG_INVALID"));
    }
    let mut active = state.0.lock().await;
    if active.is_some() {
        return Err(error("SESSION_ACTIVE"));
    }
    let stt = prepare(&settings, input.stt_profile_id).await?;
    let translate = prepare(&settings, input.translate_profile_id).await?;
    let directory = app
        .path()
        .app_data_dir()
        .map_err(|_| error("STORE_ERROR"))?;
    let store = tauri::async_runtime::spawn_blocking(move || {
        HistoryStore::open(&directory, &NativeKeychain)
    })
    .await
    .map_err(|_| error("STORE_ERROR"))?
    .map_err(|e| error(e.code))?;
    let mut sources = Vec::new();
    for capture in input.capture {
        let (source, capture) = match capture {
            CaptureInput::Wav { source, path } => {
                if !path.is_absolute() {
                    return Err(error("CAPTURE_FILE_INVALID"));
                }
                (source, Capture::wav(&path).map_err(|e| error(e.0))?)
            }
            CaptureInput::Pulse { source, device } => (
                source,
                Capture::pulse(device.as_deref(), source == AudioSource::Remote)
                    .await
                    .map_err(|e| error(e.0))?,
            ),
        };
        sources.push(Source { source, capture });
    }
    let glossary = run(&settings, |s| s.glossary_list())
        .await
        .map_err(|e| error(e.code))?;
    let handle = session::start(
        SessionConfig {
            meeting_langs: input.meeting_langs,
            output_lang: input.output_lang,
            consent_acked: input.consent_acked,
            glossary,
        },
        sources,
        stt,
        translate,
        store,
        Arc::new(move |event| channel.send(event).is_ok()),
    )
    .await?;
    let response = Started {
        session_id: handle.id.clone(),
        history: handle.history.mode,
        history_reason: handle.history.reason,
    };
    *active = Some(handle);
    Ok(response)
}
#[tauri::command]
pub async fn session_stop(
    state: State<'_, SessionState>,
    settings: State<'_, SettingsState>,
    session_id: String,
) -> Result<(), SessionError> {
    let mut active = state.0.lock().await;
    let handle = active
        .as_ref()
        .filter(|h| h.id == session_id)
        .ok_or(error("SESSION_NOT_FOUND"))?;
    let result = handle.stop().await;
    active.take();
    run(&settings, |s| {
        s.end_session();
        Ok(())
    })
    .await
    .map_err(|e| error(e.code))?;
    result
}
#[tauri::command]
pub async fn session_set_output_lang(
    state: State<'_, SessionState>,
    session_id: String,
    lang: LanguageTag,
) -> Result<(), SessionError> {
    let active = state.0.lock().await;
    active
        .as_ref()
        .filter(|h| h.id == session_id)
        .ok_or(error("SESSION_NOT_FOUND"))?
        .set_output_lang(lang)
        .await
}
#[tauri::command]
pub async fn session_switch_provider(
    state: State<'_, SessionState>,
    settings: State<'_, SettingsState>,
    session_id: String,
    kind: ProviderKind,
    profile_id: String,
) -> Result<(), SessionError> {
    let active = state.0.lock().await;
    let handle = active
        .as_ref()
        .filter(|h| h.id == session_id)
        .ok_or(error("SESSION_NOT_FOUND"))?;
    let selection = prepare(&settings, profile_id).await?;
    let actual = match &selection.prepared.instance {
        parley_provider_api::ProviderInstance::Stt(_) => ProviderKind::Stt,
        parley_provider_api::ProviderInstance::Translate(_) => ProviderKind::Translate,
        _ => ProviderKind::Llm,
    };
    if actual != kind || kind == ProviderKind::Llm {
        return Err(error("PROVIDER_CONFIG_INVALID"));
    }
    handle.switch_provider(selection).await
}
