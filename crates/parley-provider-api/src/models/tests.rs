use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    sync::Notify,
};

const URL: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/0123456789abcdef0123456789abcdef01234567/ggml-tiny.bin";
fn spec(body: &[u8]) -> &'static ModelSpec {
    Box::leak(Box::new(ModelSpec {
        id: "tiny",
        url: URL,
        size: body.len() as u64,
        sha256: Sha256::digest(body).into(),
    }))
}
struct Fixture {
    root: PathBuf,
    store: ModelStore,
}
impl Fixture {
    fn new() -> Self {
        let root = std::env::current_dir()
            .unwrap()
            .join("output")
            .join(uuid::Uuid::new_v4().to_string());
        let store = ModelStore::new(&root)
            .unwrap()
            .for_adapter("whisper-local")
            .unwrap();
        store.initialize_directory().unwrap();
        Self { root, store }
    }
    fn endpoint(&mut self, url: Url) {
        Arc::get_mut(&mut self.store.shared).unwrap().endpoint = Some(url);
    }
    fn parts(&self) -> usize {
        std::fs::read_dir(self.store.directory())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".part"))
            .count()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}
#[test]
fn policy_constants_and_urls() {
    assert_eq!(MAX_MODEL_BYTES, 2_147_483_648);
    assert_eq!(
        MODEL_SOURCES,
        &[ModelSource {
            host: "huggingface.co",
            repo: "ggerganov/whisper.cpp"
        }]
    );
    assert!(initial_url(URL).is_ok());
    let sha = "0123456789abcdef0123456789abcdef01234567";
    for raw in [
        URL.replace("ggerganov", "evil"),
        URL.replace(sha, "main"),
        URL.replace(sha, &sha[..39]),
        URL.replace(sha, &format!("{sha}0")),
        URL.replace(sha, &sha.to_uppercase()),
        URL.replace("ggml-tiny.bin", "../x.bin"),
        URL.replace("ggml-tiny.bin", "%2e.bin"),
        URL.replace("ggml-tiny.bin", "%2f.bin"),
        URL.replace("ggml-tiny.bin", "/x.bin"),
        URL.replace("ggml-tiny.bin", "sub/x.bin"),
        format!("{URL}?key=x"),
        format!("{URL}#x"),
        URL.replace("huggingface.co", "huggingface.co:443"),
        URL.replace("https:", "http:"),
        URL.replace("huggingface.co", "user@huggingface.co"),
        URL.replace("ggml-tiny.bin", "x..bin"),
    ] {
        assert!(initial_url(&raw).is_err(), "{raw}");
    }
    let good = spec(b"test");
    for id in ["", "../tiny", "A", "a/b", "a..b", ".a"] {
        assert!(ModelSpec { id, ..*good }.validate().is_err());
    }
    for size in [0, MAX_MODEL_BYTES + 1] {
        assert!(ModelSpec { size, ..*good }.validate().is_err());
    }
}
#[test]
fn redirect_hosts() {
    // HF.CO is case insensitive but its apex is intentionally excluded.
    for raw in [
        "https://CDN.HF.CO/file?sig=x",
        "https://huggingface.co/file",
        "https://cdn.huggingface.co/file",
    ] {
        assert!(redirect_url(&Url::parse(raw).unwrap()).is_ok());
    }
    for host in [
        "HF.CO",
        "huggingface.co.",
        "evilhf.co",
        "hf.co.evil.com",
        "hf.co",
        "xn--hf-9ja.co",
        "xn--evil.hf.co",
        "127.0.0.1",
        "[::1]",
    ] {
        assert!(
            redirect_url(&Url::parse(&format!("https://{host}/file")).unwrap()).is_err(),
            "{host}"
        );
    }
    for raw in [
        "http://cdn.hf.co/a",
        "https://cdn.hf.co:444/a",
        "https://user@cdn.hf.co/a",
        "https://cdn.hf.co/a#x",
    ] {
        assert!(redirect_url(&Url::parse(raw).unwrap()).is_err());
    }
}
async fn server(response: &'static str) -> (Url, Arc<AtomicUsize>, JoinHandle<()>) {
    // This fixture serves exactly one response per socket. Advertise closure
    // so redirect tests cannot race reqwest's keep-alive connection reuse.
    let response = if response.to_ascii_lowercase().contains("connection: close") {
        response.to_owned()
    } else {
        response.replacen("\r\n\r\n", "\r\nConnection: close\r\n\r\n", 1)
    };
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = Url::parse(&format!("http://{}/model", listener.local_addr().unwrap())).unwrap();
    let count = Arc::new(AtomicUsize::new(0));
    let counted = count.clone();
    let task = tokio::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            counted.fetch_add(1, Ordering::SeqCst);
            let mut req = [0; 2048];
            let n = socket.read(&mut req).await.unwrap();
            let req = String::from_utf8_lossy(&req[..n]).to_lowercase();
            assert!(req.contains("accept-encoding: identity"));
            for header in ["authorization:", "cookie:", "referer:"] {
                assert!(!req.contains(header));
            }
            let _ = socket.write_all(response.as_bytes()).await;
        }
    });
    (url, count, task)
}
async fn settled(store: &ModelStore, spec: &'static ModelSpec) -> ModelState {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let state = store.state(spec);
            if !matches!(state, ModelState::Downloading { .. }) {
                break state;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap()
}
#[tokio::test]
async fn rejected_downloads_never_publish_or_leave_parts() {
    for response in [
        "HTTP/1.1 302 Found\r\nLocation: https://evil.com/x\r\nContent-Length: 0\r\n\r\n",
        "HTTP/1.1 302 Found\r\nLocation: http://cdn.hf.co/x\r\nContent-Length: 0\r\n\r\n",
        "HTTP/1.1 302 Found\r\nLocation: /again\r\nContent-Length: 0\r\n\r\n",
        "HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello",
        "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\nhello",
        "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\nhi",
        "HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\nevil",
        "HTTP/1.1 500 Error\r\nContent-Length: 0\r\n\r\n",
    ] {
        let (url, count, server) = server(response).await;
        let mut f = Fixture::new();
        f.endpoint(url);
        let spec = spec(b"test");
        f.store.ensure(spec).unwrap();
        assert!(matches!(
            settled(&f.store, spec).await,
            ModelState::Failed { .. }
        ));
        assert_eq!(f.parts(), 0);
        assert!(!f.store.path(spec).exists());
        if response.contains("/again") {
            assert_eq!(count.load(Ordering::SeqCst), 6);
        }
        f.store.cancel_all().await.unwrap();
        server.abort();
        let _ = server.await;
    }
}
#[tokio::test]
async fn single_flight_survives_caller_and_publishes_atomically() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = Url::parse(&format!("http://{}/model", listener.local_addr().unwrap())).unwrap();
    let started = Arc::new(Notify::new());
    let finish = Arc::new(Notify::new());
    let (sent, release) = (started.clone(), finish.clone());
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut req = [0; 2048];
        assert!(socket.read(&mut req).await.unwrap() > 0);
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nte")
            .await
            .unwrap();
        sent.notify_one();
        release.notified().await;
        socket.write_all(b"st").await.unwrap();
        assert!(
            tokio::time::timeout(Duration::from_millis(100), listener.accept())
                .await
                .is_err()
        );
    });
    let mut f = Fixture::new();
    f.endpoint(url);
    let spec = spec(b"test");
    std::fs::write(f.store.directory().join("tiny.stale.part"), b"old").unwrap();
    let caller = f.store.clone();
    let future = async { caller.ensure(spec) };
    assert!(matches!(
        future.await.unwrap(),
        ModelState::Downloading { .. }
    ));
    // The caller future completed; its provider-owned store clone is dropped.
    drop(caller);
    let caller = f.store.clone();
    assert!(matches!(
        caller.ensure(spec).unwrap(),
        ModelState::Downloading { .. }
    ));
    assert!(matches!(
        f.store.ensure(spec).unwrap(),
        ModelState::Downloading { .. }
    ));
    drop(caller);
    started.notified().await;
    assert!(!f.store.path(spec).exists());
    // Wait for the first chunk to be written before releasing the second.
    while !matches!(
        f.store.state(spec),
        ModelState::Downloading { bytes_done: 2, .. }
    ) {
        tokio::task::yield_now().await;
    }
    assert_eq!(f.parts(), 1);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let part = std::fs::read_dir(f.store.directory())
            .unwrap()
            .flatten()
            .find(|e| e.file_name().to_string_lossy().ends_with(".part"))
            .unwrap();
        assert_eq!(part.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    }
    finish.notify_one();
    assert_eq!(settled(&f.store, spec).await, ModelState::Ready);
    assert_eq!(
        std::fs::read(f.store.open(spec).await.unwrap().path()).unwrap(),
        b"test"
    );
    assert_eq!(f.parts(), 0);
    std::fs::write(f.store.path(spec), b"evil").unwrap();
    assert_eq!(
        f.store.open(spec).await.err().unwrap().code(),
        "PROVIDER_CONFIG_INVALID"
    );
    assert!(!f.store.path(spec).exists());
    f.store.cancel_all().await.unwrap();
    server.await.unwrap();
}
#[tokio::test]
async fn explicit_cancel_joins_and_removes_part() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = Url::parse(&format!("http://{}/model", listener.local_addr().unwrap())).unwrap();
    let hold = Arc::new(Notify::new());
    let release = hold.clone();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut req = [0; 2048];
        assert!(socket.read(&mut req).await.unwrap() > 0);
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nte")
            .await
            .unwrap();
        release.notified().await;
    });
    let mut f = Fixture::new();
    f.endpoint(url);
    let spec = spec(b"test");
    f.store.ensure(spec).unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while !matches!(
            f.store.state(spec),
            ModelState::Downloading { bytes_done: 2, .. }
        ) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(f.parts(), 1);
    f.store.cancel_all().await.unwrap();
    assert_eq!(f.parts(), 0);
    assert!(!f.store.path(spec).exists());
    assert!(f.store.ensure(spec).is_err());
    hold.notify_one();
    server.await.unwrap();
}
#[tokio::test]
async fn stall_and_cooldown_use_monotonic_time() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = Url::parse(&format!("http://{}/model", listener.local_addr().unwrap())).unwrap();
    let hold = Arc::new(Notify::new());
    let release = hold.clone();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut req = [0; 2048];
        assert!(socket.read(&mut req).await.unwrap() > 0);
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nte")
            .await
            .unwrap();
        release.notified().await;
    });
    let mut f = Fixture::new();
    f.endpoint(url);
    let spec = spec(b"test");
    f.store.ensure(spec).unwrap();
    while !matches!(
        f.store.state(spec),
        ModelState::Downloading { bytes_done: 2, .. }
    ) {
        tokio::task::yield_now().await;
    }
    tokio::time::pause();
    tokio::time::advance(STALL + Duration::from_secs(1)).await;
    let state = settled(&f.store, spec).await;
    assert_eq!(
        state,
        ModelState::Failed {
            code: "PROVIDER_TIMEOUT"
        }
    );
    assert_eq!(f.parts(), 0);
    assert_eq!(f.store.ensure(spec).unwrap(), state);
    tokio::time::advance(COOLDOWN).await;
    assert!(matches!(
        f.store.ensure(spec).unwrap(),
        ModelState::Downloading { .. }
    ));
    f.store.cancel_all().await.unwrap();
    hold.notify_one();
    server.await.unwrap();
}
#[tokio::test]
async fn invalid_spec_has_no_io_and_delete_failure_still_denies_load() {
    let f = Fixture::new();
    let invalid_spec = Box::leak(Box::new(ModelSpec {
        id: "../escape",
        ..*spec(b"test")
    }));
    assert!(f.store.ensure(invalid_spec).is_err());
    assert!(f.store.open(invalid_spec).await.is_err());
    let good = spec(b"test");
    // A directory at the destination fails both verification and remove_file,
    // deterministically on all OS, including privileged CI users (L1).
    std::fs::create_dir(f.store.path(good)).unwrap();
    assert_eq!(
        f.store.open(good).await.err().unwrap().code(),
        "PROVIDER_CONFIG_INVALID"
    );
    assert!(f.store.path(good).is_dir());
}
#[cfg(unix)]
#[test]
fn existing_directory_permissions_are_tightened() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    let dir = f.store.directory();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    private_directory(&dir).unwrap();
    assert_eq!(
        std::fs::metadata(dir).unwrap().permissions().mode() & 0o777,
        0o700
    );
}

