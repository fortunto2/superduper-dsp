# SuperDuper Supermass

![SuperDuper Supermass](../../docs/screenshots/supermass.png)

SuperDuper Supermass feeds one reverb into another through a chorus to turn short notes into long, moving tails.
The Valhalla Supermassive-style cascade puts stereo chorus between two reverbs
(35 m / 15 s and 50 m / 28 s) for modulated tails.

| | |
|---|---|
| Runs on | CLAP and VST3 on macOS arm64, Windows x64 and Linux x64 · AU on macOS · [Free download](https://github.com/fortunto2/superduper-dsp/releases/latest) |
| Category | Effect (audio-in → audio-out) |
| Stereo | yes |
| Sidechain | yes (Ducker on wet) |
| Latency | 0 samples |

For a single plate with a pre-delay control, use [Reverb](../superduper-reverb/README.md).

## What it does

The combined tail can last longer than 28 s. Use for pad atmospherics, vocal washes and drones.

## Parameters

| Param | What |
|---|---|
| Mix | Wet/dry |
| Width | Stereo spread |
| Drive | Soft clip before the reverb |
| (Tilt, Duck Amount, Duck Attack, Duck Release) | Tone + sidechain duck |

## DSP

Built on fundsp `Net` — built once at `activate()`, geometry never
changes. Drive feeds the network. Mix, Width and Tilt act on its output.
