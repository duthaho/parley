mod segment;
use parley_provider_api::*;
use segment::{invalid, wav};
use serde::Deserialize;
use serde_json::json;
use std::time::Duration;

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    endpoint: String,
    language: LanguageTag,
}
#[derive(Clone)]
struct Azure {
    config: Config,
    http: ProviderHttp,
}
fn schema() -> serde_json::Value {
    json!({"type":"object","additionalProperties":false,"required":["endpoint","language"],"properties":{
        "endpoint":{"type":"string","format":"uri","maxLength":2048,"default":"https://eastus.stt.speech.microsoft.com/speech/recognition/conversation/cognitiveservices/v1"},
        "language":{"type":"string","minLength":2,"maxLength":64,"default":"vi-VN"}
    }})
}
inventory::submit! {ProviderDescriptor {
    id:"azure-speech",kind:ProviderKind::Stt,
    display_name:LocalizedText {en:"Azure Speech",vi:"Nhận giọng nói Azure"},
    config_schema:schema,secret_fields:&[SecretField {id:"api_key",label:LocalizedText {en:"Resource key",vi:"Khóa tài nguyên"},required:true}],
    locality:Locality::Cloud,
    factory:|init| {
        let config:Config=serde_json::from_value(init.config).map_err(|_|invalid())?;
        if config.endpoint.is_empty() || config.endpoint.len()>2048 || config.endpoint.contains(['?','#']) {return Err(invalid());}
        Ok(ProviderInstance::Stt(Box::new(Azure {config,http:init.http})))
    }
}}
fn output_error() -> ProviderError {
    ProviderError::new(
        ProviderErrorKind::Provider,
        false,
        "Invalid Azure speech response",
    )
}
fn has_region(tag: &str) -> bool {
    tag.split('-')
        .skip(1)
        // Extension/private-use values must not be mistaken for a region.
        .take_while(|subtag| subtag.len() > 1)
        .any(|subtag| {
            (subtag.len() == 2 && subtag.bytes().all(|byte| byte.is_ascii_alphabetic()))
                || (subtag.len() == 3 && subtag.bytes().all(|byte| byte.is_ascii_digit()))
        })
}
impl Azure {
    async fn recognize(
        &self,
        samples: Vec<f32>,
        language: &LanguageTag,
    ) -> Result<Option<(String, Option<LanguageTag>)>, ProviderError> {
        let mut request = HttpRequest::get(&self.config.endpoint);
        request.method = HttpMethod::POST;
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
                "Content-Type".into(),
                RequestValue::Text("audio/wav; codecs=audio/pcm; samplerate=16000".into()),
            ),
            (
                "Accept".into(),
                RequestValue::Text("application/json".into()),
            ),
            (
                "Ocp-Apim-Subscription-Key".into(),
                RequestValue::Secret {
                    reference: self.http.secret("api_key"),
                    prefix: String::new(),
                },
            ),
        ];
        request.body = wav(&samples);
        let response = self.http.request(request).await?;
        let value: serde_json::Value =
            serde_json::from_slice(&response.body).map_err(|_| output_error())?;
        match value["RecognitionStatus"].as_str() {
            Some("Success") => {
                let text = value["DisplayText"]
                    .as_str()
                    .filter(|text| !text.trim().is_empty() && text.len() <= 32768)
                    .ok_or_else(output_error)?;
                // This REST API uses a configured language; it does not detect it.
                Ok(Some((text.to_owned(), None)))
            }
            Some("NoMatch" | "InitialSilenceTimeout" | "BabbleTimeout" | "EndOfDictation") => {
                Ok(None)
            }
            _ => Err(output_error()),
        }
    }
}
#[async_trait]
impl SttProvider for Azure {
    fn capabilities(&self) -> SttCapabilities {
        SttCapabilities {
            mode: SttMode::Segmented,
            partials: false,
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
        let adapter = self.clone();
        segment::open(options, move |samples| {
            let adapter = adapter.clone();
            let language = language.clone();
            async move { adapter.recognize(samples, &language).await }
        })
    }
    async fn health_check(&self) -> Result<(), ProviderError> {
        self.recognize(vec![0.; 1600], &self.config.language)
            .await
            .map(|_| ())
    }
}
#[cfg(test)]
mod tests;
