mod segment;
use parley_provider_api::*;
use segment::{invalid, wav};
use serde::Deserialize;
use serde_json::json;
use std::time::Duration;

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Backend {
    WhisperCpp,
    FasterWhisper,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    endpoint: String,
    backend: Backend,
    model: String,
    #[serde(default)]
    use_api_key: bool,
}
#[derive(Clone)]
struct Whisper {
    config: Config,
    http: ProviderHttp,
}
fn schema() -> serde_json::Value {
    json!({"type":"object","additionalProperties":false,"required":["endpoint","backend","model"],"properties":{
        "endpoint":{"type":"string","format":"uri","maxLength":2048,"default":"http://127.0.0.1:8080"},
        "backend":{"type":"string","enum":["whisper_cpp","faster_whisper"],"default":"whisper_cpp"},
        "model":{"type":"string","minLength":1,"maxLength":120,"default":"small"},
        "use_api_key":{"type":"boolean","default":false}
    }})
}
inventory::submit! {ProviderDescriptor {
    id:"whisper-http",kind:ProviderKind::Stt,
    display_name:LocalizedText {en:"Whisper HTTP server",vi:"Máy chủ Whisper HTTP"},
    config_schema:schema,secret_fields:&[SecretField {id:"api_key",label:LocalizedText {en:"API key (optional)",vi:"API key (tùy chọn)"},required:false}],
    locality:Locality::Cloud,
    factory:|init| {
        let config:Config=serde_json::from_value(init.config).map_err(|_|invalid())?;
        if config.endpoint.is_empty() || config.endpoint.len()>2048 || config.endpoint.contains(['?','#']) || config.model.trim().is_empty() || config.model.len()>120 {return Err(invalid());}
        Ok(ProviderInstance::Stt(Box::new(Whisper {config,http:init.http})))
    }
}}
fn output_error() -> ProviderError {
    ProviderError::new(
        ProviderErrorKind::Provider,
        false,
        "Invalid Whisper response",
    )
}
fn multipart(audio: &[u8], fields: &[(&str, String)]) -> (String, Vec<u8>) {
    // Select a boundary absent from every payload (including arbitrary PCM).
    let mut boundary = "parley-whisper-boundary".to_owned();
    while audio
        .windows(boundary.len())
        .any(|bytes| bytes == boundary.as_bytes())
        || fields.iter().any(|(_, value)| value.contains(&boundary))
    {
        boundary.push('x');
    }
    let mut body = Vec::new();
    for (name, value) in fields {
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
            )
            .as_bytes(),
        );
    }
    body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"audio.wav\"\r\nContent-Type: audio/wav\r\n\r\n").as_bytes());
    body.extend_from_slice(audio);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={boundary}"), body)
}
impl Whisper {
    async fn recognize(
        &self,
        samples: Vec<f32>,
        language: Option<LanguageTag>,
    ) -> Result<Option<(String, Option<LanguageTag>)>, ProviderError> {
        let path = match self.config.backend {
            Backend::WhisperCpp => "/inference",
            Backend::FasterWhisper => "/v1/audio/transcriptions",
        };
        let mut fields = vec![("response_format", "json".into())];
        if matches!(self.config.backend, Backend::FasterWhisper) {
            fields.push(("model", self.config.model.clone()));
        }
        if let Some(language) = language {
            fields.push((
                "language",
                language
                    .as_str()
                    .split('-')
                    .next()
                    .ok_or_else(invalid)?
                    .to_ascii_lowercase(),
            ));
        } else if matches!(self.config.backend, Backend::WhisperCpp) {
            fields.push(("language", "auto".into()));
        }
        let (content_type, body) = multipart(&wav(&samples), &fields);
        let mut request = HttpRequest::get(format!(
            "{}{path}",
            self.config.endpoint.trim_end_matches('/')
        ));
        request.method = HttpMethod::POST;
        request.timeout = Duration::from_secs(15);
        request
            .headers
            .push(("Content-Type".into(), RequestValue::Text(content_type)));
        if self.config.use_api_key {
            request.headers.push((
                "Authorization".into(),
                RequestValue::Secret {
                    reference: self.http.secret("api_key"),
                    prefix: "Bearer ".into(),
                },
            ));
        }
        request.body = body;
        let response = self.http.request(request).await?;
        let value: serde_json::Value =
            serde_json::from_slice(&response.body).map_err(|_| output_error())?;
        let text = value["text"]
            .as_str()
            .filter(|text| text.len() <= 32768)
            .ok_or_else(output_error)?;
        if text.trim().is_empty() {
            return Ok(None);
        }
        // The minimal JSON response carries no reliable detected language.
        Ok(Some((text.to_owned(), None)))
    }
}
#[async_trait]
impl SttProvider for Whisper {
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
        let language = if options.language_hints.len() == 1 {
            options.language_hints.first().cloned()
        } else {
            None
        };
        let adapter = self.clone();
        segment::open(options, move |samples| {
            let adapter = adapter.clone();
            let language = language.clone();
            async move { adapter.recognize(samples, language).await }
        })
    }
    async fn health_check(&self) -> Result<(), ProviderError> {
        self.recognize(vec![0.; 1600], None).await.map(|_| ())
    }
}
#[cfg(test)]
mod tests;
