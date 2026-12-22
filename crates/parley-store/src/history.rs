//! SQLCipher history, with the identical schema in memory when the vault fails.
use parley_secrets::{CredentialBackend, SecretError};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use std::{
    path::Path,
    sync::{Arc, Mutex, MutexGuard},
};
use zeroize::Zeroizing;

#[derive(Clone, Debug, Serialize)]
pub struct StoreError {
    pub code: &'static str,
}
fn failed(_: impl std::fmt::Display) -> StoreError {
    StoreError {
        code: "STORE_ERROR",
    }
}
#[derive(Clone, Serialize)]
pub struct HistoryStatus {
    pub mode: &'static str,
    pub reason: Option<&'static str>,
}
#[derive(Clone, Serialize)]
pub struct Segment {
    #[serde(rename = "segment_id")]
    pub id: String,
    pub session_id: String,
    pub source: String,
    pub seq: u64,
    pub start_ms: u64,
    pub end_ms: u64,
    pub lang: Option<String>,
    pub lang_confidence: Option<f32>,
    pub lang_origin: Option<String>,
    pub text: String,
}
#[derive(Clone, Serialize)]
pub struct SessionSummary {
    pub session_id: String,
    pub title: Option<String>,
    pub started_at: u64,
    pub ended_at: Option<u64>,
    pub status: String,
    pub meeting_langs: Vec<String>,
    pub output_lang: String,
    pub segment_count: u64,
    pub has_notes: bool,
}
#[derive(Clone, Serialize)]
pub struct SegmentTranslation {
    pub lang: String,
    pub text: Option<String>,
    pub status: String,
}
#[derive(Clone, Serialize)]
pub struct TranscriptLine {
    #[serde(flatten)]
    pub segment: Segment,
    pub translations: Vec<SegmentTranslation>,
}
pub struct StoredNotes {
    pub schema_version: u32,
    pub content: String,
    pub adapter_id: String,
    pub created_at: u64,
}
#[derive(Serialize)]
pub struct SegmentWithTranslations {
    pub segment: Segment,
    pub translations: Vec<StoredTranslation>,
}
#[derive(Serialize)]
pub struct StoredTranslation {
    pub lang: String,
    pub text: String,
}
pub struct Assist {
    pub id: String,
    pub session_id: String,
    pub kind: String,
    pub input: Option<String>,
    pub output: String,
    pub created_at: u64,
}
/// Content access shared by assist and notes. The owner serializes DB access.
pub trait SessionStore: Send + Sync {
    fn segments_since(
        &self,
        id: &str,
        from_ms: u64,
    ) -> Result<Vec<SegmentWithTranslations>, StoreError>;
    fn record_assist(&self, assist: &Assist) -> Result<(), StoreError>;
}
/// Cloned handles retain finished-session history for notes and assist.
#[derive(Clone)]
pub struct HistoryStore {
    db: Arc<Mutex<Connection>>,
    status: HistoryStatus,
}
impl HistoryStore {
    pub fn open(directory: &Path, vault: &dyn CredentialBackend) -> Result<Self, StoreError> {
        crate::initialize_sqlcipher().map_err(failed)?;
        // Do not touch history paths when the native vault cannot be reached.
        if let Err(error @ (SecretError::Unavailable | SecretError::Locked)) = vault.read("db-key")
        {
            return Self::ephemeral(error.code());
        }
        // Serialize first-run key creation across app instances, then re-read
        // vault and file state. Never overwrite another instance's history key.
        let mut options = std::fs::OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let lock = options
            .open(directory.join("history.lock"))
            .map_err(failed)?;
        if lock.try_lock().is_err() {
            return Self::ephemeral("STORE_BUSY");
        }
        let path = directory.join("history.db");
        let existed = path.try_exists().map_err(failed)?;
        let mut created_key = false;
        let key = match vault.read("db-key") {
            Ok(key) => key,
            Err(SecretError::Missing) if existed => return Self::ephemeral("STORE_KEY_MISSING"),
            Err(SecretError::Missing) => {
                let key = random_key()?;
                if let Err(error) = vault.write("db-key", &key) {
                    return Self::ephemeral(error.code());
                }
                match vault.read("db-key") {
                    Ok(check) if check.as_str() == key.as_str() => {
                        created_key = true;
                        key
                    }
                    _ => return Self::ephemeral("KEYCHAIN_UNAVAILABLE"),
                }
            }
            Err(error) => return Self::ephemeral(error.code()),
        };
        if !valid_key(&key) {
            return Self::ephemeral("STORE_KEY_MISMATCH");
        }
        let result = (|| {
            let mut options = std::fs::OpenOptions::new();
            options.read(true).write(true).create(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
                // Protect pre-existing files as well as new files.
                std::fs::set_permissions(directory, std::fs::Permissions::from_mode(0o700))
                    .map_err(failed)?;
                options.mode(0o600);
            }
            let file = options.open(&path).map_err(failed)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                file.set_permissions(std::fs::Permissions::from_mode(0o600))
                    .map_err(failed)?;
            }
            drop(file);
            let db = Connection::open(&path).map_err(failed)?;
            apply_key(&db, &key)?;
            if db
                .query_row("SELECT count(*) FROM sqlite_master", [], |r| {
                    r.get::<_, i64>(0)
                })
                .is_err()
            {
                return Err(StoreError {
                    code: "STORE_KEY_MISMATCH",
                });
            }
            Self::initialize(
                db,
                HistoryStatus {
                    mode: "persistent",
                    reason: None,
                },
            )
        })();
        match result {
            Ok(store) => Ok(store),
            Err(error) => {
                // No session content has been written on this first-run path.
                // Keep an existing database and its key untouched on any error.
                if created_key && !existed {
                    for name in ["history.db-wal", "history.db-shm", "history.db"] {
                        let _ = std::fs::remove_file(directory.join(name));
                    }
                    let _ = vault.delete("db-key");
                }
                Self::ephemeral(error.code)
            }
        }
    }
    pub fn ephemeral(reason: &'static str) -> Result<Self, StoreError> {
        crate::initialize_sqlcipher().map_err(failed)?;
        let db = Connection::open_in_memory().map_err(failed)?;
        apply_key(&db, &random_key()?)?;
        Self::initialize(
            db,
            HistoryStatus {
                mode: "ephemeral",
                reason: Some(reason),
            },
        )
    }
    fn initialize(db: Connection, status: HistoryStatus) -> Result<Self, StoreError> {
        let cipher: String = db
            .pragma_query_value(None, "cipher_version", |r| r.get(0))
            .map_err(failed)?;
        if cipher.is_empty() {
            return Err(failed("SQLCipher required"));
        }
        // Check reader compatibility before mutating a pre-existing DB.
        let version: u32 = db
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .map_err(failed)?;
        if version > 0 {
            let reader: String = db
                .query_row(
                    "SELECT value FROM meta WHERE key='min_reader_version'",
                    [],
                    |r| r.get(0),
                )
                .map_err(failed)?;
            if reader.parse::<u32>().map_or(true, |v| v > 1) {
                return Err(StoreError {
                    code: "STORE_MIGRATION_FAILED",
                });
            }
        }
        db.execute_batch("PRAGMA foreign_keys=ON; PRAGMA secure_delete=ON; PRAGMA temp_store=MEMORY; PRAGMA journal_mode=WAL;").map_err(failed)?;
        if version < 1 {
            db.execute_batch(include_str!("../migrations/001_history.up.sql"))
                .map_err(failed)?;
        }
        if version < 2 {
            db.execute_batch(include_str!("../migrations/002_history_notes.up.sql"))
                .map_err(failed)?;
        }
        if version < 3 {
            db.execute_batch(include_str!("../migrations/003_history_assists.up.sql"))
                .map_err(failed)?;
        }
        // Only one process holds history.lock, so an active row here outlived a crash.
        db.execute(
            "UPDATE sessions SET status='interrupted' WHERE status='active'",
            [],
        )
        .map_err(failed)?;
        Ok(Self {
            db: Arc::new(Mutex::new(db)),
            status,
        })
    }
    fn db(&self) -> Result<MutexGuard<'_, Connection>, StoreError> {
        self.db.lock().map_err(failed)
    }
    pub fn status(&self) -> HistoryStatus {
        self.status.clone()
    }
    pub fn begin(
        &self,
        id: &str,
        started_at: u64,
        langs: &str,
        target: &str,
    ) -> Result<(), StoreError> {
        self.db()?.execute("INSERT INTO sessions(id,started_at,status,meeting_langs,output_lang,app_version) VALUES (?1,?2,'active',?3,?4,?5)",
            params![id,sql(started_at)?,langs,target,env!("CARGO_PKG_VERSION")]).map_err(failed)?;
        Ok(())
    }
    pub fn append(&self, s: &Segment) -> Result<(), StoreError> {
        self.db()?.execute("INSERT INTO segments(id,session_id,source,seq,start_ms,end_ms,lang,text,lang_origin,lang_confidence) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
            params![s.id,s.session_id,s.source,sql(s.seq)?,sql(s.start_ms)?,sql(s.end_ms)?,s.lang,s.text,s.lang_origin,s.lang_confidence]).map_err(failed)?;
        Ok(())
    }
    pub fn translation(
        &self,
        id: &str,
        lang: &str,
        text: Option<&str>,
        status: &str,
        adapter: &str,
    ) -> Result<(), StoreError> {
        self.db()?.execute("INSERT INTO translations VALUES (?1,?2,?3,?4,?5,unixepoch()*1000) ON CONFLICT(segment_id,target_lang) DO UPDATE SET text=excluded.text,status=excluded.status,adapter_id=excluded.adapter_id,created_at=excluded.created_at",
            params![id,lang,text,status,adapter]).map_err(failed)?;
        Ok(())
    }
    pub fn provider(
        &self,
        id: &str,
        kind: &str,
        adapter: &str,
        profile: &str,
        at: u64,
    ) -> Result<(), StoreError> {
        self.db()?
            .execute(
                "INSERT INTO session_providers VALUES (?1,?2,?3,?4,?5)",
                params![id, kind, adapter, profile, sql(at)?],
            )
            .map_err(failed)?;
        Ok(())
    }
    pub fn gap(
        &self,
        id: &str,
        source: &str,
        from: u64,
        to: u64,
        reason: &str,
    ) -> Result<(), StoreError> {
        self.db()?
            .execute(
                "INSERT INTO gaps VALUES (?1,?2,?3,?4,?5)",
                params![id, source, sql(from)?, sql(to)?, reason],
            )
            .map_err(failed)?;
        Ok(())
    }
    pub fn target(&self, id: &str, target: &str) -> Result<(), StoreError> {
        self.db()?
            .execute(
                "UPDATE sessions SET output_lang=?2 WHERE id=?1",
                params![id, target],
            )
            .map_err(failed)?;
        Ok(())
    }
    pub fn end(&self, id: &str, at: u64) -> Result<(), StoreError> {
        let db = self.db()?;
        db.execute(
            "UPDATE sessions SET status='ended',ended_at=?2 WHERE id=?1",
            params![id, sql(at)?],
        )
        .map_err(failed)?;
        db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")
            .map_err(failed)?;
        Ok(())
    }
    pub fn segments(&self, id: &str) -> Result<Vec<Segment>, StoreError> {
        self.db()?.prepare("SELECT id,session_id,source,seq,start_ms,end_ms,lang,text,lang_confidence,lang_origin FROM segments WHERE session_id=?1 ORDER BY seq").map_err(failed)?
            .query_map([id], |r| Ok(Segment { id:r.get(0)?,session_id:r.get(1)?,source:r.get(2)?,seq:read_u64(r,3)?,start_ms:read_u64(r,4)?,end_ms:read_u64(r,5)?,lang:r.get(6)?,text:r.get(7)?,lang_confidence:r.get(8)?,lang_origin:r.get(9)? })).map_err(failed)?
            .collect::<Result<_,_>>().map_err(failed)
    }
    pub fn sessions(&self) -> Result<Vec<SessionSummary>, StoreError> {
        self.summaries("", [])
    }
    pub fn session(&self, id: &str) -> Result<SessionSummary, StoreError> {
        self.summaries("WHERE s.id=?1", [id])?
            .pop()
            .ok_or(StoreError {
                code: "SESSION_NOT_FOUND",
            })
    }
    fn summaries<P: rusqlite::Params>(
        &self,
        filter: &str,
        args: P,
    ) -> Result<Vec<SessionSummary>, StoreError> {
        let db = self.db()?;
        let mut statement = db
            .prepare(&format!(
                "SELECT s.id,s.title,s.started_at,s.ended_at,s.status,s.meeting_langs,s.output_lang,\
                 (SELECT count(*) FROM segments g WHERE g.session_id=s.id),\
                 EXISTS(SELECT 1 FROM notes n WHERE n.session_id=s.id) \
                 FROM sessions s {filter} ORDER BY s.started_at DESC,s.id"
            ))
            .map_err(failed)?;
        statement
            .query_map(args, |r| {
                let langs: String = r.get(5)?;
                Ok(SessionSummary {
                    session_id: r.get(0)?,
                    title: r.get(1)?,
                    started_at: read_u64(r, 2)?,
                    ended_at: r
                        .get::<_, Option<i64>>(3)?
                        .map(|v| u64::try_from(v).unwrap_or_default()),
                    status: r.get(4)?,
                    meeting_langs: serde_json::from_str(&langs).unwrap_or_default(),
                    output_lang: r.get(6)?,
                    segment_count: read_u64(r, 7)?,
                    has_notes: r.get(8)?,
                })
            })
            .map_err(failed)?
            .collect::<Result<_, _>>()
            .map_err(failed)
    }
    pub fn transcript(&self, id: &str) -> Result<Vec<TranscriptLine>, StoreError> {
        let segments = self.segments(id)?;
        let db = self.db()?;
        let mut statement = db
            .prepare(
                "SELECT t.segment_id,t.target_lang,t.text,t.status FROM translations t \
                 JOIN segments g ON g.id=t.segment_id WHERE g.session_id=?1 ORDER BY t.created_at",
            )
            .map_err(failed)?;
        let mut translations: std::collections::HashMap<String, Vec<SegmentTranslation>> =
            std::collections::HashMap::new();
        for row in statement
            .query_map([id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    SegmentTranslation {
                        lang: r.get(1)?,
                        text: r.get(2)?,
                        status: r.get(3)?,
                    },
                ))
            })
            .map_err(failed)?
        {
            let (segment, translation) = row.map_err(failed)?;
            translations.entry(segment).or_default().push(translation);
        }
        Ok(segments
            .into_iter()
            .map(|segment| TranscriptLine {
                translations: translations.remove(&segment.id).unwrap_or_default(),
                segment,
            })
            .collect())
    }
    pub fn put_notes(&self, id: &str, notes: &StoredNotes) -> Result<(), StoreError> {
        self.db()?
            .execute(
                "INSERT INTO notes VALUES (?1,?2,?3,?4,?5) ON CONFLICT(session_id) DO UPDATE SET \
                 schema_version=excluded.schema_version,content=excluded.content,\
                 adapter_id=excluded.adapter_id,created_at=excluded.created_at",
                params![
                    id,
                    notes.schema_version,
                    notes.content,
                    notes.adapter_id,
                    sql(notes.created_at)?
                ],
            )
            .map_err(failed)?;
        Ok(())
    }
    pub fn notes(&self, id: &str) -> Result<Option<StoredNotes>, StoreError> {
        self.db()?
            .query_row(
                "SELECT schema_version,content,adapter_id,created_at FROM notes WHERE session_id=?1",
                [id],
                |r| {
                    Ok(StoredNotes {
                        schema_version: r.get(0)?,
                        content: r.get(1)?,
                        adapter_id: r.get(2)?,
                        created_at: read_u64(r, 3)?,
                    })
                },
            )
            .optional()
            .map_err(failed)
    }
    /// Cascade, then truncate the WAL so no copy of the freed pages stays in it.
    /// `secure_delete=ON` has already zeroed the freed pages in the main file.
    pub fn delete_session(&self, id: &str) -> Result<(), StoreError> {
        let db = self.db()?;
        let deleted = db
            .execute("DELETE FROM sessions WHERE id=?1", [id])
            .map_err(failed)?;
        if deleted == 0 {
            return Err(StoreError {
                code: "SESSION_NOT_FOUND",
            });
        }
        let busy: i64 = db
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))
            .map_err(failed)?;
        if busy != 0 {
            return Err(failed("checkpoint busy"));
        }
        Ok(())
    }
}
fn valid_key(key: &str) -> bool {
    key.len() == 64 && key.bytes().all(|b| b.is_ascii_hexdigit())
}
fn random_key() -> Result<Zeroizing<String>, StoreError> {
    let mut bytes = Zeroizing::new([0u8; 32]);
    getrandom::fill(bytes.as_mut()).map_err(failed)?;
    Ok(Zeroizing::new(
        bytes.iter().map(|b| format!("{b:02x}")).collect(),
    ))
}
fn apply_key(db: &Connection, key: &str) -> Result<(), StoreError> {
    if !valid_key(key) {
        return Err(failed("invalid key"));
    }
    db.execute_batch(&Zeroizing::new(format!("PRAGMA key=\"x'{key}'\";")))
        .map_err(failed)
}

