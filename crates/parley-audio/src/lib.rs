//! Read-only WAV replay and Linux PulseAudio/PipeWire capture. Never writes audio.
mod vad;
use parley_provider_api::AudioFrame;
use std::{path::Path, process::Stdio, time::Duration};
use tokio::{io::AsyncReadExt, process::Child, sync::mpsc};
pub use vad::SileroVad;

pub const BUFFER_FRAMES: usize = 1_500; // 30 seconds at 20 ms.
#[derive(Clone, Copy, Debug)]
pub struct AudioError(pub &'static str);

pub enum Capture {
    Wav(Box<hound::WavReader<std::io::BufReader<std::fs::File>>>),
    Pulse {
        device: String,
        child: Option<Box<Child>>,
    },
}
impl Capture {
    pub fn wav(path: &Path) -> Result<Self, AudioError> {
        let reader =
            hound::WavReader::open(path).map_err(|_| AudioError("CAPTURE_FILE_INVALID"))?;
        let spec = reader.spec();
        if spec.channels != 1
            || spec.sample_rate != 16_000
            || spec.bits_per_sample != 16
            || spec.sample_format != hound::SampleFormat::Int
        {
            return Err(AudioError("CAPTURE_FILE_INVALID"));
        }
        Ok(Self::Wav(Box::new(reader)))
    }
    /// Pulse monitor source for remote audio; device is one argument, no shell.
    pub async fn pulse(device: Option<&str>, remote: bool) -> Result<Self, AudioError> {
        if !cfg!(target_os = "linux") {
            return Err(AudioError("CAPTURE_UNSUPPORTED"));
        }
        let device = match device {
            Some(d) if !d.is_empty() && d.len() <= 512 && !d.starts_with('-') => d.to_owned(),
            Some(_) => return Err(AudioError("CAPTURE_DEVICE_UNAVAILABLE")),
            None => {
                let result = tokio::time::timeout(
                    Duration::from_secs(5),
                    tokio::process::Command::new("pactl")
                        .arg(if remote {
                            "get-default-sink"
                        } else {
                            "get-default-source"
                        })
                        .kill_on_drop(true)
                        .output(),
                )
                .await
                .map_err(|_| AudioError("CAPTURE_DEVICE_UNAVAILABLE"))?
                .map_err(|_| AudioError("CAPTURE_DEVICE_UNAVAILABLE"))?;
                if !result.status.success() {
                    return Err(AudioError("CAPTURE_DEVICE_UNAVAILABLE"));
                }
                let name = String::from_utf8(result.stdout)
                    .map_err(|_| AudioError("CAPTURE_DEVICE_UNAVAILABLE"))?;
                if remote {
                    format!("{}.monitor", name.trim())
                } else {
                    name.trim().into()
                }
            }
        };
        Ok(Self::Pulse {
            device,
            child: None,
        })
    }
    fn spawn_pulse(device: &str) -> Result<Child, AudioError> {
        tokio::process::Command::new("parec")
            .args([
                "--raw",
                "--format=s16le",
                "--rate=16000",
                "--channels=1",
                "--latency-msec=20",
                "--device",
                device,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|_| AudioError("CAPTURE_DEVICE_UNAVAILABLE"))
    }
    pub async fn next_frame(&mut self) -> Result<Option<AudioFrame>, AudioError> {
        let mut samples = [0.; 320];
        match self {
            Self::Wav(reader) => {
                let mut count = 0;
                for slot in &mut samples {
                    match reader.samples::<i16>().next() {
                        Some(Ok(v)) => {
                            *slot = f32::from(v) / 32768.;
                            count += 1;
                        }
                        Some(Err(_)) => return Err(AudioError("CAPTURE_FILE_INVALID")),
                        None => break,
                    }
                }
                if count == 0 {
                    return Ok(None);
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            Self::Pulse { device, child } => {
                if child.is_none() {
                    *child = Some(Box::new(Self::spawn_pulse(device)?));
                }
                let child = child
                    .as_mut()
                    .ok_or(AudioError("CAPTURE_DEVICE_UNAVAILABLE"))?;
                let mut bytes = [0u8; 640];
                child
                    .stdout
                    .as_mut()
                    .ok_or(AudioError("CAPTURE_DEVICE_UNAVAILABLE"))?
                    .read_exact(&mut bytes)
                    .await
                    .map_err(|_| AudioError("CAPTURE_DEVICE_UNAVAILABLE"))?;
                for (slot, bytes) in samples.iter_mut().zip(bytes.as_chunks::<2>().0) {
                    *slot = f32::from(i16::from_le_bytes([bytes[0], bytes[1]])) / 32768.;
                }
            }
        }
        AudioFrame::new(samples)
            .map(Some)
            .map_err(|_| AudioError("CAPTURE_FILE_INVALID"))
    }
    pub async fn run(mut self, tx: mpsc::Sender<Result<AudioFrame, AudioError>>) {
        loop {
            let frame =
                tokio::select! { _ = tx.closed() => break, frame = self.next_frame() => frame };
            let failed = frame.is_err();
            let Some(frame) = frame.transpose() else {
                break;
            };
            match tx.try_send(frame) {
                Ok(()) => {}
                Err(mpsc::error::TrySendError::Full(_)) => {
                    let _ = tx.send(Err(AudioError("CAPTURE_BUFFER_OVERFLOW"))).await;
                    break;
                }
                Err(_) => break,
            }
            if failed {
                break;
            }
        }
        if let Self::Pulse {
            child: Some(child), ..
        } = &mut self
        {
            let _ = child.kill().await;
            let _ = child.wait().await;
        }
    }
}
