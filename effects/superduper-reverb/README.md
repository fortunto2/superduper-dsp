# SuperDuper Reverb

![SuperDuper Reverb](../../docs/screenshots/reverb.png)

SuperDuper Reverb puts a track in a simulated space and can lower the reverb during vocal phrases.
The Dattorro plate reverb uses a figure-of-eight tank with modulated allpasses,
sidechain ducking and Lagrange-3 fractional taps for click-free Size sweeps.

| | |
|---|---|
| Runs on | CLAP and VST3 on macOS arm64, Windows x64 and Linux x64 · AU on macOS · [Free download](https://github.com/fortunto2/superduper-dsp/releases/latest) |
| Category | Effect (audio-in → audio-out) |
| Stereo | yes (genuine cross-coupled stereo) |
| Sidechain | yes (Ducker) |
| Latency | 0 samples |

For two reverbs with chorus between them, try [Supermass](../superduper-supermass/README.md).

## What it does

Classic Dattorro plate topology — four delay lines + two pairs of
allpass diffusers + cross-coupled feedback. The tail can exceed 30 s.
The Ducker on the wet path drops the reverb level under sidechain
peaks (typical use: route the dry vocal into the SC port so the
plate ducks under each phrase).

## Parameters

| Group | Params |
|---|---|
| Time | Size, Decay, Pre-Delay, PD Sync, PD Div |
| Tone | Damping, Width, Modulation |
| Action | Freeze (mute tank input, set decay to 0.99) |
| Ducker | Duck Amount, Duck Attack, Duck Release, Key Duck, Key Range |
| Output | Mix |

## Tips

- **Predelay sync** locks the pre-delay to host BPM (8th note delay
  before the tail is a vocal classic)
- **Freeze** extends the existing tail. It still decays.
- High-pass the trigger with an EQ before it reaches the sidechain
  to keep sub-bass from ducking the reverb.

## DSP details

- Tap reads use 3rd-order Lagrange interpolation — sweep SIZE/PD
  smoothly without aliasing clicks
- DC blocker before the feedback loop kills drift in long tails
- Two LFOs vary the allpass delay times at 0.81 and 0.97 Hz.
