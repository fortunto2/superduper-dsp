# superduper-transcribe

[![crates.io](https://img.shields.io/crates/v/superduper-transcribe.svg)](https://crates.io/crates/superduper-transcribe) [![docs.rs](https://img.shields.io/docsrs/superduper-transcribe)](https://docs.rs/superduper-transcribe)

**Audio to MIDI in pure Rust, no Python, no onnxruntime.** Spotify's Basic Pitch model is embedded and runs on [tract](https://crates.io/crates/tract-onnx), so it works inside a DAW process or a single static binary.

- **Any pitched instrument**: polyphonic notes with Basic Pitch's own note creation.
- **Guitar mode**: names the string and fret for each note under your tuning and capo, picks the cheapest hand path, catches re-plucks.
- **Standard MIDI out**: `midi::write_smf` gives you a `.mid` file.

```rust
use superduper_transcribe::{Settings, Transcriber};

let t = Transcriber::new()?;
let audio = vec![0.0f32; 48_000];
if let Some(a) = t.transcribe(&audio, 48_000, &Settings::default(), |_| true)? {
    std::fs::write("out.mid", superduper_transcribe::midi::write_smf(&a.notes, 120.0))?;
}
```

The model is Apache-2.0 (Spotify), the code MIT, see NOTICE. Part of [SuperDuper DSP](https://github.com/fortunto2/superduper-dsp).
