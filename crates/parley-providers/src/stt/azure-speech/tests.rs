use super::*;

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
        let (endpoint, server) =
            fixture::server(200, json!({"RecognitionStatus":"NoMatch"}).to_string()).await;
        let mut opts = options();
        opts.language_hints = vec![LanguageTag::parse(hint).unwrap()];
        let mut stream = adapter(endpoint).open_stream(opts).await.unwrap();
        stream
            .send(AudioFrame::new([0.5; 320]).unwrap())
            .await
            .unwrap();
        stream.finish().await.unwrap();
        assert!(stream.next_event().await.is_none());
        assert!(
            server
                .await
                .unwrap()
                .headers
                .contains(&format!("language={expected}&")),
            "hint: {hint}"
        );
    }
}

#[tokio::test]
async fn bilingual_meeting_options_use_configured_locale() {
    let (endpoint, server) = fixture::server(
        200,
        json!({"RecognitionStatus":"Success","DisplayText":"xin chào"}).to_string(),
    )
    .await;
    let mut opts = options();
    opts.language_hints.push(LanguageTag::parse("vi").unwrap());
    let mut stream = adapter(endpoint).open_stream(opts).await.unwrap();
    stream
        .send(AudioFrame::new([0.5; 320]).unwrap())
        .await
        .unwrap();
    stream.finish().await.unwrap();
    assert!(
        matches!(stream.next_event().await,Some(Ok(SttEvent::Final {text,..})) if text=="xin chào")
    );
    assert!(stream.next_event().await.is_none());
    assert!(server.await.unwrap().headers.contains("language=vi-vn"));
}
#[path = "test_http.rs"]
mod fixture;
fn adapter(endpoint: String) -> Box<dyn SttProvider> {
    let descriptor = inventory::iter::<ProviderDescriptor>
        .into_iter()
        .find(|d| d.id == "azure-speech")
        .unwrap();
    let ProviderInstance::Stt(adapter) = (descriptor.factory)(ProviderInit {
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
#[tokio::test]
async fn registered_provider_sends_wav_and_drains_final_events_at_eof() {
    let (endpoint, server) = fixture::server(
        200,
        json!({"RecognitionStatus":"Success","DisplayText":"hello","Offset":0,"Duration":200000})
            .to_string(),
    )
    .await;
    let adapter = adapter(endpoint);
    assert!(matches!(adapter.capabilities().mode, SttMode::Segmented));
    assert!(!adapter.capabilities().partials);
    let mut stream = adapter.open_stream(options()).await.unwrap();
    stream
        .send(AudioFrame::new([0.5; 320]).unwrap())
        .await
        .unwrap();
    stream.finish().await.unwrap();
    assert!(
        matches!(stream.next_event().await,Some(Ok(SttEvent::Final {utterance_id:0,text,start_ms:0,end_ms:20,language:None,..})) if text=="hello")
    );
    assert!(stream.next_event().await.is_none());
    stream.close().await.unwrap();
    let captured = server.await.unwrap();
    assert!(
        captured
            .headers
            .starts_with("post /?language=en-us&format=simple ")
    );
    assert!(
        captured
            .headers
            .contains("ocp-apim-subscription-key: test-key-marker")
    );
    assert!(
        captured
            .headers
            .contains("content-type: audio/wav; codecs=audio/pcm; samplerate=16000")
    );
    assert_eq!(&captured.body[..4], b"RIFF");
    assert_eq!(captured.body.len(), 684);
}
#[tokio::test]
async fn health_and_no_match_use_configured_language_without_fabricating_text() {
    let (endpoint, server) =
        fixture::server(200, json!({"RecognitionStatus":"NoMatch"}).to_string()).await;
    adapter(endpoint).health_check().await.unwrap();
    assert!(server.await.unwrap().headers.contains("language=vi-vn"));
    for status in [
        "NoMatch",
        "InitialSilenceTimeout",
        "BabbleTimeout",
        "EndOfDictation",
    ] {
        let (endpoint, server) =
            fixture::server(200, json!({"RecognitionStatus":status}).to_string()).await;
        let mut stream = adapter(endpoint).open_stream(options()).await.unwrap();
        stream
            .send(AudioFrame::new([0.5; 320]).unwrap())
            .await
            .unwrap();
        stream.finish().await.unwrap();
        assert!(stream.next_event().await.is_none());
        server.await.unwrap();
    }
}
#[tokio::test]
async fn provider_errors_propagate_once_and_never_echo_credentials_or_dialogue() {
    for (status, body, code) in [
        (
            401,
            "test-key-marker meeting-marker".to_owned(),
            "PROVIDER_AUTH",
        ),
        (
            429,
            "test-key-marker meeting-marker".to_owned(),
            "PROVIDER_RATE_LIMITED",
        ),
        (
            500,
            "test-key-marker meeting-marker".to_owned(),
            "PROVIDER_ERROR",
        ),
        (
            200,
            json!({"RecognitionStatus":"Error","DisplayText":"meeting-marker"}).to_string(),
            "PROVIDER_ERROR",
        ),
        (200, "not-json meeting-marker".into(), "PROVIDER_ERROR"),
        (
            200,
            json!({"RecognitionStatus":"Success","DisplayText":""}).to_string(),
            "PROVIDER_ERROR",
        ),
    ] {
        let (endpoint, server) = fixture::server(status, body).await;
        let mut stream = adapter(endpoint).open_stream(options()).await.unwrap();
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
async fn invalid_audio_options_are_rejected_before_network() {
    let adapter = adapter("http://127.0.0.1:1".into());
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

#[test]
fn ac12_second_cloud_stt_supports_streaming() {
    let provider = adapter("https://eastus.stt.speech.microsoft.com/speech/recognition/conversation/cognitiveservices/v1".into());
    assert!(
        matches!(provider.capabilities().mode, SttMode::Streaming),
        "AC12 requires two cloud streaming STT providers; Azure must not be segmented REST"
    );
}
