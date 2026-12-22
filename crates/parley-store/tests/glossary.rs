use parley_store::{glossary::GlossaryTerm, profiles::ProfileStore};
use rusqlite::Connection;
fn term(id: &str, text: &str) -> GlossaryTerm {
    GlossaryTerm {
        id: id.into(),
        term: text.into(),
        term_lang: "en".into(),
        aliases: vec!["par lay".into()],
        translations: [("vi".into(), "Parley".into())].into(),
        note: Some("name".into()),
    }
}
#[test]
fn glossary_round_trip_update_duplicate_delete_and_bound() {
    let db = ProfileStore::from_connection(Connection::open_in_memory().unwrap()).unwrap();
    let mut row = term("one", "Parley");
    db.glossary_upsert(&row).unwrap();
    assert_eq!(db.glossary_list().unwrap()[0].translations["vi"], "Parley");
    row.aliases.push("parley app".into());
    db.glossary_upsert(&row).unwrap();
    assert_eq!(db.glossary_list().unwrap()[0].aliases.len(), 2);
    assert_eq!(
        db.glossary_upsert(&term("two", "Parley")).unwrap_err().code,
        "GLOSSARY_DUPLICATE"
    );
    for i in 1..500 {
        db.glossary_upsert(&term(&i.to_string(), &format!("term{i}")))
            .unwrap();
    }
    assert_eq!(
        db.glossary_upsert(&term("overflow", "overflow"))
            .unwrap_err()
            .code,
        "GLOSSARY_LIMIT"
    );
    db.glossary_upsert(&row).unwrap(); // updates work at capacity
    db.glossary_delete("one").unwrap();
    db.glossary_delete("one").unwrap();
    assert_eq!(db.glossary_list().unwrap().len(), 499);
}
#[test]
fn migration_up_down_up_preserves_profiles_and_consent_settings() {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(include_str!("../migrations/001_profiles.up.sql"))
        .unwrap();
    db.execute_batch(include_str!("../migrations/002_credential_state.up.sql"))
        .unwrap();
    db.execute_batch(include_str!("../migrations/003_settings.up.sql"))
        .unwrap();
    db.execute(
        "INSERT INTO settings(key,value) VALUES('consent.acked','preserved-consent')",
        [],
    )
    .unwrap();
    db.execute_batch("INSERT INTO provider_profiles(id,adapter_id,kind,name,config) VALUES('profile','test','stt','name','{}')").unwrap();
    for _ in 0..2 {
        db.execute_batch(include_str!("../migrations/004_glossary.up.sql"))
            .unwrap();
        assert_eq!(
            db.pragma_query_value::<u32, _>(None, "user_version", |r| r.get(0))
                .unwrap(),
            4
        );
        db.execute_batch(include_str!("../migrations/004_glossary.down.sql"))
            .unwrap();
        assert_eq!(
            db.pragma_query_value::<u32, _>(None, "user_version", |r| r.get(0))
                .unwrap(),
            3
        );
        assert_eq!(
            db.query_row("SELECT name FROM provider_profiles", [], |r| r
                .get::<_, String>(0))
                .unwrap(),
            "name"
        );
    }
    assert_eq!(
        db.query_row(
            "SELECT value FROM settings WHERE key='consent.acked'",
            [],
            |r| r.get::<_, String>(0)
        )
        .unwrap(),
        "preserved-consent"
    );
    let db = ProfileStore::from_connection(db).unwrap();
    assert!(db.glossary_list().unwrap().is_empty());
}

#[test]
fn glossary_survives_reopening_config_without_a_keychain() {
    let directory = std::env::current_dir()
        .unwrap()
        .join("output")
        .join(format!(
            "glossary-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("config.db");
    let store = ProfileStore::open(&path).unwrap();
    store.glossary_upsert(&term("one", "Parley")).unwrap();
    drop(store);
    let store = ProfileStore::open(&path).unwrap();
    let rows = store.glossary_list().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].aliases, vec!["par lay"]);
    assert_eq!(rows[0].translations["vi"], "Parley");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    drop(store);
    std::fs::remove_dir_all(directory).unwrap();
}
