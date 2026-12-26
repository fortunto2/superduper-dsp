# SuperDuper Drum

![SuperDuper Drum](../../docs/screenshots/drum.png)

Six drum pads plus GM toms. Note Map defaults to Auto, which checks GM
first and uses the white keys for unmapped notes.
Kick / Snare / HH closed / HH open / Clap / Cowbell. On-screen
mini-keyboard, mouse-click pads, MIDI passthrough.

| | |
|---|---|
| Runs on | CLAP and VST3 on macOS arm64, Windows x64 and Linux x64 · AU on macOS · [Free download](https://github.com/fortunto2/superduper-dsp/releases/latest) |
| Category | Instrument (MIDI-in → audio-out) |
| Stereo | yes |
| Latency | 0 samples |

To play one drum hit at different pitches, use [Sampler](../superduper-sampler/README.md).

## Voice map

Choose White Keys for this mapping across MIDI notes 12–108. GM and
Auto also play toms on 41, 43, 45, 47, 48 and 50.

| Key | Voice | Synthesis |
|---|---|---|
| C | Kick | Sine + pitch envelope + click |
| D | Snare | Band-pass noise + two tones |
| E | HH closed | Six square waves + band-pass |
| F | HH open | HH closed + longer decay |
| G | Clap | Multi-tap noise burst |
| A | Cowbell | Two square waves + band-pass |

## Parameters per voice

| Param | What |
|---|---|
| Level | Voice output gain |
| Tune | Pitch offset (kick boom, snare body, …) |
| Decay | Tail length |
| Pan | Left/right position |

The six pads also have Src and Smp controls for sample playback.

Plus master:

| Param | What |
|---|---|
| Drive | Tanh saturation on the mix |
| Master | Output gain |
| Note Out | Pass unmapped notes to downstream synths |

## Workflow

- MIDI clips trigger the pads and toms according to Note Map
- `Note Out` lets a single MIDI clip drive both Drum and a melodic
  layer (bass synth on Wave / monophonic lead on Kubyz)
- Mouse-click pads for live performance / programming without a
  controller
