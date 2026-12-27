---
name: sdsp-chain
description: "Render SuperDuper DSP plugin chains headlessly from the CLI — no REAPER, no DAW. Multi-track mixing, per-stage sidechains, time-varying parameter automation, params by name, per-stage LUFS/dBTP/RMS, and PLAYABLE INSTRUMENTS (wave/kubyz/pad/drum/sampler/ambient/wind/piano) driven by a notes list in the TOML. Use when the user wants to process WAVs through the SuperDuper CLAP plugins reproducibly (mastering chains, sound-design demos, \"voice → kubyz\" renders, CI render farms, A/B recipes). Needs the sdsp-chain binary (see the note under the title). Do NOT use for single-plugin audition (sdsp-runner, in the repo), REAPER session work (superduper-song), or writing the plugins themselves (superduper-plugin)."
---

# sdsp-chain — headless renderer for plugin chains

`sdsp-chain` renders a TOML arrangement without a DAW or plugin scan. It links the same DSP
as the CLAP plugins (26 effects and 8 instruments). The agent plugin needs the separate
CLI: select agent tools in the Apple Silicon Mac or Windows x64 installer. On Linux x64
`install.sh` includes them.
The examples use a checkout of fortunto2/superduper-dsp. With an installed binary,
replace `cargo run --release -p sdsp-chain --` with `sdsp-chain`.

## Installed tools

On Windows, if needed, replace `sdsp-chain` in PowerShell with `& "$env:ProgramFiles\SuperDuperAI\SuperDuper DSP\bin\sdsp-chain.exe"`.
Run `sdsp-chain check --help`. If it fails on an older install, look for `check` in `sdsp-chain --help`.
Work in a new directory. Use `sdsp-chain --list` and `sdsp-chain --params limiter` to find the controls.
Measure `sdsp-chain check input.wav --json`, render `sdsp-chain chain.toml input.wav take.wav`,
then run `sdsp-chain check take.wav --ref input.wav --json`. Compare `lufs_integrated`,
`true_peak_dbtp` (between samples too), `peak_db` (samples only) and `crest_db`.
For a mono source use `lufs_as_stereo` to plan the gain on a stereo render.
Use `sdsp-chain clash kick.wav bass.wav chords.wav` to rank overlap on aligned exports.
For one sound, run `sdsp-chain check take.wav --start START --end END --json` on both files
with identical seconds, there and in an unaffected passage. For hiss or an S compare its band in
`band_rms_db` (`air` is 6 to 16 kHz), for a hit or ducking compare `rms_db`. Both measure
(L+R)/2, so opposite sides cancel. To check ducking, render two copies
with the key track muted (it still drives the music), one of them without the ducking stage.
Compare them while the key plays and while it rests.
For a listening copy turn the louder take down by the LUFS difference and check again.
The CLI writes files. For instant switching, align the takes in a player that shares a playhead.

## Invocation

```bash
cd <your superduper-dsp checkout>
cargo run --release -p sdsp-chain -- <config.toml> [<in.wav> <out.wav>]

# Introspection — no need to grep PARAMS tables any more:
cargo run --release -p sdsp-chain -- --list             # every plugin + param count
cargo run --release -p sdsp-chain -- --params formant   # id / name / min / max / default / unit

# Ready-made chains — the stage ORDER is the point, numbers are a start:
cargo run --release -p sdsp-chain -- --template         # list them
cargo run --release -p sdsp-chain -- --template vocal > my-vocal.toml
```

Templates live in `tools/sdsp-chain/templates/*.toml` (compiled in via
`include_str!`). `vocal` encodes the fixed channel-strip order — clean → level
→ de-ess → colour → tone → catch peaks → space — with per-genre number notes;
the reasoning is in the `sdsp-mix` skill ("The channel chain"). Start from a
template rather than improvising stage order.

The binary lands at `$CARGO_TARGET_DIR/release/sdsp-chain` (default `target/release/sdsp-chain`) — call it directly to skip cargo.

`in.wav`/`out.wav` are optional: a config with `[[track]]` entries carries its own
inputs, and `out = "…"` in the config sets the destination.

## Instrument tracks — play wave/kubyz/pad/drum/sampler/ambient/wind/piano

A `[[track]]` can be an instrument render instead of a WAV:

```toml
[[track]]
name = "drone"
instrument = "kubyz"            # wave / kubyz / pad / drum / sampler / ambient / wind / piano
preset = 1                      # factory preset INDEX (see --presets <key>)
params = { Output = 0.8 }       # by name, real units — overrides the preset
notes = [[0.0, 8.0, 45, 100],   # [start_s, dur_s, midi_note, velocity 0..127]
         [8.0, 8.0, 48, 90]]    # velocity optional, default 100

  [[track.stage]]               # effects on top, same as any track
  plugin = "reverb"
```

A standalone Wave recipe can sweep the cutoff while switching presets at 1 s.
The nearest factory index supplies the base, then `params` and finally `automate` override it.

```toml
track = [{ instrument = "wave", notes = [[0, 2, 45, 100]], automate = { Cutoff = [[0, 200], [2, 8000]], Preset = [[0, 1], [0.999, 1], [1, 9]] } }]
sample_rate = 48000
```

