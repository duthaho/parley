use parley_core::settings::*;
use parley_provider_api::*;
use parley_secrets::{CredentialBackend, SecretError, SecretInput};
use parley_store::profiles::ProfileStore;
use rusqlite::Connection;
use serde_json::json;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};
use zeroize::Zeroizing;

#[derive(Clone, Default)]
struct Fake(Arc<Mutex<BTreeMap<String, String>>>);
impl CredentialBackend for Fake {
    fn read(&self, account: &str) -> Result<Zeroizing<String>, SecretError> {
        self.0
            .lock()
            .unwrap()
            .get(account)
            .cloned()
            .map(Zeroizing::new)
            .ok_or(SecretError::Missing)
    }
    fn write(&self, account: &str, value: &str) -> Result<(), SecretError> {
        self.0.lock().unwrap().insert(account.into(), value.into());
        Ok(())
    }
    fn delete(&self, account: &str) -> Result<(), SecretError> {
        self.0.lock().unwrap().remove(account);
        Ok(())
    }
}
struct Unavailable;
impl CredentialBackend for Unavailable {
    fn read(&self, _: &str) -> Result<Zeroizing<String>, SecretError> {
        Err(SecretError::Unavailable)
    }
    fn write(&self, _: &str, _: &str) -> Result<(), SecretError> {
        Err(SecretError::Unavailable)
    }
    fn delete(&self, _: &str) -> Result<(), SecretError> {
        Err(SecretError::Unavailable)
    }
}
struct Model(String);
#[async_trait]
impl ChatModel for Model {
    async fn complete(&self, _: ChatRequest) -> Result<ChatStream, ProviderError> {
        unreachable!()
    }
    async fn health_check(&self) -> Result<(), ProviderError> {
        match self.0.as_str() {
            "hang" => {
                std::future::pending::<()>().await;
                Ok(())
            }
            "fail" => Err(ProviderError::new(
                ProviderErrorKind::Auth,
                false,
                "marker-private",
            )),
            _ => Ok(()),
        }
    }
}
inventory::submit! {
    ProviderDescriptor {
        id: "settings-test", kind: ProviderKind::Llm,
        display_name: LocalizedText { en: "Test", vi: "Thử" },
        config_schema: || json!({ "type":"object", "properties": {
            "mode": {"type":"string", "enum":["ok","fail","hang"]},
            "endpoint": {"type":"string"},
            "nested": {"type":"object"}
        }, "required":["mode"], "additionalProperties": false }),
        secret_fields: &[SecretField { id: "api_key", label: LocalizedText { en:"Key", vi:"Khóa" }, required: true }],
        locality: Locality::Cloud,
        factory: |init| Ok(ProviderInstance::Llm(Box::new(Model(init.config["mode"].as_str().unwrap().to_owned())))),
    }
}
fn input(mode: &str) -> SaveProfile {
    SaveProfile {
        id: None,
        adapter_id: "settings-test".into(),
        name: "Personal".into(),
        config: json!({"mode": mode}),
        secrets: Some(SecretInput::from([(
            "api_key".into(),
            Zeroizing::new("marker-private".into()),
        )])),
        session_only: false,
        allow_insecure_network: false,
    }
}
fn service() -> Settings {
    Settings::new(
        ProfileStore::from_connection(Connection::open_in_memory().unwrap()).unwrap(),
        Box::new(Fake::default()),
        model_store(),
    )
}
#[test]
fn descriptors_and_profiles_are_serializable_but_never_return_secret_values() {
    let mut settings = service();
    let adapters = serde_json::to_value(provider_adapters()).unwrap();
    assert_eq!(adapters[0]["secret_fields"][0]["id"], "api_key");
    let saved = settings.save(input("ok")).unwrap();
    assert!(saved.secret_error.is_none());
    let profile = settings.get(&saved.id).unwrap();
    assert!(profile.has_secret);
    let list = serde_json::to_string(&settings.list().unwrap()).unwrap();
    assert!(!list.contains("marker-private"));
    assert!(!list.contains("masked_hint")); // Even short keys are never exposed as hints.
    let mut updated = input("ok");
    updated.id = Some(saved.id.clone());
    updated.name = "Renamed".into();
    updated.secrets = None;
    settings.save(updated).unwrap();
    assert_eq!(settings.get(&saved.id).unwrap().name, "Renamed");
    assert!(settings.get(&saved.id).unwrap().has_secret);
}
#[test]
fn validation_rejects_schema_errors_secret_fields_and_keys_pasted_into_config() {
    let mut settings = service();
    for config in [
        json!({"mode":"unknown"}),
        json!({"mode":1}),
        json!({}),
        json!({"mode":"ok", "api_key":"accidental"}),
        json!({"mode":"ok", "nested":{"token":"accidental"}}),
        json!({"mode":"ok", "endpoint":"https://user:pass@example.test"}),
        json!({"mode":"ok", "endpoint":"https://example.test?api_key=accidental"}),
        json!({"mode":"ok", "endpoint":"marker-private"}),
    ] {
        let mut request = input("ok");
        request.config = config;
        assert_eq!(
            settings.save(request).err().unwrap().code,
            "PROVIDER_CONFIG_INVALID"
        );
    }
    assert!(settings.list().unwrap().is_empty());
    let mut escaped = input("ok");
    escaped
        .secrets
        .as_mut()
        .unwrap()
        .insert("api_key".into(), Zeroizing::new("quote\"key".into()));
    escaped.config["endpoint"] = json!("quote\"key");
    assert!(settings.save(escaped).is_err());
    let mut long = input("ok");
    long.config["endpoint"] = json!(format!("https://example.test/{}", "x".repeat(600)));
    assert!(settings.save(long).is_ok());
    let id = settings.save(input("ok")).unwrap().id;
    let mut update = input("ok");
    update.id = Some(id.clone());
    update.secrets = None;
    update.name = "marker-private".into();
    assert!(settings.save(update).is_err());
    let mut empty = input("ok");
    empty.id = Some(id.clone());
    empty
        .secrets
        .as_mut()
        .unwrap()
        .insert("api_key".into(), Zeroizing::new(String::new()));
    settings.save(empty).unwrap();
    assert!(!settings.get(&id).unwrap().has_secret);
    assert_eq!(
        settings.prepare(&id).err().unwrap().code,
        "PROVIDER_SECRET_MISSING"
    );
}
#[test]
fn unavailable_keychain_keeps_config_but_requires_explicit_ram_opt_in() {
    let mut settings = Settings::new(
        ProfileStore::from_connection(Connection::open_in_memory().unwrap()).unwrap(),
        Box::new(Unavailable),
        model_store(),
    );
    let saved = settings.save(input("ok")).unwrap();
    assert_eq!(saved.secret_error, Some("KEYCHAIN_UNAVAILABLE"));
    assert!(!settings.get(&saved.id).unwrap().has_secret);
    assert_eq!(
        settings.prepare(&saved.id).err().unwrap().code,
        "KEYCHAIN_UNAVAILABLE"
    );
    let mut request = input("ok");
    request.id = Some(saved.id.clone());
    request.session_only = true;
    settings.save(request).unwrap();
    assert!(settings.get(&saved.id).unwrap().has_secret);
    assert!(settings.prepare(&saved.id).is_ok());
    settings.end_session();
    assert!(!settings.get(&saved.id).unwrap().has_secret);
}
#[tokio::test(start_paused = true)]
async fn test_connection_is_bounded_and_error_payload_cannot_leak_keys() {
    let mut settings = service();
    for (mode, expected) in [
        ("fail", Some("PROVIDER_AUTH")),
        ("hang", Some("PROVIDER_TIMEOUT")),
        ("ok", None),
    ] {
        let id = settings.save(input(mode)).unwrap().id;
        let result = settings.prepare(&id).unwrap().test().await;
        assert_eq!(result.error_code, expected);
        assert_eq!(result.ok, expected.is_none());
        assert!(
            !serde_json::to_string(&result)
                .unwrap()
                .contains("marker-private")
        );
    }
    assert_eq!(settings.list().unwrap().len(), 3); // Failures do not discard profiles.
}
#[test]
fn config_survives_restart_without_plaintext_key_and_detects_lost_keychain_entry() {
    let directory = std::env::current_dir()
        .unwrap()
        .join("output")
        .join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("config.db");
    let backend = Fake::default();
    let mut settings = Settings::open(&path, Box::new(backend.clone())).unwrap();
    let id = settings.save(input("ok")).unwrap().id;
    drop(settings);
    assert!(
        !std::fs::read(&path)
            .unwrap()
            .windows(b"marker-private".len())
            .any(|b| b == b"marker-private")
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    let settings = Settings::open(&path, Box::new(backend.clone())).unwrap();
    assert!(settings.get(&id).unwrap().has_secret);
    backend.delete(&format!("profile:{id}")).unwrap();
    let profile = settings.get(&id).unwrap();
    assert!(!profile.has_secret);
    assert_eq!(profile.secret_error, Some("PROVIDER_SECRET_MISSING"));
    drop(settings);
    std::fs::remove_dir_all(directory).unwrap();
}
#[test]
fn config_migration_up_down_up_and_future_schema_guard() {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(include_str!(
        "../../parley-store/migrations/001_profiles.up.sql"
    ))
    .unwrap();
    db.execute_batch(include_str!(
        "../../parley-store/migrations/002_credential_state.up.sql"
    ))
    .unwrap();
    db.execute_batch(include_str!(
        "../../parley-store/migrations/002_credential_state.down.sql"
    ))
    .unwrap();
    db.execute_batch(include_str!(
        "../../parley-store/migrations/001_profiles.down.sql"
    ))
    .unwrap();
    assert_eq!(
        db.pragma_query_value::<u32, _>(None, "user_version", |r| r.get(0))
            .unwrap(),
        0
    );
    db.execute_batch(include_str!(
        "../../parley-store/migrations/001_profiles.up.sql"
    ))
    .unwrap();
    db.execute_batch(include_str!(
        "../../parley-store/migrations/002_credential_state.up.sql"
    ))
    .unwrap();
    db.execute_batch(include_str!(
        "../../parley-store/migrations/003_settings.up.sql"
    ))
    .unwrap();
    db.execute_batch(include_str!(
        "../../parley-store/migrations/003_settings.down.sql"
    ))
    .unwrap();
    db.execute_batch(include_str!(
        "../../parley-store/migrations/003_settings.up.sql"
    ))
    .unwrap();
    assert_eq!(
        db.pragma_query_value::<u32, _>(None, "user_version", |r| r.get(0))
            .unwrap(),
        3
    );
    for script in [
        include_str!("../../parley-store/migrations/004_glossary.up.sql"),
        include_str!("../../parley-store/migrations/004_glossary.down.sql"),
        include_str!("../../parley-store/migrations/004_glossary.up.sql"),
    ] {
        db.execute_batch(script).unwrap();
    }
    assert_eq!(
        db.pragma_query_value::<u32, _>(None, "user_version", |r| r.get(0))
            .unwrap(),
        4
    );
    db.pragma_update(None, "user_version", 5).unwrap();
    assert_eq!(
        ProfileStore::from_connection(db).err().unwrap().code,
        "CONFIG_VERSION_UNSUPPORTED"
    );
}

#[test]
fn session_override_never_reactivates_old_persistent_key_when_it_expires() {
    let mut settings = service();
    let id = settings.save(input("ok")).unwrap().id;
    let mut temporary = input("ok");
    temporary.id = Some(id.clone());
    temporary.session_only = true;
    temporary.config["endpoint"] = json!("https://new.example.test");
    temporary
        .secrets
        .as_mut()
        .unwrap()
        .insert("api_key".into(), Zeroizing::new("temporary-key".into()));
    settings.save(temporary).unwrap();
    assert!(settings.prepare(&id).is_ok());
    settings.end_session();
    assert_eq!(
        settings.prepare(&id).err().unwrap().code,
        "PROVIDER_SECRET_MISSING"
    );
}

#[test]
fn failed_credential_update_and_interrupted_acknowledgement_remain_blocked_after_restart() {
    use std::sync::atomic::{AtomicBool, Ordering};
    struct FailWrites(Fake, Arc<AtomicBool>);
    impl CredentialBackend for FailWrites {
        fn read(&self, account: &str) -> Result<Zeroizing<String>, SecretError> {
            self.0.read(account)
        }
        fn write(&self, account: &str, value: &str) -> Result<(), SecretError> {
            if self.1.load(Ordering::Relaxed) {
                Err(SecretError::Locked)
            } else {
                self.0.write(account, value)
            }
        }
        fn delete(&self, account: &str) -> Result<(), SecretError> {
            self.0.delete(account)
        }
    }
    let directory = std::env::current_dir()
        .unwrap()
        .join("output")
        .join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("config.db");
    let data = Fake::default();
    let failing = Arc::new(AtomicBool::new(false));
    let mut settings =
        Settings::open(&path, Box::new(FailWrites(data.clone(), failing.clone()))).unwrap();
    let id = settings.save(input("ok")).unwrap().id;
    failing.store(true, Ordering::Relaxed);
    let mut changed = input("ok");
    changed.id = Some(id.clone());
    changed.config["endpoint"] = json!("https://new.example.test");
    changed
        .secrets
        .as_mut()
        .unwrap()
        .insert("api_key".into(), Zeroizing::new("replacement-key".into()));
    assert_eq!(
        settings.save(changed).unwrap().secret_error,
        Some("KEYCHAIN_LOCKED")
    );
    // A deliberately readable old vault entry must not make this profile usable.
    assert_eq!(settings.prepare(&id).err().unwrap().code, "KEYCHAIN_LOCKED");
    drop(settings);
    let mut settings = Settings::open(&path, Box::new(data.clone())).unwrap();
    assert_eq!(settings.prepare(&id).err().unwrap().code, "KEYCHAIN_LOCKED");
    // Fail the acknowledgement after the keychain has already accepted the new key.
    let external = Connection::open(&path).unwrap();
    external.execute_batch("CREATE TRIGGER block_ack BEFORE UPDATE OF credential_error ON provider_profiles WHEN NEW.credential_error IS NULL BEGIN SELECT RAISE(FAIL, 'simulated disk failure'); END;").unwrap();
    let mut retry = input("ok");
    retry.id = Some(id.clone());
    assert_eq!(
        settings.save(retry).err().unwrap().code,
        "CONFIG_STORE_FAILED"
    );
    assert_eq!(
        settings.prepare(&id).err().unwrap().code,
        "PROVIDER_SECRET_PENDING"
    );
    drop(settings);
    let settings = Settings::open(&path, Box::new(data)).unwrap();
    assert_eq!(
        settings.prepare(&id).err().unwrap().code,
        "PROVIDER_SECRET_PENDING"
    );
    drop(settings);
    drop(external);
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn glossary_service_validates_ipc_input_and_generates_ids() {
    use parley_core::glossary::GlossaryTerm;
    let settings = service();
    let input = GlossaryTerm {
        id: String::new(),
        term: "Parley".into(),
        term_lang: "en".into(),
        aliases: vec!["par lay".into()],
        translations: Default::default(),
        note: None,
    };
    let saved = settings.glossary_upsert(input.clone()).unwrap();
    assert!(uuid::Uuid::parse_str(&saved.id).is_ok());
    assert_eq!(settings.glossary_list().unwrap().len(), 1);
    let mut invalid = input.clone();
    invalid.term = " ".into();
    assert_eq!(
        settings.glossary_upsert(invalid).unwrap_err().code,
        "GLOSSARY_INVALID"
    );
    let mut invalid = input.clone();
    invalid.id = "' OR 1=1--".into();
    assert_eq!(
        settings.glossary_upsert(invalid).unwrap_err().code,
        "GLOSSARY_INVALID"
    );
    let mut invalid = input;
    invalid.translations.insert("vi".into(), "x".repeat(257));
    assert_eq!(
        settings.glossary_upsert(invalid).unwrap_err().code,
        "GLOSSARY_INVALID"
    );
    assert_eq!(
        settings.glossary_delete("bad").unwrap_err().code,
        "GLOSSARY_INVALID"
    );
    settings.glossary_delete(&saved.id).unwrap();
    assert!(settings.glossary_list().unwrap().is_empty());
}

#[test]
fn consent_names_providers_survives_restart_and_lapses_when_destination_changes() {
    let directory = std::env::current_dir()
        .unwrap()
        .join("output")
        .join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("config.db");
    let backend = Fake::default();
    let mut settings = Settings::open(&path, Box::new(backend.clone())).unwrap();
    let mut first = input("ok");
    first.config = json!({"mode": "ok", "endpoint": "https://llm.example/v1"});
    let id = settings.save(first).unwrap().id;
    let ids = vec![id.clone()];

    let status = settings.consent_status(&ids).unwrap();
    assert!(!status.acked);
    assert_eq!(status.version, CONSENT_VERSION);
    let view = serde_json::to_value(&status).unwrap();
    assert_eq!(view["providers"][0]["name"], "Personal");
    assert_eq!(view["providers"][0]["kind"], "llm");
    assert_eq!(view["providers"][0]["adapter_name"]["vi"], "Thử");
    assert_eq!(view["providers"][0]["endpoint"], "https://llm.example/v1");
    assert_eq!(view["providers"][0]["locality"], "cloud");
    assert!(!view.to_string().contains("marker-private"));

    assert_eq!(
        settings
            .consent_ack(CONSENT_VERSION + 1, &ids)
            .err()
            .unwrap()
            .code,
        "CONSENT_VERSION_MISMATCH"
    );
    assert!(settings.consent_ack(CONSENT_VERSION, &ids).unwrap().acked);
    drop(settings);

    let mut settings = Settings::open(&path, Box::new(backend.clone())).unwrap();
    assert!(
        settings.consent_status(&ids).unwrap().acked,
        "ack survives restart"
    );

    let mut renamed = input("ok");
    renamed.id = Some(id.clone());
    renamed.name = "Renamed".into();
    renamed.secrets = None;
    renamed.config = json!({"mode": "ok", "endpoint": "https://llm.example/v1"});
    settings.save(renamed).unwrap();
    assert!(
        settings.consent_status(&ids).unwrap().acked,
        "renaming keeps the destination"
    );

    let mut moved = input("ok");
    moved.id = Some(id.clone());
    moved.secrets = None;
    moved.config = json!({"mode": "ok", "endpoint": "https://other.example/v1"});
    settings.save(moved).unwrap();
    assert!(
        !settings.consent_status(&ids).unwrap().acked,
        "a new endpoint asks again"
    );

    let other = settings.save(input("ok")).unwrap().id;
    assert!(
        !settings
            .consent_status(std::slice::from_ref(&other))
            .unwrap()
            .acked,
        "a new profile asks again"
    );
    assert_eq!(
        settings
            .consent_status(&[id.clone(), other])
            .err()
            .unwrap()
            .code,
        "PROVIDER_CONFIG_INVALID",
        "one profile per kind"
    );
    assert!(settings.consent_status(&[]).is_err());
    drop(settings);
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn config_v3_upgrade_keeps_profiles_and_requires_new_glossary_consent() {
    let directory = std::env::current_dir()
        .unwrap()
        .join("output")
        .join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("config.db");
    let backend = Fake::default();
    let mut settings = Settings::open(&path, Box::new(backend.clone())).unwrap();
    let id = settings.save(input("ok")).unwrap().id;
    let ids = vec![id.clone()];
    settings.consent_ack(CONSENT_VERSION, &ids).unwrap();
    drop(settings);

    // Simulate a main-branch config v3 with the pre-glossary acknowledgement.
    let db = Connection::open(&path).unwrap();
    let value: String = db
        .query_row(
            "SELECT value FROM settings WHERE key='consent.acked_version'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let old: Vec<String> = serde_json::from_str::<Vec<String>>(&value)
        .unwrap()
        .into_iter()
        .map(|v| v.replacen(&format!("v{CONSENT_VERSION}|"), "v1|", 1))
        .collect();
    db.execute(
        "UPDATE settings SET value=?1 WHERE key='consent.acked_version'",
        [serde_json::to_string(&old).unwrap()],
    )
    .unwrap();
    db.execute_batch(include_str!(
        "../../parley-store/migrations/004_glossary.down.sql"
    ))
    .unwrap();
    drop(db);

    let mut settings = Settings::open(&path, Box::new(backend)).unwrap();
    assert_eq!(settings.get(&id).unwrap().name, "Personal");
    assert!(
        settings.glossary_list().unwrap().is_empty(),
        "v3 upgrades to the glossary schema"
    );
    assert!(
        !settings.consent_status(&ids).unwrap().acked,
        "v1 must not authorize the new STT glossary disclosure"
    );
    assert_eq!(
        settings.consent_ack(1, &ids).err().unwrap().code,
        "CONSENT_VERSION_MISMATCH"
    );
    assert!(settings.consent_ack(CONSENT_VERSION, &ids).unwrap().acked);
    drop(settings);
    std::fs::remove_dir_all(directory).unwrap();
}

fn model_store() -> ModelStore {
    ModelStore::new(
        std::env::current_dir()
            .unwrap()
            .join("output")
            .join(uuid::Uuid::new_v4().to_string()),
    )
    .unwrap()
}

#[cfg(unix)]
#[tokio::test]
async fn first_model_open_tightens_existing_model_namespace() {
    use std::os::unix::fs::PermissionsExt;
    let root = std::env::current_dir()
        .unwrap()
        .join("output")
        .join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir_all(&root).unwrap();
    let mut settings = Settings::open(&root.join("config.db"), Box::new(Fake::default())).unwrap();
    let namespace = root.join("models/settings-test");
    std::fs::create_dir_all(&namespace).unwrap();
    std::fs::set_permissions(&namespace, std::fs::Permissions::from_mode(0o755)).unwrap();
    let id = settings.save(input("ok")).unwrap().id;
    settings.prepare(&id).unwrap();
    assert_eq!(
        std::fs::metadata(&namespace).unwrap().permissions().mode() & 0o777,
        0o755
    );
    static SPEC: ModelSpec = ModelSpec {
        id: "tiny",
        size: 4,
        sha256: [0; 32],
        url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/0123456789abcdef0123456789abcdef01234567/tiny.bin",
    };
    let models = settings.models().for_adapter("settings-test").unwrap();
    assert_eq!(models.state(&SPEC), ModelState::Absent);
    assert_eq!(
        models.open(&SPEC).await.err().unwrap().code(),
        "PROVIDER_CONFIG_INVALID"
    );
    assert_eq!(
        std::fs::metadata(&namespace).unwrap().permissions().mode() & 0o777,
        0o700
    );
    drop(settings);
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn cloud_prepare_survives_model_directory_security_failure() {
    let root = std::env::current_dir()
        .unwrap()
        .join("output")
        .join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir_all(&root).unwrap();
    // Deterministically prevent directory/ACL initialization on every OS,
    // including privileged runners. This must not affect a cloud profile.
    std::fs::write(root.join("models"), b"unavailable-model-directory").unwrap();
    let mut settings = Settings::open(&root.join("config.db"), Box::new(Fake::default())).unwrap();
    let id = settings.save(input("ok")).unwrap().id;
    assert!(settings.prepare(&id).unwrap().test().await.ok);
    static SPEC: ModelSpec = ModelSpec {
        id: "tiny",
        size: 4,
        sha256: [0; 32],
        url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/0123456789abcdef0123456789abcdef01234567/tiny.bin",
    };
    let local = settings.models().for_adapter("whisper-local").unwrap();
    assert_eq!(
        local.open(&SPEC).await.err().unwrap().code(),
        "PROVIDER_ERROR"
    );
    assert!(matches!(
        local.ensure(&SPEC).unwrap(),
        ModelState::Downloading { .. }
    ));
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while matches!(local.state(&SPEC), ModelState::Downloading { .. }) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        local.state(&SPEC),
        ModelState::Failed {
            code: "PROVIDER_ERROR"
        }
    );
    assert!(settings.prepare(&id).unwrap().test().await.ok);
    settings.models().cancel_all().await.unwrap();
    assert_eq!(
        std::fs::read(root.join("models")).unwrap(),
        b"unavailable-model-directory"
    );
    drop(settings);
    std::fs::remove_dir_all(root).unwrap();
}
