use super::*;

#[test]
fn factory_rejects_endpoint_queries_and_fragments() {
    let descriptor = inventory::iter::<ProviderDescriptor>
        .into_iter()
        .find(|descriptor| descriptor.id == "deepl")
        .unwrap();
    for endpoint in [
        "https://api.deepl.com/v2?foo=bar",
        "https://api.deepl.com/v2#fragment",
        "https://api.deepl.com/v2?",
        "https://api.deepl.com/v2#",
    ] {
        let result = (descriptor.factory)(ProviderInit {
            models: parley_provider_api::ModelStore::new(std::env::current_dir().unwrap().join("output").join(format!("models-{}", uuid::Uuid::new_v4()))).unwrap().for_adapter("test").unwrap(),
            config: json!({"endpoint": endpoint}),
            secrets: SecretMap::default(),
            http: fixture::http(),
        });
        assert_eq!(result.err().unwrap().code(), "PROVIDER_CONFIG_INVALID");
    }
}
use futures_util::StreamExt;
#[path = "test_http.rs"]
mod fixture;
fn adapter(endpoint: String) -> Box<dyn Translator> {
    let descriptor = inventory::iter::<ProviderDescriptor>
        .into_iter()
        .find(|d| d.id == "deepl")
        .unwrap();
    let ProviderInstance::Translate(adapter) = (descriptor.factory)(ProviderInit {
            models: parley_provider_api::ModelStore::new(std::env::current_dir().unwrap().join("output").join(format!("models-{}", uuid::Uuid::new_v4()))).unwrap().for_adapter("test").unwrap(),
        config: json!({"endpoint":format!("{endpoint}/v2")}),
        http: fixture::http(),
        secrets: SecretMap::default(),
    })
    .unwrap() else {
        panic!("kind")
    };
    adapter
}
fn request() -> TranslateRequest {
    TranslateRequest {
        text: "<b>hello</b>".into(),
        source: Some(LanguageTag::parse("en-US").unwrap()),
        target: LanguageTag::parse("vi-VN").unwrap(),
        context: vec![ContextLine {
            text: "meeting context".into(),
            source: AudioSource::Remote,
        }],
        glossary: vec![],
    }
}
#[tokio::test]
async fn registered_translator_obeys_contract_and_sends_context_and_auth() {
    let (endpoint, server) = fixture::server(
        200,
        json!({"translations":[{"text":"<b>xin chào</b>","detected_source_language":"EN"}]})
            .to_string(),
    )
    .await;
    let adapter = adapter(endpoint);
    assert!(!adapter.capabilities().streaming);
    let mut output = adapter.translate(request()).await.unwrap();
    assert!(
        matches!(output.next().await,Some(Ok(TranslateChunk::Done {text})) if text=="<b>xin chào</b>")
    );
    assert!(output.next().await.is_none());
    let captured = server.await.unwrap();
    assert!(captured.headers.starts_with("post /v2/translate "));
    assert!(
        captured
            .headers
            .contains("authorization: deepl-auth-key test-key-marker")
    );
    let body: serde_json::Value = serde_json::from_slice(&captured.body).unwrap();
    assert_eq!(
        body,
        json!({"text":["<b>hello</b>"],"source_lang":"EN","target_lang":"VI","context":"meeting context"})
    );
}
#[tokio::test]
async fn errors_are_classified_without_echoing_provider_content() {
    for (status, code) in [
        (401, "PROVIDER_AUTH"),
        (403, "PROVIDER_AUTH"),
        (429, "PROVIDER_RATE_LIMITED"),
        (500, "PROVIDER_ERROR"),
    ] {
        let (endpoint, server) =
            fixture::server(status, "test-key-marker meeting-marker".into()).await;
        let error = adapter(endpoint).translate(request()).await.err().unwrap();
        assert_eq!(error.code(), code);
        assert!(!error.message.contains("marker"));
        server.await.unwrap();
    }
    for response in [
        json!({}),
        json!({"translations":[]}),
        json!({"translations":[{"text":""}]}),
        json!({"translations":[{"text":"x".repeat(32769)}]}),
        json!({"translations":[{"text":"a"},{"text":"b"}]}),
    ] {
        let (endpoint, server) = fixture::server(200, response.to_string()).await;
        assert_eq!(
            adapter(endpoint)
                .translate(request())
                .await
                .err()
                .unwrap()
                .code(),
            "PROVIDER_ERROR"
        );
        server.await.unwrap();
    }
}
#[tokio::test]
async fn health_check_uses_usage_and_invalid_input_never_calls_network() {
    let (endpoint, server) = fixture::server(
        200,
        json!({"character_count":0,"character_limit":500000}).to_string(),
    )
    .await;
    adapter(endpoint).health_check().await.unwrap();
    let captured = server.await.unwrap();
    assert!(captured.headers.starts_with("get /v2/usage "));
    assert!(captured.body.is_empty());
    let adapter = adapter("http://127.0.0.1:1".into());
    let mut empty = request();
    empty.text.clear();
    assert_eq!(
        adapter.translate(empty).await.err().unwrap().code(),
        "PROVIDER_CONFIG_INVALID"
    );
    let mut large = request();
    large.text = "x".repeat(32769);
    assert!(adapter.translate(large).await.is_err());
    let mut glossary = request();
    glossary.glossary.push(GlossaryEntry {
        term: "a".into(),
        translation: "b".into(),
        aliases: vec![],
    });
    assert!(adapter.translate(glossary).await.is_err());
    assert_eq!(
        language(&LanguageTag::parse("en-GB").unwrap(), true),
        "EN-GB"
    );
    assert_eq!(
        language(&LanguageTag::parse("pt-BR").unwrap(), true),
        "PT-BR"
    );
}
