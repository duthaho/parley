use aes::cipher::{BlockDecryptMut, KeyIvInit, block_padding::NoPadding};
use parley_secrets::{CredentialBackend, SecretError};
use parley_store::history::{Assist, HistoryStore, Segment, SessionStore, StoredNotes};
use std::{collections::BTreeMap, path::Path, sync::Mutex};
use zeroize::Zeroizing;

#[derive(Default)]
struct Vault(Mutex<BTreeMap<String, String>>);
impl CredentialBackend for Vault {
    fn read(&self, id: &str) -> Result<Zeroizing<String>, SecretError> {
        let values = self.0.lock().unwrap();
        values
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

const PAGE: usize = 4096;
const RESERVE: usize = 80;

// SQLCipher 4 defaults with a raw key: AES-256-CBC per page, the IV in the
// reserved tail, the salt in place of the first 16 header bytes of page 1.
// Decrypting every page, used or free, is what an attacker holding the key sees.
fn decrypted_pages(path: &Path, key_hex: &str) -> Vec<u8> {
    let key: Vec<u8> = (0..32)
        .map(|i| u8::from_str_radix(&key_hex[i * 2..i * 2 + 2], 16).unwrap())
        .collect();
    let file = std::fs::read(path).unwrap();
    assert_eq!(file.len() % PAGE, 0);
    let mut plain = Vec::with_capacity(file.len());
    for (index, page) in file.chunks(PAGE).enumerate() {
        let start = if index == 0 { 16 } else { 0 };
        let iv = &page[PAGE - RESERVE..PAGE - RESERVE + 16];
        let mut body = page[start..PAGE - RESERVE].to_vec();
        cbc::Decryptor::<aes::Aes256>::new_from_slices(&key, iv)
            .unwrap()
            .decrypt_padded_mut::<NoPadding>(&mut body)
            .unwrap();
        if index == 0 {
            assert_eq!(
                &body[..2],
                &[0x10, 0x00],
                "page 1 must decrypt to a 4096-byte header"
            );
        }
        plain.extend_from_slice(&body);
    }
    plain
}
fn contains(haystack: &[u8], needle: &str) -> bool {
    haystack
        .windows(needle.len())
        .any(|w| w == needle.as_bytes())
}
fn directory() -> std::path::PathBuf {
    let p = std::env::current_dir()
        .unwrap()
        .join("output")
        .join(format!("delete-{}", uuid()));
    std::fs::create_dir_all(&p).unwrap();
    p
}
fn uuid() -> String {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).unwrap();
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
fn seed(store: &HistoryStore, id: &str, marker: &str) {
    store.begin(id, 1, "[\"en\",\"vi\"]", "vi").unwrap();
    for seq in 1..=40u64 {
        let segment = format!("{id}-segment-{seq}");
        store
            .append(&Segment {
                id: segment.clone(),
                session_id: id.into(),
                source: "remote".into(),
                seq,
                start_ms: seq * 1000,
                end_ms: seq * 1000 + 900,
                lang_confidence: None,
                lang_origin: Some("provider".into()),
                lang: Some("en".into()),
                text: format!("{marker}-original-{seq} {}", "lorem ipsum ".repeat(20)),
            })
            .unwrap();
        store
            .translation(
                &segment,
                "vi",
                Some(&format!("{marker}-translation-{seq}")),
                "ok",
                "fake",
            )
            .unwrap();
    }
    store
        .put_notes(
            id,
            &StoredNotes {
                schema_version: 1,
                content: format!("{{\"summary\":\"{marker}-notes\"}}"),
                adapter_id: "fake".into(),
                created_at: 2,
            },
        )
        .unwrap();
    store
        .record_assist(&Assist {
            id: format!("{id}-assist"),
            session_id: id.into(),
            kind: "reply".into(),
            input: Some(format!("{marker}-intent")),
            output: format!("{{\"suggestions\":[\"{marker}-assist\",\"yes\"]}}"),
            created_at: 2,
        })
        .unwrap();
    store.end(id, 3).unwrap();
}

#[test]
fn deleting_a_session_leaves_no_marker_in_decrypted_pages_or_raw_files() {
    let dir = directory();
    let vault = Vault::default();
    let store = HistoryStore::open(&dir, &vault).unwrap();
    assert_eq!(store.status().mode, "persistent");
    let key = vault.read("db-key").unwrap();
    seed(&store, "gone", "MARKER-T33-GONE");
    seed(&store, "kept", "MARKER-T33-KEPT");

    let before = decrypted_pages(&dir.join("history.db"), &key);
    assert!(
        contains(&before, "MARKER-T33-GONE-original-7"),
        "control: marker is in the decrypted file before delete"
    );
    assert!(contains(&before, "MARKER-T33-GONE-notes"));
    assert!(contains(&before, "MARKER-T33-GONE-assist"));

    store.delete_session("gone").unwrap();
    assert_eq!(
        store.delete_session("gone").unwrap_err().code,
        "SESSION_NOT_FOUND"
    );

    let db = dir.join("history.db");
    let wal = dir.join("history.db-wal");
    let after = decrypted_pages(&db, &key);
    assert!(
        !contains(&after, "MARKER-T33-GONE"),
        "freed pages still hold the deleted session"
    );
    assert!(contains(&after, "MARKER-T33-KEPT-original-7"));
    assert!(contains(&after, "MARKER-T33-KEPT-assist"));
    for raw in [&db, &wal] {
        let bytes = std::fs::read(raw).unwrap_or_default();
        assert!(!contains(&bytes, "MARKER-T33"));
    }
    assert_eq!(std::fs::metadata(&wal).map(|m| m.len()).unwrap_or(0), 0);

    assert!(
        store
            .sessions()
            .unwrap()
            .iter()
            .all(|s| s.session_id != "gone")
    );
    assert!(store.notes("gone").unwrap().is_none());
    assert!(store.segments("gone").unwrap().is_empty());
    let kept = store.session("kept").unwrap();
    assert_eq!(kept.segment_count, 40);
    assert!(kept.has_notes);
    assert_eq!(
        store.transcript("kept").unwrap()[0].translations[0]
            .text
            .as_deref(),
        Some("MARKER-T33-KEPT-translation-1")
    );
    drop(store);

    let reopened = HistoryStore::open(&dir, &vault).unwrap();
    assert_eq!(reopened.sessions().unwrap().len(), 1);
    drop(reopened);
    assert!(!contains(&decrypted_pages(&db, &key), "MARKER-T33-GONE"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn list_marks_crashed_sessions_interrupted_and_newest_first() {
    let dir = directory();
    let vault = Vault::default();
    let store = HistoryStore::open(&dir, &vault).unwrap();
    store.begin("old", 10, "[\"en\"]", "vi").unwrap();
    store.end("old", 20).unwrap();
    store.begin("crashed", 30, "[\"en\"]", "vi").unwrap();
    drop(store);
    let store = HistoryStore::open(&dir, &vault).unwrap();
    let sessions = store.sessions().unwrap();
    assert_eq!(
        sessions
            .iter()
            .map(|s| s.session_id.as_str())
            .collect::<Vec<_>>(),
        ["crashed", "old"]
    );
    assert_eq!(sessions[0].status, "interrupted");
    assert_eq!(sessions[1].ended_at, Some(20));
    assert_eq!(
        store.session("missing").err().unwrap().code,
        "SESSION_NOT_FOUND"
    );
    drop(store);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn ephemeral_store_lists_and_deletes_like_persistent() {
    let store = HistoryStore::ephemeral("KEYCHAIN_UNAVAILABLE").unwrap();
    seed(&store, "only", "MARKER-EPHEMERAL");
    assert_eq!(store.sessions().unwrap().len(), 1);
    store.delete_session("only").unwrap();
    assert!(store.sessions().unwrap().is_empty());
}
