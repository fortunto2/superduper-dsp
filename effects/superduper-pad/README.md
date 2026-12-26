# SuperDuper Pad

![SuperDuper Pad](../../docs/screenshots/pad.png)

Polyphonic MIDI pad synth. 2–16 voices (default 8), TPT/ZDF SVF + tanh, click-free
voice steal, soft-fade choke, MIDI CC + pitch-bend.

| | |
|---|---|
| Runs on | CLAP and VST3 on macOS arm64, Windows x64 and Linux x64 · AU on macOS · [Free download](https://github.com/fortunto2/superduper-dsp/releases/latest) |
| Category | Instrument (MIDI-in → audio-out) |
| Stereo | yes |
| Latency | 0 samples |

## Engine

Per voice: 4-partial oscillator + TPT/ZDF SVF lowpass + tanh
saturation and an envelope with delay, attack, hold, decay, sustain
and release. At the polyphony limit the quietest releasing voice is
chosen first, otherwise the oldest. It fades before the new note starts.

## Parameters

| Group | Params |
|---|---|
| Tone | Cutoff, Resonance, Drive, Width |
| Envelope | Env Delay, Attack, Env Hold, Decay, Sustain, Release |
| Voices | Polyphony |
| Modulation | Modulation depth (CC 1 routing) |
| Pitch | Bend Range (semitones) |
| Output | Output |

## MIDI

| Source | Default routing |
|---|---|
| Pitch bend (0xE0) | ±Bend Range semitones |
| CC 1 (Modulation) | Modulation depth knob |
| CC 11 (Expression) | Drive |
| CC 71 (Filter Resonance) | Resonance |
| CC 74 (Filter Cutoff) | Cutoff (log) |

## Use cases

- Soft pad bed under a vocal
- Background drone on key changes
- Soundtrack atmosphere (combine with [SuperDuper Reverb](../superduper-reverb/README.md) on a big plate)