Verified working (measured 2026-09-23): pitch lands on the note (wave A3 →
220.0 Hz), NoteOff releases (−16 dB into the tail), presets actually switch
(Triangle vs Reese: 0.125 vs 0.362 energy above 1 kHz), and the sampler
decodes its `Sample` slot headlessly.

- **Preset/sample recall is main-thread work**, so the render runs a setup
  dry run first (one block with the events + the main-thread callback), then the
  real run where user `params` are re-sent — params always override the preset.
- **wave and kubyz without `preset` play `~/.superduper-dsp/<key>/last.json`** — whatever
  was last edited in the GUI. Set `preset` for reproducible renders (the CLI
  prints a note when you don't).
- **ambient ignores notes** (autonomous drone): set `duration_s` on the track.
- **wind here = its Instrument mode** (8-voice poly); as a `[[track.stage]]`
  plugin it is the Overlay effect. Same key "wind", two roles.
- **drum**: write GM notes (36 kick, 38 snare, 39 clap, 42/44 hat closed,
  46 open) — the default Note Map handles GM first.
- **piano**: SuperDuper Piano, an SFZ multisample player (packs under `~/Music/SFZ`,
  Salamander Grand V3 by default). The pack loads inside activation, before the first
  block (~2 s for Salamander). No factory presets: `--presets piano` lists the packs,
  `params = { Instrument = <index> }` picks one (automated, it changes the pack at that block and cuts
  the notes still held); `Hold = 1` latches the sustain pedal,
  `Release`, `Tone`, `Width`, `Vel Curve` shape it. Velocity is real dynamics (v100 vs v20
  ≈ 27 dB). Output defaults to −6 dB: raise `gain_db` in a mix.
- **space** (effect): SuperDuper Space, a source placed in a room. `Distance` and `Spread`
  (0..1) push it away and widen it, `X`/`Y`/`Z` place it. Here it renders in the Stereo layout
  unless `Layout` is set (the plugin's own default is 7.1, which would drop the centre).
  Distance 0.9 ≈ 11 dB quieter and diffuse: automate it for a drop that pulls back.
- **sampler**: pick the shot with `params = { Sample = <index> }` — index is
  the (pack, path)-sorted position from the bank scan.
- An all-instrument config has no WAV to take the rate from: `sample_rate =
  48000` at the top level (that is also the default).
- Notes on one key may touch or overlap: each one starts, and the key is released at the latest end.
- Track length = last note end (or `duration_s`), plus global `tail_s` for
  releases and reverb tails.

## Params are addressed BY NAME, in real units

```toml
[[stage]]
plugin = "formant"
params = { Mode = 1.0, Follow = 1.0, Glide = 22.0, Width = 0.9, Mix = 0.95 }
```

Names are case-insensitive; numeric ids still work. Values are in each param's own
units — Hz, dB, ms, semitones, `gr/s` — the same numbers the plugin GUI shows, **not**
normalised 0..1. An unknown name or an out-of-range value is reported (unknown = hard
error, out-of-range = warning + clamp), so a typo can't silently do nothing.
The same goes for the TOML itself: an unknown key, or a key where nothing reads it (`notes` or `params`
on a WAV track, `[[stage]]` next to `[[track]]`), stops the render and is named.

**Presets.** `preset = <index>` on a stage or on an instrument `[[track]]` recalls a factory preset
(`--presets <plugin>` lists them); `params` win over it. An instrument track also takes the name:
`params = { Preset = "Choir" }`. On a stage the `Preset` *parameter* is only a label, so a stage that sets it is refused.

## Single chain (simple case)

```toml
out = "master.wav"

[[stage]]
plugin = "eq"
params = { "Low Gain" = 1.0, "High Gain" = -0.5 }

[[stage]]
plugin = "limiter"
params = { Input = 6.0, Ceiling = -1.0 }
```

## Multi-track mix

Each `[[track]]` has its own input and chain; the tracks are summed, then `[[master]]`
stages run on the mix.

```toml
out = "render.wav"
bpm = 96.0                      # what tempo-synced params follow (delay Time Sync, LFO Sync…); 120 without it
tail_s = 4.0                    # extra silence so reverbs/pads/clouds ring out
sidechain = "voice.wav"         # default key for every sidechain-capable stage

[[track]]
name = "kubyz speaking"
input = "kubyz.wav"
gain_automate = [[0.0, -60.0], [8.0, -8.0], [18.0, 1.0]]   # [[seconds, dB], …]

  [[track.stage]]
  plugin = "formant"
  params = { Mode = 1.0, Follow = 1.0, Drive = 0.3 }

  [[track.stage]]
  plugin = "supermass"
  sidechain = ""                # "" = no sidechain for this stage
  params = { Mix = 0.25 }

[[master]]
plugin = "limiter"
params = { Input = 8.0, Ceiling = -1.0 }
```

Track keys: `name`, `input`, `sidechain`, `gain_db`, `gain_automate`, `pan`, `mute`, `duck_from`, `duck_db`,
`duck_release_ms`, `[[track.stage]]`; an instrument track has `instrument`, `preset`, `notes`, `params`, `automate`
and `duration_s` instead of `input`. `gain_automate` is the track's whole level: `gain_db` is not added to it.

## Automation — parameters over time

```toml
[[track.stage]]
plugin = "granular"
params = { Density = 45.0, Size = 240.0, Spray = 0.55 }
# Freeze catches the moment at 12 s and holds it forever after.
automate = { Freeze = [[0.0, 0.0], [11.9, 0.0], [12.0, 1.0]] }
```

Breakpoints are `[[seconds, value]]`, linearly interpolated, clamped outside the
range, applied once per 256-sample block (5.3 ms at 48 kHz). Two things cannot move and are errors:
any `lineq` parameter (its filter is designed once), and a parameter that moves a plugin's latency
(compressor `Lookahead`, `Ceiling`, `OS`): set those in `params`. This is the only way to
show anything time-varying in a headless render — Freeze catching a moment, a voice
handing a phrase over, a filter opening.

## Sidechain

`sidechain = "file.wav"` at the top level keys **every** stage that has an input port
1; per-stage `sidechain` overrides it; `sidechain = ""` disables it for one stage.
Stages that have no sidechain input just ignore it.

Plugins with a sidechain input: `compressor`, `reverb`, `supermass`, `delay`,
`formant` (its `Voice` input — this is what Follow mode tracks), `vocal` (read when `Ext Key = 1`),
`tune` (`Target` = Sidechain follows its pitch), `vocoder` (the carrier), `morph` (the target timbre,
`Source = 0`; without a key that is an error, and so is a `Source` ramp between 0 and 2: it passes 1, make it a step). Until the key first sounds, a keyed stage stays idle.

## Plugins

`--list` is authoritative. Currently 26: `space`, `eq`, `lineq`, `compressor`, `saturator`,
`limiter`, `midside`, `vocal`, `filter`, `reverb`, `supermass`, `delay`, `chorus`,
`formant`, `granular`, `stretch`, `pitch`, `tune`, `vocoder`, `harmonic`, `wind`,
`soothe`, `multiband`, `morph`, `double`, `denoise`.

**Latency is compensated.** Every stage asks the plugin for its CLAP latency and drops
that many samples from the front, as a DAW with delay compensation does, so a stage's
output lines up with its input: `lineq` (FIR), `denoise` (2048 samples) and any other
look-ahead plugin no longer shift a track late in a multi-track mix.

**`denoise`**: `Mode` 0 = Spectral (noise floor), 1 = Dereverb (room tail, voice only),
2 = Neural (RNNoise, voice, 48 kHz only; other rates are left unprocessed). `Reduction`/`Threshold`
for Spectral, `Amount`/`RT60` for Dereverb, `Mix` on all. Learning a noise profile offline
is automation on `Learn`: on over a noise-only passage, off before the material.

```toml
[[stage]]
plugin = "denoise"
params = { Mode = 0.0, Reduction = 20.0 }
automate = { Learn = [[0.0, 1.0], [0.9, 1.0], [0.95, 0.0]] }   # learn the first 0.9 s
```

## What it guarantees

- **Sample rate comes from the input file.** All inputs must share a rate (a mismatch
  is a clear error, not a silently wrong render).
- **No broken sample passes.** NaN or infinity in a track, a key, a stage's output or the mix is an
  error that names the place and the second, and no file is written.
- **No sample is dropped.** The final partial block is padded and the output truncated
  back to the input length, so output length == input length (+ `tail_s`).
- **Deterministic.** Fixed 256-frame blocks, so a render is identical regardless of
  any host buffer setting.
- Per-stage LUFS-I / dBTP / RMS printed for every stage, plus the mix and master.

## Worked example — "voice → kubyz"

One config built from a real take (vocal stem + live
kubyz), the clearest of five, went like this: the voice sings, a `stretch` pad grows
out of it, `formant` in Follow mode makes the kubyz speak the voice's vowels, then the
voice's track gain drops away — the tracker gates, the last vowel freezes and the
instrument finishes the phrase. Three tracks, sidechain, gain automation, master
limiter: a good template for any arrangement-shaped render.

## Adding a plugin

1. `tools/sdsp-chain/Cargo.toml` — add the crate as a dependency.
2. A row in `registry()`: `effect!("<key>", superduper_<key>, SuperDuper<Name>, <has a sidechain input>)`.
   `--list`, `--params`, `--presets` and dispatch all read that one table.
3. The plugin's `PARAMS` and `presets` must be `pub`.

## Lessons

- **Don't write a second renderer.** If a render needs something this tool lacks
  (another input, automation, a mixer), extend this tool — that's the point of it.
- `OnePoleLp` used to clamp its cutoff at 20 Hz, which silently disabled every
  sub-20 Hz modulation smoother in the codebase. If a rate control seems inert, check
  what the primitive underneath clamps to.
- Level: chains routinely land 10 dB under a listenable level. The limiter's `Input`
  is the easy lift; check the printed LUFS-I rather than guessing.
