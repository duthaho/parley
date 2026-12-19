//! Non-secret config storage. Never use this database for meeting content.
use rusqlite::{Connection, OptionalExtension, params};
use std::path::Path;

pub struct ProfileRecord {
    pub id: String,
    pub adapter_id: String,
    pub kind: String,
    pub name: String,
    pub config: String,
    pub allow_insecure_network: bool,
}
#[derive(Debug)]
pub struct ConfigError {
    pub code: &'static str,
}
fn storage(_: rusqlite::Error) -> ConfigError {
    failed()
}
fn failed() -> ConfigError {
    ConfigError {
        code: "CONFIG_STORE_FAILED",
    }
}

pub struct ProfileStore(Connection);
impl ProfileStore {
    pub fn open(path: &Path) -> Result<Self, ConfigError> {
        let mut options = std::fs::OpenOptions::new();
        options.read(true).write(true).create(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.open(path).map_err(|_| failed())?;
        Self::from_connection(Connection::open(path).map_err(storage)?)
    }
    pub fn from_connection(db: Connection) -> Result<Self, ConfigError> {
        let version: u32 = db
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .map_err(storage)?;
        if version > 1 {
            return Err(ConfigError {
                code: "CONFIG_VERSION_UNSUPPORTED",
            });
        }
        if version == 0 {
            db.execute_batch(include_str!("../migrations/001_profiles.up.sql"))
                .map_err(storage)?;
        }
        Ok(Self(db))
    }
    pub fn save(&self, profile: ProfileRecord) -> Result<(), ConfigError> {
        self.0.execute(
            "INSERT INTO provider_profiles(id,adapter_id,kind,name,config,allow_insecure_network) VALUES (?1,?2,?3,?4,?5,?6) ON CONFLICT(id) DO UPDATE SET name=excluded.name,config=excluded.config,allow_insecure_network=excluded.allow_insecure_network,updated_at=unixepoch()",
            params![profile.id, profile.adapter_id, profile.kind, profile.name, profile.config, profile.allow_insecure_network],
        ).map_err(storage)?;
        Ok(())
    }
    pub fn get(&self, id: &str) -> Result<ProfileRecord, ConfigError> {
        self.0.query_row(
            "SELECT id,adapter_id,kind,name,config,allow_insecure_network FROM provider_profiles WHERE id=?1",
            [id], |r| Ok(ProfileRecord { id: r.get(0)?, adapter_id: r.get(1)?, kind: r.get(2)?, name: r.get(3)?, config: r.get(4)?, allow_insecure_network: r.get(5)? }),
        ).optional().map_err(storage)?.ok_or(ConfigError { code: "PROVIDER_PROFILE_NOT_FOUND" })
    }
    pub fn ids(&self) -> Result<Vec<String>, ConfigError> {
        self.0
            .prepare("SELECT id FROM provider_profiles ORDER BY name,id")
            .map_err(storage)?
            .query_map([], |r| r.get(0))
            .map_err(storage)?
            .collect::<Result<_, _>>()
            .map_err(storage)
    }
}