fn sql(value: u64) -> Result<i64, StoreError> {
    i64::try_from(value).map_err(failed)
}
fn read_u64(row: &rusqlite::Row, index: usize) -> rusqlite::Result<u64> {
    let value = row.get::<_, i64>(index)?;
    u64::try_from(value).map_err(|_| rusqlite::Error::IntegralValueOutOfRange(index, value))
}

impl SessionStore for HistoryStore {
    fn segments_since(
        &self,
        id: &str,
        from_ms: u64,
    ) -> Result<Vec<SegmentWithTranslations>, StoreError> {
        let db = self.db()?;
        let mut query = db.prepare_cached("SELECT id,session_id,source,seq,start_ms,end_ms,lang,text,lang_confidence,lang_origin FROM segments WHERE session_id=?1 AND end_ms>=?2 ORDER BY start_ms,seq LIMIT 2001").map_err(failed)?;
        let segments = query
            .query_map(params![id, sql(from_ms)?], |r| {
                Ok(Segment {
                    id: r.get(0)?,
                    session_id: r.get(1)?,
                    source: r.get(2)?,
                    seq: read_u64(r, 3)?,
                    start_ms: read_u64(r, 4)?,
                    end_ms: read_u64(r, 5)?,
                    lang: r.get(6)?,
                    text: r.get(7)?,
                    lang_confidence: r.get(8)?,
                    lang_origin: r.get(9)?,
                })
            })
            .map_err(failed)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(failed)?;
        if segments.len() > 2000 || segments.iter().map(|s| s.text.len()).sum::<usize>() > 120000 {
            return Err(StoreError {
                code: "ASSIST_CONTEXT_TOO_LARGE",
            });
        }
        let mut translations_query = db.prepare_cached("SELECT target_lang,text FROM translations WHERE segment_id=?1 AND status IN ('ok','same_language') ORDER BY target_lang").map_err(failed)?;
        segments
            .into_iter()
            .map(|segment| {
                let translations = translations_query
                    .query_map([&segment.id], |r| {
                        Ok(StoredTranslation {
                            lang: r.get(0)?,
                            text: r.get(1)?,
                        })
                    })
                    .map_err(failed)?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(failed)?;
                Ok(SegmentWithTranslations {
                    segment,
                    translations,
                })
            })
            .collect()
    }

    fn record_assist(&self, a: &Assist) -> Result<(), StoreError> {
        self.db()?.execute("INSERT INTO assists(id,session_id,kind,input,output,created_at) VALUES (?1,?2,?3,?4,?5,?6)", params![a.id,a.session_id,a.kind,a.input,a.output,sql(a.created_at)?]).map_err(failed)?;
        Ok(())
    }
}
