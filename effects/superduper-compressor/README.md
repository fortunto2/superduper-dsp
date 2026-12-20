# SuperDuper Compressor

![SuperDuper Compressor](../../docs/screenshots/compressor.png)

Soft-knee feed-forward compressor with three character curves
(Clean / Pump / Smooth), lookahead, sidechain HPF, external sidechain
input, M/S mode, and an oversampled ceiling clipper.

| | |
|---|---|
| Category | Effect (audio-in → audio-out) |
| Stereo | yes |
| Sidechain | yes (external port + internal SC HPF) |
| Latency | Lookahead plus oversampled ceiling delay, reported via CLAP |

## Curves

| Mode | Character |
|---|---|
| **Clean** | Giannoulis-Massberg-Reiss soft-knee — transparent, SSL-style |
| **Pump** | FET 1176 attack character — adds punch on drum bus / parallel |
| **Smooth** | Optical LA-2A-style — slow, gentle, sustained material (vocals, bass) |

## Parameters

| Group | Params |
|---|---|
| Compression | Threshold, Ratio, Knee, Curve |
| Envelope | Attack, Hold, Release, Range, Auto Release |
| Detector | SC HPF, Link, M/S mode |
| Lookahead | Lookahead |
| Output | Makeup, Ceiling, Mix, Oversampling |

## Lookahead

Adds up to **15 ms pre-delay** (default 2 ms) so the compressor can react before the
transient hits. CLAP `latency` extension reports it so REAPER's PDC
keeps parallel buses phase-aligned.

## Sidechain HPF

Detector-only HPF so kick / sub-bass doesn't pump the comp on a full
mix. Off / 60 / 100 / 150 / 200 Hz. The audio path is untouched —
this only shapes what the envelope follower sees.

## M/S mode

When ON the comp operates in Mid/Side: detector hears the **Mid**
channel, GR applies to both M and S equally. Use to compress the
centre without squashing reverb tails in the sides.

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
