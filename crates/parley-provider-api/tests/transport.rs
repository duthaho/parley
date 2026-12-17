use futures_util::{SinkExt, StreamExt};
use parley_provider_api::*;
use std::{io::ErrorKind, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};
use zeroize::Zeroizing;

fn http() -> ProviderHttp {
    let mut secrets = SecretMap::default();
    secrets.insert("api_key", Zeroizing::new("test-key-never-log".into()));
    ProviderHttp::new(secrets, false)
}
async fn serve(response: String) -> (String, tokio::task::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        let (mut stream, _) = tokio::time::timeout(Duration::from_secs(3), listener.accept())
            .await
            .unwrap()
            .unwrap();
        let mut request = vec![];
        let mut byte = [0; 1];
        while !request.ends_with(b"\r\n\r\n") {
            stream.read_exact(&mut byte).await.unwrap();
            request.push(byte[0]);
        }
        // The client may deliberately close early on an oversized response.
        let _ = stream.write_all(response.as_bytes()).await;
        String::from_utf8(request).unwrap()
    });
    (url, task)
}
fn secret_value(http: &ProviderHttp) -> RequestValue {
    RequestValue::Secret {
        reference: http.secret("api_key"),
        prefix: "Bearer ".into(),
    }
}

#[tokio::test]
async fn platform_tls_rejects_an_untrusted_self_signed_certificate() {
    use tokio_rustls::{TlsAcceptor, rustls};
    let key = rcgen::generate_simple_self_signed(vec!["127.0.0.1".into()]).unwrap();
    let certs = vec![key.cert.der().clone()];
    let private_key = rustls::pki_types::PrivatePkcs8KeyDer::from(key.signing_key.serialize_der());
    let config = rustls::ServerConfig::builder_with_provider(std::sync::Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(certs, private_key.into())
    .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let acceptor = TlsAcceptor::from(std::sync::Arc::new(config));
        for _ in 0..2 {
            let (stream, _) = listener.accept().await.unwrap();
            assert!(acceptor.accept(stream).await.is_err());
        }
    });
    let error = http()
        .request(HttpRequest::get(format!("https://{address}")))
        .await
        .err()
        .unwrap();
    assert_eq!(error.kind, ProviderErrorKind::Network);
    let error = http()
        .websocket(WsRequest::new(format!("wss://{address}")))
        .await
        .err()
        .unwrap();
    assert_eq!(error.kind, ProviderErrorKind::Network);
    server.await.unwrap();
}

#[tokio::test]
async fn loopback_auth_is_resolved_only_in_transport() {
    let (url, task) =
        serve("HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok".into()).await;
    let http = http();
    let mut req = HttpRequest::get(url);
    req.headers
        .push(("Authorization".into(), secret_value(&http)));
    let res = http.request(req).await.unwrap();
    assert_eq!(res.body, b"ok");
    assert!(task.await.unwrap().contains("Bearer test-key-never-log"));
}

#[tokio::test]
async fn rejects_schemes_userinfo_unbound_secrets_and_plaintext_lan() {
    let http = http();
    for url in [
        "file:///etc/passwd",
        "ftp://example.org",
        "https://user:password@example.org",
        "http://192.0.2.1",
        "http://127.0.0.1?token=raw",
        "http://127.0.0.1?value=test-key-never-log",
    ] {
        assert_eq!(
            http.request(HttpRequest::get(url))
                .await
                .err()
                .unwrap()
                .kind,
            ProviderErrorKind::InvalidConfig
        );
    }
    let mut req = HttpRequest::get("http://127.0.0.1");
    req.headers.push(("Authorization".into(), "raw-key".into()));
    assert_eq!(
        http.request(req).await.err().unwrap().kind,
        ProviderErrorKind::InvalidConfig
    );

    let mut secrets = SecretMap::default();
    secrets.insert("api_key", Zeroizing::new("test-key-never-log".into()));
    let opted_in = ProviderHttp::new(secrets, true);
    let mut req = HttpRequest::get("http://192.0.2.1");
    req.headers
        .push(("X-Api-Key".into(), secret_value(&opted_in)));
    assert_eq!(
        opted_in.request(req).await.err().unwrap().kind,
        ProviderErrorKind::InvalidConfig
    );
}

#[tokio::test]
async fn cross_origin_redirect_never_receives_credentials() {
    let target = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (url, task) = serve(format!(
        "HTTP/1.1 302 Found\r\nLocation: http://{}/stolen\r\nContent-Length: 0\r\n\r\n",
        target.local_addr().unwrap()
    ))
    .await;
    let http = http();
    let mut req = HttpRequest::get(url);
    req.headers
        .push(("Authorization".into(), secret_value(&http)));
    assert_eq!(
        http.request(req).await.err().unwrap().kind,
        ProviderErrorKind::InvalidConfig
    );
    task.await.unwrap();
    assert!(
        tokio::time::timeout(Duration::from_millis(50), target.accept())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn same_origin_redirect_and_redirect_limit() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        for _ in 0..4 {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            let mut byte = [0; 1];
            while !request.ends_with(b"\r\n\r\n") {
                stream.read_exact(&mut byte).await.unwrap();
                request.push(byte[0]);
            }
            stream.write_all(b"HTTP/1.1 302 Found\r\nLocation: /again\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await.unwrap();
        }
    });
    assert_eq!(
        http()
            .request(HttpRequest::get(url))
            .await
            .err()
            .unwrap()
            .kind,
        ProviderErrorKind::InvalidConfig
    );
    task.await.unwrap();
}

