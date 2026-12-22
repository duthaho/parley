use parley_core::settings::{
    AdapterView, ConnectionTest, ConsentStatus, ProfileView, SaveProfile, SavedProfile, Settings,
    SettingsError,
};
use parley_secrets::NativeKeychain;
use std::sync::{Arc, Mutex};
use tauri::{Manager, State};

pub struct SettingsState(Arc<Mutex<Settings>>);
pub fn initialize(app: &tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let path = app.path().app_data_dir()?;
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(&path)?;
    let settings = Settings::open(&path.join("config.db"), Box::new(NativeKeychain))?;
    app.manage(settings.models().clone());
    app.manage(SettingsState(Arc::new(Mutex::new(settings))));
    Ok(())
}
fn failed() -> SettingsError {
    SettingsError {
        code: "SETTINGS_UNAVAILABLE",
    }
}

#[tauri::command]
pub fn provider_adapters() -> Vec<AdapterView> {
    parley_core::settings::provider_adapters()
}

// Native keychain may show an unlock dialog; keep all blocking work off the UI thread.
pub(crate) async fn run<T: Send + 'static>(
    state: &State<'_, SettingsState>,
    action: impl FnOnce(&mut Settings) -> Result<T, SettingsError> + Send + 'static,
) -> Result<T, SettingsError> {
    let shared = state.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut settings = shared.lock().map_err(|_| failed())?;
        action(&mut settings)
    })
    .await
    .map_err(|_| failed())?
}
#[tauri::command]
pub async fn provider_profile_save(
    state: State<'_, SettingsState>,
    input: SaveProfile,
) -> Result<SavedProfile, SettingsError> {
    run(&state, move |s| s.save(input)).await
}
#[tauri::command]
pub async fn provider_profile_get(
    state: State<'_, SettingsState>,
    id: String,
) -> Result<ProfileView, SettingsError> {
    run(&state, move |s| s.get(&id)).await
}
#[tauri::command]
pub async fn provider_profile_list(
    state: State<'_, SettingsState>,
) -> Result<Vec<ProfileView>, SettingsError> {
    run(&state, |s| s.list()).await
}
#[tauri::command]
pub async fn provider_profile_test(
    state: State<'_, SettingsState>,
    id: String,
) -> Result<ConnectionTest, SettingsError> {
    let prepared = run(&state, move |s| s.prepare(&id)).await?;
    // No settings lock is held during network IO.
    Ok(prepared.test().await)
}

#[tauri::command]
pub async fn glossary_list(
    state: State<'_, SettingsState>,
) -> Result<Vec<parley_core::glossary::GlossaryTerm>, SettingsError> {
    run(&state, |s| s.glossary_list()).await
}
#[tauri::command]
pub async fn glossary_upsert(
    state: State<'_, SettingsState>,
    input: parley_core::glossary::GlossaryTerm,
) -> Result<parley_core::glossary::GlossaryTerm, SettingsError> {
    run(&state, move |s| s.glossary_upsert(input)).await
}
#[tauri::command]
pub async fn glossary_delete(
    state: State<'_, SettingsState>,
    id: String,
) -> Result<(), SettingsError> {
    run(&state, move |s| s.glossary_delete(&id)).await
}
#[tauri::command]
pub async fn consent_status(
    state: State<'_, SettingsState>,
    profile_ids: Vec<String>,
) -> Result<ConsentStatus, SettingsError> {
    run(&state, move |s| s.consent_status(&profile_ids)).await
}
#[tauri::command]
pub async fn consent_ack(
    state: State<'_, SettingsState>,
    version: u32,
    profile_ids: Vec<String>,
) -> Result<ConsentStatus, SettingsError> {
    run(&state, move |s| s.consent_ack(version, &profile_ids)).await
}
