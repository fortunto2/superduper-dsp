# SuperDuper Sampler

![SuperDuper Sampler](../../docs/screenshots/sampler.png)

SuperDuper Sampler maps a WAV file across your MIDI keyboard so you can tune it, loop it or play it backwards.
This polyphonic WAV player includes a YIN pitch tuner, multi-mode SVF filter,
reverse playback, a loop region, velocity mapping and pack discovery in your music folders.

| | |
|---|---|
| Runs on | CLAP and VST3 on macOS arm64, Windows x64 and Linux x64 · AU on macOS · [Free download](https://github.com/fortunto2/superduper-dsp/releases/latest) |
| Category | Instrument (MIDI-in → audio-out) |
| Stereo | yes |
| Latency | 0 samples |

For SFZ packs with velocity layers, use [Piano](../superduper-piano/README.md).

## Sample folders

If a sample change and a note arrive in the same block, the previous sample plays until the new file is ready.

Drop WAV files / packs into one of these (recursive scan, max depth 4):

- `~/Music/SuperDuper Samples/`
- `~/Music/Favorite 808s/`

Each top-level subfolder becomes a **Pack** in the dropdown. Add custom roots
via the in-app settings (persisted to disk).

### Free WAV sources

- **Goldbaby Free Stuff** — <https://www.goldbaby.co.nz/freestuff.html>
- **Hyperreal Music Machines — TR-808** — <http://machines.hyperreal.org/manufacturers/Roland/TR-808/>
- **Hyperreal — TR-909** — <http://machines.hyperreal.org/manufacturers/Roland/TR-909/>
- **Hyperreal Roland index** — <http://machines.hyperreal.org/manufacturers/Roland/>

## Pitch

YIN auto-detects the sample's root on import (or pick manually).
Playback rate = `2^((MIDI note - Root + Tune + Fine/100) / 12)`.

The waveform display shows the **detected pitch** + cents offset +
the played note after Tune/Fine. `→ Root` button snaps Root to the
detected pitch.

## Loop region

Drag the green/orange markers on the waveform to set Loop Start /
Loop End. **Loop** toggle wraps playback inside the region after the
initial attack. Reverse plays the trimmed section backwards once and ignores the loop.

## Filter

5-mode SVF per voice:

| Mode | What |
|---|---|
| Off | Bypass |
| LP | Low-pass |
| HP | High-pass |
| BP | Band-pass |
| Notch | Band-reject |

Cutoff maps 0..127 to 20 Hz..20 kHz. Reso reaches 0.97.
Env>Cutoff sets the envelope depth in semitones.

## Velocity

- **Vel>Amp** — scales note loudness with MIDI velocity (1 = full,
  0 = ignore)
- **Vel>Cut** — harder hits raise cutoff at positive settings and lower it
  at negative settings. Both cutoff depths run from −60 to +60 semitones.

## Parameters

| Group | Params |
|---|---|
| Pitch | Root, Tune, Fine |
| Loop | Loop, Loop Start, Loop End |
| Trim | Start, End, Reverse |
| Envelope | Attack, Decay, Sustain, Release |
| Filter | Filter (mode), Cutoff, Reso, Env>Cutoff |
| Velocity | Vel>Amp, Vel>Cut |
| Output | Output |
