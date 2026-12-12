use std::collections::BTreeMap;
use zeroize::Zeroizing;

/// Write-only container. Only the shared network client can resolve plaintext.
/// No Debug, Serialize, iterator or plaintext accessor is exposed to adapters.
#[derive(Default, Clone)]
pub struct SecretMap(pub(crate) BTreeMap<String, Zeroizing<String>>);

impl SecretMap {
    pub fn insert(&mut self, field: impl Into<String>, value: Zeroizing<String>) {
        self.0.insert(field.into(), value);
    }
}

/// Opaque field reference, resolved only at the transport boundary.
#[derive(Clone)]
pub struct SecretRef(pub(crate) String);

/// Authentication can be a whole value or prefixed (e.g. `Bearer `).
#[derive(Clone)]
pub enum RequestValue {
    Text(String),
    Secret {
        reference: SecretRef,
        prefix: String,
    },
}
impl From<&str> for RequestValue {
    fn from(value: &str) -> Self {
        Self::Text(value.to_owned())
    }
}
