use crate::session::SessionState;
use crate::settings::{SettingsState, run};
use parley_core::notes::{self, Notes, NotesModel};
use parley_core::session::{Event, SessionError};
use parley_provider_api::ProviderInstance;
use parley_secrets::NativeKeychain;
use parley_store::history::{HistoryStore, SessionSummary, TranscriptLine};
use serde::Serialize;
use std::collections::HashMap;
use tauri::{AppHandle, Manager, State, ipc::Channel};
use tauri_plugin_dialog::DialogExt;

fn error(code: &'static str) -> SessionError {
    SessionError { code }
}

enum NotesJob {
    Generating,
    Failed(&'static str),
}

// Lock order: SessionState before HistoryState, never the reverse.
#[derive(Default)]
pub struct HistoryState(tokio::sync::Mutex<Inner>);
#[derive(Default)]
pub struct Inner {
    persistent: Option<HistoryStore>,
    reason: Option<&'static str>,
    // The ephemeral store of the latest session lives until the next session or quit (§3.7.2).
    ephemeral: Option<(String, HistoryStore)>,
    notes: HashMap<String, NotesJob>,
}

impl HistoryState {
    pub async fn lock(&self) -> tokio::sync::MutexGuard<'_, Inner> {
        self.0.lock().await
    }
}
impl Inner {
    /// Retries the persistent store while it is not open; returns an ephemeral one otherwise.
    pub async fn open(&mut self, app: &AppHandle) -> Result<HistoryStore, SessionError> {
        if let Some(store) = &self.persistent {
            return Ok(store.clone());
        }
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
        if store.status().mode == "persistent" {
            self.persistent = Some(store.clone());
            self.reason = None;
        } else {
            self.reason = store.status().reason;
        }
        Ok(store)
    }
    /// Reads never re-probe a vault that already failed (no repeated keychain prompts);
    /// only `session_start` retries, as §3.7.3 specifies.
    async fn persistent(&mut self, app: &AppHandle) -> Result<Option<HistoryStore>, SessionError> {
        if self.persistent.is_none() && self.reason.is_none() {
            self.open(app).await?;
        }
        Ok(self.persistent.clone())
    }
    pub fn keep_ephemeral(&mut self, session_id: &str, store: &HistoryStore) {
        if let Some((old, _)) = self.ephemeral.take() {
            self.notes.remove(&old);
        }
        if store.status().mode == "ephemeral" {
            self.ephemeral = Some((session_id.to_owned(), store.clone()));
        }
    }
    async fn store_for(
        &mut self,
        app: &AppHandle,
        session_id: &str,
    ) -> Result<(HistoryStore, bool), SessionError> {
        if let Some((id, store)) = &self.ephemeral
            && id == session_id
        {
            return Ok((store.clone(), true));
        }
        let store = self
            .persistent(app)
            .await?
            .ok_or(error("SESSION_NOT_FOUND"))?;
        Ok((store, false))
    }
    pub fn start_notes(
        &mut self,
        app: AppHandle,
        store: HistoryStore,
        session_id: String,
        llm: NotesModel,
        channel: Option<Channel<Event>>,
    ) {
        self.notes.insert(session_id.clone(), NotesJob::Generating);
        tauri::async_runtime::spawn(async move {
            let result = notes::generate(&store, &session_id, &llm).await;
            let state = app.state::<HistoryState>();
            let mut inner = state.lock().await;
            let event = match result {
                Ok(_) => {
                    inner.notes.remove(&session_id);
                    Event::NotesReady { session_id }
                }
                Err(e) => {
                    inner
                        .notes
                        .insert(session_id.clone(), NotesJob::Failed(e.code));
                    Event::NotesFailed {
                        session_id,
                        error_code: e.code,
                    }
                }
            };
            if let Some(channel) = channel {
                let _ = channel.send(event);
            }
        });
    }
}

#[derive(Serialize)]
pub struct HistoryEntry {
    #[serde(flatten)]
    summary: SessionSummary,
    ephemeral: bool,
}
#[derive(Serialize)]
pub struct HistoryList {
    mode: &'static str,
    reason: Option<&'static str>,
    sessions: Vec<HistoryEntry>,
}
#[derive(Serialize)]
pub struct SessionDetail {
    session: HistoryEntry,
    transcript: Vec<TranscriptLine>,
}
#[derive(Serialize)]
pub struct NotesView {
    status: &'static str,
    notes: Option<Notes>,
    error_code: Option<&'static str>,
}
#[derive(Serialize)]
pub struct Exported {
    saved: bool,
}

#[tauri::command]
pub async fn session_list(
    app: AppHandle,
    history: State<'_, HistoryState>,
) -> Result<HistoryList, SessionError> {
    let mut inner = history.lock().await;
    let store = inner.persistent(&app).await?;
    let mut sessions = Vec::new();
    if let Some((_, ephemeral)) = &inner.ephemeral {
        sessions.extend(
            ephemeral
                .sessions()?
                .into_iter()
                .map(|summary| HistoryEntry {
                    summary,
                    ephemeral: true,
                }),
        );
    }
    if let Some(store) = &store {
        sessions.extend(store.sessions()?.into_iter().map(|summary| HistoryEntry {
            summary,
            ephemeral: false,
        }));
    }
    sessions.sort_by_key(|s| std::cmp::Reverse(s.summary.started_at));
    Ok(HistoryList {
        mode: if store.is_some() {
            "persistent"
        } else {
            "ephemeral"
        },
        reason: inner.reason,
        sessions,
    })
}

