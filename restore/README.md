# superduper-restore

[![crates.io](https://img.shields.io/crates/v/superduper-restore.svg)](https://crates.io/crates/superduper-restore) [![docs.rs](https://img.shields.io/docsrs/superduper-restore)](https://docs.rs/superduper-restore)

**Clean up dialogue and field recordings without a plugin host.** One processor, three modes:

| Mode | Removes | How |
|---|---|---|
| `Spectral` | hiss, fan, wind bed, room tone | STFT gating on an adaptive (minimum statistics) or learned noise profile |
| `Dereverb` | late room reverb on a voice | statistical late-reverb subtraction with an RT60 knob |
| `Neural` | anything that is not a voice | RNNoise via `nnnoiseless` (feature `neural`, 48 kHz) |

Every mode reports the same latency, so switching never shifts the timeline, and `process_offline` compensates it for you. Pure Rust, builds for wasm: the same code runs in the SuperDuper Denoise plugin and in video pipelines.

```rust
use superduper_restore::{process_offline, Mode, Settings};

let mut channels = vec![vec![0.0f32; 48_000]; 2];
let settings = Settings { mode: Mode::Dereverb, amount_pct: 60.0, ..Settings::default() };
process_offline(&mut channels, 48_000.0, settings, None);
```

The spectral algorithms are ported from FilmCraft (MIT), see NOTICE. Part of [SuperDuper DSP](https://github.com/fortunto2/superduper-dsp). MIT.
