//! Session actor: source/generation fencing, bounded capture and translation,
//! content-only events, stable errors. No raw audio writer or provider messages.
use crate::settings::PreparedProvider;
use futures_util::StreamExt;
use parley_audio::{BUFFER_FRAMES, Capture, SileroVad};
use parley_provider_api::*;
use parley_store::history::{Assist, HistoryStatus, HistoryStore, Segment, SessionStore};
use serde::Serialize;
use std::{
    collections::{HashSet, VecDeque},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    sync::{mpsc, oneshot},
    task::JoinSet,
    time::Instant,
};

const IO_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_TRANSLATIONS: usize = 16;
#[derive(Clone, Debug, Serialize)]
pub struct SessionError {
    pub code: &'static str,
}
fn err(code: &'static str) -> SessionError {
    SessionError { code }
}
impl From<parley_store::history::StoreError> for SessionError {
    fn from(e: parley_store::history::StoreError) -> Self {
        err(e.code)
    }
}

#[derive(Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    #[serde(rename = "caption.partial")]
    Partial {
        segment_tmp_id: String,
        source: AudioSource,
        text: String,
    },
    #[serde(rename = "caption.final")]
    Final {
        segment_tmp_id: String,
        #[serde(flatten)]
        segment: Segment,
    },
    #[serde(rename = "translation.delta")]
    Delta {
        segment_id: String,
        lang: String,
        delta: String,
    },
    #[serde(rename = "translation.final")]
    Translation {
        segment_id: String,
        lang: String,
        text: String,
        same_language: bool,
    },
    #[serde(rename = "translation.error")]
    TranslationError {
        segment_id: String,
        lang: String,
        error_code: &'static str,
    },
    #[serde(rename = "provider.status")]
    Provider {
        kind: &'static str,
        state: &'static str,
        error_code: Option<&'static str>,
    },
    #[serde(rename = "session.gap")]
    Gap {
        source: AudioSource,
        from_ms: u64,
        to_ms: u64,
        error_code: &'static str,
    },
    #[serde(rename = "capture.status")]
    Capture {
        source: AudioSource,
        state: &'static str,
        error_code: Option<&'static str>,
    },
    #[serde(rename = "assist.done")]
    AssistDone {
        request_id: String,
        output: serde_json::Value,
    },
    #[serde(rename = "assist.error")]
    AssistError {
        request_id: String,
        error_code: &'static str,
    },
    #[serde(rename = "session.ended")]
    Ended { ended_at: u64 },
    #[serde(rename = "session.error")]
    Error { error_code: &'static str },
    #[serde(rename = "notes.ready")]
    NotesReady { session_id: String },
    #[serde(rename = "notes.error")]
    NotesFailed {
        session_id: String,
        error_code: &'static str,
    },
}
pub type EventSink = Arc<dyn Fn(Event) -> bool + Send + Sync>;
pub struct Source {
    pub source: AudioSource,
    pub capture: Capture,
}
pub struct SessionConfig {
    pub meeting_langs: Vec<LanguageTag>,
    pub output_lang: LanguageTag,
    pub consent_acked: bool,
    pub glossary: Vec<crate::glossary::GlossaryTerm>,
}
pub struct ProviderSelection {
    pub prepared: PreparedProvider,
    pub adapter_id: String,
    pub profile_id: String,
    /// AC15: set from the stored ack for this destination; a switch never reaches an unconfirmed one.
    pub consent_acked: bool,
}
#[derive(Clone)]
pub struct SessionHandle {
    pub id: String,
    pub history: HistoryStatus,
    tx: mpsc::Sender<Command>,
}
type Ack = oneshot::Sender<Result<(), SessionError>>;
enum Command {
    Target(LanguageTag, Ack),
    Switch(ProviderSelection, Ack),
    Stop(Ack),
    Llm(Arc<dyn ChatModel>, Ack),
    Catchup(
        u32,
        LanguageTag,
        oneshot::Sender<Result<String, SessionError>>,
    ),
    Reply(
        String,
        Option<LanguageTag>,
        Option<LanguageTag>,
        oneshot::Sender<Result<serde_json::Value, SessionError>>,
    ),
}
impl SessionHandle {
    pub async fn configure_llm(&self, model: Arc<dyn ChatModel>) -> Result<(), SessionError> {
        self.command(|ack| Command::Llm(model, ack)).await
    }
    pub async fn catchup(&self, minutes: u32, lang: LanguageTag) -> Result<String, SessionError> {
        if !(1..=30).contains(&minutes) {
            return Err(err("ASSIST_INPUT_INVALID"));
        }
        let (tx, rx) = oneshot::channel();
        self.tx
            .send(Command::Catchup(minutes, lang, tx))
            .await
            .map_err(|_| err("SESSION_NOT_FOUND"))?;
        rx.await.map_err(|_| err("SESSION_NOT_FOUND"))?
    }
    pub async fn reply(
        &self,
        intent: String,
        intent_lang: Option<LanguageTag>,
        target: Option<LanguageTag>,
    ) -> Result<serde_json::Value, SessionError> {
        if intent.trim().is_empty() || intent.chars().count() > 2000 {
            return Err(err("ASSIST_INPUT_INVALID"));
        }
        let (tx, rx) = oneshot::channel();
        self.tx
            .send(Command::Reply(intent, intent_lang, target, tx))
            .await
            .map_err(|_| err("SESSION_NOT_FOUND"))?;
        rx.await.map_err(|_| err("SESSION_NOT_FOUND"))?
    }

