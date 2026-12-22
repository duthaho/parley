use parley_audio::SileroVad;
use parley_provider_api::AudioFrame;
#[test]
fn bundled_silero_runs_on_cpu_and_keeps_framing_bounded() {
    let mut vad = SileroVad::new().unwrap();
    let mut output = 0;
    for _ in 0..100 {
        if let Some(frame) = vad.push(AudioFrame::new([0.; 320]).unwrap()).unwrap() {
            assert!(frame.samples().iter().all(|s| *s == 0.));
            output += 1;
        }
    }
    assert_eq!(output + vad.drain().count(), 100);
}
