# superduper-loudness

[![crates.io](https://img.shields.io/crates/v/superduper-loudness.svg)](https://crates.io/crates/superduper-loudness) [![docs.rs](https://img.shields.io/docsrs/superduper-loudness)](https://docs.rs/superduper-loudness)

**Broadcast loudness in a few hundred lines of Rust.** ITU-R BS.1770-4 / EBU R128 metering: momentary (400 ms), short-term (3 s) and gated integrated LUFS, plus a dBTP true-peak detector. It is the meter in SuperDuper Spectrum and the number every SuperDuper render is checked against.

- K-weighting re-derived for any sample rate, within 0.05 LU of the 48 kHz reference.
- One dependency (`superduper-dsp-core`, itself dependency-free). Works in wasm, on iOS, in a DAW.
- Per-sample API: feed it from an audio callback or an offline loop.

```rust
use superduper_loudness::{LoudnessMeter, TruePeakDetector};

let mut meter = LoudnessMeter::new(48_000.0);
let mut peak = TruePeakDetector::new();
for (l, r) in [(0.1f32, 0.1f32); 48_000] {
    meter.process_stereo(l, r);
    peak.process_stereo(l, r);
}
println!("{:.1} LUFS-I, {:.1} dBTP", meter.integrated_lufs(), peak.dbtp());
```

Part of [SuperDuper DSP](https://github.com/fortunto2/superduper-dsp). MIT.
