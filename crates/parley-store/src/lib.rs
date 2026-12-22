//! Store implementation follows DUTH-240 §3.7 (SQLCipher / ephemeral sessions).
//! Profile config is separate from meeting history and contains no credentials.
pub mod glossary;
pub mod history;
pub mod profiles;

/// Finish the bundled SQLCipher startup hook before any store opens a database.
fn initialize_sqlcipher() -> Result<(), &'static str> {
    use std::sync::OnceLock;

    static INITIALIZED: OnceLock<Result<(), &'static str>> = OnceLock::new();
    *INITIALIZED.get_or_init(|| {
        // libsqlite3-sys enables SQLITE_EXTRA_INIT (not EXTRA_INIT_MUTEXED).
        // SQLite publishes isInit before that hook finishes; a concurrent open
        // can otherwise reach PRAGMA key before SQLCipher is ready. Complete a
        // single, empty in-memory open inside this gate, shared by history and
        // profile stores. Never retry a failed bootstrap or publish success early.
        let db = rusqlite::Connection::open_in_memory()
            .map_err(|_| "SQLCipher initialization failed")?;
        let version: String = db
            .pragma_query_value(None, "cipher_version", |row| row.get(0))
            .map_err(|_| "SQLCipher initialization failed")?;
        if version.is_empty() {
            return Err("SQLCipher required");
        }
        Ok(())
    })
}
