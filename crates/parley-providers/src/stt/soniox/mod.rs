use parley_provider_api::*;
use serde::Deserialize;
use serde_json::json;
use std::{collections::VecDeque, time::Duration};
use tokio::sync::mpsc;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    endpoint: String,
    model: String,
}
struct Soniox {
    config: Config,
    http: ProviderHttp,
}
fn error() -> ProviderError {
    ProviderError::new(
        ProviderErrorKind::Provider,
        false,
        "Invalid speech response",
    )
}
fn schema() -> serde_json::Value {
    json!({"type":"object","required":["endpoint","model"],"additionalProperties":false,"properties":{
        "endpoint":{"type":"string","format":"uri","default":"wss://stt-rt.soniox.com/transcribe-websocket","maxLength":2048},
        "model":{"type":"string","minLength":1,"maxLength":120,"default":"stt-rt-v6"}
    }})
}
inventory::submit! { ProviderDescriptor {
    id:"soniox",kind:ProviderKind::Stt,
    display_name:LocalizedText { en:"Soniox speech",vi:"Nhận giọng nói Soniox" },
    config_schema:schema,secret_fields:&[SecretField { id:"api_key",label:LocalizedText { en:"API key",vi:"API key" },required:true }],
    locality:Locality::Cloud,
    factory:|init| {
        let config = serde_json::from_value(init.config).map_err(|_|error())?;
        Ok(ProviderInstance::Stt(Box::new(Soniox { config,http:init.http })))
    }
} }
#[async_trait]
impl SttProvider for Soniox {
    fn capabilities(&self) -> SttCapabilities {
        SttCapabilities {
            mode: SttMode::Streaming,
            partials: true,
            language_id: LanguageIdSupport::PerToken,
            max_language_hints: 2,
            custom_vocabulary: VocabularySupport::Prompt { max_chars: 8000 },
            languages: LanguageSet::Any,
        }
    }
    async fn open_stream(
        &self,
        opts: SttStreamOptions,
    ) -> Result<Box<dyn SttStream>, ProviderError> {
        opts.validate()?;
        let mut req = WsRequest::new(&self.config.endpoint);
        req.timeout = Duration::from_secs(15);
        req.headers.push((
            "Authorization".into(),
            RequestValue::Secret {
                reference: self.http.secret("api_key"),
                prefix: "Bearer ".into(),
            },
        ));
        let mut socket = self.http.websocket(req).await?;
        socket.send(WsMessage::Text(json!({"model":self.config.model,"audio_format":"pcm_s16le","sample_rate":16000,"num_channels":1,
            "enable_language_identification":true,"enable_endpoint_detection":true,"max_endpoint_delay_ms":500,
            "context":{"terms":vocabulary_terms(&opts.vocabulary)},
            "language_hints":opts.language_hints.iter().take(2).map(LanguageTag::as_str).collect::<Vec<_>>()}).to_string())).await?;
        let (tx, rx) = mpsc::channel(1500);
        let (events_tx, events) = mpsc::channel(64);
        let task = tokio::spawn(async move {
            let result = pump(socket, rx, &events_tx).await;
            if let Err(e) = result {
                let _ = events_tx.send(Err(e)).await;
            }
        });
        Ok(Box::new(Stream { tx, events, task }))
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
        stream.finish().await?;
        while let Some(event) = stream.next_event().await {
            event?;
        }
        stream.close().await
    }
}
struct Stream {
    tx: mpsc::Sender<Option<AudioFrame>>,
    events: mpsc::Receiver<Result<SttEvent, ProviderError>>,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Stream {
    fn drop(&mut self) {
        self.task.abort();
    }
}
#[async_trait]
impl SttStream for Stream {
    async fn send(&mut self, frame: AudioFrame) -> Result<(), ProviderError> {
        self.tx.send(Some(frame)).await.map_err(|_| error())
    }
    async fn next_event(&mut self) -> Option<Result<SttEvent, ProviderError>> {
        self.events.recv().await
    }
    async fn finish(&mut self) -> Result<(), ProviderError> {
        self.tx.send(None).await.map_err(|_| error())
    }
    async fn close(self: Box<Self>) -> Result<(), ProviderError> {
        Ok(())
    }
}
async fn pump(
    mut socket: WsConnection,
    mut frames: mpsc::Receiver<Option<AudioFrame>>,
    events: &mpsc::Sender<Result<SttEvent, ProviderError>>,
) -> Result<(), ProviderError> {
    let mut parser = Parser::default();
    let mut ending = false;
    loop {
        tokio::select! {
            _=events.closed()=>return Ok(()),
            frame=frames.recv(), if !ending => {
                let Some(frame)=frame else { return Ok(()); };
                if let Some(frame)=frame {
                    let bytes=frame.samples().iter().flat_map(|s| ((*s*32767.).round() as i16).to_le_bytes()).collect();
                    socket.send(WsMessage::Binary(bytes)).await?;
                } else { socket.send(WsMessage::Binary(vec![].into())).await?; ending=true; }
            }
            message=socket.next()=> {
                match message {
                    Some(Ok(WsMessage::Text(text)))=> {
                        let response:Response=serde_json::from_str(&text).map_err(|_|error())?;
                        let finished=response.finished;
                        for event in parser.parse(response)? { if events.send(Ok(event)).await.is_err() {return Ok(());} }
                        if finished { return socket.close().await; }
                    }
                    Some(Ok(WsMessage::Ping(payload)))=>socket.send(WsMessage::Pong(payload)).await?,
                    Some(Ok(WsMessage::Pong(_)))=>{},
                    Some(Err(e))=>return Err(e),
                    _=>return Err(ProviderError::new(ProviderErrorKind::Network,true,"Speech stream closed")),
                }
            }
        }
    }
}
// Conservative UTF-8 byte budget (below the documented ~10k-character context limit).
fn vocabulary_terms(values: &[String]) -> Vec<&str> {
    let mut size: usize = 16; // context object and array delimiters
    values.iter().filter_map(|term| {
        let cost=term.len()+1;
        if size+cost>8000 { return None; }
        size+=cost;
        Some(term.as_str())
    }).collect()
}
#[derive(Deserialize)]
struct Response {
    #[serde(default)]
    tokens: Vec<Token>,
    #[serde(default)]
    finished: bool,
    error_code: Option<u16>,
}
#[derive(Deserialize)]
struct Token {
    text: String,
    #[serde(default)]
    is_final: bool,
    start_ms: Option<u64>,
    end_ms: Option<u64>,
    language: Option<String>,
}
#[derive(Default)]
struct Parser {
    id: u64,
    tokens: Vec<Token>,
}
impl Parser {
    fn commit(&mut self) -> Option<SttEvent> {
        if self.tokens.is_empty() {
            return None;
        }
        let text = self
            .tokens
            .iter()
            .map(|t| t.text.as_str())
            .collect::<String>();
        let start_ms = self
            .tokens
            .iter()
            .filter_map(|t| t.start_ms)
            .min()
            .unwrap_or(0);
        let end_ms = self
            .tokens
            .iter()
            .filter_map(|t| t.end_ms)
            .max()
            .unwrap_or(start_ms);
        let mut counts = std::collections::BTreeMap::<&str, usize>::new();
        for t in &self.tokens {
            if let Some(l) = &t.language {
                *counts.entry(l).or_default() += t.text.chars().count();
            }
        }
        let language = counts
            .into_iter()
            .max_by_key(|(_, n)| *n)
            .and_then(|(l, _)| LanguageTag::parse(l).ok());
        let tokens = self.tokens.drain(..).map(|t| SttToken {
            text:t.text, start_ms:t.start_ms.unwrap_or(start_ms),
            end_ms:t.end_ms.unwrap_or(end_ms), language:t.language.and_then(|l| LanguageTag::parse(&l).ok()),
            confidence:None
        }).collect();
        self.id += 1;
        Some(SttEvent::Final {
            utterance_id: self.id - 1,
            text,
            start_ms,
            end_ms,
            language,
            language_confidence: None,
            tokens: Some(tokens),
        })
    }
    fn parse(&mut self, response: Response) -> Result<VecDeque<SttEvent>, ProviderError> {
        if let Some(code) = response.error_code {
            return Err(ProviderError::new(
                match code {
                    401 | 403 => ProviderErrorKind::Auth,
                    429 => ProviderErrorKind::RateLimited {
                        retry_after_ms: None,
                    },
                    _ => ProviderErrorKind::Provider,
                },
                code >= 500 || code == 429,
                "Speech request failed",
            ));
        }
        let mut events = VecDeque::new();
        let mut partial = String::new();
        for t in response.tokens {
            if matches!(t.text.as_str(), "<end>" | "<fin>") {
                if let Some(event) = self.commit() {
                    events.push_back(event);
                }
            } else if t.is_final {
                self.tokens.push(t);
            } else {
                partial.push_str(&t.text);
            }
        }
        let mut text = self
            .tokens
            .iter()
            .map(|t| t.text.as_str())
            .collect::<String>();
        text.push_str(&partial);
        if text.len() > 32768 || self.tokens.len() > 8192 {
            return Err(error());
        }
        if response.finished {
            if let Some(e) = self.commit() {
                events.push_back(e);
            }
        } else if !text.is_empty() {
            events.push_back(SttEvent::Partial {
                utterance_id: self.id,
                text,
            });
        }
        Ok(events)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn vocabulary_budget_keeps_whole_utf8_terms() {
        let values=vec!["ế".repeat(3000),"Parley".into(),"par lay".into()];
        assert_eq!(vocabulary_terms(&values),vec!["Parley","par lay"]);
    }
    fn response(value: serde_json::Value) -> Response {
        serde_json::from_value(value).unwrap()
    }
    #[test]
    fn final_tokens_accumulate_until_endpoint_and_partial_id_matches_final() {
        let mut parser = Parser::default();
        let first=parser.parse(response(json!({"tokens":[{"text":"Hello ","is_final":true,"start_ms":10,"end_ms":20,"language":"en"},{"text":"worl","is_final":false}]}))).unwrap();
        assert!(matches!(&first[0],SttEvent::Partial {utterance_id:0,text} if text=="Hello worl"));
        let second=parser.parse(response(json!({"tokens":[{"text":"world","is_final":true,"start_ms":20,"end_ms":40,"language":"en"},{"text":"<end>","is_final":true}]}))).unwrap();
        assert_eq!(second.len(), 1);
        assert!(
            matches!(&second[0],SttEvent::Final {utterance_id:0,text,start_ms:10,end_ms:40,..} if text=="Hello world")
        );
        let eof = parser
            .parse(response(
                json!({"tokens":[{"text":"bye","is_final":true}],"finished":true}),
            ))
            .unwrap();
        assert!(matches!(&eof[0],SttEvent::Final {utterance_id:1,text,..} if text=="bye"));
    }
    #[test]
    fn protocol_error_classifies_auth_rate_limit_and_oversized_transcripts() {
        for (code, expected) in [
            (401, "PROVIDER_AUTH"),
            (429, "PROVIDER_RATE_LIMITED"),
            (500, "PROVIDER_ERROR"),
        ] {
            let e = Parser::default()
                .parse(response(
                    json!({"error_code":code,"error_message":"key-and-transcript-marker"}),
                ))
                .err()
                .unwrap();
            assert_eq!(e.code(), expected);
            assert!(!e.message.contains("marker"));
        }
        assert!(
            Parser::default()
                .parse(response(
                    json!({"tokens":[{"text":"x".repeat(32769),"is_final":true}]})
                ))
                .is_err()
        );
    }
}
