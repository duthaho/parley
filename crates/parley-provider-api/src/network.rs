use crate::error::{invalid, network_error, timeout_error};
use crate::{ProviderError, ProviderErrorKind, RequestValue, SecretMap, SecretRef};
use futures_util::{SinkExt, StreamExt};
use regex::Regex;
use reqwest::{
    Client, Method, Url,
    header::{HeaderMap, HeaderName, HeaderValue},
};
use reqwest_websocket::{Upgrade, WebSocket};
use std::{
    sync::{Arc, LazyLock},
    time::Duration,
};
use zeroize::Zeroizing;

pub const MAX_RESPONSE_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_WS_MESSAGE_BYTES: usize = 1024 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Opaque transport; no arbitrary reqwest builder, TLS or proxy escape hatch.
#[derive(Clone)]
pub struct ProviderHttp {
    secrets: Arc<SecretMap>,
    allow_insecure_network: bool,
}
pub struct HttpRequest {
    pub method: Method,
    pub url: String,
    pub headers: Vec<(String, RequestValue)>,
    pub query: Vec<(String, RequestValue)>,
    pub body: Vec<u8>,
    /// Can only lower the 60-second limit.
    pub timeout: Duration,
}
impl HttpRequest {
    pub fn get(url: impl Into<String>) -> Self {
        Self {
            method: Method::GET,
            url: url.into(),
            headers: vec![],
            query: vec![],
            body: vec![],
            timeout: REQUEST_TIMEOUT,
        }
    }
}
pub struct HttpResponse {
    pub status: u16,
    pub body: Vec<u8>,
}
pub struct WsRequest {
    pub url: String,
    pub headers: Vec<(String, RequestValue)>,
    pub query: Vec<(String, RequestValue)>,
    pub timeout: Duration,
}
impl WsRequest {
    pub fn new(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            headers: vec![],
            query: vec![],
            timeout: REQUEST_TIMEOUT,
        }
    }
}
pub use reqwest::Method as HttpMethod;
pub use reqwest_websocket::Message as WsMessage;

impl ProviderHttp {
    /// Called by core after validating a profile and resolving its keychain entry.
    /// The bool is a persisted user opt-in, never supplied by an adapter.
    pub fn new(secrets: SecretMap, allow_insecure_network: bool) -> Self {
        Self {
            secrets: Arc::new(secrets),
            allow_insecure_network,
        }
    }
    pub fn secret(&self, field: &str) -> SecretRef {
        SecretRef(field.to_owned())
    }

    /// Core can reject known credentials in non-secret config without retrieving
    /// plaintext or using the truncated, presentation-only redaction result.
    pub fn contains_secret_text(&self, text: &str) -> bool {
        self.secrets
            .0
            .values()
            .filter(|v| !v.is_empty())
            .any(|value| text.contains(value.as_str()) || text.contains(&encoded_secret(value)))
    }