#[tauri::command]
pub async fn session_get(
    app: AppHandle,
    history: State<'_, HistoryState>,
    session_id: String,
) -> Result<SessionDetail, SessionError> {
    let mut inner = history.lock().await;
    let (store, ephemeral) = inner.store_for(&app, &session_id).await?;
    Ok(SessionDetail {
        session: HistoryEntry {
            summary: store.session(&session_id)?,
            ephemeral,
        },
        transcript: store.transcript(&session_id)?,
    })
}

#[tauri::command]
pub async fn session_delete(
    app: AppHandle,
    sessions: State<'_, SessionState>,
    history: State<'_, HistoryState>,
    session_id: String,
) -> Result<(), SessionError> {
    let active = sessions.lock().await;
    if active.as_ref().is_some_and(|a| a.id() == session_id) {
        return Err(error("SESSION_ACTIVE"));
    }
    let mut inner = history.lock().await;
    if matches!(inner.notes.get(&session_id), Some(NotesJob::Generating)) {
        return Err(error("NOTES_GENERATING"));
    }
    let (store, ephemeral) = inner.store_for(&app, &session_id).await?;
    let id = session_id.clone();
    tauri::async_runtime::spawn_blocking(move || store.delete_session(&id))
        .await
        .map_err(|_| error("STORE_ERROR"))??;
    inner.notes.remove(&session_id);
    if ephemeral {
        inner.ephemeral = None;
    }
    Ok(())
}

#[tauri::command]
pub async fn notes_get(
    app: AppHandle,
    history: State<'_, HistoryState>,
    session_id: String,
) -> Result<NotesView, SessionError> {
    let mut inner = history.lock().await;
    if matches!(inner.notes.get(&session_id), Some(NotesJob::Generating)) {
        return Ok(NotesView {
            status: "generating",
            notes: None,
            error_code: None,
        });
    }
    let (store, _) = inner.store_for(&app, &session_id).await?;
    store.session(&session_id)?;
    if let Some(notes) = notes::load(&store, &session_id)? {
        return Ok(NotesView {
            status: "ready",
            notes: Some(notes),
            error_code: None,
        });
    }
    Ok(match inner.notes.get(&session_id) {
        Some(NotesJob::Failed(code)) => NotesView {
            status: "failed",
            notes: None,
            error_code: Some(code),
        },
        _ => NotesView {
            status: "none",
            notes: None,
            error_code: None,
        },
    })
}

#[tauri::command]
pub async fn notes_regenerate(
    app: AppHandle,
    sessions: State<'_, SessionState>,
    settings: State<'_, SettingsState>,
    history: State<'_, HistoryState>,
    session_id: String,
    llm_profile_id: String,
) -> Result<NotesView, SessionError> {
    if sessions
        .lock()
        .await
        .as_ref()
        .is_some_and(|a| a.id() == session_id)
    {
        return Err(error("SESSION_ACTIVE"));
    }
    let ids = vec![llm_profile_id.clone()];
    let consent = run(&settings, move |s| s.consent_status(&ids))
        .await
        .map_err(|e| error(e.code))?;
    if !consent.acked {
        return Err(error("CONSENT_REQUIRED"));
    }
    let llm = prepare_llm(&settings, llm_profile_id).await?;
    let mut inner = history.lock().await;
    if matches!(inner.notes.get(&session_id), Some(NotesJob::Generating)) {
        return Err(error("NOTES_GENERATING"));
    }
    let (store, _) = inner.store_for(&app, &session_id).await?;
    store.session(&session_id)?;
    inner.start_notes(app.clone(), store, session_id, llm, None);
    Ok(NotesView {
        status: "generating",
        notes: None,
        error_code: None,
    })
}

pub async fn prepare_llm(
    settings: &State<'_, SettingsState>,
    id: String,
) -> Result<NotesModel, SessionError> {
    let (instance, adapter_id) = run(settings, move |s| {
        let profile = s.get(&id)?;
        Ok((s.prepare(&id)?.instance, profile.adapter_id))
    })
    .await
    .map_err(|e| error(e.code))?;
    let ProviderInstance::Llm(model) = instance else {
        return Err(error("PROVIDER_CONFIG_INVALID"));
    };
    Ok(NotesModel {
        model: model.into(),
        adapter_id,
    })
}

#[tauri::command]
pub async fn notes_export_markdown(
    app: AppHandle,
    history: State<'_, HistoryState>,
    session_id: String,
    locale: String,
) -> Result<Exported, SessionError> {
    let (markdown, file_name) = {
        let mut inner = history.lock().await;
        let (store, _) = inner.store_for(&app, &session_id).await?;
        let session = store.session(&session_id)?;
        let notes = notes::load(&store, &session_id)?.ok_or(error("NOTES_NOT_READY"))?;
        (
            notes::to_markdown(&notes, &session, &locale),
            notes::file_name(&session),
        )
    };
    // The webview never supplies a path (T4.5): core asks the OS dialog and writes.
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .add_filter("Markdown", &["md"])
        .set_file_name(file_name)
        .save_file(move |path| {
            let _ = tx.send(path);
        });
    let Some(path) = rx.await.ok().flatten() else {
        return Ok(Exported { saved: false });
    };
    let path = path.into_path().map_err(|_| error("EXPORT_WRITE_FAILED"))?;
    tauri::async_runtime::spawn_blocking(move || std::fs::write(path, markdown))
        .await
        .map_err(|_| error("EXPORT_WRITE_FAILED"))?
        .map_err(|_| error("EXPORT_WRITE_FAILED"))?;
    Ok(Exported { saved: true })
}
