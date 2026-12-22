//! User-authored glossary; separate from encrypted meeting history.
use crate::profiles::{ConfigError, ProfileStore};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GlossaryTerm {
    #[serde(default)]
    pub id: String,
    pub term: String,
    pub term_lang: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub translations: BTreeMap<String, String>,
    pub note: Option<String>,
}
fn failed(_: impl std::fmt::Display) -> ConfigError {
    ConfigError {
        code: "GLOSSARY_STORE_FAILED",
    }
}
impl ProfileStore {
    pub fn glossary_list(&self) -> Result<Vec<GlossaryTerm>, ConfigError> {
        let mut query = self.0.prepare("SELECT id,term,term_lang,aliases,translations,note FROM glossary_terms ORDER BY term,term_lang,id").map_err(failed)?;
        let rows = query
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, Option<String>>(5)?,
                ))
            })
            .map_err(failed)?;
        rows.map(|row| {
            let (id, term, term_lang, aliases, translations, note) = row.map_err(failed)?;
            Ok(GlossaryTerm {
                id,
                term,
                term_lang,
                aliases: serde_json::from_str(&aliases).map_err(failed)?,
                translations: serde_json::from_str(&translations).map_err(failed)?,
                note,
            })
        })
        .collect()
    }
    pub fn glossary_upsert(&self, term: &GlossaryTerm) -> Result<(), ConfigError> {
        // Enforce the global resource bound in the same statement as the write.
        let count = self.0.execute("INSERT INTO glossary_terms(id,term,term_lang,aliases,translations,note,updated_at)
            SELECT ?1,?2,?3,?4,?5,?6,unixepoch() WHERE (SELECT count(*) FROM glossary_terms)<500 OR EXISTS(SELECT 1 FROM glossary_terms WHERE id=?1)
            ON CONFLICT(id) DO UPDATE SET term=excluded.term,term_lang=excluded.term_lang,aliases=excluded.aliases,translations=excluded.translations,note=excluded.note,updated_at=excluded.updated_at",
            params![term.id,term.term,term.term_lang,serde_json::to_string(&term.aliases).map_err(failed)?,
                serde_json::to_string(&term.translations).map_err(failed)?,term.note])
            .map_err(|error| ConfigError { code: if matches!(error,rusqlite::Error::SqliteFailure(ref e,_) if e.extended_code.get() == 2067) { "GLOSSARY_DUPLICATE" } else { "GLOSSARY_STORE_FAILED" } })?;
        if count == 0 {
            return Err(ConfigError {
                code: "GLOSSARY_LIMIT",
            });
        }
        Ok(())
    }
    pub fn glossary_delete(&self, id: &str) -> Result<(), ConfigError> {
        self.0
            .execute("DELETE FROM glossary_terms WHERE id=?1", [id])
            .map_err(failed)?;
        Ok(())
    }
}
