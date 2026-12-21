# superduper-dsp-core

[![crates.io](https://img.shields.io/crates/v/superduper-dsp-core.svg)](https://crates.io/crates/superduper-dsp-core) [![docs.rs](https://img.shields.io/docsrs/superduper-dsp-core)](https://docs.rs/superduper-dsp-core)

**The three DSP primitives everything else stands on.** An RBJ-cookbook biquad, a fixed latency delay and, behind feature `stft`, a streaming STFT overlap-add processor. These are the exact blocks inside the 36 SuperDuper CLAP plugins, the loudness meter and the restoration crate, kept in one place so there is only one copy of each.

- **Zero dependencies** by default. `stft` adds only `realfft` (pure Rust).
- **Real-time safe**: no allocation after construction, no locks.
- **Builds for `wasm32-unknown-unknown`** and iOS.

```rust
use superduper_dsp_core::Biquad;

let mut eq = Biquad::default();
eq.set_peaking(48_000.0, 3_000.0, 1.0, -4.0); // 3 kHz, Q 1, -4 dB
let y = eq.process(0.5);
```

Part of [SuperDuper DSP](https://github.com/fortunto2/superduper-dsp). MIT.
