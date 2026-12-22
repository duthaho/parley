mod stream;
use parley_provider_api::*;
use serde::Deserialize;
use serde_json::json;
use std::time::Duration;

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    endpoint: String,
    language: LanguageTag,
}
struct Azure {
    config: Config,
    http: ProviderHttp,
}
fn invalid() -> ProviderError {
    ProviderError::new(
        ProviderErrorKind::InvalidConfig,
        false,
        "Invalid Azure speech configuration",
    )
}
fn output_error() -> ProviderError {
    ProviderError::new(
        ProviderErrorKind::Provider,
        false,
        "Invalid Azure speech response",
    )
}
fn schema() -> serde_json::Value {
    json!({"type":"object","additionalProperties":false,"required":["endpoint","language"],"properties":{
        "endpoint":{"type":"string","format":"uri","maxLength":2048,"default":"wss://eastus.stt.speech.microsoft.com/speech/recognition/conversation/cognitiveservices/v1"},
        "language":{"type":"string","minLength":2,"maxLength":64,"default":"vi-VN"}
    }})
}
fn websocket_endpoint(endpoint: &str) -> Result<String, ProviderError> {
    if endpoint.is_empty() || endpoint.len() > 2048 || endpoint.contains(['?', '#']) {
        return Err(invalid());
    }
    // Preserve existing HTTPS profiles while switching their transport to WSS.
    for (old, new) in [
        ("https://", "wss://"),
        ("http://", "ws://"),
        ("wss://", "wss://"),
        ("ws://", "ws://"),
    ] {
        if let Some(rest) = endpoint.strip_prefix(old) {
            return Ok(format!("{new}{rest}"));
        }
    }
    Err(invalid())
}
inventory::submit! {ProviderDescriptor {
    id:"azure-speech",kind:ProviderKind::Stt,
    display_name:LocalizedText {en:"Azure Speech",vi:"Nhận giọng nói Azure"},
    config_schema:schema,secret_fields:&[SecretField {id:"api_key",label:LocalizedText {en:"Resource key",vi:"Khóa tài nguyên"},required:true}],
    locality:Locality::Cloud,
    factory:|init| {
        let mut config:Config=serde_json::from_value(init.config).map_err(|_|invalid())?;
        config.endpoint=websocket_endpoint(&config.endpoint)?;
        Ok(ProviderInstance::Stt(Box::new(Azure {config,http:init.http})))
    }
}}
fn has_region(tag: &str) -> bool {
    tag.split('-')
        .skip(1)
        .take_while(|subtag| subtag.len() > 1)
        .any(|subtag| {
            (subtag.len() == 2 && subtag.bytes().all(|byte| byte.is_ascii_alphabetic()))
                || (subtag.len() == 3 && subtag.bytes().all(|byte| byte.is_ascii_digit()))
        })
}
#[async_trait]
impl SttProvider for Azure {
    fn capabilities(&self) -> SttCapabilities {
        SttCapabilities {
            mode: SttMode::Streaming,
            partials: true,
            language_id: LanguageIdSupport::None,
            max_language_hints: 1,
            custom_vocabulary: VocabularySupport::None,
            languages: LanguageSet::Any,
        }
    }
    async fn open_stream(
        &self,
        options: SttStreamOptions,
    ) -> Result<Box<dyn SttStream>, ProviderError> {
        options.validate()?;
        if options.language_hints.len() > 2 || !options.vocabulary.is_empty() {
            return Err(invalid());
        }
        let hint = if options.language_hints.len() == 1 {
            options.language_hints.first().map(LanguageTag::as_str)
        } else {
            None
        };
        let language = match hint {
            Some("vi") => LanguageTag::parse("vi-VN")?,
            Some("en") => LanguageTag::parse("en-US")?,
            Some(tag) if has_region(tag) => LanguageTag::parse(tag)?,
            _ => self.config.language.clone(),
        };
        let mut request = WsRequest::new(&self.config.endpoint);
        request.timeout = Duration::from_secs(15);
        request.query = vec![
            (
                "language".into(),
                RequestValue::Text(language.as_str().into()),
            ),
            ("format".into(), RequestValue::Text("simple".into())),
        ];
        request.headers = vec![
            (
                "Ocp-Apim-Subscription-Key".into(),
                RequestValue::Secret {
                    reference: self.http.secret("api_key"),
                    prefix: String::new(),
                },
            ),
            (
                "X-ConnectionId".into(),
                RequestValue::Text(uuid::Uuid::new_v4().simple().to_string()),
            ),
        ];
        let socket = self.http.websocket(request).await?;
        stream::open(socket).await
    }
    async fn health_check(&self) -> Result<(), ProviderError> {
        let mut stream = self
            .open_stream(SttStreamOptions {
                source: AudioSource::Remote,
                sample_rate_hz: 16000,
                language_hints: vec![],
                vocabulary: vec![],
            })
            .await?;
        for _ in 0..5 {
            stream.send(AudioFrame::new([0.; 320])?).await?;
        }
        stream.finish().await?;
        while let Some(event) = stream.next_event().await {
            event?;
        }
        stream.close().await
    }
}
#[cfg(test)]
mod tests;
