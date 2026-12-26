# SuperDuper Spectrum

![SuperDuper Spectrum](../../docs/screenshots/spectrum.png)

SuperDuper Spectrum shows which frequencies are loud now and how they change over the course of a song.
This pass-through analyzer is a mastering tool with a BS.1770 LUFS meter and a dBTP true-peak monitor for the mix bus.

| | |
|---|---|
| Runs on | CLAP and VST3 on macOS arm64, Windows x64 and Linux x64 · AU on macOS · [Free download](https://github.com/fortunto2/superduper-dsp/releases/latest) |
| Category | Effect (audio-in → audio-out, identity) |
| Stereo | yes |
| Sidechain | no |
| Latency | 0 samples |

To cut a frequency you spot in the spectrum, use [EQ](../superduper-eq/README.md).

## Views

| Mode | What |
|---|---|
| Spectrum | Instantaneous log-Hz × dB magnitude curve |
| Spectrogram | Time-frequency waterfall (3 colour palettes) |
| Split | Both stacked — top spectrum, bottom waterfall |

## Loudness meters

- **LUFS-M** — momentary (400 ms window, K-weighted)
- **LUFS-S** — short-term (3 s window)
- **LUFS-I** — integrated (gated per ITU-R BS.1770-4)
- **dBTP** — true peak via 4× windowed-sinc interpolation. Goes red above
  -1 dBTP.

Calibrated against a 1 kHz sine — readings within 0.1 LU of reference.
The meters update after each 20 ms interval, at the end of the host block.
Integrated loudness starts at 400 ms and updates every 100 ms. A long block
can combine several updates.

## Parameters

| Param | What |
|---|---|
| Mode | Spectrum / Spectrogram / Split |
| Palette | Phosphor / Heat / Mono |
| FFT Size | 1024, 2048, 4096 or 8192 (default 2048) |
| Smoothing | Inter-frame averaging |
| Tilt | −6..+6 dB/oct (default +4.5) |
| Window | Spectrogram duration, 0.5..30 s (default 5) |

## Use cases

- Mastering chain end — verify LUFS-I + dBTP before render
- Check tonal balance pre-EQ
- Spot resonances on the master bus before they bake into the mix
- Compare A/B versions of a master visually

## DSP

K-weighting = 2-biquad pre-filter (high-shelf + high-pass) before
mean-square integration. Two-stage gating: -70 LUFS absolute + -10 LU
relative to the mean after the absolute gate. Implementation in
`synth_core::loudness::LoudnessMeter`.
