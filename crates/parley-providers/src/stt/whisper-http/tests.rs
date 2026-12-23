use super::*;

#[test]
fn descriptor_marks_arbitrary_server_endpoints_as_cloud() {
    let descriptor = inventory::iter::<ProviderDescriptor>
        .into_iter()
        .find(|descriptor| descriptor.id == "whisper-http")
        .unwrap();
    assert!(matches!(descriptor.locality, Locality::Cloud));
}

#[tokio::test]
async fn bilingual_meeting_options_use_server_autodetection() {
    let (endpoint, server) = fixture::server(200, json!({"text":"xin chào"}).to_string()).await;
    let mut opts = options();
    opts.language_hints.push(LanguageTag::parse("en").unwrap());
    let mut stream = adapter(endpoint, "faster_whisper", false)
        .open_stream(opts)
        .await
        .unwrap();
    stream
        .send(AudioFrame::new([0.5; 320]).unwrap())
        .await
        .unwrap();
    stream.finish().await.unwrap();
    assert!(
        matches!(stream.next_event().await,Some(Ok(SttEvent::Final {text,..})) if text=="xin chào")
    );
    assert!(stream.next_event().await.is_none());
    assert!(!String::from_utf8_lossy(&server.await.unwrap().body).contains("name=\"language\""));
}
#[path = "test_http.rs"]
mod fixture;
fn adapter(endpoint: String, backend: &str, auth: bool) -> Box<dyn SttProvider> {
    let descriptor = inventory::iter::<ProviderDescriptor>
        .into_iter()
        .find(|d| d.id == "whisper-http")
        .unwrap();
    let ProviderInstance::Stt(adapter) = (descriptor.factory)(ProviderInit {
            models: parley_provider_api::ModelStore::new(std::env::current_dir().unwrap().join("output").join(format!("models-{}", uuid::Uuid::new_v4()))).unwrap().for_adapter("test").unwrap(),
        config: json!({"endpoint":endpoint,"backend":backend,"model":"small","use_api_key":auth}),
        http: fixture::http(),
        secrets: SecretMap::default(),
    })
    .unwrap() else {
        panic!("kind")
    };
    adapter
}
fn options() -> SttStreamOptions {
    SttStreamOptions {
        source: AudioSource::Remote,
        sample_rate_hz: 16000,
        language_hints: vec![LanguageTag::parse("vi-VN").unwrap()],
        vocabulary: vec![],
    }
}
#[tokio::test]
async fn both_registered_backends_send_multipart_wav_and_drain_final_events() {
    for (backend, path) in [
        ("whisper_cpp", "/inference"),
        ("faster_whisper", "/v1/audio/transcriptions"),
    ] {
        let (endpoint, server) = fixture::server(200, json!({"text":"xin chào"}).to_string()).await;
        let adapter = adapter(endpoint, backend, true);
        assert!(matches!(adapter.capabilities().mode, SttMode::Segmented));
        assert!(!adapter.capabilities().partials);
        let mut stream = adapter.open_stream(options()).await.unwrap();
        stream
            .send(AudioFrame::new([0.5; 320]).unwrap())
            .await
            .unwrap();
        stream.finish().await.unwrap();
        assert!(
            matches!(stream.next_event().await,Some(Ok(SttEvent::Final {utterance_id:0,text,start_ms:0,end_ms:20,..})) if text=="xin chào")
        );
        assert!(stream.next_event().await.is_none());
        stream.close().await.unwrap();
        let captured = server.await.unwrap();
        assert!(captured.headers.starts_with(&format!("post {path} ")));
        assert!(
            captured
                .headers
                .contains("authorization: bearer test-key-marker")
        );
        assert!(
            captured
                .headers
                .contains("content-type: multipart/form-data; boundary=")
        );
        let text = String::from_utf8_lossy(&captured.body);
        assert!(text.contains("name=\"file\"; filename=\"audio.wav\""));
        assert!(text.contains("name=\"language\"\r\n\r\nvi\r\n"));
        assert_eq!(text.contains("name=\"model\""), backend == "faster_whisper");
        let wav_start = captured
            .body
            .windows(4)
            .position(|bytes| bytes == b"RIFF")
            .unwrap();
        assert_eq!(&captured.body[wav_start + 8..wav_start + 12], b"WAVE");
    }
}
#[tokio::test]
async fn optional_auth_is_absent_and_health_probes_inference() {
    let (endpoint, server) = fixture::server(200, json!({"text":""}).to_string()).await;
    adapter(endpoint, "whisper_cpp", false)
        .health_check()
        .await
        .unwrap();
    let captured = server.await.unwrap();
    assert!(!captured.headers.contains("authorization"));
    assert!(String::from_utf8_lossy(&captured.body).contains("name=\"language\"\r\n\r\nauto\r\n"));
}
#[tokio::test]
async fn failures_are_classified_and_invalid_outputs_are_not_exposed() {
    for (status, body, code) in [
        (
            401,
            "test-key-marker meeting-marker".into(),
            "PROVIDER_AUTH",
        ),
        (
            429,
            "test-key-marker meeting-marker".into(),
            "PROVIDER_RATE_LIMITED",
        ),
        (
            500,
            "test-key-marker meeting-marker".into(),
            "PROVIDER_ERROR",
        ),
        (200, "bad-json meeting-marker".into(), "PROVIDER_ERROR"),
        (
            200,
            json!({"text":"x".repeat(32769)}).to_string(),
            "PROVIDER_ERROR",
        ),
        (
            200,
            json!({"error":"meeting-marker"}).to_string(),
            "PROVIDER_ERROR",
        ),
    ] {
        let (endpoint, server) = fixture::server(status, body).await;
        let mut stream = adapter(endpoint, "faster_whisper", false)
            .open_stream(options())
            .await
            .unwrap();
        stream
            .send(AudioFrame::new([0.5; 320]).unwrap())
            .await
            .unwrap();
        stream.finish().await.unwrap();
        let error = stream.next_event().await.unwrap().err().unwrap();
        assert_eq!(error.code(), code);
        assert!(!error.message.contains("marker"));
        assert!(stream.next_event().await.is_none());
        server.await.unwrap();
    }
}
#[tokio::test]
async fn insecure_lan_and_invalid_options_fail_closed() {
    let adapter = adapter("http://192.0.2.1:8080".into(), "faster_whisper", true);
    assert_eq!(
        adapter.health_check().await.err().unwrap().code(),
        "PROVIDER_CONFIG_INVALID"
    );
    let mut opts = options();
    opts.sample_rate_hz = 48000;
    assert!(adapter.open_stream(opts).await.is_err());
    let mut opts = options();
    opts.language_hints.extend([
        LanguageTag::parse("en").unwrap(),
        LanguageTag::parse("fr").unwrap(),
    ]);
    assert!(adapter.open_stream(opts).await.is_err());
}
#[test]
fn multipart_boundary_cannot_be_injected_by_fields_or_audio() {
    let audio = b"parley-whisper-boundary";
    let fields = [("model", "parley-whisper-boundaryx\r\ncontent".into())];
    let (header, body) = multipart(audio, &fields);
    assert!(header.ends_with("parley-whisper-boundaryxx"));
    assert!(body.ends_with(b"--parley-whisper-boundaryxx--\r\n"));
}
