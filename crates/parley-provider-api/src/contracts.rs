use crate::{ModelStore, ProviderError, ProviderHttp, SecretMap};
use async_trait::async_trait;
use futures_util::stream::BoxStream;
use serde::{Deserialize, Deserializer, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    Stt,
    Translate,
    Llm,
}
pub struct LocalizedText {
    pub en: &'static str,
    pub vi: &'static str,
}
pub struct SecretField {
    pub id: &'static str,
    pub label: LocalizedText,
    pub required: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Locality {
    Cloud,
    Local,
}
pub struct ProviderDescriptor {
    pub id: &'static str,
    pub kind: ProviderKind,
    pub display_name: LocalizedText,
    pub config_schema: fn() -> serde_json::Value,
    pub secret_fields: &'static [SecretField],
    pub locality: Locality,
    pub factory: fn(ProviderInit) -> Result<ProviderInstance, ProviderError>,
}
inventory::collect!(ProviderDescriptor);

pub struct ProviderInit {
    /// Core validates against the descriptor schema before calling factory.
    pub config: serde_json::Value,
    pub secrets: SecretMap,
    pub http: ProviderHttp,
    pub models: ModelStore,
}
pub enum ProviderInstance {
    Stt(Box<dyn SttProvider>),
    Translate(Box<dyn Translator>),
    Llm(Box<dyn ChatModel>),
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
#[serde(transparent)]
pub struct LanguageTag(String);
impl LanguageTag {
    pub fn parse(value: &str) -> Result<Self, ProviderError> {
        value
            .parse::<language_tags::LanguageTag>()
            .map_err(|_| crate::error::invalid())?;
        Ok(Self(value.to_owned()))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl<'de> Deserialize<'de> for LanguageTag {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Self::parse(&String::deserialize(d)?).map_err(serde::de::Error::custom)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioSource {
    Remote,
    Mic,
}
/// Always exactly 20 ms, mono f32 at 16 kHz. No audio Debug/serialization.
pub struct AudioFrame {
    samples: [f32; 320],
}
impl AudioFrame {
    pub fn new(samples: [f32; 320]) -> Result<Self, ProviderError> {
        if samples.iter().any(|x| !x.is_finite() || x.abs() > 1.0) {
            return Err(crate::error::invalid());
        }
        Ok(Self { samples })
    }
    pub fn samples(&self) -> &[f32; 320] {
        &self.samples
    }
}
pub enum LanguageSet {
    Any,
    List(Vec<LanguageTag>),
}
pub enum SttMode {
    Streaming,
    Segmented,
}
pub enum LanguageIdSupport {
    None,
    PerSegment,
    PerToken,
}
pub enum VocabularySupport {
    None,
    Boost { max_terms: usize },
    Prompt { max_chars: usize },
}
pub struct SttCapabilities {
    pub mode: SttMode,
    pub partials: bool,
    pub language_id: LanguageIdSupport,
    pub max_language_hints: u8,
    pub custom_vocabulary: VocabularySupport,
    pub languages: LanguageSet,
}
pub struct SttStreamOptions {
    pub source: AudioSource,
    pub sample_rate_hz: u32,
    pub language_hints: Vec<LanguageTag>,
    pub vocabulary: Vec<String>,
}
impl SttStreamOptions {
    pub fn validate(&self) -> Result<(), ProviderError> {
        if self.sample_rate_hz != 16_000 {
            return Err(crate::error::invalid());
        }
        Ok(())
    }
}
#[async_trait]
pub trait SttProvider: Send + Sync {
    fn capabilities(&self) -> SttCapabilities;
    async fn open_stream(
        &self,
        opts: SttStreamOptions,
    ) -> Result<Box<dyn SttStream>, ProviderError>;
    async fn health_check(&self) -> Result<(), ProviderError>;
}
#[async_trait]
pub trait SttStream: Send {
    async fn send(&mut self, frame: AudioFrame) -> Result<(), ProviderError>;
    async fn next_event(&mut self) -> Option<Result<SttEvent, ProviderError>>;
    /// Signal input EOF without consuming the stream, then drain final events.
    /// Existing adapters may only support close; those fail explicitly at EOF.
    async fn finish(&mut self) -> Result<(), ProviderError> {
        Err(ProviderError::new(
            crate::ProviderErrorKind::Provider,
            false,
            "EOF unsupported",
        ))
    }
    async fn close(self: Box<Self>) -> Result<(), ProviderError>;
}
pub struct SttToken {
    pub text: String,
    pub start_ms: u64,
    pub end_ms: u64,
    pub language: Option<LanguageTag>,
    pub confidence: Option<f32>,
}
pub enum SttEvent {
    Partial {
        utterance_id: u64,
        text: String,
    },
    Final {
        utterance_id: u64,
        text: String,
        start_ms: u64,
        end_ms: u64,
        language: Option<LanguageTag>,
        language_confidence: Option<f32>,
        tokens: Option<Vec<SttToken>>,
    },
}
pub enum GlossarySupport {
    Native,
    Prompt,
    None,
}
pub struct TranslateCapabilities {
    pub streaming: bool,
    pub glossary: GlossarySupport,
    pub context: bool,
    pub languages: LanguageSet,
}
pub struct ContextLine {
    pub text: String,
    pub source: AudioSource,
}
pub struct GlossaryEntry {
    pub term: String,
    pub translation: String,
    pub aliases: Vec<String>,
}
pub struct TranslateRequest {
    pub text: String,
    pub source: Option<LanguageTag>,
    pub target: LanguageTag,
    pub context: Vec<ContextLine>,
    pub glossary: Vec<GlossaryEntry>,
}
pub type TranslateStream = BoxStream<'static, Result<TranslateChunk, ProviderError>>;
pub enum TranslateChunk {
    Delta(String),
    Done { text: String },
}
#[async_trait]
pub trait Translator: Send + Sync {
    fn capabilities(&self) -> TranslateCapabilities;
    async fn translate(&self, req: TranslateRequest) -> Result<TranslateStream, ProviderError>;
    async fn health_check(&self) -> Result<(), ProviderError>;
}
pub enum ChatRole {
    System,
    User,
    Assistant,
}
pub struct ChatMessage {
    pub role: ChatRole,
    pub content: String,
}
/// Deliberately no tool or function-calling fields (T4.1).
pub struct ChatRequest {
    pub messages: Vec<ChatMessage>,
    pub max_tokens: u32,
    pub json_schema: Option<serde_json::Value>,
}
pub type ChatStream = BoxStream<'static, Result<ChatChunk, ProviderError>>;
pub enum ChatChunk {
    Delta(String),
    Done { text: String },
}
#[async_trait]
pub trait ChatModel: Send + Sync {
    async fn complete(&self, req: ChatRequest) -> Result<ChatStream, ProviderError>;
    async fn health_check(&self) -> Result<(), ProviderError>;
}
