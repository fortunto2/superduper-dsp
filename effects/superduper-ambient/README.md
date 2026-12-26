# SuperDuper Ambient

![SuperDuper Ambient](../../docs/screenshots/ambient.png)

Autonomous chord-drone generator — no MIDI input required.
Drop it on a track for a slow, evolving pad, ambient beds, soundtrack underlays or an idle-state DAW background.

| | |
|---|---|
| Runs on | CLAP and VST3 on macOS arm64, Windows x64 and Linux x64 · AU on macOS · [Free download](https://github.com/fortunto2/superduper-dsp/releases/latest) |
| Category | Instrument (no MIDI input, audio-out only) |
| Stereo | yes |
| Latency | 0 samples |

To play your own chord changes over MIDI, use [Pad](../superduper-pad/README.md).

## What it does

Four voices hold a chord. Root sets the pitch in Hz. Voice 2, Voice 3
and Voice 4 set intervals in semitones above it. Modulation adds pitch
drift and Width detunes the channels.

## Parameters

| Param | What |
|---|---|
| Cutoff | Low-pass frequency per voice |
| Resonance | 0..0.9 |
| Drive | Tanh saturation per voice |
| Output | Output gain |

## DSP

Built on `synth_core::dsp_blocks::PadVoice` — 4 partials per voice +
per-voice TPT/ZDF SVF lowpass + tanh saturation. Voices never gate
off; they drift forever.

## Use cases

- DAW background while composing
- Soundtrack pad bed (record one take, layer real instruments on top)
- Generative ambient — leave running for an hour and bounce
- Sleep audio
