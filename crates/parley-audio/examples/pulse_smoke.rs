//! Exercise a real PulseAudio monitor without persisting captured audio.
use parley_audio::Capture;
#[tokio::main]
async fn main() {
    let device = std::env::args().nth(1).expect("monitor source name");
    let mut capture = Capture::pulse(Some(&device), true)
        .await
        .expect("open monitor");
    let result = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        for _ in 0..500 {
            let frame = capture
                .next_frame()
                .await
                .expect("read monitor")
                .expect("live frame");
            if frame.samples().iter().any(|s| s.abs() > 0.01) {
                return true;
            }
        }
        false
    })
    .await
    .expect("monitor deadline");
    assert!(result, "no audible samples received");
    // Gracefully stop/reap the process through Capture::run's closed receiver.
    let (tx, rx) = tokio::sync::mpsc::channel(1);
    drop(rx);
    capture.run(tx).await;
    println!("Linux monitor capture: PASS (16 kHz mono, RAM only)");
}