    /// Second-pass redaction for core, before error details reach IPC.
    /// Logs must still use error.code(), never content from this method.
    pub fn redact_error(&self, mut error: ProviderError) -> ProviderError {
        error.message = self.redact(&error.message);
        error
    }
    pub fn redact(&self, text: &str) -> String {
        static SENSITIVE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(
            r#"(?i)((?:authorization|x-api-key|api-key|ocp-apim-subscription-key|xi-api-key|access_token|api_key|token|key)[\"']?\s*[:=]\s*)[^\r\n&,}]+"#
        ).expect("constant redaction expression")
        });
        let mut redacted = text.to_owned();
        // Longest first avoids leaking a suffix when one secret prefixes another.
        let mut values: Vec<_> = self.secrets.0.values().filter(|v| !v.is_empty()).collect();
        values.sort_by_key(|v| std::cmp::Reverse(v.len()));
        for value in values {
            redacted = redacted.replace(value.as_str(), "[REDACTED]");
            let encoded = encoded_secret(value);
            redacted = redacted.replace(&encoded, "[REDACTED]");
        }
        redacted = SENSITIVE
            .replace_all(&redacted, "${1}[REDACTED]")
            .into_owned();
        // Truncate after redaction on a UTF-8 boundary.
        let mut end = redacted.len().min(512);
        while !redacted.is_char_boundary(end) {
            end -= 1;
        }
        redacted.truncate(end);
        redacted
    }

    pub async fn request(&self, req: HttpRequest) -> Result<HttpResponse, ProviderError> {
        let duration = req.timeout.min(REQUEST_TIMEOUT);
        tokio::time::timeout(duration, self.request_inner(req))
            .await
            .map_err(|_| timeout_error())?
    }
    async fn request_inner(&self, req: HttpRequest) -> Result<HttpResponse, ProviderError> {
        let mut url = parse_url(&req.url, false)?;
        self.validate_query(&url)?;
        let secret = references_secret(&req.headers, &req.query) || self.contains_secret(&req.body);
        self.add_query(&mut url, &req.query)?;
        let headers = self.headers(&req.headers)?;
        let mut method = req.method;
        let mut body = req.body;
        for redirects in 0..=3 {
            let (client, _) = self.client(&url, secret).await?;
            let mut response = client
                .request(method.clone(), url.clone())
                .headers(headers.clone())
                .body(body.clone())
                .send()
                .await
                .map_err(map_reqwest)?;
            let status = response.status();
            if matches!(status.as_u16(), 301 | 302 | 303 | 307 | 308) {
                if redirects == 3 {
                    return Err(invalid());
                }
                let location = response
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .ok_or_else(invalid)?;
                let next = url.join(location).map_err(|_| invalid())?;
                if next.origin() != url.origin()
                    || !next.username().is_empty()
                    || next.password().is_some()
                {
                    return Err(invalid());
                }
                self.validate_query(&next)?;
                if status.as_u16() == 303 && method != Method::HEAD
                    || matches!(status.as_u16(), 301 | 302) && method == Method::POST
                {
                    method = Method::GET;
                    body.clear();
                }
                url = next;
                continue;
            }
            if response
                .content_length()
                .is_some_and(|len| len > MAX_RESPONSE_BYTES as u64)
            {
                return Err(invalid());
            }
            let mut bytes = Vec::new();
            while let Some(chunk) = response.chunk().await.map_err(map_reqwest)? {
                if bytes.len().saturating_add(chunk.len()) > MAX_RESPONSE_BYTES {
                    return Err(invalid());
                }
                bytes.extend_from_slice(&chunk);
            }
            if !status.is_success() {
                // Never expose a provider error body (it can contain meeting content
                // as well as credentials). Only return a stable status classification.
                let retry_after_ms = response
                    .headers()
                    .get(reqwest::header::RETRY_AFTER)
                    .and_then(|s| s.to_str().ok())
                    .and_then(|s| s.parse::<u64>().ok())
                    .map(|s| s.saturating_mul(1000));
                let kind = match status.as_u16() {
                    401 | 403 => ProviderErrorKind::Auth,
                    429 => ProviderErrorKind::RateLimited { retry_after_ms },
                    _ => ProviderErrorKind::Provider,
                };
                return Err(ProviderError::new(
                    kind,
                    status.is_server_error() || status.as_u16() == 429,
                    "Provider request failed",
                ));
            }
            return Ok(HttpResponse {
                status: status.as_u16(),
                body: bytes,
            });
        }
        Err(invalid())
    }

    pub async fn websocket(&self, req: WsRequest) -> Result<WsConnection, ProviderError> {
        let duration = req.timeout.min(REQUEST_TIMEOUT);
        tokio::time::timeout(duration, async {
            let mut url = parse_url(&req.url, true)?;
            self.validate_query(&url)?;
            let secret = references_secret(&req.headers, &req.query);
            self.add_query(&mut url, &req.query)?;
            let headers = self.headers(&req.headers)?;
            // The upgrade uses the same reqwest client, proxy and platform TLS verifier.
            // Redirects are disabled for upgrades; any 3xx fails closed.
            let (client, secrets_permitted) = self.client(&url, secret).await?;
            let config = tungstenite::protocol::WebSocketConfig::default()
                .max_message_size(Some(MAX_WS_MESSAGE_BYTES))
                .max_frame_size(Some(MAX_WS_MESSAGE_BYTES));
            let response = client
                .get(url)
                .headers(headers)
                .upgrade()
                .web_socket_config(config)
                .send()
                .await
                .map_err(|_| network_error())?;
            let socket = response
                .into_websocket()
                .await
                .map_err(|_| network_error())?;
            Ok(WsConnection {
                socket,
                timeout: duration,
                http: self.clone(),
                secrets_permitted,
            })
        })
        .await
        .map_err(|_| timeout_error())?
    }

    fn contains_secret(&self, bytes: &[u8]) -> bool {
        self.secrets
            .0
            .values()
            .any(|s| !s.is_empty() && bytes.windows(s.len()).any(|v| v == s.as_bytes()))
    }
    fn resolve(&self, value: &RequestValue) -> Result<Zeroizing<String>, ProviderError> {
        match value {
            RequestValue::Text(v) => {
                if self.contains_secret(v.as_bytes()) {
                    return Err(invalid());
                }
                Ok(Zeroizing::new(v.clone()))
            }
            RequestValue::Secret { reference, prefix } => {
                let value = self
                    .secrets
                    .0
                    .get(&reference.0)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(invalid)?;
                Ok(Zeroizing::new(format!("{prefix}{}", value.as_str())))
            }
        }
    }
    fn headers(&self, headers: &[(String, RequestValue)]) -> Result<HeaderMap, ProviderError> {
        let mut map = HeaderMap::new();
        for (name, value) in headers {
            // Do not let an adapter override the resolved destination / proxy auth.
            if matches!(
                name.to_ascii_lowercase().as_str(),
                "host" | "proxy-authorization" | "proxy-connection"
            ) {
                return Err(invalid());
            }
            if sensitive_name(name) && matches!(value, RequestValue::Text(_)) {
                return Err(invalid());
            }
            let name = HeaderName::from_bytes(name.as_bytes()).map_err(|_| invalid())?;
            let mut value = HeaderValue::from_str(&self.resolve(value)?).map_err(|_| invalid())?;
            value.set_sensitive(true);
            map.insert(name, value);
        }
        Ok(map)
    }
    fn validate_query(&self, url: &Url) -> Result<(), ProviderError> {
        if url.query_pairs().any(|(key, _)| sensitive_name(&key))
            || self.contains_secret(url.as_str().as_bytes())
        {
            return Err(invalid()); // Credentials must use SecretRef, never a raw URL.
        }
        Ok(())
    }
    fn add_query(
        &self,
        url: &mut Url,
        query: &[(String, RequestValue)],
    ) -> Result<(), ProviderError> {
        for (name, value) in query {
            if sensitive_name(name) && matches!(value, RequestValue::Text(_)) {
                return Err(invalid());
            }
            url.query_pairs_mut()
                .append_pair(name, &self.resolve(value)?);
        }
        Ok(())
    }
    async fn client(&self, url: &Url, has_secret: bool) -> Result<(Client, bool), ProviderError> {
        let mut secrets_permitted = true;
        let mut builder = Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(REQUEST_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none());
        if matches!(url.scheme(), "https" | "wss") {
            let host = url.host_str().ok_or_else(invalid)?.trim_matches(['[', ']']);
            if host == "localhost"
                || host
                    .parse::<std::net::IpAddr>()
                    .is_ok_and(|ip| ip.is_loopback())
            {
                builder = builder.no_proxy();
            }
        }
        if matches!(url.scheme(), "http" | "ws") {
            let host = url.host_str().ok_or_else(invalid)?.trim_matches(['[', ']']);
            let port = url.port_or_known_default().ok_or_else(invalid)?;
            let addresses: Vec<_> =
                tokio::time::timeout(CONNECT_TIMEOUT, tokio::net::lookup_host((host, port)))
                    .await
                    .map_err(|_| timeout_error())?
                    .map_err(|_| network_error())?
                    .collect();
            let loopback = all_loopback(&addresses);
            secrets_permitted = loopback;
            if !loopback && (!self.allow_insecure_network || has_secret) {
                return Err(invalid());
            }
            // Pin exactly the checked DNS answers, avoiding a second resolution.
            builder = builder.resolve_to_addrs(host, &addresses);
            if loopback {
                // Never send loopback credentials to a system proxy. All other
                // endpoints honor the OS/environment proxy with no adapter override.
                builder = builder.no_proxy();
            }
        }
        builder
            .build()
            .map(|client| (client, secrets_permitted))
            .map_err(|_| network_error())
    }
}

