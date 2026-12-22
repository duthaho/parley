use parley_audio::Capture;
use parley_core::{session::*, settings::PreparedProvider};
use parley_provider_api::*;
use parley_store::history::HistoryStore;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};
use tokio::sync::mpsc;

type Opened = Arc<Mutex<Vec<mpsc::Sender<Result<SttEvent, ProviderError>>>>>;
struct Speech {
    opened: Opened,
    frames: Arc<AtomicUsize>,
    fail_health: bool,
}
struct Stream {
    events: mpsc::Receiver<Result<SttEvent, ProviderError>>,
    frames: Arc<AtomicUsize>,
    finished: bool,
}
#[async_trait]
impl SttProvider for Speech {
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
    async fn health_check(&self) -> Result<(), ProviderError> {
        if self.fail_health {
            Err(ProviderError::new(
                ProviderErrorKind::Auth,
                false,
                "secret-marker",
            ))
        } else {
            Ok(())
        }
    }
    async fn open_stream(&self, _: SttStreamOptions) -> Result<Box<dyn SttStream>, ProviderError> {
        let (tx, events) = mpsc::channel(16);
        self.opened.lock().unwrap().push(tx);
        Ok(Box::new(Stream {
            events,
            frames: self.frames.clone(),
            finished: false,
        }))
    }
}
#[async_trait]
impl SttStream for Stream {
    async fn send(&mut self, _: AudioFrame) -> Result<(), ProviderError> {
        self.frames.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
    async fn next_event(&mut self) -> Option<Result<SttEvent, ProviderError>> {
        if self.finished && self.events.is_empty() {
            None
        } else {
            self.events.recv().await
        }
    }
    async fn finish(&mut self) -> Result<(), ProviderError> {
        self.finished = true;
        Ok(())
    }
    async fn close(self: Box<Self>) -> Result<(), ProviderError> {
        Ok(())
    }
}
struct Translation {
    delay: std::time::Duration,
    fail: bool,
}
#[async_trait]
impl Translator for Translation {
    fn capabilities(&self) -> TranslateCapabilities {
        TranslateCapabilities {
            streaming: false,
            glossary: GlossarySupport::None,
            context: true,
            languages: LanguageSet::Any,
        }
    }
    async fn translate(&self, req: TranslateRequest) -> Result<TranslateStream, ProviderError> {
        tokio::time::sleep(self.delay).await;
        if self.fail {
            return Err(ProviderError::new(
                ProviderErrorKind::Timeout,
                false,
                "secret-marker",
            ));
        }
        Ok(Box::pin(futures_util::stream::once(async move {
            Ok(TranslateChunk::Done {
                text: format!("{}:{}", req.target.as_str(), req.text),
            })
        })))
    }
    async fn health_check(&self) -> Result<(), ProviderError> {
        Ok(())
    }
}
fn select(instance: ProviderInstance) -> ProviderSelection {
    ProviderSelection {
        prepared: PreparedProvider {
            instance,
            http: ProviderHttp::new(SecretMap::default(), false),
        },
        adapter_id: "test".into(),
        profile_id: "test".into(),
        consent_acked: true,
    }
}
fn speech(opened: Opened, frames: Arc<AtomicUsize>, fail_health: bool) -> ProviderSelection {
    select(ProviderInstance::Stt(Box::new(Speech {
        opened,
        frames,
        fail_health,
    })))
}
fn translation(delay_ms: u64, fail: bool) -> ProviderSelection {
    select(ProviderInstance::Translate(Box::new(Translation {
        delay: std::time::Duration::from_millis(delay_ms),
        fail,
    })))
}
fn final_event(id: u64, text: &str) -> SttEvent {
    SttEvent::Final {
        utterance_id: id,
        text: text.into(),
        start_ms: 0,
        end_ms: 20,
        language: Some(LanguageTag::parse("en").unwrap()),
        language_confidence: None,
        tokens: None,
    }
}
async fn wait(events: &Arc<Mutex<Vec<Event>>>, predicate: impl Fn(&[Event]) -> bool) {
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            if predicate(&events.lock().unwrap()) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
}
fn fixture() -> std::path::PathBuf {
    let dir = std::env::current_dir()
        .unwrap()
        .join("output")
        .join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("input.wav");
    let mut wav = hound::WavWriter::create(
        &path,
        hound::WavSpec {
            channels: 1,
            sample_rate: 16000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )
    .unwrap();
    for _ in 0..160000 {
        wav.write_sample(0i16).unwrap();
    }
    wav.finalize().unwrap();
    path
}
fn config() -> SessionConfig {
    SessionConfig {
        meeting_langs: vec![LanguageTag::parse("en").unwrap()],
        output_lang: LanguageTag::parse("vi").unwrap(),
        consent_acked: true,
    }
}

#[tokio::test]
async fn wav_vad_caption_translation_switch_preserves_transcript_and_never_writes_audio() {
    let file = fixture();
    let dir = file.parent().unwrap();
    let events = Arc::new(Mutex::new(Vec::new()));
    let output = events.clone();
    let opened = Opened::default();
    let frames = Arc::new(AtomicUsize::new(0));
    let handle = start(
        config(),
        vec![Source {
            source: AudioSource::Remote,
            capture: Capture::wav(&file).unwrap(),
        }],
        speech(opened.clone(), frames.clone(), false),
        translation(0, false),
        HistoryStore::ephemeral("KEYCHAIN_UNAVAILABLE").unwrap(),
        Arc::new(move |e| {
            output.lock().unwrap().push(e);
            true
        }),
    )
    .await
    .unwrap();
    assert_eq!(handle.history.mode, "ephemeral");
    let first = opened.lock().unwrap()[0].clone();
    first
        .send(Ok(SttEvent::Partial {
            utterance_id: 1,
            text: "<img src=x onerror=bad()>".into(),
        }))
        .await
        .unwrap();
    first
        .send(Ok(final_event(1, "<img src=x onerror=bad()>")))
        .await
        .unwrap();
    first.send(Ok(final_event(1, "duplicate"))).await.unwrap();
    wait(&events, |e| {
        e.iter().any(|e| matches!(e, Event::Translation { .. }))
    })
    .await;
    assert_eq!(
        handle
            .switch_provider(speech(Opened::default(), frames.clone(), true))
            .await
            .unwrap_err()
            .code,
        "PROVIDER_AUTH"
    );
    handle
        .set_output_lang(LanguageTag::parse("fr").unwrap())
        .await
        .unwrap();
    let replacement = Opened::default();
    handle
        .switch_provider(speech(replacement.clone(), frames.clone(), false))
        .await
        .unwrap();
    let _ = first.send(Ok(final_event(2, "retired"))).await;
    let next = replacement.lock().unwrap()[0].clone();
    next.send(Ok(final_event(1, "new provider"))).await.unwrap();
    wait(&events, |e| {
        e.iter()
            .any(|e| matches!(e,Event::Translation{lang,..} if lang=="fr"))
    })
    .await;
    handle.switch_provider(translation(0, true)).await.unwrap();
    next.send(Ok(final_event(2, "original survives")))
        .await
        .unwrap();
    wait(&events, |e| {
        e.iter().any(|e| {
            matches!(
                e,
                Event::TranslationError {
                    error_code: "PROVIDER_TIMEOUT",
                    ..
                }
            )
        })
    })
    .await;
    tokio::time::sleep(std::time::Duration::from_millis(160)).await;
    handle.stop().await.unwrap();
    assert!(frames.load(Ordering::Relaxed) > 0);
    let events = events.lock().unwrap();
    let finals: Vec<_> = events
        .iter()
        .filter_map(|e| {
            if let Event::Final { segment, .. } = e {
                Some(segment)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(finals.len(), 3);
    assert_eq!(finals[0].text, "<img src=x onerror=bad()>");
    assert_eq!(finals[2].text, "original survives");
    assert_eq!(finals[2].seq, 3);
    assert_eq!(std::fs::read_dir(dir).unwrap().count(), 1); // only the supplied fixture
    drop(events);
    std::fs::remove_dir_all(dir).unwrap();
}
#[tokio::test]
async fn retired_translation_cannot_overwrite_after_switch() {
    let file = fixture();
    let events = Arc::new(Mutex::new(Vec::new()));
    let output = events.clone();
    let opened = Opened::default();
    let handle = start(
        config(),
        vec![Source {
            source: AudioSource::Mic,
            capture: Capture::wav(&file).unwrap(),
        }],
        speech(opened.clone(), Arc::new(AtomicUsize::new(0)), false),
        translation(100, false),
        HistoryStore::ephemeral("KEYCHAIN_LOCKED").unwrap(),
        Arc::new(move |e| {
            output.lock().unwrap().push(e);
            true
        }),
    )
    .await
    .unwrap();
    let sender = opened.lock().unwrap()[0].clone();
    sender
        .send(Ok(final_event(0, "old translation")))
        .await
        .unwrap();
    wait(&events, |e| {
        e.iter().any(|e| matches!(e, Event::Final { .. }))
    })
    .await;
    handle.switch_provider(translation(0, false)).await.unwrap();
    wait(&events, |e| {
        e.iter().any(|e| {
            matches!(
                e,
                Event::TranslationError {
                    error_code: "PROVIDER_REPLACED",
                    ..
                }
            )
        })
    })
    .await;
    assert!(
        !events
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, Event::Translation { .. }))
    );
    handle.stop().await.unwrap();
    std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
}

#[tokio::test]
async fn remote_and_mic_keep_independent_ids_and_retry_accepts_new_stream_generation() {
    let file = fixture();
    let events = Arc::new(Mutex::new(Vec::new()));
    let output = events.clone();
    let opened = Opened::default();
    let sources = vec![
        Source {
            source: AudioSource::Remote,
            capture: Capture::wav(&file).unwrap(),
        },
        Source {
            source: AudioSource::Mic,
            capture: Capture::wav(&file).unwrap(),
        },
    ];
    let handle = start(
        config(),
        sources,
        speech(opened.clone(), Arc::new(AtomicUsize::new(0)), false),
        translation(0, false),
        HistoryStore::ephemeral("KEYCHAIN_UNAVAILABLE").unwrap(),
        Arc::new(move |e| {
            output.lock().unwrap().push(e);
            true
        }),
    )
    .await
    .unwrap();
    let remote = opened.lock().unwrap()[0].clone();
    let mic = opened.lock().unwrap()[1].clone();
    remote.send(Ok(final_event(0, "remote"))).await.unwrap();
    mic.send(Ok(final_event(0, "mic"))).await.unwrap();
    wait(&events, |e| {
        e.iter()
            .filter(|e| matches!(e, Event::Final { .. }))
            .count()
            == 2
    })
    .await;
    remote
        .send(Err(ProviderError::new(
            ProviderErrorKind::Network,
            true,
            "secret-marker",
        )))
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            if opened.lock().unwrap().len() == 3 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let recovered = opened.lock().unwrap()[2].clone();
    recovered
        .send(Ok(final_event(0, "recovered")))
        .await
        .unwrap();
    wait(&events, |e| {
        e.iter()
            .filter(|e| matches!(e, Event::Final { .. }))
            .count()
            == 3
    })
    .await;
    handle.stop().await.unwrap();
    let e = events.lock().unwrap();
    let finals: Vec<_> = e
        .iter()
        .filter_map(|e| {
            if let Event::Final { segment, .. } = e {
                Some(segment)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(finals.len(), 3);
    assert!(finals.iter().any(|s| s.source == "mic" && s.text == "mic"));
    assert!(
        finals
            .iter()
            .any(|s| s.source == "remote" && s.text == "recovered")
    );
    assert!(
        !serde_json::to_string(&*e)
            .unwrap()
            .contains("secret-marker")
    );
    drop(e);
    std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
}

#[tokio::test]
async fn consent_required_before_any_stream_or_capture_task_starts() {
    let file = fixture();
    let opened = Opened::default();
    let frames = Arc::new(AtomicUsize::new(0));
    let mut config = config();
    config.consent_acked = false;
    let result = start(
        config,
        vec![Source {
            source: AudioSource::Remote,
            capture: Capture::wav(&file).unwrap(),
        }],
        speech(opened.clone(), frames.clone(), false),
        translation(0, false),
        HistoryStore::ephemeral("KEYCHAIN_UNAVAILABLE").unwrap(),
        Arc::new(|_| true),
    )
    .await;
    assert_eq!(result.err().unwrap().code, "CONSENT_REQUIRED");
    assert!(opened.lock().unwrap().is_empty());
    assert_eq!(frames.load(Ordering::Relaxed), 0);
    std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
}

#[tokio::test]
async fn switch_to_unconfirmed_destination_is_refused_before_any_contact() {
    let file = fixture();
    let events = Arc::new(Mutex::new(Vec::new()));
    let output = events.clone();
    let handle = start(
        config(),
        vec![Source {
            source: AudioSource::Remote,
            capture: Capture::wav(&file).unwrap(),
        }],
        speech(Opened::default(), Arc::new(AtomicUsize::new(0)), false),
        translation(0, false),
        HistoryStore::ephemeral("KEYCHAIN_UNAVAILABLE").unwrap(),
        Arc::new(move |e| {
            output.lock().unwrap().push(e);
            true
        }),
    )
    .await
    .unwrap();

    // fail_health=true: reaching the health check would report PROVIDER_AUTH instead.
    let unconfirmed = Opened::default();
    let mut stt = speech(unconfirmed.clone(), Arc::new(AtomicUsize::new(0)), true);
    stt.consent_acked = false;
    assert_eq!(
        handle.switch_provider(stt).await.unwrap_err().code,
        "CONSENT_REQUIRED"
    );
    assert!(unconfirmed.lock().unwrap().is_empty(), "no stream opened");
    let mut tr = translation(0, false);
    tr.consent_acked = false;
    assert_eq!(
        handle.switch_provider(tr).await.unwrap_err().code,
        "CONSENT_REQUIRED"
    );
    assert!(
        !events
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, Event::Provider { state: "ok", .. }))
    );

    let confirmed = Opened::default();
    handle
        .switch_provider(speech(
            confirmed.clone(),
            Arc::new(AtomicUsize::new(0)),
            false,
        ))
        .await
        .unwrap();
    assert_eq!(confirmed.lock().unwrap().len(), 1);
    handle.switch_provider(translation(0, false)).await.unwrap();
    handle.stop().await.unwrap();
    std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
}
