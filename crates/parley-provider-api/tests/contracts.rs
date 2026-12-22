//! An out-of-crate adapter proves inventory factories and all four object-safe
//! traits can be consumed without a dependency on core, app, store or secrets.
use futures_util::{StreamExt, stream};
use parley_provider_api::*;

struct Fake;
struct Stream {
    pending: Option<SttEvent>,
}

#[async_trait]
impl SttProvider for Fake {
    fn capabilities(&self) -> SttCapabilities {
        SttCapabilities {
            mode: SttMode::Streaming,
            partials: true,
            language_id: LanguageIdSupport::PerSegment,
            max_language_hints: 2,
            custom_vocabulary: VocabularySupport::None,
            languages: LanguageSet::Any,
        }
    }
    async fn open_stream(
        &self,
        opts: SttStreamOptions,
    ) -> Result<Box<dyn SttStream>, ProviderError> {
        opts.validate()?;
        Ok(Box::new(Stream { pending: None }))
    }
    async fn health_check(&self) -> Result<(), ProviderError> {
        Ok(())
    }
}
#[async_trait]
impl SttStream for Stream {
    async fn send(&mut self, frame: AudioFrame) -> Result<(), ProviderError> {
        assert_eq!(frame.samples().len(), 320);
        self.pending = Some(SttEvent::Final {
            utterance_id: 1,
            text: "xin chào".into(),
            start_ms: 0,
            end_ms: 20,
            language: Some(LanguageTag::parse("vi")?),
            language_confidence: Some(1.0),
            tokens: None,
        });
        Ok(())
    }
    async fn next_event(&mut self) -> Option<Result<SttEvent, ProviderError>> {
        self.pending.take().map(Ok)
    }
    async fn close(self: Box<Self>) -> Result<(), ProviderError> {
        Ok(())
    }
}
#[async_trait]
impl Translator for Fake {
    fn capabilities(&self) -> TranslateCapabilities {
        TranslateCapabilities {
            streaming: true,
            glossary: GlossarySupport::None,
            context: true,
            languages: LanguageSet::Any,
        }
    }
    async fn translate(&self, _req: TranslateRequest) -> Result<TranslateStream, ProviderError> {
        Ok(Box::pin(stream::iter([
            Ok(TranslateChunk::Delta("hello".into())),
            Ok(TranslateChunk::Done {
                text: "hello".into(),
            }),
        ])))
    }
    async fn health_check(&self) -> Result<(), ProviderError> {
        Ok(())
    }
}
#[async_trait]
impl ChatModel for Fake {
    async fn complete(&self, _req: ChatRequest) -> Result<ChatStream, ProviderError> {
        Ok(Box::pin(stream::iter([Ok(ChatChunk::Done {
            text: "{}".into(),
        })])))
    }
    async fn health_check(&self) -> Result<(), ProviderError> {
        Ok(())
    }
}

inventory::submit! {
    ProviderDescriptor {
        id: "contract-test", kind: ProviderKind::Llm,
        display_name: LocalizedText { en: "Test", vi: "Thử" },
        config_schema: || serde_json::json!({"type":"object", "additionalProperties":false}),
        secret_fields: &[], locality: Locality::Local,
        factory: |_| Ok(ProviderInstance::Llm(Box::new(Fake))),
    }
}

#[tokio::test]
async fn external_adapter_registers_and_streams_through_trait_objects() {
    let descriptor = inventory::iter::<ProviderDescriptor>
        .into_iter()
        .find(|d| d.id == "contract-test")
        .unwrap();
    let init = ProviderInit {
        models: parley_provider_api::ModelStore::new(
            std::env::current_dir()
                .unwrap()
                .join("output")
                .join(format!("models-{}", uuid::Uuid::new_v4())),
        )
        .unwrap()
        .for_adapter("test")
        .unwrap(),
        config: serde_json::json!({}),
        secrets: SecretMap::default(),
        http: ProviderHttp::new(SecretMap::default(), false),
    };
    let ProviderInstance::Llm(chat) = (descriptor.factory)(init).unwrap() else {
        panic!("factory kind")
    };
    chat.health_check().await.unwrap();
    let mut output = chat
        .complete(ChatRequest {
            messages: vec![],
            max_tokens: 10,
            json_schema: Some(serde_json::json!({"type":"object"})),
        })
        .await
        .unwrap();
    assert!(matches!(output.next().await, Some(Ok(ChatChunk::Done { text })) if text == "{}"));
    assert!(output.next().await.is_none());

    let stt: Box<dyn SttProvider> = Box::new(Fake);
    let mut stream = stt
        .open_stream(SttStreamOptions {
            source: AudioSource::Remote,
            sample_rate_hz: 16_000,
            language_hints: vec![LanguageTag::parse("vi").unwrap()],
            vocabulary: vec![],
        })
        .await
        .unwrap();
    stream
        .send(AudioFrame::new([0.0; 320]).unwrap())
        .await
        .unwrap();
    assert!(
        matches!(stream.next_event().await, Some(Ok(SttEvent::Final { text, language: Some(lang), .. })) if text == "xin chào" && lang.as_str() == "vi")
    );
    assert!(stream.next_event().await.is_none());
    stream.close().await.unwrap();

    let translator: Box<dyn Translator> = Box::new(Fake);
    let chunks: Vec<_> = translator
        .translate(TranslateRequest {
            text: "xin chào".into(),
            source: Some(LanguageTag::parse("vi").unwrap()),
            target: LanguageTag::parse("en").unwrap(),
            context: vec![],
            glossary: vec![],
        })
        .await
        .unwrap()
        .collect()
        .await;
    assert!(matches!(&chunks[0], Ok(TranslateChunk::Delta(s)) if s == "hello"));
    assert!(matches!(&chunks[1], Ok(TranslateChunk::Done { text }) if text == "hello"));
}

#[test]
fn language_and_audio_inputs_are_validated_before_adapter_calls() {
    assert!(LanguageTag::parse("vi-VN").is_ok());
    assert!(LanguageTag::parse("en-US").is_ok());
    assert!(LanguageTag::parse("not a language").is_err());
    assert!(serde_json::from_str::<LanguageTag>("\"bad tag\"").is_err());
    assert!(AudioFrame::new([f32::NAN; 320]).is_err());
    assert!(AudioFrame::new([1.1; 320]).is_err());
    assert!(
        SttStreamOptions {
            source: AudioSource::Mic,
            sample_rate_hz: 48_000,
            language_hints: vec![],
            vocabulary: vec![]
        }
        .validate()
        .is_err()
    );
}