fn encoded_secret(value: &str) -> String {
    reqwest::Url::parse_with_params("https://redact.invalid", [("v", value)])
        .expect("constant URL")
        .query()
        .unwrap_or_default()
        .trim_start_matches("v=")
        .to_owned()
}

fn references_secret(headers: &[(String, RequestValue)], query: &[(String, RequestValue)]) -> bool {
    headers
        .iter()
        .chain(query)
        .any(|(_, value)| matches!(value, RequestValue::Secret { .. }))
}
fn sensitive_name(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "authorization"
            | "x-api-key"
            | "api-key"
            | "ocp-apim-subscription-key"
            | "xi-api-key"
            | "key"
            | "token"
            | "api_key"
            | "access_token"
    )
}
fn parse_url(raw: &str, ws: bool) -> Result<Url, ProviderError> {
    let url = Url::parse(raw).map_err(|_| invalid())?;
    let valid = if ws {
        matches!(url.scheme(), "ws" | "wss")
    } else {
        matches!(url.scheme(), "http" | "https")
    };
    if !valid
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(invalid());
    }
    Ok(url)
}
fn all_loopback(addresses: &[std::net::SocketAddr]) -> bool {
    !addresses.is_empty()
        && addresses.iter().all(|a| match a.ip() {
            std::net::IpAddr::V4(ip) => ip.is_loopback(),
            std::net::IpAddr::V6(ip) => {
                ip.is_loopback() || ip.to_ipv4_mapped().is_some_and(|ip| ip.is_loopback())
            }
        })
}
fn map_reqwest(err: reqwest::Error) -> ProviderError {
    if err.is_timeout() {
        timeout_error()
    } else {
        network_error()
    }
}

