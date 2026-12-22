use super::output_error;
use parley_provider_api::*;
use std::collections::VecDeque;
use tokio::sync::mpsc;

fn closed() -> ProviderError {
    ProviderError::new(
        ProviderErrorKind::Network,
        true,
        "Azure speech input unavailable",
    )
}
fn timestamp() -> Result<String, ProviderError> {
    time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .map_err(|_| output_error())
}
fn headers(path: &str, id: &str, content_type: Option<&str>) -> Result<String, ProviderError> {
    let mut text = format!(
        "Path:{path}\r\nX-RequestId:{id}\r\nX-Timestamp:{}\r\n",
        timestamp()?
    );
    if let Some(content_type) = content_type {
        text.push_str(&format!("Content-Type:{content_type}\r\n"));
    }
    Ok(text)
}
fn audio(id: &str, bytes: &[u8], eof: bool) -> Result<WsMessage, ProviderError> {
    let header = headers("audio", id, if eof { None } else { Some("audio/x-wav") })?;
    let mut payload = Vec::with_capacity(2 + header.len() + bytes.len());
    payload.extend_from_slice(&(header.len() as u16).to_be_bytes());
    payload.extend_from_slice(header.as_bytes());
    payload.extend_from_slice(bytes);
    Ok(WsMessage::Binary(payload.into()))
}
fn wave_header() -> Vec<u8> {
    let mut bytes = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0".to_vec();
    bytes.extend_from_slice(&16000u32.to_le_bytes());
    bytes.extend_from_slice(&32000u32.to_le_bytes());
    bytes.extend_from_slice(b"\x02\0\x10\0data\0\0\0\0");
    bytes
}
async fn begin(socket: &mut WsConnection, id: &str, config: bool) -> Result<(), ProviderError> {
    if config {
        let body = serde_json::json!({"context":{"system":{"name":"Parley","version":"0.1"},"os":{"platform":std::env::consts::OS},"audio":{"source":{"type":"Stream"}}}});
        socket
            .send(WsMessage::Text(format!(
                "{}\r\n{body}",
                headers("speech.config", id, Some("application/json"))?
            )))
            .await?;
    }
    socket.send(audio(id, &wave_header(), false)?).await
}
pub(super) async fn open(mut socket: WsConnection) -> Result<Box<dyn SttStream>, ProviderError> {
    let id = uuid::Uuid::new_v4().simple().to_string();
    begin(&mut socket, &id, true).await?;
    let (input, frames) = mpsc::channel(1500);
    let (tx, events) = mpsc::channel(64);
    let task = tokio::spawn(async move {
        if let Err(error) = pump(socket, frames, &tx, id).await {
            let _ = tx.send(Err(error)).await;
        }
    });
    Ok(Box::new(Stream {
        input,
        events,
        task,
        finished: false,
    }))
}
struct Stream {
    input: mpsc::Sender<Option<AudioFrame>>,
    events: mpsc::Receiver<Result<SttEvent, ProviderError>>,
    task: tokio::task::JoinHandle<()>,
    finished: bool,
}
impl Drop for Stream {
    fn drop(&mut self) {
        self.task.abort();
    }
}
#[async_trait]
impl SttStream for Stream {
    async fn send(&mut self, frame: AudioFrame) -> Result<(), ProviderError> {
        if self.finished {
            return Err(super::invalid());
        }
        self.input.try_send(Some(frame)).map_err(|_| closed())
    }
    async fn next_event(&mut self) -> Option<Result<SttEvent, ProviderError>> {
        self.events.recv().await
    }
    async fn finish(&mut self) -> Result<(), ProviderError> {
        if !self.finished {
            self.input.try_send(None).map_err(|_| closed())?;
            self.finished = true;
        }
        Ok(())
    }
    async fn close(self: Box<Self>) -> Result<(), ProviderError> {
        Ok(())
    }
}
struct Sent {
    at_ms: u64,
    bytes: Vec<u8>,
}
async fn pump(
    mut socket: WsConnection,
    mut frames: mpsc::Receiver<Option<AudioFrame>>,
    events: &mpsc::Sender<Result<SttEvent, ProviderError>>,
    mut id: String,
) -> Result<(), ProviderError> {
    let mut eof = false;
    let mut utterance = 0;
    let mut sent_ms = 0u64;
    let mut base_ms = 0u64;
    let mut replay = VecDeque::<Sent>::new();
    loop {
        tokio::select! {
            _=events.closed()=>return Ok(()),
            frame=frames.recv(),if !eof=> {
                let Some(frame)=frame else {return Ok(());};
                if let Some(frame)=frame {
                    // Keep only unacknowledged audio for turn transitions, at most 30 s.
                    if replay.len()>=1500 {return Err(closed());}
                    let bytes:Vec<u8>=frame.samples().iter().flat_map(|sample|((*sample*32767.).round() as i16).to_le_bytes()).collect();
                    socket.send(audio(&id,&bytes,false)?).await?;
                    replay.push_back(Sent {at_ms:sent_ms,bytes});sent_ms+=20;
                } else {socket.send(audio(&id,&[],true)?).await?;eof=true;}
            }
            message=socket.next()=> {
                match message {
                    Some(Ok(WsMessage::Text(text)))=> {
                        let (path,body)=parse_message(&text,&id)?;
                        match path.as_str() {
                            "speech.hypothesis"|"speech.phrase"=> {
                                let value:serde_json::Value=serde_json::from_str(body).map_err(|_|output_error())?;
                                if path=="speech.phrase" {
                                    let status=value["RecognitionStatus"].as_str().ok_or_else(output_error)?;
                                    if !matches!(status,"Success"|"NoMatch"|"InitialSilenceTimeout"|"BabbleTimeout"|"EndOfDictation") {return Err(output_error());}
                                    let start=value["Offset"].as_u64().ok_or_else(output_error)?/10000;
                                    let duration=value["Duration"].as_u64().ok_or_else(output_error)?/10000;
                                    let start_ms=base_ms.checked_add(start).ok_or_else(output_error)?;
                                    let end_ms=start_ms.checked_add(duration).filter(|end|*end<=sent_ms).ok_or_else(output_error)?;
                                    while replay.front().is_some_and(|frame|frame.at_ms+20<=end_ms) {replay.pop_front();}
                                    if status=="Success" {
                                        let text=valid_text(&value,"DisplayText")?;
                                        if events.send(Ok(SttEvent::Final {utterance_id:utterance,text,start_ms,end_ms,language:None,language_confidence:None,tokens:None})).await.is_err() {return Ok(());}
                                        utterance+=1;
                                    }
                                } else {
                                    let text=valid_text(&value,"Text")?;
                                    if events.send(Ok(SttEvent::Partial {utterance_id:utterance,text})).await.is_err() {return Ok(());}
                                }
                            }
                            "turn.end"=> {
                                if eof {return socket.close().await;}
                                id=uuid::Uuid::new_v4().simple().to_string();
                                base_ms=replay.front().map(|frame|frame.at_ms).unwrap_or(sent_ms);
                                begin(&mut socket,&id,false).await?;
                                for frame in &replay {socket.send(audio(&id,&frame.bytes,false)?).await?;}
                            }
                            "turn.start"|"speech.startdetected"|"speech.enddetected"=>{},
                            _=>return Err(output_error()),
                        }
                    }
                    Some(Ok(WsMessage::Ping(bytes)))=>socket.send(WsMessage::Pong(bytes)).await?,
                    Some(Ok(WsMessage::Pong(_)))=>{},
                    Some(Err(error))=>return Err(error),
                    _=>return Err(closed()),
                }
            }
        }
    }
}
fn valid_text(value: &serde_json::Value, key: &str) -> Result<String, ProviderError> {
    value[key]
        .as_str()
        .filter(|text| !text.trim().is_empty() && text.len() <= 32768)
        .map(str::to_owned)
        .ok_or_else(output_error)
}
fn parse_message<'a>(text: &'a str, id: &str) -> Result<(String, &'a str), ProviderError> {
    let (headers, body) = text.split_once("\r\n\r\n").ok_or_else(output_error)?;
    if headers.len() > 8192 {
        return Err(output_error());
    }
    let mut path = None;
    let mut request = None;
    for line in headers.split("\r\n") {
        let (name, value) = line.split_once(':').ok_or_else(output_error)?;
        if name.eq_ignore_ascii_case("Path") {
            if path.is_some() {
                return Err(output_error());
            }
            path = Some(value.trim().to_ascii_lowercase());
        }
        if name.eq_ignore_ascii_case("X-RequestId") {
            if request.is_some() {
                return Err(output_error());
            }
            request = Some(value.trim());
        }
    }
    if request != Some(id) {
        return Err(output_error());
    }
    Ok((path.ok_or_else(output_error)?, body))
}
