use parley_provider_api::*;
use serde::Deserialize;
use serde_json::json;
use std::time::Duration;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    endpoint: String,
    model: String,
    #[serde(default)]
    structured_output: bool,
}
struct OpenAi {
    config: Config,
    http: ProviderHttp,
}
fn invalid() -> ProviderError {
    ProviderError::new(
        ProviderErrorKind::InvalidConfig,
        false,
        "Invalid configuration",
    )
}
fn schema() -> serde_json::Value {
    json!({"type":"object","required":["endpoint","model"],"additionalProperties":false,"properties":{
        "endpoint":{"type":"string","format":"uri","default":"https://api.openai.com/v1","maxLength":2048,"x-label":{"en":"Endpoint","vi":"Địa chỉ dịch vụ"}},
        "model":{"type":"string","minLength":1,"maxLength":120,"x-label":{"en":"Model","vi":"Mô hình"}},
        "structured_output":{"type":"boolean","default":false,"x-label":{"en":"Provider supports JSON schema","vi":"Nhà cung cấp hỗ trợ JSON schema"},"x-description":{"en":"Enable only when the endpoint supports strict structured output.","vi":"Chỉ bật khi dịch vụ hỗ trợ đầu ra có cấu trúc nghiêm ngặt."}}
    }})
}
inventory::submit! { ProviderDescriptor {
    id:"llm/openai-compatible",kind:ProviderKind::Llm,
    display_name:LocalizedText { en:"OpenAI-compatible assistant",vi:"Trợ lý tương thích OpenAI" },
    config_schema:schema,secret_fields:&[SecretField { id:"api_key",label:LocalizedText { en:"API key",vi:"API key" },required:true }],
    locality:Locality::Cloud,
    factory:|init| {
        let config: Config = serde_json::from_value(init.config).map_err(|_|invalid())?;
        Ok(ProviderInstance::Llm(Box::new(OpenAi { config,http:init.http })))
    }
} }
impl OpenAi {
    async fn request(&self, request: ChatRequest) -> Result<String, ProviderError> {
        if request.max_tokens == 0 || request.max_tokens > 8192 || request.messages.iter().map(|m|m.content.len()).sum::<usize>() > 262144 { return Err(invalid()); }
        let messages: Vec<_> = request.messages.into_iter().map(|m| json!({"role":match m.role { ChatRole::System=>"system", ChatRole::User=>"user", ChatRole::Assistant=>"assistant" },"content":m.content})).collect();
        let mut body = json!({"model":self.config.model,"messages":messages,"stream":false,"max_tokens":request.max_tokens});
        if self.config.structured_output && let Some(schema) = request.json_schema {
            body["response_format"] = json!({"type":"json_schema","json_schema":{"name":"parley_output","strict":true,"schema":schema}});
        }
        let mut req = HttpRequest::get(format!(
            "{}/chat/completions",
            self.config.endpoint.trim_end_matches('/')
        ));
        req.method = HttpMethod::POST;
        req.timeout = Duration::from_secs(5);
        req.headers.push((
            "Content-Type".into(),
            RequestValue::Text("application/json".into()),
        ));
        req.headers.push((
            "Authorization".into(),
            RequestValue::Secret {
                reference: self.http.secret("api_key"),
                prefix: "Bearer ".into(),
            },
        ));
        req.body = serde_json::to_vec(&body).map_err(|_|invalid())?;
        let response = self.http.request(req).await?;
        let value: serde_json::Value =
            serde_json::from_slice(&response.body).map_err(|_| output_error())?;
        let choice = &value["choices"][0];
        if choice["finish_reason"] != "stop" || (!choice["message"]["tool_calls"].is_null() || !choice["message"]["function_call"].is_null()) {
            return Err(output_error());
        }
        let text = choice["message"]["content"]
            .as_str()
            .filter(|s| !s.trim().is_empty() && s.len() <= 32_768)
            .ok_or_else(output_error)?;
        Ok(text.to_owned())
    }
}
fn output_error() -> ProviderError {
    ProviderError::new(
        ProviderErrorKind::Provider,
        false,
        "Invalid provider response",
    )
}
#[async_trait]
impl ChatModel for OpenAi {
    async fn complete(&self, req: ChatRequest) -> Result<ChatStream, ProviderError> {
        let text = self.request(req).await?;
        Ok(Box::pin(futures_util::stream::once(async move { Ok(ChatChunk::Done { text }) })))
    }
    async fn health_check(&self) -> Result<(), ProviderError> {
        self.request(ChatRequest { messages: vec![ChatMessage { role:ChatRole::User, content:"Reply with OK.".into() }], max_tokens:16,json_schema:None }).await.map(|_|())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::StreamExt;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    async fn server(body: String) -> (String, tokio::task::JoinHandle<serde_json::Value>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut bytes = Vec::new();
            let mut buffer = [0; 4096];
            let (header_end, length) = loop {
                let n = socket.read(&mut buffer).await.unwrap();
                assert!(n > 0);
                bytes.extend_from_slice(&buffer[..n]);
                if let Some(index) = bytes.windows(4).position(|b| b == b"\r\n\r\n") {
                    let header = String::from_utf8_lossy(&bytes[..index]).to_lowercase();
                    assert!(header.starts_with("post /v1/chat/completions "));
                    assert!(header.contains("authorization: bearer test-key"));
                    let length = header
                        .lines()
                        .find_map(|l| {
                            l.strip_prefix("content-length: ")
                                .and_then(|v| v.parse::<usize>().ok())
                        })
                        .unwrap();
                    break (index + 4, length);
                }
            };
            while bytes.len() < header_end + length {
                let n = socket.read(&mut buffer).await.unwrap();
                assert!(n > 0);
                bytes.extend_from_slice(&buffer[..n]);
            }
            socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{}",body.len(),body).as_bytes()).await.unwrap();
            serde_json::from_slice(&bytes[header_end..header_end + length]).unwrap()
        });
        (format!("http://{address}/v1"), task)
    }

    fn adapter(endpoint:String, structured_output:bool)->OpenAi {
        let mut secrets=SecretMap::default();secrets.insert("api_key",zeroize::Zeroizing::new("test-key".into()));
        OpenAi {config:Config {endpoint,model:"test".into(),structured_output},http:ProviderHttp::new(secrets,false)}
    }
    fn request()->ChatRequest {ChatRequest {messages:vec![ChatMessage {role:ChatRole::User,content:"test".into()}],max_tokens:1024,json_schema:Some(json!({"type":"object"}))}}
    #[tokio::test]
    async fn llm_contract_uses_shared_http_and_optional_json_schema_without_tools() {
        for structured_output in [false,true] {
            let (endpoint,task)=server(json!({"choices":[{"finish_reason":"stop","message":{"content":"{}"}}]}).to_string()).await;
            let model=adapter(endpoint,structured_output);
            let mut stream=model.complete(request()).await.unwrap();
            assert!(matches!(stream.next().await,Some(Ok(ChatChunk::Done {text})) if text=="{}"));
            assert!(stream.next().await.is_none());
            let body=task.await.unwrap();
            for field in ["tools","tool_choice","functions","function_call"] {assert!(body.get(field).is_none());}
            assert_eq!(body.get("response_format").is_some(),structured_output);
            if structured_output {assert_eq!(body["response_format"]["type"],"json_schema");assert_eq!(body["response_format"]["json_schema"]["strict"],true);}
        }
    }
    #[tokio::test]
    async fn refuses_tool_calls_truncated_and_oversized_output_without_echoing_body() {
        for choice in [json!({"finish_reason":"length","message":{"content":"secret-marker"}}),json!({"finish_reason":"stop","message":{"content":"secret-marker","tool_calls":[{}]}}),json!({"finish_reason":"stop","message":{"content":"secret-marker","function_call":{}}}),json!({"finish_reason":"stop","message":{"content":"x".repeat(32769)}})] {
            let (endpoint,task)=server(json!({"choices":[choice]}).to_string()).await;
            let error=adapter(endpoint,false).complete(request()).await.err().unwrap();
            assert!(!format!("{error:?}").contains("secret-marker"));
            task.await.unwrap();
        }
    }
    #[tokio::test]
    async fn rejects_invalid_request_bounds_before_network_io() {
        let model=adapter("http://127.0.0.1:1/v1".into(),false);
        for (tokens,bytes) in [(0,1),(8193,1),(2048,262145)] {
            let mut req=request();req.max_tokens=tokens;
            req.messages[0].content="x".repeat(bytes);
            let error=model.complete(req).await.err().unwrap();
            assert_eq!(error.kind,ProviderErrorKind::InvalidConfig);
        }
    }

}
