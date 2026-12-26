# SuperDuper Supermass

![SuperDuper Supermass](../../docs/screenshots/supermass.png)

Valhalla Supermassive-style cascade — reverb (35 m / 15 s) → stereo
chorus → reverb (50 m / 28 s). Massive, modulated, dreamy tails.

| | |
|---|---|
| Category | Effect (audio-in → audio-out) |
| Stereo | yes |
| Sidechain | yes (Ducker on wet) |
| Latency | 0 samples |

## What it does

Long-tail texture reverb. Two large reverbs in series with a stereo
chorus between them. The second reverb is set to 28 s. The combined
tail can last longer. Use for pad atmospherics, vocal washes and drones.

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
