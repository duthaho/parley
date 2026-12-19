use crate::AudioError;
use ort::{session::Session, value::Tensor};
use parley_provider_api::AudioFrame;
use std::collections::VecDeque;

/// Silero v5.1.2. 100 ms pre-roll, 300 ms hangover; suppressed frames become
/// zeros, preserving the provider's capture clock and endpoint detection.
pub struct SileroVad {
    model: Session,
    state: Vec<f32>,
    context: Vec<f32>,
    pending: VecDeque<AudioFrame>,
    input: VecDeque<f32>,
    hangover: u8,
}
fn failed(_: impl std::fmt::Display) -> AudioError {
    AudioError("VAD_UNAVAILABLE")
}
impl SileroVad {
    pub fn new() -> Result<Self, AudioError> {
        let model = Session::builder()
            .map_err(failed)?
            .with_intra_threads(1)
            .map_err(failed)?
            .commit_from_memory(include_bytes!("../assets/silero_vad.onnx"))
            .map_err(failed)?;
        Ok(Self {
            model,
            state: vec![0.; 256],
            context: vec![0.; 64],
            pending: VecDeque::new(),
            input: VecDeque::new(),
            hangover: 0,
        })
    }
    pub fn push(&mut self, frame: AudioFrame) -> Result<Option<AudioFrame>, AudioError> {
        self.input.extend(frame.samples());
        self.pending.push_back(frame);
        while self.input.len() >= 512 {
            let mut input = self.context.clone();
            input.extend(self.input.drain(..512));
            self.context.copy_from_slice(&input[512..]);
            let outputs = self.model.run(ort::inputs![
                "input" => Tensor::from_array(([1, 576], input)).map_err(failed)?,
                "state" => Tensor::from_array(([2, 1, 128], self.state.clone())).map_err(failed)?,
                "sr" => Tensor::from_array((Vec::<i64>::new(), vec![16000i64])).map_err(failed)?,
            ]).map_err(failed)?;
            let probability = outputs["output"]
                .try_extract_tensor::<f32>()
                .map_err(failed)?
                .1[0];
            self.state.copy_from_slice(
                outputs["stateN"]
                    .try_extract_tensor::<f32>()
                    .map_err(failed)?
                    .1,
            );
            if probability >= 0.5 {
                self.hangover = 15;
            }
        }
        if self.pending.len() <= 5 {
            return Ok(None);
        }
        let frame = self.pending.pop_front();
        if self.hangover > 0 {
            self.hangover -= 1;
            Ok(frame)
        } else {
            Ok(Some(AudioFrame::new([0.; 320]).map_err(failed)?))
        }
    }
    pub fn drain(&mut self) -> impl Iterator<Item = AudioFrame> + '_ {
        self.pending.drain(..)
    }
}
