# Free MIDI jaw harp plugin with an IPA vowel pad

Play a jaw harp from a MIDI keyboard with SuperDuper Kubyz and move between vowels as the note rings. Load **Bashkir Kubyz**, repeat middle C and drag on the pad from ɑ to i to hear the tone change.
This khomus uses a 16-harmonic additive engine, a formant filter with 1–6 bands and an interactive IPA vowel pad with an animated mouth trajectory.

![SuperDuper Kubyz](../../docs/screenshots/kubyz.png)

| | |
|---|---|
| Runs on | CLAP and VST3 on macOS arm64, Windows x64 and Linux x64 · AU on macOS · [Free download](https://github.com/fortunto2/superduper-dsp/releases/latest) |
| Category | Instrument (MIDI-in → audio-out) |
| Stereo | yes (mouth trajectory pans) |
| Latency | 0 samples |

To shape vowels on a recorded instrument, use [Formant](../superduper-formant/README.md).

## Engine

- **Additive oscillator** — 16 user-editable harmonic amplitudes
- **Formant filter (3 bands by default)** — F1 / F2 / F3 resonances
- **Vowel pad** — drag the cursor on the IPA grid to morph between
  Peterson-Barney male-average formants of ɑ, ɛ, i, o, u
- **Auto-mouth motion** — Circle / Sine / Figure-8 / Triangle / Line
  trajectories through formant space, tempo-syncable
- **Stereo motion** — mouth trajectory pans L/R for a wider field

## Mouth pad (IPA vowels)

The vowel grid shows F1 (jaw aperture) on the Y-axis and F2 (tongue
position) on the X-axis. Drag the cursor to morph between resonance
configurations. Snap targets near each IPA vowel:

| Vowel | F1 | F2 | F3 |
|---|---|---|---|
| ɑ (father) | 730 | 1090 | 2440 |
| ɛ (bed) | 530 | 1840 | 2480 |
| i (see) | 270 | 2290 | 3010 |
| o (boat) | 570 | 840 | 2410 |
| u (boot) | 300 | 870 | 2240 |

Different vowels = different timbres on the same fundamental note.

## Mouth motion

- **Mouth Shp** — Circle / Sine / Figure-8 / Triangle / Line
- **Mouth Rate** — Hz when M Sync is off. M Div sets the rate when synced.
- **Mouth Dep** — how much the trajectory moves through formant space
- **Mouth Stereo** — pans the motion left/right
- **M Sync** — sync mouth motion to host BPM

## Presets

- **Init (sine)**
- **Bashkir Kubyz**
- **Khomus Sample**
- **Real D2 (sample-fit)**
- **Aulos (Odyssey)**

## Parameters

| Group | Params |
|---|---|
| Voice | VoxMix, Vel Shift, Bright, Tongue ST, Bend Range |
| Mouth | Mouth Dep, Mouth Stereo, Mouth Shp, Mouth Rate, M Div, M Sync |
| Formant | F1, F2, F3 (interactive via pad) |
| Envelope | Attack, Decay, Sustain, Release |
| Output | Output |

## MIDI mapping (defaults)

| CC | Param |
|---|---|
| CC 1 | Mouth Dep |
| CC 2 | Mouth Stereo |
| CC 11 | F1 |
| CC 71 | F3 |
| CC 74 | F2 |

Send Modulation + Expression from a foot controller for hands-free
morphing while playing.

## Workflow

1. Pick a preset.
2. Tweak with the Mouth pad first — drag to find the timbre you want.
3. Adjust formant gain second to balance overtones.
4. Shape the envelope last.
