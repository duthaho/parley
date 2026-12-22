use std::fmt;

/// Messages are untrusted content. Core must call ProviderHttp::redact_error
/// before presenting one. Debug/Display deliberately expose only the code.
pub struct ProviderError {
    pub kind: ProviderErrorKind,
    pub retryable: bool,
    pub message: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProviderErrorKind {
    Auth,
    RateLimited { retry_after_ms: Option<u64> },
    Timeout,
    Network,
    UnsupportedLanguage,
    InvalidConfig,
    QuotaExceeded,
    Provider,
    ModelNotReady,
}

impl ProviderError {
    pub fn new(kind: ProviderErrorKind, retryable: bool, message: impl Into<String>) -> Self {
        Self {
            kind,
            retryable,
            message: message.into(),
        }
    }

    pub fn code(&self) -> &'static str {
        match self.kind {
            ProviderErrorKind::Auth => "PROVIDER_AUTH",
            ProviderErrorKind::RateLimited { .. } => "PROVIDER_RATE_LIMITED",
            ProviderErrorKind::Timeout => "PROVIDER_TIMEOUT",
            ProviderErrorKind::Network => "PROVIDER_NETWORK",
            ProviderErrorKind::UnsupportedLanguage => "PROVIDER_UNSUPPORTED_LANGUAGE",
            ProviderErrorKind::InvalidConfig => "PROVIDER_CONFIG_INVALID",
            ProviderErrorKind::QuotaExceeded => "PROVIDER_QUOTA",
            ProviderErrorKind::Provider => "PROVIDER_ERROR",
            ProviderErrorKind::ModelNotReady => "PROVIDER_MODEL_DOWNLOADING",
        }
    }
}
impl fmt::Debug for ProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}
impl fmt::Display for ProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}
impl std::error::Error for ProviderError {}

pub(crate) fn invalid() -> ProviderError {
    ProviderError::new(
        ProviderErrorKind::InvalidConfig,
        false,
        "Invalid provider configuration",
    )
}
pub(crate) fn network_error() -> ProviderError {
    // Never propagate dependency errors: they may embed URLs, headers or bodies.
    ProviderError::new(
        ProviderErrorKind::Network,
        true,
        "Provider connection failed",
    )
}
pub(crate) fn timeout_error() -> ProviderError {
    ProviderError::new(
        ProviderErrorKind::Timeout,
        true,
        "Provider operation timed out",
    )
}
