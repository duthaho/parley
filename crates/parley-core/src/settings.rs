//! Descriptor-driven profile service; only explicit response types cross IPC.
use parley_provider_api::{
    ModelStore, ProviderDescriptor, ProviderHttp, ProviderInit, ProviderInstance, ProviderKind,
    SecretMap,
};
use parley_secrets::{CredentialBackend, ProfileSecrets, SecretError, SecretInput};
use parley_store::profiles::{ConfigError, ProfileRecord, ProfileStore};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    path::Path,
    time::{Duration, Instant},
};

pub const HEALTH_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Serialize)]
pub struct SettingsError {
    pub code: &'static str,
}
impl std::fmt::Display for SettingsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.code)
    }
}
impl std::error::Error for SettingsError {}
impl From<SecretError> for SettingsError {
    fn from(e: SecretError) -> Self {
        Self { code: e.code() }
    }
}
fn invalid() -> SettingsError {
    SettingsError {
        code: "PROVIDER_CONFIG_INVALID",
    }
}
impl From<ConfigError> for SettingsError {
    fn from(e: ConfigError) -> Self {
        Self { code: e.code }
    }
}

#[derive(Serialize)]
pub struct Label {
    pub en: &'static str,
    pub vi: &'static str,
}
#[derive(Serialize)]
pub struct SecretFieldView {
    pub id: &'static str,
    pub label: Label,
    pub required: bool,
}
#[derive(Serialize)]
pub struct AdapterView {
    pub id: &'static str,
    pub kind: ProviderKind,
    pub display_name: Label,
    pub config_schema: Value,
    pub secret_fields: Vec<SecretFieldView>,
    pub locality: &'static str,
}
pub fn provider_adapters() -> Vec<AdapterView> {
    let mut views: Vec<_> = crate::adapters()
        .map(|d| AdapterView {
            id: d.id,
            kind: d.kind,
            display_name: Label {
                en: d.display_name.en,
                vi: d.display_name.vi,
            },
            config_schema: (d.config_schema)(),
            secret_fields: d
                .secret_fields
                .iter()
                .map(|f| SecretFieldView {
                    id: f.id,
                    label: Label {
                        en: f.label.en,
                        vi: f.label.vi,
                    },
                    required: f.required,
                })
                .collect(),
            locality: match d.locality {
                parley_provider_api::Locality::Cloud => "cloud",
                parley_provider_api::Locality::Local => "local",
            },
        })
        .collect();
    views.sort_by_key(|d| d.id);
    views
}

/// Write-only input: deliberately no Debug or Serialize.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveProfile {
    pub id: Option<String>,
    pub adapter_id: String,
    pub name: String,
    pub config: Value,
    pub secrets: Option<SecretInput>,
    #[serde(default)]
    pub session_only: bool,
    #[serde(default)]
    pub allow_insecure_network: bool,
}
#[derive(Serialize)]
pub struct SavedProfile {
    pub id: String,
    pub secret_error: Option<&'static str>,
}
#[derive(Serialize)]
pub struct ProfileView {
    pub id: String,
    pub adapter_id: String,
    pub kind: ProviderKind,
    pub name: String,
    pub config: Value,
    pub allow_insecure_network: bool,
    pub has_secret: bool,
    pub secret_error: Option<&'static str>,
}

