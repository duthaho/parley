use parley_secrets::{CredentialBackend, SecretError};
use parley_store::history::{HistoryStore, Segment};
use std::{collections::BTreeMap, sync::Mutex};
use zeroize::Zeroizing;

#[derive(Default)]
struct Vault(Mutex<BTreeMap<String, String>>);
impl CredentialBackend for Vault {
    fn read(&self, id: &str) -> Result<Zeroizing<String>, SecretError> {
        self.0
            .lock()
            .unwrap()
            .get(id)
            .cloned()
            .map(Zeroizing::new)
            .ok_or(SecretError::Missing)
    }
    fn write(&self, id: &str, value: &str) -> Result<(), SecretError> {
        self.0.lock().unwrap().insert(id.into(), value.into());
        Ok(())
    }
    fn delete(&self, id: &str) -> Result<(), SecretError> {
        self.0.lock().unwrap().remove(id);
        Ok(())
    }
}
struct Locked;
impl CredentialBackend for Locked {
    fn read(&self, _: &str) -> Result<Zeroizing<String>, SecretError> {
        Err(SecretError::Locked)
    }
    fn write(&self, _: &str, _: &str) -> Result<(), SecretError> {
        panic!("must not write")
    }
    fn delete(&self, _: &str) -> Result<(), SecretError> {
        panic!("must not delete")
    }
}
fn directory() -> std::path::PathBuf {
    directory_at(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
    )
}
fn directory_at(timestamp: u128) -> std::path::PathBuf {
    // Windows can return the same clock tick to parallel tests. Never let
    // fixtures share a database or remove another test's directory.
    static NEXT_DIRECTORY: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let sequence = NEXT_DIRECTORY.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let p = std::env::current_dir()
        .unwrap()
        .join("output")
        .join(format!(
            "history-{}-{}-{}",
            std::process::id(),
            timestamp,
            sequence
        ));
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::create_dir(&p).unwrap();
    p
}
#[test]
fn fixture_directories_are_unique_when_clock_does_not_advance() {
    let first = directory_at(0);
    let second = directory_at(0);
    std::fs::remove_dir_all(&first).unwrap();
    if second != first {
        std::fs::remove_dir_all(&second).unwrap();
    }
    assert_ne!(first, second);
}
#[test]
fn sqlcipher_reopens_with_vault_key_and_fails_closed_on_missing_or_wrong_key() {
    let dir = directory();
    let vault = Vault::default();
    let store = HistoryStore::open(&dir, &vault).unwrap();
    assert_eq!(store.status().mode, "persistent");
    store.begin("session", 1, "[\"en\"]", "vi").unwrap();
    store
        .append(&Segment {
            id: "segment".into(),
            session_id: "session".into(),
            source: "remote".into(),
            seq: 1,
            start_ms: 1,
            end_ms: 20,
            lang_confidence: Some(0.99),
            lang_origin: Some("provider".into()),
            lang: Some("en".into()),
            text: "private-transcript-marker-254".into(),
        })
        .unwrap();
    store
        .translation("segment", "vi", Some("xin chào"), "ok", "test")
        .unwrap();
    store.end("session", 100).unwrap();
    drop(store);
    let bytes = std::fs::read(dir.join("history.db")).unwrap();
    assert!(
        !bytes
            .windows(29)
            .any(|b| b == b"private-transcript-marker-254")
    );
    assert!(!bytes.starts_with(b"SQLite format 3"));
    let raw = rusqlite::Connection::open(dir.join("history.db")).unwrap();
    assert!(
        raw.query_row("SELECT count(*) FROM sessions", [], |r| r.get::<_, i64>(0))
            .is_err()
    );
    drop(raw);
    assert_eq!(
        HistoryStore::open(&dir, &vault)
            .unwrap()
            .segments("session")
            .unwrap()[0]
            .text,
        "private-transcript-marker-254"
    );
    let reopened = HistoryStore::open(&dir, &vault).unwrap();
    let segments = reopened.segments("session").unwrap();
    assert_eq!(segments[0].lang_origin.as_deref(), Some("provider"));
    assert_eq!(segments[0].lang_confidence, Some(0.99));
    drop(reopened);
    let previous = std::fs::read(dir.join("history.db")).unwrap();
    let missing = Vault::default();
    let store = HistoryStore::open(&dir, &missing).unwrap();
    assert_eq!(store.status().reason, Some("STORE_KEY_MISSING"));
    assert!(missing.0.lock().unwrap().is_empty());
    drop(store);
    assert_eq!(std::fs::read(dir.join("history.db")).unwrap(), previous);
    missing.write("db-key", &"ab".repeat(32)).unwrap();
    assert_eq!(
        HistoryStore::open(&dir, &missing).unwrap().status().reason,
        Some("STORE_KEY_MISMATCH")
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(dir.join("history.db"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }
    std::fs::remove_dir_all(dir).unwrap();
}
#[test]
fn locked_vault_runs_same_schema_in_memory_without_creating_history_file() {
    let dir = directory();
    let store = HistoryStore::open(&dir, &Locked).unwrap();
    assert_eq!(store.status().reason, Some("KEYCHAIN_LOCKED"));
    store.begin("ephemeral", 1, "[]", "vi").unwrap();
    assert!(!dir.join("history.db").exists());
    drop(store);
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    std::fs::remove_dir_all(dir).unwrap();
}
#[test]
fn isolated_history_migration_up_down_up() {
    let db = rusqlite::Connection::open_in_memory().unwrap();
    db.execute_batch(include_str!("../migrations/001_history.up.sql"))
        .unwrap();
    db.execute_batch(include_str!("../migrations/001_history.down.sql"))
        .unwrap();
    assert_eq!(
        db.pragma_query_value(None, "user_version", |r| r.get::<_, u32>(0))
            .unwrap(),
        0
    );
    db.execute_batch(include_str!("../migrations/001_history.up.sql"))
        .unwrap();
    assert_eq!(
        db.pragma_query_value(None, "user_version", |r| r.get::<_, u32>(0))
            .unwrap(),
        1
    );
    db.execute_batch(include_str!("../migrations/002_history_notes.up.sql"))
        .unwrap();
    db.execute_batch(include_str!("../migrations/002_history_notes.down.sql"))
        .unwrap();
    db.execute_batch(include_str!("../migrations/002_history_notes.up.sql"))
        .unwrap();
    assert_eq!(
        db.pragma_query_value(None, "user_version", |r| r.get::<_, u32>(0))
            .unwrap(),
        2
    );
}

#[test]
fn existing_history_path_without_key_never_generates_replacement_key() {
    let dir = directory();
    std::fs::create_dir(dir.join("history.db")).unwrap();
    // A present path is never treated as first-run: preserve it and do not mint a key.
    let vault = Vault::default();
    let store = HistoryStore::open(&dir, &vault).unwrap();
    assert_eq!(store.status().reason, Some("STORE_KEY_MISSING"));
    assert!(vault.0.lock().unwrap().is_empty());
    drop(store);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn newer_reader_requirement_is_rejected_before_migration_writes() {
    let dir = directory();
    let vault = Vault::default();
    drop(HistoryStore::open(&dir, &vault).unwrap());
    let db = rusqlite::Connection::open(dir.join("history.db")).unwrap();
    let key = vault.read("db-key").unwrap();
    db.execute_batch(&format!("PRAGMA key=\"x'{}'\";", key.as_str()))
        .unwrap();
    db.execute_batch("UPDATE meta SET value='2' WHERE key='min_reader_version'; PRAGMA user_version=2; PRAGMA wal_checkpoint(TRUNCATE);").unwrap();
    drop(db);
    let before = std::fs::read(dir.join("history.db")).unwrap();
    assert_eq!(
        HistoryStore::open(&dir, &vault).unwrap().status().reason,
        Some("STORE_MIGRATION_FAILED")
    );
    assert_eq!(std::fs::read(dir.join("history.db")).unwrap(), before);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn version_one_history_gains_notes_table_and_keeps_sessions() {
    let dir = directory();
    let vault = Vault::default();
    let store = HistoryStore::open(&dir, &vault).unwrap();
    store.begin("old", 1, "[\"en\"]", "vi").unwrap();
    store.end("old", 2).unwrap();
    drop(store);
    let db = rusqlite::Connection::open(dir.join("history.db")).unwrap();
    let key = vault.read("db-key").unwrap();
    db.execute_batch(&format!("PRAGMA key=\"x'{}'\";", key.as_str()))
        .unwrap();
    db.execute_batch(include_str!("../migrations/003_history_assists.down.sql"))
        .unwrap();
    db.execute_batch(include_str!("../migrations/002_history_notes.down.sql"))
        .unwrap();
    db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
        .unwrap();
    drop(db);
    let store = HistoryStore::open(&dir, &vault).unwrap();
    assert_eq!(store.status().mode, "persistent");
    assert_eq!(store.sessions().unwrap()[0].session_id, "old");
    store
        .put_notes(
            "old",
            &parley_store::history::StoredNotes {
                schema_version: 1,
                content: "{}".into(),
                adapter_id: "fake".into(),
                created_at: 3,
            },
        )
        .unwrap();
    assert!(store.session("old").unwrap().has_notes);
    drop(store);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn assist_migration_up_down_up_preserves_existing_history() {
    let db = rusqlite::Connection::open_in_memory().unwrap();
    db.execute_batch(include_str!("../migrations/001_history.up.sql"))
        .unwrap();
    db.execute_batch(include_str!("../migrations/002_history_notes.up.sql"))
        .unwrap();
    db.execute("INSERT INTO sessions(id,started_at,status,meeting_langs,output_lang,app_version) VALUES ('keep',0,'active','[]','en','test')",[]).unwrap();
    for migration in [
        include_str!("../migrations/003_history_assists.up.sql"),
        include_str!("../migrations/003_history_assists.down.sql"),
        include_str!("../migrations/003_history_assists.up.sql"),
    ] {
        db.execute_batch(migration).unwrap();
    }
    assert_eq!(
        db.query_row("SELECT count(*) FROM sessions", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        1
    );
    assert_eq!(
        db.pragma_query_value(None, "user_version", |r| r.get::<_, u32>(0))
            .unwrap(),
        3
    );
}
#[test]
fn assist_queries_isolate_sessions_and_survive_persistent_reopen() {
    use parley_store::history::{Assist, SessionStore};
    let dir = directory();
    let vault = Vault::default();
    for persistent in [true, false] {
        let store = if persistent {
            HistoryStore::open(&dir, &vault).unwrap()
        } else {
            HistoryStore::ephemeral("KEYCHAIN_UNAVAILABLE").unwrap()
        };
        for id in ["a", "b"] {
            store.begin(id, 0, "[]", "en").unwrap();
        }
        for (id, session_id, start_ms, end_ms) in [
            ("old", "a", 0, 20),
            ("recent", "a", 100, 200),
            ("other", "b", 150, 200),
        ] {
            store
                .append(&Segment {
                    id: id.into(),
                    session_id: session_id.into(),
                    source: "remote".into(),
                    seq: if id == "old" { 0 } else { 1 },
                    start_ms,
                    end_ms,
                    lang: Some("en".into()),
                    lang_confidence: None,
                    lang_origin: Some("provider".into()),
                    text: id.into(),
                })
                .unwrap();
        }
        store
            .translation("recent", "vi", Some("gần đây"), "ok", "test")
            .unwrap();
        let rows = store.segments_since("a", 100).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].segment.id, "recent");
        assert_eq!(rows[0].translations[0].text, "gần đây");
        assert!(store.segments_since("missing", 0).unwrap().is_empty());
        let record = Assist {
            id: "assist".into(),
            session_id: "a".into(),
            kind: "reply".into(),
            input: Some("yes".into()),
            output: r#"{"suggestions":["yes","sure"]}"#.into(),
            created_at: 2,
        };
        store.record_assist(&record).unwrap();
        let invalid = Assist {
            id: "invalid".into(),
            session_id: "missing".into(),
            ..record
        };
        assert!(store.record_assist(&invalid).is_err());
        drop(store);
        if persistent {
            let store = HistoryStore::open(&dir, &vault).unwrap();
            assert_eq!(store.segments_since("a", 100).unwrap().len(), 1);
            drop(store);
            let db = rusqlite::Connection::open(dir.join("history.db")).unwrap();
            let key = vault.read("db-key").unwrap();
            db.execute_batch(&format!(
                "PRAGMA key=\"x'{}'\"; PRAGMA foreign_keys=ON;",
                key.as_str()
            ))
            .unwrap();
            assert_eq!(
                db.query_row("SELECT count(*) FROM assists", [], |r| r.get::<_, i64>(0))
                    .unwrap(),
                1
            );
            db.execute("DELETE FROM sessions WHERE id='a'", []).unwrap();
            assert_eq!(
                db.query_row("SELECT count(*) FROM assists", [], |r| r.get::<_, i64>(0))
                    .unwrap(),
                0
            );
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn version_two_history_gains_assists_without_changing_notes() {
    use parley_store::history::{Assist, SessionStore, StoredNotes};
    let dir = directory();
    let vault = Vault::default();
    let store = HistoryStore::open(&dir, &vault).unwrap();
    store.begin("v2", 0, "[]", "en").unwrap();
    store
        .put_notes(
            "v2",
            &StoredNotes {
                schema_version: 1,
                content: r#"{"summary":"keep existing notes"}"#.into(),
                adapter_id: "test".into(),
                created_at: 1,
            },
        )
        .unwrap();
    store.end("v2", 2).unwrap();
    drop(store);
    let db = rusqlite::Connection::open(dir.join("history.db")).unwrap();
    let key = vault.read("db-key").unwrap();
    db.execute_batch(&format!("PRAGMA key=\"x'{}'\";", key.as_str()))
        .unwrap();
    db.execute_batch(include_str!("../migrations/003_history_assists.down.sql"))
        .unwrap();
    drop(db);
    let store = HistoryStore::open(&dir, &vault).unwrap();
    assert_eq!(
        store.notes("v2").unwrap().unwrap().content,
        r#"{"summary":"keep existing notes"}"#
    );
    store
        .record_assist(&Assist {
            id: "new".into(),
            session_id: "v2".into(),
            kind: "reply".into(),
            input: Some("yes".into()),
            output: r#"{"suggestions":["yes","sure"]}"#.into(),
            created_at: 3,
        })
        .unwrap();
    drop(store);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn cached_assist_queries_keep_translations_with_their_own_segment() {
    use parley_store::history::SessionStore;
    let store = HistoryStore::ephemeral("KEYCHAIN_UNAVAILABLE").unwrap();
    store.begin("snapshot", 0, "[]", "en").unwrap();
    for seq in 0..3u64 {
        store
            .append(&Segment {
                id: format!("segment-{seq}"),
                session_id: "snapshot".into(),
                source: "remote".into(),
                seq,
                start_ms: seq * 100,
                end_ms: seq * 100 + 10,
                lang: Some("en".into()),
                lang_confidence: Some(0.9),
                lang_origin: Some("provider".into()),
                text: format!("line {seq}"),
            })
            .unwrap();
    }
    store
        .translation("segment-0", "fr", Some("bonjour"), "ok", "test")
        .unwrap();
    store
        .translation("segment-1", "vi", Some("xin chào"), "ok", "test")
        .unwrap();
    let first = store.segments_since("snapshot", 0).unwrap();
    assert_eq!(first.len(), 3);
    assert_eq!(first[0].segment.lang_confidence, Some(0.9));
    assert_eq!(first[0].segment.lang_origin.as_deref(), Some("provider"));
    assert_eq!(first[0].translations[0].text, "bonjour");
    assert_eq!(first[1].translations[0].text, "xin chào");
    assert!(first[2].translations.is_empty());
    let recent = store.segments_since("snapshot", 50).unwrap();
    assert_eq!(recent.len(), 2);
    assert_eq!(recent[0].segment.id, "segment-1");
    assert_eq!(recent[0].translations.len(), 1);
    assert_eq!(recent[0].translations[0].lang, "vi");
    assert_eq!(recent[0].translations[0].text, "xin chào");
    assert!(recent[1].translations.is_empty());
}
