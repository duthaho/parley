use parley_provider_api::*;
use serde::Deserialize;
use serde_json::json;
use std::time::Duration;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    endpoint: String,
}
struct DeepL {
    config: Config,
    http: ProviderHttp,
}
fn invalid() -> ProviderError {
    ProviderError::new(
        ProviderErrorKind::InvalidConfig,
        false,
        "Invalid DeepL configuration",
    )
}
fn output_error() -> ProviderError {
    ProviderError::new(ProviderErrorKind::Provider, false, "Invalid DeepL response")
}
fn schema() -> serde_json::Value {
    json!({"type":"object","additionalProperties":false,"required":["endpoint"],"properties":{
        "endpoint":{"type":"string","format":"uri","maxLength":2048,"default":"https://api-free.deepl.com/v2"}
    }})
}
inventory::submit! { ProviderDescriptor {
    id:"deepl", kind:ProviderKind::Translate,
    display_name:LocalizedText { en:"DeepL translation",vi:"Dịch DeepL" },
    config_schema:schema, secret_fields:&[SecretField {id:"api_key",label:LocalizedText {en:"API key",vi:"API key"},required:true}],
    locality:Locality::Cloud,
    factory:|init| {
        let config:Config=serde_json::from_value(init.config).map_err(|_|invalid())?;
        if config.endpoint.trim().is_empty() || config.endpoint.len()>2048 || config.endpoint.contains(['?','#']) { return Err(invalid()); }
        Ok(ProviderInstance::Translate(Box::new(DeepL {config,http:init.http})))
    }
} }
// DeepL accepts EN-US/EN-GB and PT-BR/PT-PT as targets. For other
// BCP-47 variants use the primary language; the service validates support.
fn language(tag: &LanguageTag, target: bool) -> String {
    let full = tag.as_str().to_ascii_uppercase();
    if target && matches!(full.as_str(), "EN-US" | "EN-GB" | "PT-BR" | "PT-PT") {
        full
    } else {
        full.split('-').next().unwrap_or(&full).to_owned()
    }
}
#[derive(Deserialize)]
struct Response {
    translations: Vec<Translation>,
}
#[derive(Deserialize)]
struct Translation {
    text: String,
}
#[async_trait]
impl Translator for DeepL {
    fn capabilities(&self) -> TranslateCapabilities {
        TranslateCapabilities {
            streaming: false,
            glossary: GlossarySupport::None,
            context: true,
            languages: LanguageSet::Any,
        }
    }
    async fn translate(&self, input: TranslateRequest) -> Result<TranslateStream, ProviderError> {
        if input.text.trim().is_empty()
            || input.text.len() > 32768
            || !input.glossary.is_empty()
            || input.context.len() > 32
            || input
                .context
                .iter()
                .map(|line| line.text.len())
                .sum::<usize>()
                > 32768
        {
            return Err(invalid());
        }
        let mut body = json!({"text":[input.text],"target_lang":language(&input.target,true)});
        if let Some(source) = input.source {
            body["source_lang"] = json!(language(&source, false));
        }
        if !input.context.is_empty() {
            body["context"] = json!(
                input
                    .context
                    .iter()
                    .map(|line| line.text.as_str())
                    .collect::<Vec<_>>()
                    .join("\n")
            );
        }
        let mut request = HttpRequest::get(format!(
            "{}/translate",
            self.config.endpoint.trim_end_matches('/')
        ));
        request.method = HttpMethod::POST;
        request.timeout = Duration::from_secs(15);
        request.headers = vec![
            (
                "Content-Type".into(),
                RequestValue::Text("application/json".into()),
            ),
            (
                "Authorization".into(),
                RequestValue::Secret {
                    reference: self.http.secret("api_key"),
                    prefix: "DeepL-Auth-Key ".into(),
                },
            ),
        ];
        request.body = serde_json::to_vec(&body).map_err(|_| invalid())?;
        let response = self.http.request(request).await?;
        let mut output: Response =
            serde_json::from_slice(&response.body).map_err(|_| output_error())?;
        if output.translations.len() != 1 {
            return Err(output_error());
        }
        let text = output.translations.remove(0).text;
        if text.trim().is_empty() || text.len() > 32768 {
            return Err(output_error());
        }
        Ok(Box::pin(futures_util::stream::once(async move {
            Ok(TranslateChunk::Done { text })
        })))
    }
    async fn health_check(&self) -> Result<(), ProviderError> {
        // Usage checks credentials without submitting meeting text or billing a translation.
        let mut request = HttpRequest::get(format!(
            "{}/usage",
            self.config.endpoint.trim_end_matches('/')
        ));
        request.timeout = Duration::from_secs(15);
        request.headers.push((
            "Authorization".into(),
            RequestValue::Secret {
                reference: self.http.secret("api_key"),
                prefix: "DeepL-Auth-Key ".into(),
            },
        ));
        let response = self.http.request(request).await?;
        let value: serde_json::Value =
            serde_json::from_slice(&response.body).map_err(|_| output_error())?;
        if !value["character_count"].is_u64() || !value["character_limit"].is_u64() {
            return Err(output_error());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
