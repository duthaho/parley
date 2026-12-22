//! Adapter-owned bounded segmentation. Audio never leaves RAM except via ProviderHttp.
use parley_provider_api::*;
use std::future::Future;
use tokio::sync::mpsc;

pub(super) fn invalid() -> ProviderError {
    ProviderError::new(
        ProviderErrorKind::InvalidConfig,
        false,
        "Invalid speech configuration",
    )
}
fn closed() -> ProviderError {
    ProviderError::new(
        ProviderErrorKind::Network,
        true,
        "Speech input queue unavailable",
    )
}
pub(super) fn wav(samples: &[f32]) -> Vec<u8> {
    let length = (samples.len() * 2) as u32;
    let mut bytes = Vec::with_capacity(44 + length as usize);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + length).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    bytes.extend_from_slice(&16000u32.to_le_bytes());
    bytes.extend_from_slice(&32000u32.to_le_bytes());
    bytes.extend_from_slice(b"\x02\0\x10\0data");
    bytes.extend_from_slice(&length.to_le_bytes());
    for sample in samples {
        bytes.extend_from_slice(&((sample * 32767.).round() as i16).to_le_bytes());
    }
    bytes
}
pub(super) fn open<F, Fut>(
    options: SttStreamOptions,
    transcribe: F,
) -> Result<Box<dyn SttStream>, ProviderError>
where
    F: Fn(Vec<f32>) -> Fut + Send + 'static,
    Fut: Future<Output = Result<Option<(String, Option<LanguageTag>)>, ProviderError>> + Send,
{
    options.validate()?;
    if options.language_hints.len() > 2 || !options.vocabulary.is_empty() {
        return Err(invalid());
    }
    // At most 30 seconds queued and 5 seconds in the active request.
    let (input, mut frames) = mpsc::channel::<Option<AudioFrame>>(1500);
    let (events_tx, events) = mpsc::channel(64);
    let task = tokio::spawn(async move {
        let mut samples = Vec::with_capacity(80000);
        let mut silent = 0;
        let mut position = 0u64;
        let mut start = 0;
        let mut id = 0;
        while let Some(frame) = frames.recv().await {
            let eof = frame.is_none();
            if let Some(frame) = frame {
                if samples.is_empty() {
                    start = position;
                }
                position += 20;
                let quiet = frame.samples().iter().map(|x| x * x).sum::<f32>() / 320. < 0.0001;
                silent = if quiet { silent + 1 } else { 0 };
                samples.extend_from_slice(frame.samples());
            }
            // A quiet tail ends an utterance; continuous speech is capped at 5 s.
            if !samples.is_empty()
                && (eof || samples.len() >= 80000 || (silent >= 30 && samples.len() >= 3200))
            {
                let audio = std::mem::replace(&mut samples, Vec::with_capacity(80000));
                silent = 0;
                if audio.iter().any(|sample| sample.abs() > 0.001) {
                    match transcribe(audio).await {
                        Ok(Some((text, language))) => {
                            let event = SttEvent::Final {
                                utterance_id: id,
                                text,
                                start_ms: start,
                                end_ms: position,
                                language,
                                language_confidence: None,
                                tokens: None,
                            };
                            id += 1;
                            if events_tx.send(Ok(event)).await.is_err() {
                                return;
                            }
                        }
                        Ok(None) => {}
                        Err(error) => {
                            let _ = events_tx.send(Err(error)).await;
                            return;
                        }
                    }
                }
            }
            if eof {
                return;
            }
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
            return Err(invalid());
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

#[cfg(test)]
mod tests {
    use super::*;
    fn options() -> SttStreamOptions {
        SttStreamOptions {
            source: AudioSource::Remote,
            sample_rate_hz: 16000,
            language_hints: vec![],
            vocabulary: vec![],
        }
    }
    #[tokio::test]
    async fn continuous_audio_is_bounded_and_eof_flushes_remaining_audio() {
        let mut stream = open(options(), |samples| async move {
            Ok(Some((samples.len().to_string(), None)))
        })
        .unwrap();
        for _ in 0..251 {
            stream
                .send(AudioFrame::new([0.5; 320]).unwrap())
                .await
                .unwrap();
        }
        stream.finish().await.unwrap();
        stream.finish().await.unwrap();
        assert!(
            stream
                .send(AudioFrame::new([0.5; 320]).unwrap())
                .await
                .is_err()
        );
        assert!(
            matches!(stream.next_event().await,Some(Ok(SttEvent::Final {utterance_id:0,start_ms:0,end_ms:5000,text,..})) if text=="80000")
        );
        assert!(
            matches!(stream.next_event().await,Some(Ok(SttEvent::Final {utterance_id:1,start_ms:5000,end_ms:5020,text,..})) if text=="320")
        );
        assert!(stream.next_event().await.is_none());
        stream.close().await.unwrap();
    }
    #[tokio::test]
    async fn silence_tail_flushes_before_eof_and_empty_stream_produces_no_event() {
        let mut stream = open(options(), |_| async { Ok(Some(("hello".into(), None))) }).unwrap();
        stream
            .send(AudioFrame::new([0.5; 320]).unwrap())
            .await
            .unwrap();
        for _ in 0..30 {
            stream
                .send(AudioFrame::new([0.; 320]).unwrap())
                .await
                .unwrap();
        }
        let event = tokio::time::timeout(std::time::Duration::from_secs(1), stream.next_event())
            .await
            .unwrap();
        assert!(matches!(
            event,
            Some(Ok(SttEvent::Final { end_ms: 620, .. }))
        ));
        stream.finish().await.unwrap();
        assert!(stream.next_event().await.is_none());
        let mut empty = open(options(), |_| async {
            panic!("silent input must not call provider");
            #[allow(unreachable_code)]
            Ok(None)
        })
        .unwrap();
        empty.finish().await.unwrap();
        assert!(empty.next_event().await.is_none());
    }
    #[test]
    fn wav_header_and_pcm_are_valid() {
        let bytes = wav(&[1., -1., 0.]);
        assert_eq!(bytes.len(), 50);
        assert_eq!(&bytes[..4], b"RIFF");
        assert_eq!(&bytes[8..16], b"WAVEfmt ");
        assert_eq!(&bytes[40..44], &6u32.to_le_bytes());
        assert_eq!(&bytes[44..], &[255, 127, 1, 128, 0, 0]);
    }

    #[tokio::test]
    async fn close_and_drop_cancel_in_flight_recognition() {
        use std::sync::Arc;
        use tokio::sync::Notify;
        struct Cancelled(Arc<Notify>);
        impl Drop for Cancelled {
            fn drop(&mut self) {
                self.0.notify_one();
            }
        }
        for explicit_close in [true, false] {
            let started = Arc::new(Notify::new());
            let cancelled = Arc::new(Notify::new());
            let notify_started = started.clone();
            let notify_cancelled = cancelled.clone();
            let mut stream = open(options(), move |_| {
                let started = notify_started.clone();
                let cancelled = notify_cancelled.clone();
                async move {
                    let _guard = Cancelled(cancelled);
                    started.notify_one();
                    std::future::pending().await
                }
            })
            .unwrap();
            for _ in 0..250 {
                stream
                    .send(AudioFrame::new([0.5; 320]).unwrap())
                    .await
                    .unwrap();
            }
            tokio::time::timeout(std::time::Duration::from_secs(5), started.notified())
                .await
                .unwrap();
            if explicit_close {
                stream.close().await.unwrap();
            } else {
                drop(stream);
            }
            tokio::time::timeout(std::time::Duration::from_secs(5), cancelled.notified())
                .await
                .expect("recognition must be cancelled when its stream is closed or dropped");
        }
    }

    #[tokio::test]
    async fn stalled_recognition_reports_queue_overflow_without_blocking() {
        use std::sync::Arc;
        use tokio::sync::Notify;
        let started = Arc::new(Notify::new());
        let notify_started = started.clone();
        let mut stream = open(options(), move |_| {
            let started = notify_started.clone();
            async move {
                started.notify_one();
                std::future::pending().await
            }
        })
        .unwrap();
        for _ in 0..250 {
            stream
                .send(AudioFrame::new([0.5; 320]).unwrap())
                .await
                .unwrap();
        }
        tokio::time::timeout(std::time::Duration::from_secs(5), started.notified())
            .await
            .unwrap();
        let mut accepted = 0;
        let error = loop {
            let result = tokio::time::timeout(
                std::time::Duration::from_secs(5),
                stream.send(AudioFrame::new([0.5; 320]).unwrap()),
            )
            .await
            .expect("full queue must not block capture");
            match result {
                Ok(()) => {
                    accepted += 1;
                    assert!(accepted <= 1500, "queued audio must not exceed 30 seconds");
                }
                Err(error) => break error,
            }
        };
        assert!(accepted > 0);
        assert_eq!(error.code(), "PROVIDER_NETWORK");
        assert!(error.retryable);
        // EOF must report failure too when it cannot be queued.
        assert!(stream.finish().await.is_err());
        stream.close().await.unwrap();
    }
}
