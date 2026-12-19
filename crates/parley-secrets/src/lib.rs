//! Native credential storage. No file, kernel-keyutils or environment fallback.
use parley_provider_api::SecretMap;
use std::collections::BTreeMap;
use zeroize::Zeroizing;

pub type SecretInput = BTreeMap<String, Zeroizing<String>>;
pub const SERVICE: &str = "app.parley.desktop";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SecretError {
    Unavailable,
    Locked,
    Missing,
    Invalid,
}
impl SecretError {
    pub fn code(self) -> &'static str {
        match self {
            Self::Unavailable => "KEYCHAIN_UNAVAILABLE",
            Self::Locked => "KEYCHAIN_LOCKED",
            Self::Missing => "PROVIDER_SECRET_MISSING",
            Self::Invalid => "PROVIDER_SECRET_INVALID",
        }
    }
}
/// Injection seam for platform-independent contract tests. Never expose through IPC.
pub trait CredentialBackend: Send + Sync {
    fn read(&self, account: &str) -> Result<Zeroizing<String>, SecretError>;
    fn write(&self, account: &str, value: &str) -> Result<(), SecretError>;
    fn delete(&self, account: &str) -> Result<(), SecretError>;
}
pub struct NativeKeychain;
fn entry(account: &str) -> Result<keyring::Entry, SecretError> {
    keyring::Entry::new(SERVICE, account).map_err(classify)
}
fn classify(error: keyring::Error) -> SecretError {
    match error {
        keyring::Error::NoEntry => SecretError::Missing,
        keyring::Error::NoStorageAccess(_) => SecretError::Locked,
        keyring::Error::BadEncoding(_)
        | keyring::Error::TooLong(_, _)
        | keyring::Error::Invalid(_, _) => SecretError::Invalid,
        _ => SecretError::Unavailable,
    }
}
impl CredentialBackend for NativeKeychain {
    fn read(&self, account: &str) -> Result<Zeroizing<String>, SecretError> {
        entry(account)?
            .get_password()
            .map(Zeroizing::new)
            .map_err(classify)
    }
    fn write(&self, account: &str, value: &str) -> Result<(), SecretError> {
        entry(account)?.set_password(value).map_err(classify)
    }
    fn delete(&self, account: &str) -> Result<(), SecretError> {
        match entry(account)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(classify(e)),
        }
    }
}
pub struct ProfileSecrets {
    backend: Box<dyn CredentialBackend>,
    session: BTreeMap<String, SecretInput>,
}
impl ProfileSecrets {
    pub fn new(backend: Box<dyn CredentialBackend>) -> Self {
        Self {
            backend,
            session: BTreeMap::new(),
        }
    }
    /// A failed persistent write never silently downgrades to memory or disk.
    pub fn save(
        &mut self,
        id: &str,
        values: SecretInput,
        session_only: bool,
    ) -> Result<(), SecretError> {
        if session_only {
            self.session.insert(id.to_owned(), values);
        } else {
            let encoded =
                Zeroizing::new(serde_json::to_string(&values).map_err(|_| SecretError::Invalid)?);
            let account = format!("profile:{id}");
            self.backend.write(&account, &encoded)?;
            if self.backend.read(&account)?.as_str() != encoded.as_str() {
                return Err(SecretError::Unavailable);
            }
            self.session.remove(id);
        }
        Ok(())
    }
    fn load(&self, id: &str) -> Result<SecretInput, SecretError> {
        if let Some(values) = self.session.get(id) {
            return Ok(values.clone());
        }
        let encoded = self.backend.read(&format!("profile:{id}"))?;
        serde_json::from_str(&encoded).map_err(|_| SecretError::Invalid)
    }
    /// Only an opaque write-only map leaves this module.
    pub fn resolve(&self, id: &str) -> Result<SecretMap, SecretError> {
        let mut result = SecretMap::default();
        for (field, value) in self.load(id)? {
            result.insert(field, value);
        }
        Ok(result)
    }
    pub fn fields(&self, id: &str) -> Result<Vec<String>, SecretError> {
        Ok(self
            .load(id)?
            .into_iter()
            .filter(|(_, value)| !value.is_empty())
            .map(|(field, _)| field)
            .collect())
    }
    pub fn clear_session(&mut self) {
        self.session.clear();
    }
    pub fn has_session(&self, id: &str) -> bool {
        self.session.contains_key(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    struct Fake(Arc<Mutex<Option<String>>>);
    impl CredentialBackend for Fake {
        fn read(&self, _: &str) -> Result<Zeroizing<String>, SecretError> {
            self.0
                .lock()
                .unwrap()
                .clone()
                .map(Zeroizing::new)
                .ok_or(SecretError::Missing)
        }
        fn write(&self, _: &str, value: &str) -> Result<(), SecretError> {
            *self.0.lock().unwrap() = Some(value.to_owned());
            Ok(())
        }
        fn delete(&self, _: &str) -> Result<(), SecretError> {
            *self.0.lock().unwrap() = None;
            Ok(())
        }
    }
    struct Denied(SecretError);
    impl CredentialBackend for Denied {
        fn read(&self, _: &str) -> Result<Zeroizing<String>, SecretError> {
            Err(self.0)
        }
        fn write(&self, _: &str, _: &str) -> Result<(), SecretError> {
            Err(self.0)
        }
        fn delete(&self, _: &str) -> Result<(), SecretError> {
            Err(self.0)
        }
    }
    fn values(key: &str) -> SecretInput {
        BTreeMap::from([("api_key".into(), Zeroizing::new(key.into()))])
    }
    #[test]
    fn backend_contract_roundtrip_update_and_missing_after_delete() {
        let data = Arc::new(Mutex::new(None));
        let mut vault = ProfileSecrets::new(Box::new(Fake(data.clone())));
        vault.save("a", values("marker-old"), false).unwrap();
        vault.save("a", values("marker-new"), false).unwrap();
        let http = parley_provider_api::ProviderHttp::new(vault.resolve("a").unwrap(), false);
        assert_eq!(http.redact("marker-new"), "[REDACTED]");
        Fake(data).delete("profile:a").unwrap();
        assert_eq!(vault.fields("a").unwrap_err(), SecretError::Missing);
    }
    #[test]
    fn locked_and_unavailable_require_explicit_session_only_and_expire() {
        for error in [SecretError::Locked, SecretError::Unavailable] {
            let mut vault = ProfileSecrets::new(Box::new(Denied(error)));
            assert_eq!(vault.save("a", values("marker"), false), Err(error));
            assert_eq!(vault.fields("a"), Err(error));
            vault.save("a", values("marker"), true).unwrap();
            assert_eq!(vault.fields("a").unwrap(), ["api_key"]);
            vault.clear_session();
            assert_eq!(vault.fields("a"), Err(error));
        }
    }
}