#[tokio::test]
async fn status_errors_drop_raw_body_and_obey_retry_after() {
    let body = "private transcript test-key-never-log";
    let (url, task) = serve(format!(
        "HTTP/1.1 429 Too Many Requests\r\nRetry-After: 2\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    ))
    .await;
    let error = http().request(HttpRequest::get(url)).await.err().unwrap();
    assert_eq!(
        error.kind,
        ProviderErrorKind::RateLimited {
            retry_after_ms: Some(2000)
        }
    );
    assert!(error.retryable);
    assert!(!error.message.contains(body));
    assert!(!format!("{error:?} {error}").contains("test-key"));
    task.await.unwrap();
}

#[tokio::test]
async fn response_limits_cover_declared_and_chunked_bodies() {
    let (url, task) = serve(format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n",
        MAX_RESPONSE_BYTES + 1
    ))
    .await;
    assert_eq!(
        http()
            .request(HttpRequest::get(url))
            .await
            .err()
            .unwrap()
            .kind,
        ProviderErrorKind::InvalidConfig
    );
    task.await.unwrap();
    let body = "x".repeat(MAX_RESPONSE_BYTES + 1);
    let (url, task) = serve(format!(
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{body}\r\n0\r\n\r\n",
        body.len()
    ))
    .await;
    assert_eq!(
        http()
            .request(HttpRequest::get(url))
            .await
            .err()
            .unwrap()
            .kind,
        ProviderErrorKind::InvalidConfig
    );
    task.await.unwrap();
}

#[tokio::test]
async fn adapter_can_lower_timeout() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut req = HttpRequest::get(format!("http://{}", listener.local_addr().unwrap()));
    req.timeout = Duration::from_millis(20);
    assert_eq!(
        http().request(req).await.err().unwrap().kind,
        ProviderErrorKind::Timeout
    );
}

#[test]
fn redaction_covers_headers_query_known_secrets_and_utf8_truncation() {
    let http = http();
    let text = "test-key-never-log Authorization: Bearer hidden\nx-api-key=unknown\nhttps://host/?access_token=unknown&api_key=unknown&key=unknown&token=unknown\nOcp-Apim-Subscription-Key: azure\nxi-api-key: eleven";
    let sanitized = http.redact_error(ProviderError::new(ProviderErrorKind::Provider, false, text));
    for forbidden in ["test-key-never-log", "hidden", "unknown", "azure", "eleven"] {
        assert!(!sanitized.message.contains(forbidden), "{forbidden}");
    }
    let redacted = http.redact(&"ệ".repeat(300));
    assert!(redacted.len() <= 512);
}

#[tokio::test]
async fn websocket_uses_same_auth_transport_and_message_limit() {
    assert_websocket_frame_limit(MAX_WS_MESSAGE_BYTES + 1).await;
}

#[tokio::test]
async fn websocket_rejection_releases_backpressured_fixture() {
    assert_websocket_frame_limit(MAX_WS_MESSAGE_BYTES * 8).await;
}

async fn assert_websocket_frame_limit(inbound_bytes: usize) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_hdr_async(
            stream,
            |req: &tungstenite::handshake::server::Request, res| {
                assert_eq!(req.headers()["authorization"], "Bearer test-key-never-log");
                Ok(res)
            },
        )
        .await
        .unwrap();
        let message = ws.next().await.unwrap().unwrap();
        assert!(message.to_text().unwrap().contains("test-key-never-log"));
        ws.send(tungstenite::Message::Text("ok".into()))
            .await
            .unwrap();
        // The large-frame case exceeds socket buffers too, so backpressure
        // cannot hide a teardown deadlock. The client rejects the header
        // without draining this body.
        let result = ws
            .send(tungstenite::Message::Text("x".repeat(inbound_bytes).into()))
            .await;
        if let Err(error) = result {
            assert!(
                matches!(error, tungstenite::Error::Io(ref io) if matches!(
                    io.kind(),
                    ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted | ErrorKind::BrokenPipe
                )),
                "unexpected oversized-frame fixture error: {error}"
            );
        }
    });
    let http = http();
    let mut req = WsRequest::new(format!("ws://{addr}"));
    req.headers
        .push(("Authorization".into(), secret_value(&http)));
    let mut ws = http.websocket(req).await.unwrap();
    assert!(
        ws.send(WsMessage::Text("x".repeat(MAX_WS_MESSAGE_BYTES + 1)))
            .await
            .is_err()
    );
    ws.send_secret_json(
        serde_json::json!({"api_key":""}),
        &[("/api_key".into(), http.secret("api_key"))],
    )
    .await
    .unwrap();
    assert!(matches!(ws.next().await, Some(Ok(WsMessage::Text(text))) if text == "ok"));
    assert!(matches!(ws.next().await, Some(Err(_))));
    // Release the rejected connection before joining a potentially blocked
    // server writer. Keeping it alive leaves both sides waiting on macOS.
    drop(ws);
    tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .expect("oversized-frame fixture must finish after client rejection")
        .unwrap();
}
