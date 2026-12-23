use super::*;
#[path = "test_ws.rs"]
mod fixture;
use std::time::Duration;
fn adapter(endpoint: String) -> Box<dyn SttProvider> {
    let descriptor = inventory::iter::<ProviderDescriptor>
        .into_iter()
        .find(|d| d.id == "azure-speech")
        .unwrap();
    let ProviderInstance::Stt(adapter) = (descriptor.factory)(ProviderInit {
            models: parley_provider_api::ModelStore::new(std::env::current_dir().unwrap().join("output").join(format!("models-{}", uuid::Uuid::new_v4()))).unwrap().for_adapter("test").unwrap(),
        config: json!({"endpoint":endpoint,"language":"vi-VN"}),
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
        source: AudioSource::Mic,
        sample_rate_hz: 16000,
        language_hints: vec![LanguageTag::parse("en").unwrap()],
        vocabulary: vec![],
    }
}
async fn event(stream: &mut dyn SttStream) -> Option<Result<SttEvent, ProviderError>> {
    tokio::time::timeout(Duration::from_secs(5), stream.next_event())
        .await
        .expect("Azure event deadline")
}
#[test]
fn ac12_second_cloud_stt_supports_streaming() {
    let provider = adapter("https://eastus.stt.speech.microsoft.com/speech/recognition/conversation/cognitiveservices/v1".into());
    assert!(
        matches!(provider.capabilities().mode, SttMode::Streaming),
        "AC12 requires two cloud streaming STT providers; Azure must not be segmented REST"
    );
    assert!(provider.capabilities().partials);
}
#[tokio::test]
async fn partial_and_final_arrive_before_eof_with_matching_ids_and_service_timestamps() {
    let (endpoint, server) = fixture::server().await;
    let task = tokio::spawn(async move {
        let mut socket = server.accept().await;
        assert!(
            socket
                .headers
                .starts_with("get /?language=en-us&format=simple ")
        );
        assert!(
            socket
                .headers
                .contains("ocp-apim-subscription-key: test-key-marker")
        );
        assert!(!socket.headers.lines().next().unwrap().contains("test-key"));
        let id = socket.begin().await;
        let (kind, bytes) = socket.receive().await.unwrap();
        assert_eq!(kind, 2);
        let (request, pcm) = fixture::binary(&bytes);
        assert_eq!(request, id);
        assert_eq!(pcm.len(), 640);
        assert!(
            pcm.as_chunks::<2>()
                .0
                .iter()
                .all(|sample| *sample == [0, 64])
        );
        socket.send(9, b"ping").await;
        let (kind, pong) = socket.receive().await.unwrap();
        assert_eq!((kind, pong), (10, b"ping".to_vec()));
        socket
            .event(
                "speech.hypothesis",
                &id,
                json!({"Text":"hel","Offset":0,"Duration":100000}),
            )
            .await;
        socket.event("speech.phrase",&id,json!({"RecognitionStatus":"Success","DisplayText":"hello","Offset":0,"Duration":200000})).await;
        // Client must be able to send more audio after both events, without EOF.
        let (_, bytes) = socket.receive().await.unwrap();
        assert_eq!(fixture::binary(&bytes).1.len(), 640);
        socket.eof(&id).await;
        socket.event("speech.phrase",&id,json!({"RecognitionStatus":"Success","DisplayText":"bye","Offset":200000,"Duration":200000})).await;
        socket.event("turn.end", &id, json!({})).await;
        let (kind, _) = socket.receive().await.unwrap();
        assert_eq!(kind, 8);
    });
    let mut stream = adapter(endpoint).open_stream(options()).await.unwrap();
    stream
        .send(AudioFrame::new([0.5; 320]).unwrap())
        .await
        .unwrap();
    assert!(
        matches!(event(stream.as_mut()).await,Some(Ok(SttEvent::Partial {utterance_id:0,text})) if text=="hel")
    );
    assert!(
        matches!(event(stream.as_mut()).await,Some(Ok(SttEvent::Final {utterance_id:0,start_ms:0,end_ms:20,text,..})) if text=="hello")
    );
    stream
        .send(AudioFrame::new([0.5; 320]).unwrap())
        .await
        .unwrap();
    stream.finish().await.unwrap();
    stream.finish().await.unwrap();
    assert!(
        stream
            .send(AudioFrame::new([0.; 320]).unwrap())
            .await
            .is_err()
    );
    assert!(
        matches!(event(stream.as_mut()).await,Some(Ok(SttEvent::Final {utterance_id:1,start_ms:20,end_ms:40,text,..})) if text=="bye")
    );
    assert!(event(stream.as_mut()).await.is_none());
    stream.close().await.unwrap();
    task.await.unwrap();
}
#[tokio::test]
async fn turn_transition_replays_only_unacknowledged_audio_and_keeps_clock_and_ids() {
    let (endpoint, server) = fixture::server().await;
    let task = tokio::spawn(async move {
        let mut socket = server.accept().await;
        let id = socket.begin().await;
        for _ in 0..2 {
            let (_, frame) = socket.receive().await.unwrap();
            assert_eq!(fixture::binary(&frame).1.len(), 640);
        }
        socket.event("speech.phrase",&id,json!({"RecognitionStatus":"Success","DisplayText":"one","Offset":0,"Duration":200000})).await;
        socket.event("turn.end", &id, json!({})).await;
        let next = socket.wave().await;
        assert_ne!(next, id);
        let (_, replay) = socket.receive().await.unwrap();
        assert_eq!(fixture::binary(&replay).0, next);
        assert_eq!(fixture::binary(&replay).1.len(), 640);
        socket
            .event(
                "speech.hypothesis",
                &next,
                json!({"Text":"tw","Offset":0,"Duration":100000}),
            )
            .await;
        socket.event("speech.phrase",&next,json!({"RecognitionStatus":"Success","DisplayText":"two","Offset":0,"Duration":200000})).await;
        socket.eof(&next).await;
        socket.event("turn.end", &next, json!({})).await;
    });
    let mut stream = adapter(endpoint).open_stream(options()).await.unwrap();
    for _ in 0..2 {
        stream
            .send(AudioFrame::new([0.5; 320]).unwrap())
            .await
            .unwrap();
    }
    assert!(matches!(
        event(stream.as_mut()).await,
        Some(Ok(SttEvent::Final {
            utterance_id: 0,
            end_ms: 20,
            ..
        }))
    ));
    assert!(matches!(
        event(stream.as_mut()).await,
        Some(Ok(SttEvent::Partial {
            utterance_id: 1,
            ..
        }))
    ));
    assert!(matches!(
        event(stream.as_mut()).await,
        Some(Ok(SttEvent::Final {
            utterance_id: 1,
            start_ms: 20,
            end_ms: 40,
            ..
        }))
    ));
    stream.finish().await.unwrap();
    assert!(event(stream.as_mut()).await.is_none());
    task.await.unwrap();
}
#[tokio::test]
async fn hints_without_a_region_fall_back_to_configured_locale() {
    for (hint, expected) in [
        ("ja", "vi-vn"),
        ("fr", "vi-vn"),
        ("zh-Hans", "vi-vn"),
        ("fr-x-ab", "vi-vn"),
        ("ja-JP", "ja-jp"),
        ("zh-Hant-TW", "zh-hant-tw"),
        ("es-419", "es-419"),
    ] {
        let (endpoint, server) = fixture::server().await;
        let task = tokio::spawn(async move {
            let mut socket = server.accept().await;
            assert!(socket.headers.contains(&format!("language={expected}&")));
            let id = socket.begin().await;
            socket.eof(&id).await;
            socket.event("turn.end", &id, json!({})).await;
        });
        let mut opts = options();
        opts.language_hints = vec![LanguageTag::parse(hint).unwrap()];
        let mut stream = adapter(endpoint).open_stream(opts).await.unwrap();
        stream.finish().await.unwrap();
        assert!(event(stream.as_mut()).await.is_none());
        task.await.unwrap();
    }
}
#[tokio::test]
async fn bilingual_meeting_options_use_configured_locale() {
    let (endpoint, server) = fixture::server().await;
    let task = tokio::spawn(async move {
        let mut socket = server.accept().await;
        assert!(socket.headers.contains("language=vi-vn&"));
        let id = socket.begin().await;
        socket.eof(&id).await;
        socket.event("turn.end", &id, json!({})).await;
    });
    let mut opts = options();
    opts.language_hints.push(LanguageTag::parse("vi").unwrap());
    let mut stream = adapter(endpoint).open_stream(opts).await.unwrap();
    stream.finish().await.unwrap();
    assert!(event(stream.as_mut()).await.is_none());
    task.await.unwrap();
}
#[tokio::test]
async fn health_and_no_match_use_configured_language_without_fabricating_text() {
    let (endpoint, server) = fixture::server().await;
    let task = tokio::spawn(async move {
        let mut socket = server.accept().await;
        assert!(socket.headers.contains("language=vi-vn&"));
        let id = socket.begin().await;
        for _ in 0..5 {
            let (kind, frame) = socket.receive().await.unwrap();
            assert_eq!(kind, 2);
            let (request, pcm) = fixture::binary(&frame);
            assert_eq!(request, id);
            assert_eq!(pcm, &[0; 640]);
        }
        socket.eof(&id).await;
        socket
            .event(
                "speech.phrase",
                &id,
                json!({"RecognitionStatus":"NoMatch","Offset":0,"Duration":0}),
            )
            .await;
        socket.event("turn.end", &id, json!({})).await;
    });
    adapter(endpoint).health_check().await.unwrap();
    task.await.unwrap();
}
#[tokio::test]
async fn provider_errors_propagate_once_and_never_echo_credentials_or_dialogue() {
    for (path, body) in [
        (
            "speech.error",
            json!({"message":"test-key-marker meeting-marker"}),
        ),
        (
            "speech.phrase",
            json!({"RecognitionStatus":"Error","DisplayText":"meeting-marker"}),
        ),
        ("speech.hypothesis", json!({"Text":"x".repeat(32769)})),
        (
            "speech.phrase",
            json!({"RecognitionStatus":"Success","DisplayText":"","Offset":0,"Duration":0}),
        ),
        (
            "speech.phrase",
            json!({"RecognitionStatus":"Success","DisplayText":"meeting-marker","Offset":u64::MAX,"Duration":u64::MAX}),
        ),
    ] {
        let (endpoint, server) = fixture::server().await;
        let task = tokio::spawn(async move {
            let mut socket = server.accept().await;
            let id = socket.begin().await;
            socket.event(path, &id, body).await;
        });
        let mut stream = adapter(endpoint).open_stream(options()).await.unwrap();
        let error = event(stream.as_mut()).await.unwrap().err().unwrap();
        assert_eq!(error.code(), "PROVIDER_ERROR");
        assert!(!error.message.contains("marker"));
        assert!(event(stream.as_mut()).await.is_none());
        task.await.unwrap();
    }
}
#[tokio::test]
async fn malformed_or_mismatched_messages_fail_closed() {
    for text in [
        "missing-headers meeting-marker",
        "Path:speech.hypothesis\r\nX-RequestId:wrong\r\n\r\n{}",
    ] {
        let (endpoint, server) = fixture::server().await;
        let task = tokio::spawn(async move {
            let mut socket = server.accept().await;
            socket.begin().await;
            socket.send(1, text.as_bytes()).await;
        });
        let mut stream = adapter(endpoint).open_stream(options()).await.unwrap();
        let error = event(stream.as_mut()).await.unwrap().err().unwrap();
        assert_eq!(error.code(), "PROVIDER_ERROR");
        assert!(!error.message.contains("marker"));
        task.await.unwrap();
    }
}
#[tokio::test]
async fn close_and_drop_cancel_in_flight_recognition() {
    for explicit_close in [true, false] {
        let (endpoint, server) = fixture::server().await;
        let (ready, waiting) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(async move {
            let mut socket = server.accept().await;
            socket.begin().await;
            ready.send(()).unwrap();
            assert!(socket.receive().await.is_none());
        });
        let stream = adapter(endpoint).open_stream(options()).await.unwrap();
        waiting.await.unwrap();
        if explicit_close {
            stream.close().await.unwrap();
        } else {
            drop(stream);
        }
        tokio::time::timeout(Duration::from_secs(5), task)
            .await
            .expect("recognition must be cancelled when its stream is closed or dropped")
            .unwrap();
    }
}
#[tokio::test]
async fn stalled_recognition_reports_queue_overflow_without_blocking() {
    let (endpoint, server) = fixture::server().await;
    let task = tokio::spawn(async move {
        let mut socket = server.accept().await;
        socket.begin().await;
        assert!(socket.receive().await.is_none());
    });
    let mut stream = adapter(endpoint).open_stream(options()).await.unwrap();
    for _ in 0..1500 {
        stream
            .send(AudioFrame::new([0.5; 320]).unwrap())
            .await
            .unwrap();
    }
    let error = tokio::time::timeout(
        Duration::from_secs(1),
        stream.send(AudioFrame::new([0.5; 320]).unwrap()),
    )
    .await
    .expect("full queue must not block capture")
    .err()
    .unwrap();
    assert_eq!(error.code(), "PROVIDER_NETWORK");
    assert!(error.retryable);
    assert!(stream.finish().await.is_err());
    stream.close().await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .unwrap()
        .unwrap();
}
#[tokio::test]
async fn invalid_audio_options_are_rejected_before_network() {
    let adapter = adapter("ws://127.0.0.1:1".into());
    let mut opts = options();
    opts.sample_rate_hz = 48000;
    assert!(adapter.open_stream(opts).await.is_err());
    let mut opts = options();
    opts.language_hints.extend([
        LanguageTag::parse("vi").unwrap(),
        LanguageTag::parse("fr").unwrap(),
    ]);
    assert!(adapter.open_stream(opts).await.is_err());
    let mut opts = options();
    opts.vocabulary.push("term".into());
    assert!(adapter.open_stream(opts).await.is_err());
}

#[tokio::test]
async fn unacknowledged_audio_is_bounded_when_service_never_acknowledges() {
    let (endpoint, server) = fixture::server().await;
    let (received, mut consumed) = tokio::sync::mpsc::channel(1);
    let task = tokio::spawn(async move {
        let mut socket = server.accept().await;
        socket.begin().await;
        for _ in 0..1500 {
            let (kind, frame) = socket.receive().await.unwrap();
            assert_eq!(kind, 2);
            assert_eq!(fixture::binary(&frame).1.len(), 640);
            received.send(()).await.unwrap();
        }
        assert!(socket.receive().await.is_none());
    });
    let mut stream = adapter(endpoint).open_stream(options()).await.unwrap();
    for _ in 0..1500 {
        stream
            .send(AudioFrame::new([0.5; 320]).unwrap())
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(5), consumed.recv())
            .await
            .unwrap()
            .unwrap();
    }
    stream
        .send(AudioFrame::new([0.5; 320]).unwrap())
        .await
        .unwrap();
    let error = event(stream.as_mut()).await.unwrap().err().unwrap();
    assert_eq!(error.code(), "PROVIDER_NETWORK");
    assert!(error.retryable);
    assert!(event(stream.as_mut()).await.is_none());
    task.await.unwrap();
}
#[test]
fn existing_https_profiles_use_wss_without_a_migration() {
    assert_eq!(
        websocket_endpoint("https://eastus.stt.speech.microsoft.com/path").unwrap(),
        "wss://eastus.stt.speech.microsoft.com/path"
    );
    for endpoint in [
        "file:///audio",
        "wss://example.com/path?query",
        "wss://example.com/path#fragment",
    ] {
        assert!(websocket_endpoint(endpoint).is_err());
    }
}
