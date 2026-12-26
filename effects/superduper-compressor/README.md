# SuperDuper Compressor

![SuperDuper Compressor](../../docs/screenshots/compressor.png)

SuperDuper Compressor controls peaks on a track or turns down the bass each time the kick hits.
The soft-knee feed-forward compressor has three character curves (Clean, Pump, Smooth),
lookahead, a sidechain HPF, an external sidechain input, M/S mode and an oversampled ceiling clipper.

| | |
|---|---|
| Runs on | CLAP and VST3 on macOS arm64, Windows x64 and Linux x64 · AU on macOS · [Free download](https://github.com/fortunto2/superduper-dsp/releases/latest) |
| Category | Effect (audio-in → audio-out) |
| Stereo | yes |
| Sidechain | yes (external port + internal SC HPF) |
| Latency | Lookahead plus oversampled ceiling delay, reported via CLAP |

To compress the bass and treble separately, use [Multiband](../superduper-multiband/README.md).

## Curves

| Mode | Character |
|---|---|
| **Clean** | Giannoulis-Massberg-Reiss soft-knee — transparent, SSL-style |
| **Pump** | More gain reduction over the first 6 dB above the knee |
| **Smooth** | Smoothstep interpolation across the knee |

## Parameters

| Group | Params |
|---|---|
| Compression | Threshold, Ratio, Knee, Curve |
| Envelope | Attack, Hold, Release, Range, Auto Rel |
| Detector | Detector, SC HPF, Link, M/S, Peak Crest, Release Peak, Release RMS |
| Bus key | Key, Key Lo, Key Hi |
| Lookahead | Lookahead |
| Output | Makeup, Ceiling, Mix, OS |

## Lookahead

Adds up to **15 ms pre-delay** (default 2 ms) so the compressor can react before the
transient hits. CLAP `latency` extension reports it so REAPER's PDC
keeps parallel buses phase-aligned.

## Sidechain HPF

Detector-only HPF so kick / sub-bass doesn't pump the comp on a full
mix. Off / 80 (default) / 150 / 300 Hz. The audio path is untouched —
this only shapes what the envelope follower sees.

## M/S mode

M/S feeds both Mid and Side into the internal detector. Link blends
their mean absolute level with the larger one. The same gain reduction
applies to both channels.

## External sidechain

Port 2 accepts a separate trigger signal. Route a stem from REAPER's
pin connector — useful for ducking bass under kick without polluting
the kick's own dynamics.

## Oversampling

Ceiling is off at 0 dB. Negative values engage the wet tanh clipper and
cap output samples after Mix and M/S decoding. Native mode (default)
can still produce inter-sample peaks. At 2× and 4× a stereo-linked
true-peak limiter targets at most 0.2 dB above Ceiling. Its 74 samples
of lookahead plus the oversampling filters add 101 samples at 2× or
115 at 4×. Bypass passes delayed dry audio without limiting.

## Live readouts

- GR meter — current gain reduction in dB
- Pre/post waveform scope (input + output overlaid)
- Static curve preview with the operating point dotted on
