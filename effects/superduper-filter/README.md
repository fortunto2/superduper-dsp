# SuperDuper Filter

![SuperDuper Filter](../../docs/screenshots/filter.png)

SuperDuper Filter sweeps a filter in time with the beat or opens it on each drum hit.
For Daft-Punk-style filter sweeps on the master bus, the multi-mode resonant
filter offers Drive (Tanh/Tape/Tube), an LFO with free rate or tempo sync and an envelope follower.

| | |
|---|---|
| Runs on | CLAP and VST3 on macOS arm64, Windows x64 and Linux x64 · AU on macOS · [Free download](https://github.com/fortunto2/superduper-dsp/releases/latest) |
| Category | Effect (audio-in → audio-out) |
| Stereo | yes |
| Sidechain | no |
| Latency | 0 samples |

For a midrange cut with adjustable Q, use [EQ](../superduper-eq/README.md).

## Modes

| Type | What |
|---|---|
| LP | Low-pass — classic sweep |
| HP | High-pass — top-end pump |
| BP | Band-pass — telephone / radio |
| Notch | Band-reject — pull a resonance out |

Raise Reso for a peak near Cutoff. Modulate Cutoff with the LFO or by hand.

## Drive

Drive runs before the filter.

| Mode | Curve |
|---|---|
| Tanh | Soft symmetric — clean overdrive |
| Tape | Symmetric soft clip |
| Tube | Asymmetric clip |

## LFO

- **LFO Shp** — Sine / Tri / Saw / Square
- **Free mode** — Rate in Hz
- **Sync mode** — locks Rate to host BPM via tempo division
  (1/1 down to 1/16t, dotted + triplet variants)

## Env Follow

Sidechain-style envelope from the input signal modulates Cutoff:

- Positive **Env Dpt** opens the filter on transients ("wah" on drum hits)
- Env Atk and Env Rel set the follower times

## Parameters

| Param | Range | Default |
|---|---|---|
| Type | LP / HP / BP / Notch | LP |
| Cutoff | 0..127 (20 Hz..20 kHz, log) | 90 |
| Reso | 0..0.97 | 0.4 |
| DrvType | Off / Tanh / Tape / Tube | Tanh |
| Drive | 0..1 | 0 |
| LFO Shp | Sine / Tri / Saw / Square | Sine |
| LFO Sync | bool | off |
| LFO Rate | 0.05..20 Hz | 0.5 |
| LFO Div | 0..16 (1/1 to 1/16t, indices 11–16 use 1/16t) | 6 (1/4t) |
| LFO Dpt | -60..+60 semitones | 0 |
| Env Dpt | -60..+60 semitones | 0 |
| Env Atk | 0.1..200 ms | 5 |
| Env Rel | 5..1000 ms | 120 |
| Output | -24..+12 dB | 0 |
| Mix | 0..1 | 1 |
| Key Mod | -4..+4 octaves | 0 |
| Key Range | 6..40 dB | 24 |
