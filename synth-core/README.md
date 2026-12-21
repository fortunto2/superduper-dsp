# superduper-synth-core

[![crates.io](https://img.shields.io/crates/v/superduper-synth-core.svg)](https://crates.io/crates/superduper-synth-core) [![docs.rs](https://img.shields.io/docsrs/superduper-synth-core)](https://docs.rs/superduper-synth-core)

**The DSP inside 36 CLAP plugins, as a library.** Everything the SuperDuper reverbs, pitch tools, vocoder, synths and mixing tools do lives here, measured and real-time safe, so you can use it without our plugins:

- **Pitch**: streaming YIN (FFT difference function), SwiftF0 neural tracker in pure Rust, TD-PSOLA and a phase vocoder with identity phase locking, and an engine that measures the material and picks the one that stays transparent.
- **Voice**: formant tracker (F1/F2/F3), formant filter bank, vocal doubler, scale quantiser, jaw-harp (kubyz) model.
- **Texture**: granular cloud with freeze and feedback, PaulStretch, Valhalla-style cascade reverb on fundsp.
- **Amp models**: Neural Amp Modeler (.nam) WaveNet / LSTM / Linear inference, bit-compatible with NAM Core.
- **Instruments**: SFZ parser and player (feature `sfz-load` decodes FLAC/WAV/OGG), wavetable oscillator, drum voices.
- **Dynamics and tone**: soft-knee compressor curves, lookahead peak limiter, polyphase oversampler flat to 18 kHz, linear-phase FIR EQ, saturation curves.
- **Measurement**: spectrum, THD, aliasing, IMD, sine sweeps, BS.1770 loudness.

Default features have no GUI and cross-compile to iOS. The `gui` feature adds the shared egui widgets the plugins draw with.

```rust
use superduper_synth_core::pitch::YinPitchTracker;
```

Bundles SwiftF0 weights (CC BY 4.0) and the VT323 font (OFL 1.1), see NOTICE. Part of [SuperDuper DSP](https://github.com/fortunto2/superduper-dsp).