pub struct Settings {
    pub(crate) db: ProfileStore,
    secrets: ProfileSecrets,
    models: ModelStore,
}
impl Settings {
    /// Opens only config.db. It never opens or migrates meeting history.
    pub fn open(path: &Path, backend: Box<dyn CredentialBackend>) -> Result<Self, SettingsError> {
        let root = path.parent().ok_or_else(invalid)?.join("models");
        let models = ModelStore::new(root).map_err(|e| SettingsError { code: e.code() })?;
        Ok(Self::new(ProfileStore::open(path)?, backend, models))
    }
    pub fn new(db: ProfileStore, backend: Box<dyn CredentialBackend>, models: ModelStore) -> Self {
        Self {
            db,
            secrets: ProfileSecrets::new(backend),
            models,
        }
    }
    pub fn models(&self) -> &ModelStore {
        &self.models
    }
    pub fn save(&mut self, input: SaveProfile) -> Result<SavedProfile, SettingsError> {
        let descriptor = descriptor(&input.adapter_id)?;
        if input.name.trim().is_empty()
            || input.name.len() > 120
            || input.config.to_string().len() > 64 * 1024
        {
            return Err(invalid());
        }
        validate_config(descriptor, &input.config)?;
        if let Some(values) = &input.secrets {
            if values.iter().any(|(field, value)| {
                value.len() > 2048 || !descriptor.secret_fields.iter().any(|f| f.id == field)
            }) {
                return Err(invalid());
            }
            // Reject accidental key pastes anywhere in the non-secret payload.
            let mut map = SecretMap::default();
            for (field, value) in values {
                map.insert(field, value.clone());
            }
            let http = ProviderHttp::new(map, false);
            if http.contains_secret_text(&input.name) || needs_redaction(&http, &input.config) {
                return Err(invalid());
            }
        }
        let (id, previous_error) = match input.id {
            Some(id) => {
                valid_id(&id)?;
                let existing = self.get(&id)?;
                if existing.adapter_id != input.adapter_id {
                    return Err(invalid());
                }
                // Also prevent moving a previously stored secret into config/name.
                if let Ok(map) = self.secrets.resolve(&id) {
                    let http = ProviderHttp::new(map, false);
                    if http.contains_secret_text(&input.name)
                        || needs_redaction(&http, &input.config)
                    {
                        return Err(invalid());
                    }
                }
                let previous_error = self.db.get(&id)?.credential_error;
                (id, previous_error)
            }
            None => (uuid::Uuid::new_v4().to_string(), None),
        };
        // Config survives a keychain outage, as required by D1. Report the outage
        // explicitly; the user must opt into a separate session-only submission.
        self.db.save(ProfileRecord {
            id: id.clone(),
            adapter_id: input.adapter_id,
            kind: kind_name(descriptor.kind).into(),
            name: input.name.trim().into(),
            config: input.config.to_string(),
            allow_insecure_network: input.allow_insecure_network,
            // Commit an invalidation before touching the non-transactional vault.
            // Crashes, keychain failures or failed DB acknowledgement fail closed.
            credential_error: if input.secrets.is_some() {
                Some("PROVIDER_SECRET_PENDING".into())
            } else {
                previous_error
            },
        })?;
        let mut secret_error = None;
        if let Some(values) = input.secrets {
            secret_error = self
                .secrets
                .save(&id, values, input.session_only)
                .err()
                .map(SecretError::code);
            self.db.set_credential_error(
                &id,
                secret_error.or(if input.session_only {
                    Some("SESSION_ONLY")
                } else {
                    None
                }),
            )?;
        }
        Ok(SavedProfile { id, secret_error })
    }
    pub fn get(&self, id: &str) -> Result<ProfileView, SettingsError> {
        valid_id(id)?;
        let row = self.db.get(id)?;
        let d = descriptor(&row.adapter_id)?;
        let blocked = match row.credential_error.as_deref() {
            Some("SESSION_ONLY") if self.secrets.has_session(id) => None,
            Some("SESSION_ONLY") => Some("PROVIDER_SECRET_MISSING"),
            Some(error) => Some(stored_secret_error(error)),
            None => None,
        };
        let (has_secret, secret_error) = if d.secret_fields.is_empty() {
            (false, None)
        } else if let Some(error) = blocked {
            (false, Some(error))
        } else {
            match self.secrets.fields(id) {
                Ok(fields) => (
                    d.secret_fields
                        .iter()
                        .filter(|f| f.required)
                        .all(|f| fields.iter().any(|s| s == f.id))
                        && !fields.is_empty(),
                    None,
                ),
                Err(e) => (false, Some(e.code())),
            }
        };
        Ok(ProfileView {
            id: id.to_owned(),
            adapter_id: row.adapter_id,
            kind: d.kind,
            name: row.name,
            config: serde_json::from_str(&row.config).map_err(|_| invalid())?,
            allow_insecure_network: row.allow_insecure_network,
            has_secret,
            secret_error,
        })
    }
    pub fn list(&self) -> Result<Vec<ProfileView>, SettingsError> {
        self.db.ids()?.iter().map(|id| self.get(id)).collect()
    }
    /// Instantiate before a session swap. Failed construction leaves the existing
    /// session untouched; DUTH-254 owns transcript and stream generation fencing.
    pub fn prepare(&self, id: &str) -> Result<PreparedProvider, SettingsError> {
        let profile = self.get(id)?;
        if let Some(code) = profile.secret_error {
            return Err(SettingsError { code });
        }
        let d = descriptor(&profile.adapter_id)?;
        validate_config(d, &profile.config)?;
        let secrets = if d.secret_fields.is_empty() {
            SecretMap::default()
        } else {
            let fields = self.secrets.fields(id)?;
            if d.secret_fields
                .iter()
                .any(|f| f.required && !fields.iter().any(|v| v == f.id))
            {
                return Err(SecretError::Missing.into());
            }
            self.secrets.resolve(id)?
        };
        let http = ProviderHttp::new(secrets.clone(), profile.allow_insecure_network);
        let instance = (d.factory)(ProviderInit {
            config: profile.config,
            secrets,
            http: http.clone(),
            models: self
                .models
                .for_adapter(d.id)
                .map_err(|e| SettingsError { code: e.code() })?,
        })
        .map_err(|e| SettingsError { code: e.code() })?;
        let actual_kind = match &instance {
            ProviderInstance::Stt(_) => ProviderKind::Stt,
            ProviderInstance::Translate(_) => ProviderKind::Translate,
            ProviderInstance::Llm(_) => ProviderKind::Llm,
        };
        if actual_kind != d.kind {
            return Err(invalid());
        }
        Ok(PreparedProvider { instance, http })
    }
    /// AC15: what the consent screen names. An ack covers each named
    /// destination, so a new profile, adapter or endpoint asks again.
    pub fn consent_status(&self, profile_ids: &[String]) -> Result<ConsentStatus, SettingsError> {
        let providers = self.consent_providers(profile_ids)?;
        let known = self.acked_consents()?;
        let acked = providers
            .iter()
            .all(|p| known.contains(&consent_fingerprint(p)));
        Ok(ConsentStatus {
            version: CONSENT_VERSION,
            acked,
            providers,
        })
    }
    pub fn consent_ack(
        &mut self,
        version: u32,
        profile_ids: &[String],
    ) -> Result<ConsentStatus, SettingsError> {
        if version != CONSENT_VERSION {
            return Err(SettingsError {
                code: "CONSENT_VERSION_MISMATCH",
            });
        }
        let mut status = self.consent_status(profile_ids)?;
        let mut acked = self.acked_consents()?;
        for provider in &status.providers {
            let fingerprint = consent_fingerprint(provider);
            acked.retain(|v| v != &fingerprint);
            acked.push(fingerprint);
        }
        let keep = acked.len().saturating_sub(MAX_CONSENTS);
        acked.drain(..keep);
        self.db.set_setting(
            CONSENT_SETTING,
            &serde_json::to_string(&acked).map_err(|_| invalid())?,
        )?;
        status.acked = true;
        Ok(status)
    }
    fn acked_consents(&self) -> Result<Vec<String>, SettingsError> {
        Ok(self
            .db
            .setting(CONSENT_SETTING)?
            .and_then(|v| serde_json::from_str(&v).ok())
            .unwrap_or_default())
    }
    fn consent_providers(&self, ids: &[String]) -> Result<Vec<ConsentProvider>, SettingsError> {
        if ids.is_empty() || ids.len() > 3 {
            return Err(invalid());
        }
        let mut providers = Vec::new();
        for id in ids {
            let profile = self.get(id)?;
            if providers
                .iter()
                .any(|p: &ConsentProvider| p.kind == profile.kind || &p.profile_id == id)
            {
                return Err(invalid());
            }
            let d = descriptor(&profile.adapter_id)?;
            providers.push(ConsentProvider {
                kind: profile.kind,
                profile_id: profile.id,
                name: profile.name,
                adapter_id: d.id,
                adapter_name: Label {
                    en: d.display_name.en,
                    vi: d.display_name.vi,
                },
                endpoint: profile
                    .config
                    .get("endpoint")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                locality: match d.locality {
                    parley_provider_api::Locality::Cloud => "cloud",
                    parley_provider_api::Locality::Local => "local",
                },
            });
        }
        providers.sort_by_key(|p| kind_name(p.kind));
        Ok(providers)
    }
    /// Call at session end, after dropping provider instances and their transports.
    pub fn end_session(&mut self) {
        self.secrets.clear_session();
    }
}