#[tokio::test]
async fn verified_cache_needs_no_socket_and_namespaces_do_not_alias() {
    let f = Fixture::new();
    let spec = spec(b"test");
    std::fs::write(f.store.path(spec), b"test").unwrap();
    f.store.ensure(spec).unwrap();
    assert_eq!(settled(&f.store, spec).await, ModelState::Ready);
    let other = f.store.for_adapter("another-adapter").unwrap();
    assert!(other.open(spec).await.is_err());
    let changed = Box::leak(Box::new(ModelSpec { size: 5, ..*spec }));
    assert_eq!(
        f.store.ensure(changed).unwrap_err().code(),
        "PROVIDER_CONFIG_INVALID"
    );
    f.store.cancel_all().await.unwrap();
}

#[tokio::test]
async fn oversize_body_is_rejected_before_eof() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = Url::parse(&format!("http://{}/model", listener.local_addr().unwrap())).unwrap();
    let release = Arc::new(Notify::new());
    let hold = release.clone();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut req = [0; 2048];
        assert!(socket.read(&mut req).await.unwrap() > 0);
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n")
            .await
            .unwrap();
        // No terminal chunk: the store must fail before EOF/stall.
        hold.notified().await;
    });
    let mut f = Fixture::new();
    f.endpoint(url);
    let spec = spec(b"test");
    f.store.ensure(spec).unwrap();
    assert_eq!(
        settled(&f.store, spec).await,
        ModelState::Failed {
            code: "PROVIDER_CONFIG_INVALID"
        }
    );
    assert_eq!(f.parts(), 0);
    assert!(!f.store.path(spec).exists());
    f.store.cancel_all().await.unwrap();
    release.notify_one();
    server.await.unwrap();
}

