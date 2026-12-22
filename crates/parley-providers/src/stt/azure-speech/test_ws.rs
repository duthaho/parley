//! Minimal RFC 6455 loopback fixture. Production only uses ProviderHttp.
use base64::{Engine, engine::general_purpose::STANDARD};
use sha1::{Digest, Sha1};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};

pub struct Server {
    listener: TcpListener,
}
pub struct Socket {
    pub stream: TcpStream,
    pub headers: String,
}
pub async fn server() -> (String, Server) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    (
        format!("ws://{}", listener.local_addr().unwrap()),
        Server { listener },
    )
}
impl Server {
    pub async fn accept(self) -> Socket {
        let (mut stream, _) = self.listener.accept().await.unwrap();
        let mut bytes = Vec::new();
        loop {
            bytes.push(stream.read_u8().await.unwrap());
            if bytes.ends_with(b"\r\n\r\n") {
                break;
            }
            assert!(bytes.len() < 16384);
        }
        let headers = String::from_utf8(bytes).unwrap();
        let key = headers
            .lines()
            .find_map(|line| {
                line.split_once(':')
                    .filter(|(name, _)| name.eq_ignore_ascii_case("Sec-WebSocket-Key"))
                    .map(|(_, value)| value.trim())
            })
            .unwrap();
        let accept = STANDARD.encode(Sha1::digest(
            format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes(),
        ));
        stream.write_all(format!("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n").as_bytes()).await.unwrap();
        Socket {
            stream,
            headers: headers.to_ascii_lowercase(),
        }
    }
}
impl Socket {
    pub async fn receive(&mut self) -> Option<(u8, Vec<u8>)> {
        let first = self.stream.read_u8().await.ok()?;
        let second = self.stream.read_u8().await.unwrap();
        assert_ne!(second & 128, 0, "client frames must be masked");
        assert_ne!(first & 128, 0);
        let len = match second & 127 {
            126 => self.stream.read_u16().await.unwrap() as u64,
            127 => self.stream.read_u64().await.unwrap(),
            value => value as u64,
        };
        assert!(len <= 1024 * 1024);
        let mut mask = [0; 4];
        self.stream.read_exact(&mut mask).await.unwrap();
        let mut bytes = vec![0; len as usize];
        self.stream.read_exact(&mut bytes).await.unwrap();
        for (i, byte) in bytes.iter_mut().enumerate() {
            *byte ^= mask[i % 4];
        }
        Some((first & 15, bytes))
    }
    pub async fn send(&mut self, opcode: u8, bytes: &[u8]) {
        let mut frame = vec![128 | opcode];
        if bytes.len() < 126 {
            frame.push(bytes.len() as u8);
        } else if bytes.len() <= 65535 {
            frame.push(126);
            frame.extend_from_slice(&(bytes.len() as u16).to_be_bytes());
        } else {
            frame.push(127);
            frame.extend_from_slice(&(bytes.len() as u64).to_be_bytes());
        }
        frame.extend_from_slice(bytes);
        self.stream.write_all(&frame).await.unwrap();
    }
    pub async fn event(&mut self, path: &str, id: &str, body: serde_json::Value) {
        self.send(
            1,
            format!(
                "Path:{path}\r\nX-RequestId:{id}\r\nContent-Type:application/json\r\n\r\n{body}"
            )
            .as_bytes(),
        )
        .await;
    }
    pub async fn begin(&mut self) -> String {
        let (kind, config) = self.receive().await.unwrap();
        assert_eq!(kind, 1);
        let config = String::from_utf8(config).unwrap();
        assert!(config.starts_with("Path:speech.config\r\n"));
        let body = config.split_once("\r\n\r\n").unwrap().1;
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(body).unwrap()["context"]["audio"]["source"]
                ["type"],
            "Stream"
        );
        self.wave().await
    }
    pub async fn wave(&mut self) -> String {
        let (kind, bytes) = self.receive().await.unwrap();
        assert_eq!(kind, 2);
        let (id, body) = binary(&bytes);
        assert_eq!(body.len(), 44);
        assert_eq!(&body[..8], b"RIFF\0\0\0\0");
        assert_eq!(&body[8..16], b"WAVEfmt ");
        assert_eq!(&body[24..28], &16000u32.to_le_bytes());
        assert_eq!(&body[40..], &[0, 0, 0, 0]);
        id
    }
    pub async fn eof(&mut self, id: &str) {
        let (kind, bytes) = self.receive().await.unwrap();
        assert_eq!(kind, 2);
        let (request, body) = binary(&bytes);
        assert_eq!(request, id);
        assert!(body.is_empty());
        let header = String::from_utf8_lossy(&bytes[2..]);
        assert!(!header.to_ascii_lowercase().contains("content-type"));
    }
}
pub fn binary(bytes: &[u8]) -> (String, &[u8]) {
    let len = u16::from_be_bytes(bytes[..2].try_into().unwrap()) as usize;
    let headers = std::str::from_utf8(&bytes[2..2 + len]).unwrap();
    assert!(headers.starts_with("Path:audio\r\n"));
    let id = headers
        .lines()
        .find_map(|line| line.strip_prefix("X-RequestId:"))
        .unwrap()
        .to_owned();
    assert_eq!(id.len(), 32);
    assert!(id.bytes().all(|byte| byte.is_ascii_hexdigit()));
    (id, &bytes[2 + len..])
}
pub fn http() -> parley_provider_api::ProviderHttp {
    let mut secrets = parley_provider_api::SecretMap::default();
    secrets.insert("api_key", zeroize::Zeroizing::new("test-key-marker".into()));
    parley_provider_api::ProviderHttp::new(secrets, false)
}
