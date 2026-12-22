//! Shared IPC validation and segment-local matching. Glossary strings remain data.
use crate::settings::{Settings, SettingsError};
use parley_provider_api::{GlossaryEntry, LanguageTag};
pub use parley_store::glossary::GlossaryTerm;

fn invalid() -> SettingsError {
    SettingsError {
        code: "GLOSSARY_INVALID",
    }
}
fn text(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= 256 && !value.chars().any(char::is_control)
}
fn language(value: &str) -> bool {
    value.len() <= 64 && LanguageTag::parse(value).is_ok()
}
pub fn validate(term: &GlossaryTerm) -> Result<(), SettingsError> {
    if !text(&term.term)
        || !language(&term.term_lang)
        || term.aliases.len() > 20
        || term.aliases.iter().any(|v| !text(v))
        || term.translations.len() > 20
        || term
            .translations
            .iter()
            .any(|(l, v)| !language(l) || !text(v))
        || term
            .note
            .as_ref()
            .is_some_and(|s| s.len() > 2048 || s.contains('\0'))
    {
        return Err(invalid());
    }
    Ok(())
}
pub fn valid_id(id: &str) -> Result<(), SettingsError> {
    if uuid::Uuid::parse_str(id).is_ok_and(|u| u.to_string() == id) {
        Ok(())
    } else {
        Err(invalid())
    }
}
impl Settings {
    pub fn glossary_list(&self) -> Result<Vec<GlossaryTerm>, SettingsError> {
        Ok(self.db.glossary_list()?)
    }
    pub fn glossary_upsert(&self, mut term: GlossaryTerm) -> Result<GlossaryTerm, SettingsError> {
        validate(&term)?;
        if term.id.is_empty() {
            term.id = uuid::Uuid::new_v4().to_string();
        }
        valid_id(&term.id)?;
        self.db.glossary_upsert(&term)?;
        Ok(term)
    }
    pub fn glossary_delete(&self, id: &str) -> Result<(), SettingsError> {
        valid_id(id)?;
        Ok(self.db.glossary_delete(id)?)
    }
}
fn contains(text: &str, term: &str) -> bool {
    let text = text.to_lowercase();
    let term = term.to_lowercase();
    text.match_indices(&term).any(|(start, value)| {
        let end = start + value.len();
        !text[..start]
            .chars()
            .next_back()
            .is_some_and(char::is_alphanumeric)
            && !text[end..]
                .chars()
                .next()
                .is_some_and(char::is_alphanumeric)
    })
}
pub fn vocabulary(terms: &[GlossaryTerm]) -> Vec<String> {
    let mut values = std::collections::BTreeSet::new();
    for t in terms {
        values.insert(t.term.clone());
        values.extend(t.aliases.clone());
    }
    values.into_iter().collect()
}
pub fn matched(terms: &[GlossaryTerm], text: &str, target: &LanguageTag) -> Vec<GlossaryEntry> {
    terms
        .iter()
        .filter(|t| contains(text, &t.term) || t.aliases.iter().any(|a| contains(text, a)))
        .map(|t| GlossaryEntry {
            term: t.term.clone(),
            translation: t
                .translations
                .iter()
                .find(|(lang, _)| lang.eq_ignore_ascii_case(target.as_str()))
                .or_else(|| {
                    t.translations.iter().find(|(lang, _)| {
                        LanguageTag::parse(lang)
                            .is_ok_and(|tag| crate::language::same_language(&tag, target))
                    })
                })
                .map(|(_, text)| text.clone())
                .unwrap_or_else(|| t.term.clone()),
            aliases: t.aliases.clone(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn term() -> GlossaryTerm {
        GlossaryTerm {
            id: String::new(),
            term: "Parley".into(),
            term_lang: "en".into(),
            aliases: vec!["par lay".into()],
            translations: Default::default(),
            note: None,
        }
    }
    #[test]
    fn matches_aliases_case_and_word_boundaries_and_preserves_names() {
        let terms = vec![term()];
        let vi = LanguageTag::parse("vi").unwrap();
        let hit = matched(&terms, "Use PAR LAY, please.", &vi);
        assert_eq!(hit.len(), 1);
        assert_eq!(hit[0].translation, "Parley");
        assert!(matched(&terms, "Parleyish", &vi).is_empty());
        assert_eq!(
            matched(&terms, "Hãy dùng Parley cho cuộc họp", &vi).len(),
            1
        );
        let mut invalid = term();
        invalid.aliases.push("".into());
        assert!(validate(&invalid).is_err());
    }
}
