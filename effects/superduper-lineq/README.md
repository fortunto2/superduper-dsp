# SuperDuper LinEq

![SuperDuper LinEq](../../docs/screenshots/lineq.png)

Linear-phase 3-band FIR mastering EQ. Same target curve as the
parametric [EQ](../superduper-eq/README.md) but with **zero phase
distortion** after delay compensation. Sharp cuts can cause pre-ringing.

| | |
|---|---|
| Runs on | CLAP and VST3 on macOS arm64, Windows x64 and Linux x64 · AU on macOS · [Free download](https://github.com/fortunto2/superduper-dsp/releases/latest) |
| Category | Effect (audio-in → audio-out) |
| Stereo | yes |
| Sidechain | no |
| Latency | ~21 ms (1024 samples @ 48 kHz, reported via CLAP) |

## How it works

1. Build a target magnitude curve from the user's RBJ biquad params
   (same maths as the parametric EQ)
2. iFFT the magnitude → symmetric (linear-phase) impulse response
3. Hann-window to a 2048-tap FIR
4. Apply via direct circular-history convolution per sample

Rebuilds FIR off the audio hot path when params drift. CLAP `latency`
extension reports the delay so REAPER's PDC keeps parallel buses
aligned.

## Parameters

Uses the static controls of the parametric EQ.

| Group | Params |
|---|---|
| Low | Low Freq, Low Gain |
| Mid | Mid Freq, Mid Gain, Mid Q |
| High | High Freq, High Gain |
| Filters | HP, LP |
| Output | Output |

## When to use LinEq vs EQ

- **LinEq** — mastering when the phase response matters.
- **EQ (parametric)** — tracking, mixing. Lower latency (0 vs 21 ms).
  Phase-rotation can actually help "glue" — minimum-phase is more
  natural on individual sources.

## Linear-phase tradeoffs

- **Pro** — constant group delay across frequencies
- **Pro** — A/B against EQ is a fair magnitude-only comparison
- **Con** — 21 ms latency (PDC handles it for offline, but live
  monitoring needs lookahead)
- **Con** — pre-ringing on sharp cuts (inherent to symmetric FIR; only
  audible on transients at high gain)

## DSP details

Implementation: `synth_core::linphase::design_linear_phase_fir` (iFFT
→ window → store) + `DirectFirConvolver` (RT-safe circular history).
