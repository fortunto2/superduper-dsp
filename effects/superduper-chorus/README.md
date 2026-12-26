# SuperDuper Chorus

![SuperDuper Chorus](../../docs/screenshots/chorus.png)

SuperDuper Chorus thickens a guitar or synth by blending in a copy that drifts in pitch across the stereo field.
This stereo chorus has one modulated delay tap per channel and eight presets.

| | |
|---|---|
| Runs on | CLAP and VST3 on macOS arm64, Windows x64 and Linux x64 · AU on macOS · [Free download](https://github.com/fortunto2/superduper-dsp/releases/latest) |
| Category | Effect (audio-in → audio-out) |
| Stereo | yes |
| Sidechain | no |
| Latency | 0 samples |

For separate vocal doubles with timing and pitch controls, try [Double](../superduper-double/README.md).

## Parameters

| Param | Range | Default |
|---|---|---|
| Rate | 0.05..6 Hz | 0.6 |
| Depth | 0..1 | 0.5 |
| Time | 3..30 ms | 12 |
| Spread | 0..1 (L/R phase offset) | 1 |
| Width | 0..1 (stereo) | 1 |
| Feedback | 0..0.9 | 0 |
| Mix | 0..1 | 0.15 |

## Presets

- **Init**
- **Joy Division (Atmosphere)**
- **Cocteau Twins (Shimmer)**
- **Boards of Canada (Lo-Fi Tape)**
- **Vangelis (Blade Runner CS-80)**
- **My Bloody Valentine (Tremolo Chorus)**
- **80s Synth Lead**
- **Subtle Bus Glue**

## DSP

- One modulated delay tap per channel. `Spread` sets the L/R phase offset from 0° to 90°.
- Third-order Lagrange interpolation
- Optional feedback for chorus → ensemble territory
