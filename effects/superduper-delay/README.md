# SuperDuper Delay

![SuperDuper Delay](../../docs/screenshots/delay.png)

SuperDuper Delay adds echoes that can bounce between speakers or duck under a vocal.
The 3rd-order Lagrange-interpolated delay offers Stereo, Ping-Pong and Slap modes,
tape-style feedback saturation and sidechain ducking.

| | |
|---|---|
| Runs on | CLAP and VST3 on macOS arm64, Windows x64 and Linux x64 · AU on macOS · [Free download](https://github.com/fortunto2/superduper-dsp/releases/latest) |
| Category | Effect (audio-in → audio-out) |
| Stereo | yes |
| Sidechain | yes (Ducker on wet) |
| Latency | 0 samples |

For a plate tail between phrases, try [Reverb](../superduper-reverb/README.md).

## Modes

- **Stereo** — each feedback loop uses 80% of its own channel and 20% of the other.
- **Ping-Pong** — repeats bounce L↔R
- **Slap (Haas)** — The left channel stays dry, even with ducking.
  The right wet tap plays the left input 25 ms later. Mono uses the same
  25 ms tap. Haas Width uses this mode. Neither tap feeds back.

## Parameters

| Group | Params |
|---|---|
| Time | Time, Width, Time Sync, Time Div, Mode |
| Feedback | Feedback, Tone, Drive |
| Output | Mix |
| Ducking | Duck Amount, Duck Attack, Duck Release, Key Duck, Key Range |

## Sync

Time Sync ON locks Time to host BPM via the Time Div selector. Free
mode gives milliseconds via the Time knob.

## DSP

- 3rd-order Lagrange fractional taps — sweep Time without aliasing clicks
- Tape feedback path: each repeat softly saturates and darkens via
  a one-pole LPF (Tone control)
- DC blocker before the feedback loop
- Two-pole slew on Time so pitch automation is C¹ continuous (single
  one-pole = audible click on target changes)

## Sidechain

Route the trigger to the sidechain and raise Duck Amount above 0 dB
to turn down the repeats during phrases.