pub const CONSENT_VERSION: u32 = 2;
const CONSENT_SETTING: &str = "consent.acked_version";
const MAX_CONSENTS: usize = 64;
#[derive(Serialize)]
pub struct ConsentProvider {
    pub kind: ProviderKind,
    pub profile_id: String,
    pub name: String,
    pub adapter_id: &'static str,
    pub adapter_name: Label,
    pub endpoint: Option<String>,
    pub locality: &'static str,
}
#[derive(Serialize)]
pub struct ConsentStatus {
    pub version: u32,
    pub acked: bool,
    pub providers: Vec<ConsentProvider>,
}
fn consent_fingerprint(p: &ConsentProvider) -> String {
    format!(
        "v{CONSENT_VERSION}|{}|{}|{}|{}",
        kind_name(p.kind),
        p.profile_id,
        p.adapter_id,
        p.endpoint.as_deref().unwrap_or("")
    )
}

pub struct PreparedProvider {
    pub instance: ProviderInstance,
    pub http: ProviderHttp,
}
#[derive(Serialize)]
pub struct ConnectionTest {
    pub ok: bool,
    pub latency_ms: u64,
    pub error_code: Option<&'static str>,
}
impl PreparedProvider {
    pub async fn test(&self) -> ConnectionTest {
        let start = Instant::now();
        let check = async {
            match &self.instance {
                ProviderInstance::Stt(p) => p.health_check().await,
                ProviderInstance::Translate(p) => p.health_check().await,
                ProviderInstance::Llm(p) => p.health_check().await,
            }
        };
        let error_code = match tokio::time::timeout(HEALTH_TIMEOUT, check).await {
            Ok(Ok(())) => None,
            Ok(Err(error)) => Some(error.code()),
            Err(_) => Some("PROVIDER_TIMEOUT"),
        };
        // Untrusted adapter messages never leave core, even if they echo a key.
        ConnectionTest {
            ok: error_code.is_none(),
            latency_ms: start.elapsed().as_millis() as u64,
            error_code,
        }
    }
}
fn descriptor(id: &str) -> Result<&'static ProviderDescriptor, SettingsError> {
    crate::adapters().find(|d| d.id == id).ok_or_else(invalid)
}
fn stored_secret_error(error: &str) -> &'static str {
    match error {
        "KEYCHAIN_UNAVAILABLE" => "KEYCHAIN_UNAVAILABLE",
        "KEYCHAIN_LOCKED" => "KEYCHAIN_LOCKED",
        "PROVIDER_SECRET_MISSING" => "PROVIDER_SECRET_MISSING",
        "PROVIDER_SECRET_INVALID" => "PROVIDER_SECRET_INVALID",
        _ => "PROVIDER_SECRET_PENDING",
    }
}
fn valid_id(id: &str) -> Result<(), SettingsError> {
    if uuid::Uuid::parse_str(id).is_ok_and(|v| v.to_string() == id) {
        Ok(())
    } else {
        Err(invalid())
    }
}
fn kind_name(kind: ProviderKind) -> &'static str {
    match kind {
        ProviderKind::Stt => "stt",
        ProviderKind::Translate => "translate",
        ProviderKind::Llm => "llm",
    }
}
fn validate_config(d: &ProviderDescriptor, config: &Value) -> Result<(), SettingsError> {
    let schema = (d.config_schema)();
    let object = config.as_object().ok_or_else(invalid)?;
    let properties = schema
        .get("properties")
        .and_then(Value::as_object)
        .ok_or_else(invalid)?;
    if object.keys().any(|key| !properties.contains_key(key)) || contains_secret_field(config, d) {
        return Err(invalid());
    }
    let validator = jsonschema::validator_for(&schema).map_err(|_| invalid())?;
    if !validator.is_valid(config) {
        return Err(invalid());
    }
    Ok(())
}
fn needs_redaction(http: &ProviderHttp, value: &Value) -> bool {
    match value {
        Value::String(s) => http.contains_secret_text(s),
        Value::Object(map) => map.values().any(|v| needs_redaction(http, v)),
        Value::Array(values) => values.iter().any(|v| needs_redaction(http, v)),
        _ => false,
    }
}
fn contains_secret_field(value: &Value, d: &ProviderDescriptor) -> bool {
    match value {
        Value::Object(map) => map.iter().any(|(key, value)| {
            let key_lower = key.to_ascii_lowercase();
            matches!(
                key_lower.as_str(),
                "api_key"
                    | "apikey"
                    | "api-key"
                    | "authorization"
                    | "token"
                    | "access_token"
                    | "password"
                    | "secret"
            ) || d
                .secret_fields
                .iter()
                .any(|f| f.id.eq_ignore_ascii_case(key))
                || contains_secret_field(value, d)
        }),
        Value::Array(values) => values.iter().any(|v| contains_secret_field(v, d)),
        Value::String(text) => {
            if let Ok(url) = url::Url::parse(text) {
                !url.username().is_empty()
                    || url.password().is_some()
                    || url.query_pairs().any(|(key, _)| {
                        matches!(
                            key.to_ascii_lowercase().as_str(),
                            "api_key" | "key" | "token" | "access_token" | "password" | "secret"
                        )
                    })
            } else {
                false
            }
        }
        _ => false,
    }
}