    pub async fn set_output_lang(&self, lang: LanguageTag) -> Result<(), SessionError> {
        self.command(|ack| Command::Target(lang, ack)).await
    }
    pub async fn switch_provider(&self, selection: ProviderSelection) -> Result<(), SessionError> {
        self.command(|ack| Command::Switch(selection, ack)).await
    }
    pub async fn stop(&self) -> Result<(), SessionError> {
        self.command(Command::Stop).await
    }
    async fn command(&self, make: impl FnOnce(Ack) -> Command) -> Result<(), SessionError> {
        let (tx, rx) = oneshot::channel();
        self.tx
            .send(make(tx))
            .await
            .map_err(|_| err("SESSION_NOT_FOUND"))?;
        rx.await.map_err(|_| err("SESSION_NOT_FOUND"))?
    }
}
fn options(source: AudioSource, langs: &[LanguageTag], vocabulary: &[String]) -> SttStreamOptions {
    SttStreamOptions {
        source,
        sample_rate_hz: 16000,
        language_hints: langs.to_vec(),
        vocabulary: vocabulary.to_vec(),
    }
}
async fn open(
    provider: &dyn SttProvider,
    source: AudioSource,
    langs: &[LanguageTag],
    vocabulary: &[String],
) -> Result<Box<dyn SttStream>, SessionError> {
    tokio::time::timeout(
        IO_TIMEOUT,
        provider.open_stream(options(source, langs, vocabulary)),
    )
    .await
    .map_err(|_| err("PROVIDER_TIMEOUT"))?
    .map_err(|e| err(e.code()))
}
fn millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
fn source_name(source: AudioSource) -> &'static str {
    match source {
        AudioSource::Remote => "remote",
        AudioSource::Mic => "mic",
    }
}