#[cfg(windows)]
#[tokio::test]
async fn locked_corrupt_file_is_never_returned_for_load() {
    use std::os::windows::fs::OpenOptionsExt;
    let f = Fixture::new();
    let spec = spec(b"test");
    std::fs::write(f.store.path(spec), b"evil").unwrap();
    let reader = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(f.store.path(spec))
        .unwrap();
    assert_eq!(
        f.store.open(spec).await.err().unwrap().code(),
        "PROVIDER_CONFIG_INVALID"
    );
    assert!(f.store.path(spec).exists()); // deletion really failed while locked
    drop(reader);
}

#[tokio::test]
async fn failed_attempts_are_shared_until_cooldown_expires() {
    let (url, count, server) =
        server("HTTP/1.1 503 Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
    let mut f = Fixture::new();
    f.endpoint(url);
    let spec = spec(b"test");
    f.store.ensure(spec).unwrap();
    let failed = settled(&f.store, spec).await;
    assert_eq!(
        failed,
        ModelState::Failed {
            code: "PROVIDER_ERROR"
        }
    );
    tokio::time::pause();
    for _ in 0..4 {
        assert_eq!(f.store.ensure(spec).unwrap(), failed);
    }
    assert_eq!(count.load(Ordering::SeqCst), 1);
    tokio::time::advance(Duration::from_secs(29)).await;
    assert_eq!(f.store.ensure(spec).unwrap(), failed);
    tokio::time::advance(Duration::from_secs(1)).await;
    f.store.ensure(spec).unwrap();
    // Resume real time for loopback IO; the retry was already admitted.
    tokio::time::resume();
    assert_eq!(settled(&f.store, spec).await, failed);
    assert_eq!(count.load(Ordering::SeqCst), 2);
    f.store.cancel_all().await.unwrap();
    server.abort();
    let _ = server.await;
}

#[tokio::test]
async fn construction_scoping_and_state_are_lazy_until_first_model_use() {
    let root = std::env::current_dir()
        .unwrap()
        .join("output")
        .join(uuid::Uuid::new_v4().to_string());
    let manager = ModelStore::new(&root).unwrap();
    let store = manager.for_adapter("whisper-local").unwrap();
    let spec = spec(b"test");
    assert_eq!(store.state(spec), ModelState::Absent);
    assert!(!root.exists());
    assert_eq!(
        store.open(spec).await.err().unwrap().code(),
        "PROVIDER_CONFIG_INVALID"
    );
    assert!(store.directory().is_dir());
    let cloud = manager.for_adapter("cloud-provider").unwrap();
    assert_eq!(cloud.state(spec), ModelState::Absent);
    assert!(!root.join("cloud-provider").exists());
    std::fs::remove_dir_all(root).unwrap();
}

#[cfg(windows)]
#[test]
fn native_acl_is_protected_and_grants_only_current_user() {
    let f = Fixture::new();
    windows_acl::assert_private(&f.root);
    windows_acl::assert_private(&f.store.directory());
    // Reapplying to an existing namespace preserves the same private DACL.
    f.store.initialize_directory().unwrap();
    windows_acl::assert_private(&f.store.directory());
}
