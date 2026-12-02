//! A second activate() after the processor consumed the instrument used to
//! self-deadlock (MutexGuard in an `if let` scrutinee), and the first one
//! returned before anything was decoded, so an offline bounce began silent.

use std::sync::mpsc;
use std::time::Duration;
use superduper_piano::{prepare_activation, request_path, PluginShared};

fn fixture() -> std::path::PathBuf {
    let root = std::env::temp_dir().join(format!("sdsp-piano-reactivate-{}", std::process::id()));
    std::fs::create_dir_all(&root).expect("mkdir");
    let spec = hound::WavSpec { channels: 1, sample_rate: 48_000, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let mut w = hound::WavWriter::create(root.join("s.wav"), spec).expect("wav");
    for i in 0..4800 { w.write_sample(((i as f32 * 0.05).sin() * 8000.0) as i16).expect("w"); }
    w.finalize().expect("fin");
    std::fs::write(root.join("t.sfz"), "<region> sample=s.wav lokey=0 hikey=127 pitch_keycenter=60\n").expect("sfz");
    root
}

#[test]
fn activate_loads_before_returning_and_reactivates_without_deadlock() {
    let root = fixture();
    let shared = PluginShared::with_root(root.clone());
    let inner = shared.shared_handle();
    request_path(&inner, root.join("t.sfz"));

    // First activate: the instrument is ready when it returns.
    prepare_activation(&inner, Duration::from_secs(10));
    let first = inner.pending.lock().take();
    assert!(first.is_some(), "activate() returned before the instrument was loaded");

    // The processor consumed it; the host re-activates (sample-rate change).
    let (tx, rx) = mpsc::channel();
    let inner2 = inner.clone();
    std::thread::spawn(move || {
        prepare_activation(&inner2, Duration::from_secs(10));
        let _ = tx.send(inner2.pending.lock().is_some());
    });
    let refilled = rx.recv_timeout(Duration::from_secs(5)).expect("second activate() deadlocked");
    assert!(refilled, "re-activation lost the instrument");
}