pub async fn start(
    config: SessionConfig,
    sources: Vec<Source>,
    stt: ProviderSelection,
    translate: ProviderSelection,
    store: HistoryStore,
    sink: EventSink,
) -> Result<SessionHandle, SessionError> {
    if !config.consent_acked {
        return Err(err("CONSENT_REQUIRED"));
    }
    if sources.is_empty()
        || sources.len() > 2
        || config.meeting_langs.len() > 2
        || sources.len() == 2 && sources[0].source == sources[1].source
    {
        return Err(err("SESSION_CONFIG_INVALID"));
    }
    let ProviderInstance::Stt(stt_provider) = stt.prepared.instance else {
        return Err(err("PROVIDER_CONFIG_INVALID"));
    };
    let ProviderInstance::Translate(translator) = translate.prepared.instance else {
        return Err(err("PROVIDER_CONFIG_INVALID"));
    };
    if config.glossary.len() > 500
        || config
            .glossary
            .iter()
            .any(|t| crate::glossary::validate(t).is_err())
    {
        return Err(err("GLOSSARY_INVALID"));
    }
    let vocabulary = crate::glossary::vocabulary(&config.glossary);
    let language_id = crate::language::LanguageId::new(&config.meeting_langs);
    let language_support = stt_provider.capabilities().language_id;
    let stt_provider: Arc<dyn SttProvider> = Arc::from(stt_provider);
    let mut ready = Vec::new();
    for source in sources {
        let stream = open(
            stt_provider.as_ref(),
            source.source,
            &config.meeting_langs,
            &vocabulary,
        )
        .await?;
        let vad = SileroVad::new().map_err(|e| err(e.0))?;
        ready.push((source, stream, vad));
    }
    let id = uuid::Uuid::new_v4().to_string();
    let started_at = millis();
    store.begin(
        &id,
        started_at,
        &serde_json::to_string(&config.meeting_langs).map_err(|_| err("SESSION_CONFIG_INVALID"))?,
        config.output_lang.as_str(),
    )?;
    store.provider(&id, "stt", &stt.adapter_id, &stt.profile_id, 0)?;
    store.provider(
        &id,
        "translate",
        &translate.adapter_id,
        &translate.profile_id,
        0,
    )?;
    let history = store.status();
    let (tx, commands) = mpsc::channel(16);
    let (input_tx, inputs) = mpsc::channel(128);
    let mut workers = JoinSet::new();
    let mut controls = Vec::new();
    let start = Instant::now();
    for (source, stream, vad) in ready {
        let (control_tx, control_rx) = mpsc::channel(4);
        controls.push((source.source, control_tx));
        workers.spawn(source_worker(
            source,
            stream,
            vad,
            stt_provider.clone(),
            config.meeting_langs.clone(),
            vocabulary.clone(),
            control_rx,
            input_tx.clone(),
            start,
        ));
    }
    drop(input_tx);
    let connected = Arc::new(AtomicBool::new(true));
    let connection = connected.clone();
    let sink: EventSink = Arc::new(move |event| {
        let ok = sink(event);
        if !ok {
            connection.store(false, Ordering::Relaxed);
        }
        ok
    });
    let actor = Actor {
        id: id.clone(),
        target: config.output_lang,
        langs: config.meeting_langs,
        glossary: config.glossary,
        vocabulary,
        language_id,
        language_support,
        store,
        sink,
        commands,
        inputs,
        workers,
        controls,
        generation: 0,
        seq: 0,
        seen: HashSet::new(),
        context: VecDeque::new(),
        translator: Arc::from(translator),
        adapter: translate.adapter_id,
        translation_generation: 0,
        translations: JoinSet::new(),
        llm: None,
        assists: JoinSet::new(),
        start,
        stopping: None,
        last_switch: 0,
        connected,
    };
    tokio::spawn(actor.run());
    Ok(SessionHandle { id, history, tx })
}

