use tokio::io::{AsyncReadExt, AsyncWriteExt};
pub struct Request {
    pub headers: String,
    pub body: Vec<u8>,
}
pub async fn server(status: u16, body: String) -> (String, tokio::task::JoinHandle<Request>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut bytes = Vec::new();
        let mut buffer = [0; 4096];
        let (end, length) = loop {
            let count = socket.read(&mut buffer).await.unwrap();
            assert!(count > 0);
            bytes.extend_from_slice(&buffer[..count]);
            if let Some(end) = bytes.windows(4).position(|part| part == b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&bytes[..end]).to_ascii_lowercase();
                let length = headers
                    .lines()
                    .find_map(|line| {
                        line.strip_prefix("content-length: ")
                            .and_then(|v| v.parse::<usize>().ok())
                    })
                    .unwrap_or(0);
                break (end + 4, length);
            }
        };
        while bytes.len() < end + length {
            let count = socket.read(&mut buffer).await.unwrap();
            assert!(count > 0);
            bytes.extend_from_slice(&buffer[..count]);
        }
        socket.write_all(format!("HTTP/1.1 {status} Test\r\nContent-Length: {}\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{body}",body.len()).as_bytes()).await.unwrap();
        Request {
            headers: String::from_utf8(bytes[..end].to_vec())
                .unwrap()
                .to_ascii_lowercase(),
            body: bytes[end..end + length].to_vec(),
        }
    });
    (format!("http://{address}"), task)
}
pub fn http() -> parley_provider_api::ProviderHttp {
    let mut secrets = parley_provider_api::SecretMap::default();
    secrets.insert("api_key", zeroize::Zeroizing::new("test-key-marker".into()));
    parley_provider_api::ProviderHttp::new(secrets, false)
}