/// Bounded WebSocket wrapper; raw socket and dependency errors never escape.
pub struct WsConnection {
    socket: WebSocket,
    timeout: Duration,
    http: ProviderHttp,
    secrets_permitted: bool,
}
impl WsConnection {
    pub async fn send(&mut self, message: WsMessage) -> Result<(), ProviderError> {
        let bytes = match &message {
            WsMessage::Text(s) => s.as_bytes(),
            WsMessage::Binary(b) | WsMessage::Ping(b) | WsMessage::Pong(b) => b.as_ref(),
            WsMessage::Close { reason, .. } => reason.as_bytes(),
        };
        if !self.secrets_permitted && self.http.contains_secret(bytes) {
            return Err(invalid());
        }
        let len = match &message {
            WsMessage::Text(s) => s.len(),
            WsMessage::Binary(b) | WsMessage::Ping(b) | WsMessage::Pong(b) => b.len(),
            WsMessage::Close { reason, .. } => reason.len(),
        };
        if len > MAX_WS_MESSAGE_BYTES {
            return Err(invalid());
        }
        tokio::time::timeout(self.timeout, self.socket.send(message))
            .await
            .map_err(|_| timeout_error())?
            .map_err(|_| network_error())
    }
    /// Bind secrets into a JSON authentication message inside the transport.
    /// JSON pointers must reference existing string fields (e.g. `/api_key`).
    pub async fn send_secret_json(
        &mut self,
        mut json: serde_json::Value,
        bindings: &[(String, SecretRef)],
    ) -> Result<(), ProviderError> {
        if !self.secrets_permitted {
            return Err(invalid());
        }
        for (pointer, reference) in bindings {
            if !json.pointer(pointer).is_some_and(|v| v.is_string())
                || !self.http.secrets.0.contains_key(&reference.0)
            {
                return Err(invalid());
            }
        }
        for (pointer, reference) in bindings {
            let slot = json
                .pointer_mut(pointer)
                .filter(|v| v.is_string())
                .ok_or_else(invalid)?;
            let value = self.http.secrets.0.get(&reference.0).ok_or_else(invalid)?;
            *slot = serde_json::Value::String(value.to_string());
        }
        let encoded = serde_json::to_string(&json).map_err(|_| invalid())?;
        // serde_json owns temporary secret copies; erase those before returning.
        for (pointer, _) in bindings {
            if let Some(serde_json::Value::String(value)) = json.pointer_mut(pointer) {
                zeroize::Zeroize::zeroize(value);
            }
        }
        self.send(WsMessage::Text(encoded)).await
    }
    pub async fn next(&mut self) -> Option<Result<WsMessage, ProviderError>> {
        match tokio::time::timeout(self.timeout, self.socket.next()).await {
            Ok(Some(result)) => Some(result.map_err(|_| network_error())),
            Ok(None) => None,
            Err(_) => Some(Err(timeout_error())),
        }
    }
    pub async fn close(self) -> Result<(), ProviderError> {
        tokio::time::timeout(
            self.timeout,
            self.socket
                .close(reqwest_websocket::CloseCode::Normal, None),
        )
        .await
        .map_err(|_| timeout_error())?
        .map_err(|_| network_error())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn loopback_policy_checks_every_dns_answer_and_mapped_ipv4() {
        assert!(all_loopback(&[
            "127.0.0.2:80".parse().unwrap(),
            "[::1]:80".parse().unwrap(),
            "[::ffff:127.0.0.1]:80".parse().unwrap()
        ]));
        assert!(!all_loopback(&[]));
        assert!(!all_loopback(&[
            "127.0.0.1:80".parse().unwrap(),
            "192.168.1.1:80".parse().unwrap()
        ]));
    }
}