enum SourceControl {
    Replace {
        stream: Box<dyn SttStream>,
        provider: Arc<dyn SttProvider>,
        generation: u64,
    },
    Stop,
}
enum Input {
    Stt {
        source: AudioSource,
        generation: u64,
        offset: u64,
        event: SttEvent,
    },
    Status(Event),
    Done,
}
struct AssistInput {
    id: String,
    minutes: Option<u32>,
    intent: Option<String>,
    intent_lang: Option<LanguageTag>,
    lang: LanguageTag,
    reply: Option<oneshot::Sender<Result<serde_json::Value, SessionError>>>,
}
struct AssistResult {
    record: Assist,
    result: Result<serde_json::Value, SessionError>,
    reply: Option<oneshot::Sender<Result<serde_json::Value, SessionError>>>,
}
struct Actor {
    id: String,
    target: LanguageTag,
    langs: Vec<LanguageTag>,
    glossary: Vec<crate::glossary::GlossaryTerm>,
    vocabulary: Vec<String>,
    language_id: crate::language::LanguageId,
    language_support: LanguageIdSupport,
    store: HistoryStore,
    sink: EventSink,
    commands: mpsc::Receiver<Command>,
    inputs: mpsc::Receiver<Input>,
    workers: JoinSet<()>,
    controls: Vec<(AudioSource, mpsc::Sender<SourceControl>)>,
    generation: u64,
    seq: u64,
    seen: HashSet<(u64, u8, u64)>,
    context: VecDeque<ContextLine>,
    translator: Arc<dyn Translator>,
    adapter: String,
    translation_generation: u64,
    translations: JoinSet<TranslationResult>,
    llm: Option<Arc<dyn ChatModel>>,
    assists: JoinSet<AssistResult>,
    start: Instant,
    stopping: Option<(Ack, Instant)>,
    last_switch: u64,
    connected: Arc<AtomicBool>,
}
struct TranslationResult {
    id: String,
    lang: String,
    generation: u64,
    adapter: String,
    result: Result<String, &'static str>,
}
impl Actor {
    async fn run(mut self) {
        let mut done = 0;
        let mut timed_out = false;
        loop {
            if !self.connected.load(Ordering::Relaxed) {
                break;
            }
            if self.stopping.is_some()
                && done >= self.controls.len()
                && self.translations.is_empty()
            {
                break;
            }
            let deadline = self
                .stopping
                .as_ref()
                .map(|s| s.1)
                .unwrap_or_else(|| Instant::now() + Duration::from_secs(86400));
            tokio::select! {
                command=self.commands.recv()=>match command {
                    Some(Command::Llm(model,ack))=> {
                        self.llm=Some(model);
                        let _=ack.send(Ok(()));
                    }
                    Some(Command::Catchup(minutes,lang,ack))=> {
                        let request_id = uuid::Uuid::new_v4().to_string();
                        let result=self.launch_assist(AssistInput {id:request_id.clone(),minutes:Some(minutes),intent:None,intent_lang:None,lang,reply:None}).map(|_|request_id);
                        let _=ack.send(result);
                    }
                    Some(Command::Reply(intent,intent_lang,target,ack))=> {
                        self.launch_reply(intent,intent_lang,target,ack);
                    }
                    Some(Command::Target(lang,ack))=> {
                        let result=self.store.target(&self.id,lang.as_str()).map_err(SessionError::from);
                        if result.is_ok(){self.target=lang;}
                        let _=ack.send(result);
                    }
                    Some(Command::Switch(selection,ack))=> {
                        let result=if self.stopping.is_some(){Err(err("SESSION_STOPPING"))}else{self.switch(selection).await};
                        let _=ack.send(result);
                    }
                    Some(Command::Stop(ack))=> {
                        if self.stopping.is_some(){let _=ack.send(Err(err("SESSION_STOPPING")));}
                        else {
                            for (_,tx) in &self.controls {let _=tx.send(SourceControl::Stop).await;}
                            self.stopping=Some((ack,Instant::now()+Duration::from_secs(20)));
                        }
                    }
                    None=>break,
                },
                input=self.inputs.recv(), if done<self.controls.len()=>match input {
                    Some(Input::Done)=>done+=1,
                    Some(Input::Status(event))=>{
                        if let Event::Gap {source,from_ms,to_ms,error_code}= &event
                            && let Err(error)=self.store.gap(&self.id,source_name(*source),*from_ms,*to_ms,error_code) {
                                (self.sink)(Event::Error {error_code:error.code});
                        }
                        if !(self.sink)(event){break;}
                    },
                    Some(Input::Stt {source,generation,offset,event})=>{
                        if generation & 0xffff_ffff == self.generation
                            && let Err(error)=self.stt(source,generation,offset,event) {(self.sink)(Event::Error {error_code:error.code});}
                    }
                    None=>done=self.controls.len(),
                },
                Some(result)=self.assists.join_next(), if !self.assists.is_empty()=> {
                    match result {
                        Ok(mut a)=> {
                            if let Ok(output)=&a.result {
                                a.record.output=output.to_string();
                                if let Err(e)=self.store.record_assist(&a.record) {a.result=Err(e.into());}
                            }
                            if let Some(reply)=a.reply {let _=reply.send(a.result);}
                            else {match a.result {
                                Ok(output)=>{(self.sink)(Event::AssistDone {request_id:a.record.id,output});},
                                Err(e)=>{(self.sink)(Event::AssistError {request_id:a.record.id,error_code:e.code});},
                            }}
                        },
                        Err(_)=>{(self.sink)(Event::Error {error_code:"SESSION_TASK_FAILED"});},
                    }
                },
                Some(result)=self.translations.join_next(), if !self.translations.is_empty()=>{
                    match result {
                        Ok(t)=>self.translated(t),
                        Err(_)=>{(self.sink)(Event::Error {error_code:"SESSION_TASK_FAILED"});},
                    }
                },
                Some(result)=self.workers.join_next(), if !self.workers.is_empty()=>{
                    if result.is_err(){(self.sink)(Event::Error {error_code:"SESSION_TASK_FAILED"});}
                },
                _=tokio::time::sleep_until(deadline), if self.stopping.is_some()=>{timed_out=true;break;},
            }
        }
        self.assists.abort_all();
        while self.assists.join_next().await.is_some() {}
        self.workers.abort_all();
        while self.workers.join_next().await.is_some() {}
        self.translations.abort_all();
        while self.translations.join_next().await.is_some() {}
        let ended_at = millis();
        let result = self
            .store
            .end(&self.id, ended_at)
            .map_err(SessionError::from);
        let result = if timed_out && result.is_ok() {
            Err(err("PROVIDER_TIMEOUT"))
        } else {
            result
        };
        (self.sink)(Event::Ended { ended_at });
        if let Some((ack, _)) = self.stopping.take() {
            let _ = ack.send(result);
        }
    }
    fn assist_ready(&self) -> Result<Arc<dyn ChatModel>, SessionError> {
        if self.stopping.is_some() {
            return Err(err("SESSION_STOPPING"));
        }
        if self.assists.len() >= 2 {
            return Err(err("ASSIST_BUSY"));
        }
        self.llm.clone().ok_or(err("LLM_PROFILE_REQUIRED"))
    }
    fn launch_reply(
        &mut self,
        intent: String,
        intent_lang: Option<LanguageTag>,
        target: Option<LanguageTag>,
        ack: oneshot::Sender<Result<serde_json::Value, SessionError>>,
    ) {
        // Validate before moving the reply channel into a worker.
        if let Err(e) = self.assist_ready() {
            let _ = ack.send(Err(e));
            return;
        }
        let lang = target.unwrap_or_else(|| {
            self.langs
                .first()
                .cloned()
                .unwrap_or_else(|| self.target.clone())
        });
        // launch_assist reports snapshot errors through the reply channel.
        let _ = self.launch_assist(AssistInput {
            id: uuid::Uuid::new_v4().to_string(),
            minutes: None,
            intent: Some(intent),
            intent_lang,
            lang,
            reply: Some(ack),
        });
    }
    fn launch_assist(&mut self, input: AssistInput) -> Result<(), SessionError> {
        let AssistInput {
            id,
            minutes,
            intent,
            intent_lang,
            lang,
            reply,
        } = input;
        let snapshot = (|| {
            let model = self.assist_ready()?;
            let from = (self.start.elapsed().as_millis() as u64)
                .saturating_sub(u64::from(minutes.unwrap_or(3)) * 60000);
            let segments = self.store.segments_since(&self.id, from)?;
            if segments.is_empty() {
                return Err(err("ASSIST_NO_CONTEXT"));
            }
            let data = serde_json::json!({"segments":segments,"intent":intent,"intent_lang":intent_lang,"target_lang":lang});
            crate::llm::data_message(&data)?;
            Ok((model, data))
        })();
        let (model, data) = match snapshot {
            Ok(s) => s,
            Err(e) => {
                if let Some(ack) = reply {
                    let _ = ack.send(Err(e.clone()));
                }
                return Err(e);
            }
        };
        let catchup = minutes.is_some();
        let schema = if catchup {
            crate::llm::catchup_schema()
        } else {
            crate::llm::reply_schema()
        };
        let instruction = if catchup {
            "Summarize the recent meeting in target_lang with a summary and 1–5 key points."
        } else {
            "Offer 2–3 distinct replies expressing the user's intent in target_lang. Never send or speak a reply."
        };
        let record = Assist {
            id,
            session_id: self.id.clone(),
            kind: if catchup { "catchup" } else { "reply" }.into(),
            input: if catchup {
                minutes.map(|n| n.to_string())
            } else {
                intent
            },
            output: String::new(),
            created_at: millis(),
        };
        self.assists.spawn(async move {
            let result = crate::llm::structured(
                model.as_ref(),
                instruction,
                &data,
                &schema,
                Duration::from_secs(if catchup { 5 } else { 4 }),
            )
            .await;
            AssistResult {
                record,
                result,
                reply,
            }
        });
        Ok(())
    }
    fn stt(
        &mut self,
        source: AudioSource,
        generation: u64,
        offset: u64,
        event: SttEvent,
    ) -> Result<(), SessionError> {
        let utterance_id = match &event {
            SttEvent::Partial { utterance_id, .. } | SttEvent::Final { utterance_id, .. } => {
                *utterance_id
            }
        };
        let key = (
            generation,
            if source == AudioSource::Mic { 1 } else { 0 },
            utterance_id,
        );
        if self.seen.contains(&key) {
            return Ok(());
        }
        match event {
            SttEvent::Partial { text, .. } => {
                if text.len() <= 32768 {
                    (self.sink)(Event::Partial {
                        segment_tmp_id: format!(
                            "{generation}-{}-{utterance_id}",
                            source_name(source)
                        ),
                        source,
                        text,
                    });
                }
            }
            SttEvent::Final {
                text,
                start_ms,
                end_ms,
                language,
                language_confidence,
                tokens,
                ..
            } => {
                if text.trim().is_empty() || text.len() > 32768 || end_ms < start_ms {
                    return Err(err("PROVIDER_ERROR"));
                }
                let identified = self.language_id.identify(
                    &text,
                    &self.language_support,
                    language,
                    language_confidence,
                    tokens.as_deref(),
                );
                let language = identified.language;
                self.seq += 1;
                let segment = Segment {
                    id: uuid::Uuid::new_v4().to_string(),
                    session_id: self.id.clone(),
                    source: source_name(source).into(),
                    seq: self.seq,
                    start_ms: offset.saturating_add(start_ms),
                    end_ms: offset.saturating_add(end_ms),
                    lang: language.as_ref().map(|l| l.as_str().into()),
                    lang_confidence: identified.confidence,
                    lang_origin: identified.origin,
                    text,
                };
                self.store.append(&segment)?;
                self.seen.insert(key);
                (self.sink)(Event::Final {
                    segment_tmp_id: format!("{generation}-{}-{utterance_id}", source_name(source)),
                    segment: segment.clone(),
                });
                let lang = self.target.as_str().to_owned();
                if language
                    .as_ref()
                    .is_some_and(|l| crate::language::same_language(l, &self.target))
                {
                    self.store.translation(
                        &segment.id,
                        &lang,
                        Some(&segment.text),
                        "same_language",
                        &self.adapter,
                    )?;
                    (self.sink)(Event::Translation {
                        segment_id: segment.id.clone(),
                        lang,
                        text: segment.text.clone(),
                        same_language: true,
                    });
                } else if self.translations.len() >= MAX_TRANSLATIONS {
                    self.store
                        .translation(&segment.id, &lang, None, "failed", &self.adapter)?;
                    (self.sink)(Event::TranslationError {
                        segment_id: segment.id.clone(),
                        lang,
                        error_code: "TRANSLATION_BUSY",
                    });
                } else {
                    let request = TranslateRequest {
                        text: segment.text.clone(),
                        source: language.clone(),
                        target: self.target.clone(),
                        context: self
                            .context
                            .iter()
                            .map(|l| ContextLine {
                                text: l.text.clone(),
                                source: l.source,
                            })
                            .collect(),
                        glossary: if matches!(
                            self.translator.capabilities().glossary,
                            GlossarySupport::None
                        ) {
                            vec![]
                        } else {
                            crate::glossary::matched(&self.glossary, &segment.text, &self.target)
                        },
                    };
                    let provider = self.translator.clone();
                    let id = segment.id.clone();
                    let generation = self.translation_generation;
                    let adapter = self.adapter.clone();
                    self.translations.spawn(async move {
                        let result = tokio::time::timeout(IO_TIMEOUT, async {
                            let mut stream =
                                provider.translate(request).await.map_err(|e| e.code())?;
                            let mut size = 0;
                            while let Some(chunk) = stream.next().await {
                                match chunk.map_err(|e| e.code())? {
                                    TranslateChunk::Delta(s) => {
                                        size += s.len();
                                        if size > 32768 {
                                            return Err("PROVIDER_ERROR");
                                        }
                                    }
                                    TranslateChunk::Done { text } if text.len() <= 32768 => {
                                        return Ok(text);
                                    }
                                    _ => return Err("PROVIDER_ERROR"),
                                }
                            }
                            Err("PROVIDER_ERROR")
                        })
                        .await
                        .unwrap_or(Err("PROVIDER_TIMEOUT"));
                        TranslationResult {
                            id,
                            lang,
                            generation,
                            adapter,
                            result,
                        }
                    });
                }
                self.context.push_back(ContextLine {
                    text: segment.text,
                    source,
                });
                if self.context.len() > 6 {
                    self.context.pop_front();
                }
            }
        }
        Ok(())
    }
    fn translated(&self, t: TranslationResult) {
        // A retired provider cannot overwrite output after a successful swap.
        let result = if t.generation != self.translation_generation {
            Err("PROVIDER_REPLACED")
        } else {
            t.result
        };
        let stored = self.store.translation(
            &t.id,
            &t.lang,
            result.as_ref().ok().map(String::as_str),
            if result.is_ok() { "ok" } else { "failed" },
            &t.adapter,
        );
        if let Err(error) = stored {
            (self.sink)(Event::Error {
                error_code: error.code,
            });
            return;
        }
        match result {
            Ok(text) => {
                (self.sink)(Event::Translation {
                    segment_id: t.id,
                    lang: t.lang,
                    text,
                    same_language: false,
                });
            }
            Err(error_code) => {
                (self.sink)(Event::TranslationError {
                    segment_id: t.id,
                    lang: t.lang,
                    error_code,
                });
            }
        }
    }
    async fn switch(&mut self, s: ProviderSelection) -> Result<(), SessionError> {
        if !s.consent_acked {
            return Err(err("CONSENT_REQUIRED"));
        }
        let test = s.prepared.test().await;
        if !test.ok {
            return Err(err(test.error_code.unwrap_or("PROVIDER_ERROR")));
        }
        let at = (self.start.elapsed().as_millis() as u64).max(self.last_switch + 1);
        match s.prepared.instance {
            ProviderInstance::Stt(provider) => {
                if self.controls.iter().any(|(_, tx)| tx.is_closed()) {
                    return Err(err("CAPTURE_DEVICE_UNAVAILABLE"));
                }
                let provider: Arc<dyn SttProvider> = Arc::from(provider);
                let ready =
                    futures_util::future::try_join_all(self.controls.iter().map(|(source, _)| {
                        open(provider.as_ref(), *source, &self.langs, &self.vocabulary)
                    }))
                    .await?;
                let mut permits = Vec::new();
                for (_, tx) in &self.controls {
                    permits.push(
                        tx.clone()
                            .reserve_owned()
                            .await
                            .map_err(|_| err("CAPTURE_DEVICE_UNAVAILABLE"))?,
                    );
                }
                self.store
                    .provider(&self.id, "stt", &s.adapter_id, &s.profile_id, at)?;
                self.language_support = provider.capabilities().language_id;
                self.generation += 1;
                self.seen.clear();
                for (((source, _), stream), permit) in self.controls.iter().zip(ready).zip(permits)
                {
                    permit.send(SourceControl::Replace {
                        stream,
                        provider: provider.clone(),
                        generation: self.generation,
                    });
                    self.store
                        .gap(&self.id, source_name(*source), at, at, "PROVIDER_REPLACED")?;
                    (self.sink)(Event::Gap {
                        source: *source,
                        from_ms: at,
                        to_ms: at,
                        error_code: "PROVIDER_REPLACED",
                    });
                }
                (self.sink)(Event::Provider {
                    kind: "stt",
                    state: "ok",
                    error_code: None,
                });
            }
            ProviderInstance::Translate(provider) => {
                self.store
                    .provider(&self.id, "translate", &s.adapter_id, &s.profile_id, at)?;
                self.translator = Arc::from(provider);
                self.adapter = s.adapter_id;
                self.translation_generation += 1;
                (self.sink)(Event::Provider {
                    kind: "translate",
                    state: "ok",
                    error_code: None,
                });
            }
            _ => return Err(err("PROVIDER_CONFIG_INVALID")),
        }
        self.last_switch = at;
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
async fn source_worker(
    source: Source,
    initial: Box<dyn SttStream>,
    mut vad: SileroVad,
    mut provider: Arc<dyn SttProvider>,
    langs: Vec<LanguageTag>,
    vocabulary: Vec<String>,
    mut controls: mpsc::Receiver<SourceControl>,
    tx: mpsc::Sender<Input>,
    start: Instant,
) {
    let source_id = source.source;
    let (audio_tx, mut audio) = mpsc::channel(BUFFER_FRAMES);
    let mut capture = JoinSet::new();
    capture.spawn(source.capture.run(audio_tx));
    let mut stream = Some(initial);
    let mut generation = 0;
    let mut offset = start.elapsed().as_millis() as u64;
    let mut frames = 0u64;
    let mut closing = false;
    let mut close_at = None;
    let mut attempts = 0u32;
    let mut retry_at: Option<Instant> = None;
    let mut gap_from = None;
    let _ = tx
        .send(Input::Status(Event::Capture {
            source: source_id,
            state: "running",
            error_code: None,
        }))
        .await;
    loop {
        let retry_deadline =
            retry_at.unwrap_or_else(|| Instant::now() + Duration::from_secs(86400));
        let close_deadline =
            close_at.unwrap_or_else(|| Instant::now() + Duration::from_secs(86400));
        tokio::select! {
            _=tx.closed()=>break,
            _=tokio::time::sleep_until(close_deadline), if close_at.is_some()=>break,
            control=controls.recv()=>match control {
                Some(SourceControl::Replace {stream:new,provider:new_provider,generation:new_gen})=>{
                    stream=Some(new);provider=new_provider;generation=new_gen;offset=frames*20;attempts=0;retry_at=None;
                    if let Some(from_ms)=gap_from.take(){let _=tx.send(Input::Status(Event::Gap {source:source_id,from_ms,to_ms:frames*20,error_code:"PROVIDER_REPLACED"})).await;}
                }
                Some(SourceControl::Stop)=>{
                    closing=true;close_at=Some(Instant::now()+IO_TIMEOUT);audio.close();
                    if let Some(s)=&mut stream {
                        if let Err(error)=finish_stream(s.as_mut(),&mut vad).await {
                            let _=tx.send(Input::Status(Event::Provider {kind:"stt",state:"failed",error_code:Some(error.code())})).await;
                            gap_from.get_or_insert(frames*20);break;
                        }
                    }else{break;}
                }
                None=>break,
            },
            frame=audio.recv(), if !closing=> {
                match frame {
                    Some(Ok(frame))=>{
                        frames+=1;
                        match vad.push(frame) {
                            Ok(Some(frame))=>if let Some(s)=&mut stream {
                                let result=tokio::time::timeout(IO_TIMEOUT,s.send(frame)).await.unwrap_or_else(|_|Err(ProviderError::new(ProviderErrorKind::Timeout,true,"timeout")));
                                if let Err(error)=result {
                                    stream=None;gap_from.get_or_insert(frames*20);attempts+=1;
                                    retry_at=if error.retryable && attempts<=4 {Some(Instant::now()+Duration::from_millis(500 << (attempts-1)))}else{None};
                                    let _=tx.send(Input::Status(Event::Provider {kind:"stt",state:if retry_at.is_some(){"retrying"}else{"failed"},error_code:Some(error.code())})).await;
                                }
                            },
                            Ok(None)=>{},
                            Err(error)=>{let _=tx.send(Input::Status(Event::Capture {source:source_id,state:"failed",error_code:Some(error.0)})).await;break;},
                        }
                    }
                    Some(Err(error))=>{let _=tx.send(Input::Status(Event::Capture {source:source_id,state:"failed",error_code:Some(error.0)})).await;break;},
                    None=>{
                        closing=true;close_at=Some(Instant::now()+IO_TIMEOUT);
                        if let Some(s)=&mut stream {
                            if let Err(error)=finish_stream(s.as_mut(),&mut vad).await {
                                let _=tx.send(Input::Status(Event::Provider {kind:"stt",state:"failed",error_code:Some(error.code())})).await;
                                gap_from.get_or_insert(frames*20);break;
                            }
                        }else{break;}
                    }
                }
            },
            event=async {stream.as_mut().expect("guarded stream").next_event().await}, if stream.is_some()=>{
                match event {
                    Some(Ok(event))=>{attempts=0;let _=tx.send(Input::Stt {source:source_id,generation,offset,event}).await;},
                    other=>{
                        if closing {break;}
                        let error=other.and_then(Result::err).unwrap_or_else(||ProviderError::new(ProviderErrorKind::Network,true,"stream ended"));
                        stream=None;gap_from.get_or_insert(frames*20);attempts+=1;
                        retry_at=if error.retryable && attempts<=4 {Some(Instant::now()+Duration::from_millis(500 << (attempts-1)))}else{None};
                        let _=tx.send(Input::Status(Event::Provider {kind:"stt",state:if retry_at.is_some(){"retrying"}else{"failed"},error_code:Some(error.code())})).await;
                    }
                }
            },
            _=tokio::time::sleep_until(retry_deadline), if retry_at.is_some()=>{
                match open(provider.as_ref(),source_id,&langs,&vocabulary).await {
                    Ok(new)=>{
                        // Reconnects get a distinct utterance namespace too.
                        generation=generation.wrapping_add(1<<32);offset=frames*20;stream=Some(new);retry_at=None;
                        if let Some(from_ms)=gap_from.take(){let _=tx.send(Input::Status(Event::Gap {source:source_id,from_ms,to_ms:frames*20,error_code:"PROVIDER_NETWORK"})).await;}
                    }
                    Err(error)=>{attempts+=1;retry_at=if attempts<=4 {Some(Instant::now()+Duration::from_millis(500 << (attempts-1)))}else{None};
                        let _=tx.send(Input::Status(Event::Provider {kind:"stt",state:if retry_at.is_some(){"retrying"}else{"failed"},error_code:Some(error.code)})).await;
                    }
                }
            }
        }
    }
    if let Some(from_ms) = gap_from {
        let _ = tx
            .send(Input::Status(Event::Gap {
                source: source_id,
                from_ms,
                to_ms: frames * 20,
                error_code: "PROVIDER_ERROR",
            }))
            .await;
    }
    if let Some(stream) = stream {
        let _ = tokio::time::timeout(Duration::from_secs(1), stream.close()).await;
    }
    capture.abort_all();
    while capture.join_next().await.is_some() {}
    let _ = tx
        .send(Input::Status(Event::Capture {
            source: source_id,
            state: "stopped",
            error_code: None,
        }))
        .await;
    let _ = tx.send(Input::Done).await;
}

async fn finish_stream(
    stream: &mut dyn SttStream,
    vad: &mut SileroVad,
) -> Result<(), ProviderError> {
    tokio::time::timeout(IO_TIMEOUT, async {
        for frame in vad.drain() {
            stream.send(frame).await?;
        }
        stream.finish().await
    })
    .await
    .unwrap_or_else(|_| {
        Err(ProviderError::new(
            ProviderErrorKind::Timeout,
            true,
            "Speech flush timed out",
        ))
    })
}
