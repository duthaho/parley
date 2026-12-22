use crate::history::{HistoryState, prepare_llm};
use crate::settings::{SettingsState, run};
use parley_audio::Capture;
use parley_core::notes::NotesModel;
use parley_core::session::{
    self, Event, ProviderSelection, SessionConfig, SessionError, SessionHandle, Source,
};
use parley_provider_api::{AudioSource, LanguageTag, ProviderKind};
use parley_store::history::HistoryStore;
use serde::{Deserialize, Serialize};
use std::{path::PathBuf, sync::Arc};
#[cfg(any(target_os = "macos", target_os = "windows"))]
use tauri::Manager;
use tauri::{State, ipc::Channel};

pub struct Active {
    handle: SessionHandle,
    store: HistoryStore,
    llm: Option<NotesModel>,
    channel: Channel<Event>,
}
impl Active {
    pub fn id(&self) -> &str {
        &self.handle.id
    }
}
#[derive(Default)]
pub struct SessionState(tokio::sync::Mutex<Option<Active>>);
impl SessionState {
    pub async fn lock(&self) -> tokio::sync::MutexGuard<'_, Option<Active>> {
        self.0.lock().await
    }
}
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
    #[serde(default)]
    llm_profile_id: Option<String>,
    capture: Vec<CaptureInput>,
}
#[derive(Serialize)]
pub struct Started {
    session_id: String,
    history: &'static str,
    history_reason: Option<&'static str>,
    assist_error: Option<&'static str>,
}
fn error(code: &'static str) -> SessionError {
    SessionError { code }
}
/// Enable before the first LLM session exposes the assist UI. Keep it enabled
/// for the rest of this window's lifetime, including ended-session results.
#[cfg(any(target_os = "macos", target_os = "windows"))]
fn protect_assist_window(app: &tauri::AppHandle) -> Result<(), SessionError> {
    app.get_webview_window("main")
        .ok_or(error("ASSIST_WINDOW_PROTECTION_FAILED"))?
        .set_content_protected(true)
        .map_err(|_| error("ASSIST_WINDOW_PROTECTION_FAILED"))
}
async fn prepare(
    settings: &State<'_, SettingsState>,
    id: String,
) -> Result<ProviderSelection, SessionError> {
    run(settings, move |s| {
        let profile = s.get(&id)?;
        let consent_acked = s.consent_status(std::slice::from_ref(&id))?.acked;
        Ok(ProviderSelection {
            prepared: s.prepare(&id)?,
            adapter_id: profile.adapter_id,
            profile_id: id,
            consent_acked,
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
    history: State<'_, HistoryState>,
    input: StartInput,
    channel: Channel<Event>,
) -> Result<Started, SessionError> {
    if input.capture.is_empty() || input.capture.len() > 2 || input.meeting_langs.len() > 2 {
        return Err(error("SESSION_CONFIG_INVALID"));
    }
    let mut active = state.0.lock().await;
    if active.is_some() {
        return Err(error("SESSION_ACTIVE"));
    }
    // AC15: core decides from the stored acknowledgement, never from a UI flag.
    let mut ids = vec![
        input.stt_profile_id.clone(),
        input.translate_profile_id.clone(),
    ];
    ids.extend(input.llm_profile_id.clone());
    let consent_acked = run(&settings, move |s| s.consent_status(&ids))
        .await
        .map_err(|e| error(e.code))?
        .acked;
    if !consent_acked {
        return Err(error("CONSENT_REQUIRED"));
    }
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    if input.llm_profile_id.is_some() {
        protect_assist_window(&app)?;
    }
    let stt = prepare(&settings, input.stt_profile_id).await?;
    let translate = prepare(&settings, input.translate_profile_id).await?;
    let (llm, assist_error) = match input.llm_profile_id.clone() {
        Some(id) => match prepare_llm(&settings, id).await {
            Ok(model) => (Some(model), None),
            Err(e) => (None, Some(e.code)),
        },
        None => (None, None),
    };
    let store = history.lock().await.open(&app).await?;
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
    let events = channel.clone();
    let handle = session::start(
        SessionConfig {
            meeting_langs: input.meeting_langs,
            output_lang: input.output_lang,
            consent_acked,
            glossary,
        },
        sources,
        stt,
        translate,
        store.clone(),
        Arc::new(move |event| events.send(event).is_ok()),
    )
    .await?;
    if let (Some(llm), Some(profile)) = (&llm, &input.llm_profile_id) {
        store.provider(&handle.id, "llm", &llm.adapter_id, profile, 0)?;
        handle.configure_llm(llm.model.clone()).await?;
    }
    history.lock().await.keep_ephemeral(&handle.id, &store);
    let response = Started {
        session_id: handle.id.clone(),
        history: handle.history.mode,
        history_reason: handle.history.reason,
        assist_error,
    };
    *active = Some(Active {
        handle,
        store,
        llm,
        channel,
    });
    Ok(response)
}
#[tauri::command]
pub async fn session_stop(
    app: tauri::AppHandle,
    state: State<'_, SessionState>,
    settings: State<'_, SettingsState>,
    history: State<'_, HistoryState>,
    session_id: String,
) -> Result<(), SessionError> {
    let mut active = state.0.lock().await;
    let current = active
        .as_ref()
        .filter(|a| a.handle.id == session_id)
        .ok_or(error("SESSION_NOT_FOUND"))?;
    let result = current.handle.stop().await;
    let Some(ended) = active.take() else {
        return result;
    };
    run(&settings, |s| {
        s.end_session();
        Ok(())
    })
    .await
    .map_err(|e| error(e.code))?;
    // AC11: notes start as soon as the session has ended; the channel stays open for notes.*.
    if let Some(llm) = ended.llm {
        history
            .lock()
            .await
            .start_notes(app, ended.store, session_id, llm, Some(ended.channel));
    }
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
        .filter(|a| a.handle.id == session_id)
        .ok_or(error("SESSION_NOT_FOUND"))?
        .handle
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
    let handle = &active
        .as_ref()
        .filter(|a| a.handle.id == session_id)
        .ok_or(error("SESSION_NOT_FOUND"))?
        .handle;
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

#[tauri::command]
pub async fn assist_catchup(
    state: State<'_, SessionState>,
    session_id: String,
    minutes: Option<u32>,
    lang: LanguageTag,
) -> Result<serde_json::Value, SessionError> {
    let handle = state
        .0
        .lock()
        .await
        .as_ref()
        .filter(|a| a.handle.id == session_id)
        .map(|a| a.handle.clone())
        .ok_or(error("SESSION_NOT_FOUND"))?;
    Ok(serde_json::json!({"request_id":handle.catchup(minutes.unwrap_or(3),lang).await?}))
}
#[tauri::command]
pub async fn assist_reply(
    state: State<'_, SessionState>,
    session_id: String,
    intent: String,
    intent_lang: Option<LanguageTag>,
    target_lang: Option<LanguageTag>,
) -> Result<serde_json::Value, SessionError> {
    let handle = state
        .0
        .lock()
        .await
        .as_ref()
        .filter(|a| a.handle.id == session_id)
        .map(|a| a.handle.clone())
        .ok_or(error("SESSION_NOT_FOUND"))?;
    handle.reply(intent, intent_lang, target_lang).await
}
