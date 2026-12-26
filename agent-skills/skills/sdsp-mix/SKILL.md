---
name: sdsp-mix
description: "Mix and master a track with the SuperDuper plugins the way a professional engineer would — a live mix map of who masks whom (SuperDuper bus, mixmap.py, MCP mix_masking), kick/bass sidechain ducking, a pocket for the vocal, mono low end, parallel drum compression, and a mastering chain aimed at a loudness target that keeps its dynamics. Includes a bundled mixcheck.py for measuring a mix against a commercial reference. Use when a render sounds \"flat\", \"muddy\", \"doesn't hit\", \"too quiet next to other tracks\", or before delivering anything. Do NOT use for writing the arrangement (superduper-song) or building plugins (superduper-plugin)."
---

# sdsp-mix — mixing and mastering that is measured, not guessed

> **Installed tools.** Choose agent tools in the release installer. Run `sdsp-chain check --help`.
> On Windows, if needed, replace `sdsp-chain` in PowerShell with `& "$env:ProgramFiles\SuperDuperAI\SuperDuper DSP\bin\sdsp-chain.exe"`.
> If help fails, look for `check`, `clash`, `verify` and `opt` in `sdsp-chain --help`.
> Offline rendering and measurement need only `sdsp-chain`. A second,
> live reading for `verify` needs `sdsp-bus` and plugins playing together in a host.
> Python alternatives for `check`, `verify` and `opt` are `mixcheck.py`, `mixverify.py`
> and `mixopt.py` respectively (Python 3.11+, numpy and scipy for full analysis).
> Output fields differ. Use native `check` for true peak.
>
> **Scripts** (`mixcheck.py`, `mixverify.py`, `mixopt.py`, `mixmap.py`): the plugin cannot carry `.py` files, so each is a fenced
> python block in `references/<name>-source.md`. Before running one, look for it already installed: a `superduper-dsp` checkout
> (`tools/<name>.py`, `tools/sdsp-bus/mixmap.py`) or the installed SuperDuper DSP tools; prefer that copy. Otherwise save the block to a
> file named `<name>.py` in the user's working folder (`mixverify.py` and `mixopt.py` import `mixcheck`, so save `mixcheck.py` next to
> them) and run it as shown below. Commands below assume the scripts are in the current folder.


Every mix fault on this project was invisible until measured, and obvious after.
A kit rendered with no hi-hats at all. A master whose three drops sat within
0.1 dB of each other. A build louder than the drop it was building to. Weeks of
listening missed all three; four seconds of `mixcheck.py` found each one.

So the loop is: **render → measure → compare to a reference → change one thing**.
Not "listen and tweak".

## Measure first

```bash
sdsp-chain check mix.wav --ref /path/to/reference-track.wav
sdsp-chain check mix.wav --bpm 140 --bars 8,16,32,40,56,64,76,80
```

Add `--json` for `reference.delta_db` (mix minus reference in dB) and `bars`
(section RMS with `--bpm` and `--bars`). For two takes use `--start 42 --end 45`
and `--ref-start 42 --ref-end 45` together. `verify --question mono` returns UNKNOWN.
Compare `mono_loss_db` by band on each take and listen in mono. For mono input
use `lufs_as_stereo` to set gain for a stereo render, then measure the result.

What the numbers mean:

| Reading | Healthy | What a bad value means |
|---|---|---|
| crest factor | 10–13 dB | under 8: the chain flattened the performance; over 14 with a quiet mix: nothing is gluing it |
| band delta vs reference | within ±3 dB | ≥4 dB reads as "darker" / "harsher" than the reference, every time |
| correlation | +0.4 … +1.0 | below +0.2 the sides cancel on a phone and in a club |
| section arc | build < drop | a build louder than its drop means the drop never lands, whatever the sounds are |

Use `--ref` with a local reference for a tonal target, or the original mix to measure a change.

## Find a clash from stems without a host

Use the exported mix levels and a common start, end and sample rate. Preserve leading rests.
List the part that must come through first. Put every suspect after it.

```bash
sdsp-chain clash kick.wav bass.wav chords.wav --json
```

Rank by `score` over the song. Report `band_hz` and `share` (fraction of frames)
for `worst`, the listening window of up to six seconds. Replay its printed times
with `--span` to reproduce `worst_score`. With `--span 42:48` all figures cover
that interval. Similar levels do not prove masking. Listen before changing gain or EQ.

For a ride, measure each stem
with `verify before.toml after.toml --question balance --track bass --section 42 45 --json`.
Without live labels use `render.reading` and report UNKNOWN for the independent verdict.

## Measure the live session — the bus and the mix map

`mixcheck.py` measures a finished render. While the session is open in the DAW,
every SuperDuper plugin is already publishing its track's level and a 32-band
spectrum on the bus (`~/.superduper-dsp/bus`), so **who fights whom** can be
seen while the song plays, without bouncing stems.

**Before measuring:**
- every track to judge has at least one SuperDuper plugin (any — a flat EQ or
  Spectrum at the end of the chain will do; the bus reads where it sits);
- **all mutes off** and a section where everything plays (the chorus) —
  a muted or silent part hides every clash it causes;
- **before trusting a zero from the bus, run `sdsp-bus controls`** (15 known-answer
  scenes on a temp bus: planted clash found, nothing found where nothing is,
  returns never paired, a partial `fader_db` never moves the wrong track). A
  meter you have not seen go red is not a meter.

```bash
sdsp-bus                                              # table: track, plugin, level, spectrum strip
uv run mixmap.py -s 30 -o mixmap.png   # record 30 s of playback → picture
```

Then **look at the PNG** (Read it). Three panels:

1. **Track spectra** — each track's average band RMS, one colour each. Masters
   and unnamed buses are drawn but never counted as clashing (they carry
   everything).
2. **Masking** — per pair of tracks, per band, the share of time both were loud
   (> −50 dB) and **within 6 dB** of each other: neither owns the band. The
   console also prints the worst pairs, e.g. measured 2026-10-20:
   `Бас 808 × Гитара 2015: worst at 267-331 Hz (72% of the time)`.
3. **Spectrograms** per track over time — a clash that only happens on the
   chorus shows up here as two bright stripes at the same height.

**Mud is masking, and masking is usually arrangement.** "Cut 200–500 Hz on
everything" is folklore: it thins every part and fixes nothing that has a name.
Mud is two parts holding the same band at the same time — find *which two* on
the map, then ask why before reaching for an EQ:
- **register first.** Read the parts' MIDI note ranges (the .rpp or the DAW):
  a chord part whose lowest notes sit an octave above the bass's fundamentals
  lands exactly on the bass's 2nd harmonic. Measured 2026-10-21 on
  «Выше и дальше»: guitar part (Piano) F2–C4, 18 of 102 notes below C3
  (87–117 Hz); 808 at F1–G#1 (44–52 Hz) → 75% clash at 91–112 Hz. The fix is
  the voicing — those notes up an octave, or out where the 808 plays — not a
  shelf that dulls the whole part;
- **time second.** If both must stay, do they need to play *together*? A part
  that rests on the bass hits, or a sidechain duck in that band, keeps both;
- **EQ last**, and narrow: only when the register and the timing are right and
  two timbres still overlap.

**Reading and moving notes (REAPER MCP, `dsl-production` profile):**
- `midi_note_stats(track_index)` — range and pitch histogram with Hz: read
  both parts of a clashing pair before touching an EQ;
- `midi_transpose_notes(track_index, semitones, below_pitch=…, above_pitch=…,
  drop_doubled=true, dry_run=true)` — dry run first, then for real; notes
  whose target already sounds are dropped instead of doubled, pooled items
  are edited once, one undo step (`dsl_undo`). The 2026-10-21 fix:
  `track_index=2, semitones=12, below_pitch=48` → 51 up, 51 dropped,
  91–112 Hz clash 75% → 0%;
- `run_lua(code)` — anything else: the code runs inside REAPER with the full
  `reaper.*` API and `return`s JSON. The bridge alone cannot hand a track or
  take handle back in, so anything that walks items → takes → notes goes
  here. Wrap edits in `Undo_BeginBlock2(0)` / `Undo_EndBlock2(0, "what", -1)`.

**Fix at the source, not after it.** When an instrument is ours, change the
sound it makes before EQing it. Measured 2026-10-21, 808 (Wave) vs the guitar:
Pulse 25% with the filter at 4 kHz put the 808's 6th harmonic on the guitar
(267–331 Hz, 59%); preset "808 Sub" + LP 120 Hz + resonance 0 cleared it and
the bass got 1.3 dB *louder* (energy moved into the fundamental) — but a pure
sine vanishes on laptop speakers. Audibility needs harmonics, and the 808's
3rd (131–156 Hz) sat on the guitar's commonest note, D#3: no free band, so one
owner — 808 kept LP 300 + Drive 0.25, the guitar got HP 260 after Piano (its
pitch survives through its harmonics): 69% → 0%, guitar −2.2 dB.
- the resonance of a low-pass is a bump at the cutoff: a clash cleared above
  can reappear *at* the cutoff (seen: LP 180, res 0.2 → new 40% at 173–215 Hz);
- non-parameter state is reachable too: `plugin_docs` / `plugin_get` /
  `plugin_set` on the bus server. Wave's `wavetable` is read and written in
  harmonics — `{harmonics: [[1, 0.4, 0, 0.15, 0.1]]}` = fundamental, some 2nd,
  no 3rd, a little 4th/5th for audibility. `plugin_get` first and keep it:
  that is the undo. Kubyz's `harmonics` doc: `harmonics` (16 amplitudes
  0..1.5, a short list zeroes the rest), `formants: [{f, bw, gain}]` (1–6, the
  list length sets the band count), `formant_bw` / `formant_gain` (exactly one
  value per live band).
  WT Pos (a parameter) morphs between Wave's frames, so an
  automation envelope on it changes the timbre per section.

**Drive the plugins through the bus first (MCP-first).** Every SuperDuper
plugin answers on the bus server without the DAW: `plugin_params(track,
plugin)` lists every parameter with its range, `plugin_set_params(track,
plugin, {"Name": value})` sets them (clamped; the host sees the change, so it
saves with the project and can be automated), `plugin_docs` lists the rest.
Keep the `plugin_params` reading from before a change: that is the undo.
REAPER MCP is for what the bus cannot do — adding or removing FX, MIDI,
volume/pan, transport, render.

**Which plugin for what** (all reachable on the bus: `plugin_params` lists
exact names; everything below is off by default):

| Problem | Plugin → what to set (bus) |
|---|---|
| a part covers a more important one only while that one plays | Soothe `duck_under(track, key, depth_db)`; or Multiband preset "Duck Under Key" (one band ducks, the rest compress) |
| one band of a part needs taming only while the key plays | EQ `Dyn Source`=Key, `Dyn Gain` (−dB) at Mid Freq, key = the lead; `Self` = classic dynamic EQ |
| level jumps; transparent program control | Compressor `Detector`=Dual (RMS stage + peak stage above `Peak Crest`), `Release RMS`/`Release Peak`; read GR: `plugin_get(…, "Compressor", "meter")` |
| slow ducking from another track, no routing | Compressor `Key` 0..1 with `Key Lo`/`Key Hi`; for kick pumping use the side-chain input instead |
| a part needs a place in the room (surround bus, Atmos-bound stem, or just a wide stereo pan) | Space: `plugin_set(track, "Space", "position", {"x": 0.6, "y": -0.3, "z": 0.4, "spread": 0.2, "distance": 0.5, "layout": "7.1.4"})`; `plugin_get(…, "position")` reads back the speaker gains the block used. 12-channel output port (L R C LFE Ls Rs Lb Rb Tfl Tfr Tbl Tbr); `Monitor` = Stereo fold to audition on two speakers. The bus scope carries the fold, so the mix map still sees the track |
| one region too dynamic (mud, harshness, boom) | Multiband: 2–4 bands, transparent when idle (bit-exact), per-band `B<n> Key` (%); presets De-Mud Low-Mid, Vocal De-Harsh, Bass Control, Mastering Glue. Crossovers at least ½ octave apart (the sanitiser enforces it: closer than that the shelf solver misses its targets by up to 12 dB, measured on 2000 random settings) |
| reverb/delay wash over the vocal | Reverb/Delay `Key Duck` (dB) + `Key Range`, key = the vocal |
| pad/synth in the vocal's way | Filter `Key Mod` (octaves, negative closes) while the key plays |
| vocal level vs the music | Vocal `Rider`, `Rider Target` (dB over the key), `Rider Max`; key = the instrumental bus, not the master |
| more density/loudness without peaks (mastering) | Saturator `Type`=Inflate (3), `Curve` −50..50, `Drive` = input, `Mix` = effect |
| an 808/synth's harmonics fight a part | Wave `plugin_set(…, "Wave", "wavetable", {harmonics: [[…]]})` — design the harmonics; read first with `plugin_get` |
| Kubyz timbre / mouth | `plugin_set(…, "Kubyz", "harmonics", {harmonics, formants: [{f, bw, gain}]})` (1–6 formants) |
| Piano packs | `plugin_get(track, "Piano", "packs")` lists status and progress. On request use `plugin_set(track, "Piano", "packs", {"download":"salamander"})` or `{"cancel":true}`. |
| recall a factory preset on a synth (Wave, Pad, Wind, Drum, Kubyz, Sampler, Formant, Granular, Stretch) | `plugin_set(track, "Wave", "preset", {"name": "808 Sub"})` or `{"index": 4}`; `plugin_get(track, "Wave", "preset")` lists the names. Setting the `Preset` *param* only changes the label — it recalls nothing |
| a thin vocal, needs a double | Double: `Voices` 1–4, `Timing` (ms of drift), `Pitch Var` (cents), `Spread`, `Mode` Natural / Tuned (doubles snapped to `Key`/`Scale` at `Retune`) / Tuned Lead; `Dry` 0 prints only the doubles; `Key Open` lets a bus key swell them; latency 2744 |
| morph one sound into another, performance kept | Morph: `Morph` 0..1, `Source` Sidechain (the target on the side-chain input) / Captured / Model (Kubyz), `Mode` Harmonic / Envelope, `Vowels` (keep the voice's envelope), `Breath`; doc `target`: `plugin_set(track, "Morph", "target", plugin_get(track, "Kubyz", "harmonics"))` copies a running Kubyz, `{"capture": true}` freezes the side-chain; latency 2048 |

**Phase: parts that cancel in the sum** (after Sound Radix Pi). Two tracks can
each sound fine and lose their low end together: kick against bass in
opposite polarity, two layered kicks a few ms apart, two mics on one source.
Electronic producers use Pi for exactly this — to "pack" a beat: aligned
kick/sub/bass layers hit harder at the same level. Ours, explicitly:
1. a SuperDuper plugin on the master (first in its chain) and on every track
   that matters; loop the section;
2. `mix_phase(seconds=10, fader_db=…, master_plugin="EQ")` — name the *first*
   plugin in the master chain; the default takes the loudest master instance,
   which behind a mastering EQ and limiter reads their curve as "cancellation";
   `cancelling` lists bands 2+ dB short
   of the tracks' sum, with the loudest tracks there as suspects;
   `not_on_bus_hz` warns where the master holds sources the bus cannot see;
3. flip one suspect's polarity (REAPER `run_lua`:
   `reaper.SetMediaTrackInfo_Value(reaper.GetTrack(0, i), "B_PHASE", 1)`) or
   nudge it 1–5 ms (item position), run `mix_phase` again; keep the change
   only if that band's deficit shrinks and nothing else grows. One change at
   a time; pitched material (bass vs keys) can swing either way across notes.
Pi's channel weight is our track ranking (the more important part keeps its
phase, the other moves), its groups are the tracks you move together (all
drum mics flip as one).

**Ducking: when two parts must both play** (MS ch14). If register and timing
are right and a part still covers a more important one *only while that one
plays* — guitar or pad under the vocal, a synth under the lead — the fix is not
a static EQ cut (it thins the part all the time) but a duck in the shared
bands, only while the key plays: `duck_under(track, key, depth_db,
range_db, amount_db)`.
1. the yielding track needs a SuperDuper Soothe as its *last* enabled plugin
   (REAPER MCP `track_fx_add_by_name "CLAP: SuperDuper Soothe"`; then
   `amount_db: 0` so it only ducks);
2. loop the section; `mix_masking(seconds=20, label="pre-duck", prefer={track:
   "Soothe"})` — a clash or a `buried` entry for the key is the evidence;
3. `duck_under(track, key="<lead>", depth_db=6)`; start at 3–6 dB, Key Range
   24 dB; more than ~9 dB is audible as pumping;
4. measure again with the same prefer, `mix_compare`: the clash/buried share
   for that pair should fall, the yielding track's average level should lose
   no more than ~1–2 dB (it only moves while the key plays);
5. undo: `duck_under(track, key="")`.
Not for kick→bass pumping: the bus lags 50–100 ms, so the duck lands late on a
transient. That is the compressor's side-chain input, routed in the DAW.

**Deciding the fix** — one band, one owner:
- the part whose *job* is that band keeps it: kick and bass under ~150 Hz,
  the vocal 1–4 kHz, the lead its own fundamental;
- cut the other one **2–3 dB, Q ≈ 2, at the clash band's centre**
  (√(low·high)); a 20 dB gap is ownership, not masking — leave it;
- if the clash only happens when both play (vocal over the beat), it is a job
  for band-wise ducking (`duck_under`, Soothe keyed from the bus), not a static cut;
- re-run `mixmap.py`: the pair's share should drop well below 50 %. One change
  at a time, as everywhere here.

The same data is on MCP as `superduper-bus` (stdio:
`sdsp-bus serve --stdio`, started by the client; `sdsp-bus serve` gives HTTP on
:7892 — 7891 is each plugin's own server; `sdsp-bus setup` registers it in the
agent apps you already have): `bus_list`,
`track_spectrum`, `mix_masking` (listens N seconds, share = clashing time /
listened time, and says which track is louder in the band and by how much),
`get_song_key` / `set_song_key`. Use `mix_masking` instead of the picture when
only the numbers are needed.

**Agent loop — measure, change, compare, keep or undo.** The bus server
measures, REAPER MCP changes; neither does the other's job:
1. play one section on loop (the chorus); `mix_masking(seconds=10, label="before")`;
2. check what is actually sounding: `track_fx_get_enabled` on the track — the
   loudest *enabled* instance is the track, and an EQ placed before the
   instrument that really plays does nothing (measured 2026-10-21: the
   "Гитара" track was Piano at FX 7, its EQ at FX 6);
3. one change through REAPER MCP (`track_fx_set_param` on an EQ *after* the
   sounding instrument, or `dsl_track_volume`);
4. `mix_masking(seconds=10, label="cut-300-gtr")` on the same section, then
   `mix_compare(before="before", after="cut-300-gtr")`;
5. the clash dropped and the track did not lose its level → keep; otherwise
   `dsl_undo`. Runs live in `~/.superduper-dsp/mix-log.jsonl`.

**The bus hears before the fader.** A SuperDuper plugin measures where it
sits in the chain, so a fader move in the DAW is invisible to it (Sound Radix
Pi asks to sit post-fader for the same reason). Before a mix_masking run read
the faders — REAPER MCP `run_lua` with
`local o={} for i=0,reaper.CountTracks(0)-1 do local t=reaper.GetTrack(0,i) local _,n=reaper.GetTrackName(t) o[n]=20*math.log(reaper.GetMediaTrackInfo_Value(t,"D_VOL"),10) end return o`
— and supply the map as `fader_db`. Same map for runs you compare. Track names in
`prefer` and `fader_db` match like everywhere else: exact, case-insensitive,
or containment either way (the bus cuts names at 64 bytes). **Check that a map
entry took:** change a fader's entry between two runs and see the track's
reported level move. A key that silently matched nothing reported one track
pre-fader, and a groove read 15 dB too loud got cut 8 dB it did not need
(2026-10-30). Two open project tabs with the same track names also put two
instances on the bus: `plugin_get` then answers "2 instances match" — close the
other tab or address the plugin from the DAW.

**Name effect returns so the map knows them.** A reverb or delay return holds
its source's signal and clashes with it in every band; the bus cannot see
routing, so a track whose name contains Reverb / Verb / Delay / Echo / Return
/ Send / Aux / FX / Wet (or ревер / дилей / эхо) counts as a bus: drawn grey,
never a clash, never buried. Measured 2026-10-21: with "Vox Reverb" counted,
the whole heat strip was red (75 % at 1.9–3.6 kHz against the vocal) and the
real clash, 808 × guitar 140–173 Hz 40 %, was buried in the list.

**Measuring right:** loop one section for every labelled run (otherwise the
song moves on and every level shifts — a bass that nobody touched dropped 6 dB
between two runs); supply `prefer={"<track>": "EQ"}` naming the last enabled
SuperDuper plugin in the chain, or a cut placed after the instrument is
invisible (the track defaults to its loudest instance, the instrument before
the cut). Track names follow the host (CLAP track-info `changed()`, since
2026-10-21): a plugin added through the API or a renamed track shows up under
its real name without reopening the project. **Use the CLAP versions for
measuring:** the AU/VST3 wrappers carry no track-info, so a wrapped instance
publishes an empty name, reads as a bus and is left out of masking (measured:
the three `AU: SuperDuper…` FX on both vocal tracks).

A plugin that is bypassed publishes silence (since 2026-10-21); before that a
disabled plugin kept its last spectrum on the bus and produced clashes that
did not exist — distrust any older measurement.

For the person at the DAW: **SuperDuper Spectrum → `[ ] mix`** draws every
track's curve on one graph, shades the worst clash band and lists the top four
pairs over the last ~8 s. Put it on the master; clicking a track brings its
curve forward.

**Limits:** one curve per track = its loudest SuperDuper instance (the bus has
no plugin order); bands are ~1/3 octave (32 over 20 Hz–20 kHz) from an 85 ms
window — enough to find a fight, too coarse to place a surgical notch (use the
plugin's own spectrum for that).

## The moves, in the order they matter

### 1. Sidechain the bass off the kick — do this before anything else

Kick and bass both live in 40–120 Hz. Summed, they stack into a peak the limiter
then has to eat, which is exactly how a mix ends up loud and gutless. Duck the
bass 4–6 dB for ~90 ms on every kick and it hands back the headroom.

Headless, one line in the chain config:

```toml
[[track]]
name = "kick"
input = "kick.wav"
mute = true              # optional: key only, never heard

[[track]]
name = "bass"
input = "bass.wav"
duck_from = "kick"       # appends a compressor keyed off the kick's render
duck_db = 5.0            # depth in dB, the same for any key above about -20 dBFS
duck_release_ms = 90     # back up before the next beat (90 ms suits 100-150 BPM)
```

Any stage can key off any earlier track with `sidechain = "track:<name>"` —
`duck_from` is just the sugar for the common case.

In REAPER, the routing is: target track to 4 channels, a send from the drums to
its channels 3/4, compressor last in the chain, plugin input pins 2/3 mapped to
channels 3/4. Script it over the REAPER bridge (it is safe to re-run) rather than clicking.
"Last in the chain" has one exception: **SuperDuper Space writes every output
channel**, so on a 4-channel track it overwrites the key on 3/4 — a keyed
compressor must sit *before* Space. Set its Threshold above the target's own
peaks (−14 dB for an 808 peaking at −17…−20) so only the key can trigger it; the
depth is then Range. The same key can duck several parts at different depths:
808 5 dB, synth lead 4, synth pad and chord pad 3 (slower release, it breathes),
a doubling layer 2 — and leave the part the song stands on unducked.

Compressor settings for ducking (not for compressing) — **depth comes from
`Range`, not from threshold arithmetic**:
`Threshold -30, Ratio 10, Range = the depth you want (4-6 dB), Attack 0.5 ms,
Release 80 ms, Knee 3, SC HPF **0**, Lookahead **0**, Auto Rel off`. The
threshold sits far below any hit, the steep ratio slams into the Range cap, so
the duck is exactly Range dB regardless of how hot the key is. (Setting depth
via threshold-overshoot × ratio — Thr −10 / Ratio 1.6 hoping for ~4 dB —
measured 1.3 dB on real material.) SC HPF stays off because the key *is* low
end; Lookahead 0 because ducking before the hit sounds like a mistake.

Match **Release to the gap after the key**, not to taste alone: GR holds while
the key sounds and needs Release + detector time (~150 ms total) to come back,
so a 300 ms kick tail in a 580 ms beat leaves the bass only ~150 ms of freedom.
A long swelling key means a duck that never breathes — shorten the kick, don't
fight the release.

Verify it, don't assume — and not by comparing the bass to itself (when kick
and bass strike the same beat, the bass's own attack confounds "5 ms vs 150 ms
after the hit"). Render the ducked track twice, with and without the duck
stage, and plot `20*log10(env_ducked/env_dry)` against the kick envelope: the
curve must sit at −depth while the kick sounds and return to 0 before the next
beat. A flat line at −depth is a fader, not a duck.

And when the A/B says **0.00 dB difference**, check the DRY state before
blaming the routing (measured 2026-09-23): with the music loud enough that its
own dry-fallback GR also slams into the Range cap, keyed and un-keyed states
are BOTH exactly −Range — identical by construction, and the duck is invisible
to any off/on comparison. For the verification render set Range 0 (or drop the
music below threshold); the same rig then showed a 9.4 dB duck in an offline
render. The plugin and REAPER's ch3/4 routing were never the problem.

**Fixed 2026-08-27, worth remembering:** the keyed plugins used to decide
"sidechain routed?" per 256-frame block by checking for non-zero samples — so
between kick hits the silent key handed detection back to the MAIN input, and
with a low threshold a compressor's GR never released (the duck measured as a
constant −Range) while a ducker re-keyed off dry. All five (compressor,
delay, reverb, supermass, vocal) now share a latch
(`sdk::clap_helpers::SidechainSnapshot`): once a key is seen, silence on it
means release. Renders made before the fix have static gain where a pump was
intended.

### 2. Clear the low end everywhere else

High-pass everything that is not kick or bass at 80–120 Hz — pads, vocals,
percussion, reverb returns. Rumble you cannot hear still eats the limiter.
Kick itself gets a 30 Hz high-pass; nothing musical lives below that.

### 3. Mono under 120 Hz

One insert now: SuperDuper Mid/Side, `Mono Below = 120` (a 2nd-order HP on
the side signal; 0 = off). Known-answer on a pure-side test tone: 60 Hz side
down 12.3 dB with the crossover at 120, 1 kHz side untouched to 0.01 dB,
nothing leaks into the mid. Put it on the master right after the tone EQ —
it is the direct answer to "side energy below 120 Hz" reading hot in a mix
measurement.

### 4. Cut a pocket for the voice

If a vocal or a rap is coming, take 3–5 dB out of 300–800 Hz on the pads and
anything else harmonic, with a wide Q. Do it **before** the voice arrives, so
the beat is already right when it does. In a finished instrumental this reads as
a dip in `body` vs the reference — that is correct, not a fault.

### 5. Parallel compression on drums, not serial

`compressor` with `Mix 0.3–0.5`, `Ratio 4:1`, attack 5–10 ms. Keeps the
transients while raising the body. Serial compression at the same ratio just
removes the punch.

### 6. Reverb that doesn't fog the mix

Pre-delay 20–40 ms (the dry hit lands first), high-pass the return at 300 Hz,
and use the built-in `Duck Amount` so the tail steps out of the way while the
source sounds. Our reverb, supermass, delay and formant all have ducking built
in — they take the dry signal as the key when no sidechain is routed.

### 7. Resonances: soothe, don't EQ

A static EQ cut that fixes the loud note ruins every other note. `soothe` cuts
only when the band actually spikes. Amount 6–9 dB, Sens −9, bracket the range
you care about (2.5–9 kHz for harsh vocals; `Hi` cannot go below 3 kHz, so a
boxy 200–500 Hz region is EQ Dyn Source=Self or Multiband De-Mud instead).

## The channel chain — one order, only the numbers change

A channel strip's stage ORDER is the part that costs nothing and matters most.
The canonical vocal chain, each slot one job:

```
0 tune → 1 HP + trim → 2 mud cut → 3 comp FAST (peaks) → 4 comp SLOW (level)
       → 5 de-ess → 6 saturate → 7 tonal EQ → 8 delay + reverb
```

Why each thing sits where it sits — these are the rules, the numbers are taste:

- **Pitch correction first, on the dry take** (0). The tracker reads pitch
  reliably before anything nonlinear touches the signal.
- **Gain-stage into the chain, ride before the comps** (1). Aim ~−20 LUFS
  into stage 3 via the first eq's `Output`, and level uneven phrases there
  with `automate = { Output = … }` — that is clip gain, so the compressors
  work less. `gain_automate` rides the track fader after the chain. Use it for a section lift.
- **Subtractive EQ before compression** (1–2). The comps must react to the
  voice, not to rumble and box they then drag along.
- **Fast compressor before slow** (3→4) — the 1176-into-LA-2A stack. The
  fast FET-style stage (Pump curve) takes 3–5 dB off peaks only; the slow
  leveler (Smooth curve) then holds 2–3 dB constantly. Reversed, the slow
  one slams on every transient and pumps. The signatures are measurable in
  the per-stage printout: stage 3 should barely move the LUFS (peaks only),
  stage 4 should shave a steady 2–3 dB. 3 dB twice beats 6 dB once.
- **De-ess after the comps and before the saturator** (5). The comps just
  raised the esses; drive would then exaggerate them. Between the two is the
  only slot where a de-esser wins.
- **Saturation after compression** (6) — the drive amount stops depending on
  how loud the performer got. `Mix < 1` = parallel: expensive, not distorted.
- **Additive EQ after saturation** (7). It shapes the harmonics the drive just
  added; boosting *before* the drive feeds back the mud slot 2 removed.
- **Space last** (8), so it hears the finished, de-essed voice — a reverb fed
  before the de-esser sprays sibilance across every tail. Duck it. In a mix
  the pro topology is a 100%-wet return track; serial low-Mix is the shortcut.

Genre changes only the numbers (rap: hard tune, harder comp, slap not tail,
parallel comp Ratio 10 / Mix 0.35 for thickness; pop: more air and plate;
house: darker, longer). Ready starting config with per-genre notes:
`sdsp-chain --template vocal`. The same chain exists as a REAPER project
template ("SuperDuper Vocal Chain", File → Project templates) with the space
stages as ducked send returns and every parameter saved in the .rpp; its
generator reads the same TOML.

The same slot logic — clean → level → character → tone → control → space —
applies to any source chain, and the mastering chain below follows it too.

## The mastering chain

Order matters, and each stage should do one job:

```toml
[[master]]  # 1. tone — fix the balance the reference told you about
plugin = "eq"
params = { HP = 30.0, "Mid Freq" = 350.0, "Mid Gain" = -2.0, "Mid Q" = 0.9 }

[[master]]  # 2. lift, if mixcheck says the top is dark
plugin = "eq"
params = { "Mid Freq" = 1600.0, "Mid Gain" = 5.0, "Mid Q" = 0.4, "High Freq" = 8000.0, "High Gain" = 6.0 }

[[master]]  # 3. glue — gentle, parallel, slow attack
plugin = "compressor"
params = { Threshold = -14.0, Ratio = 2.2, Attack = 15.0, Release = 120.0, Mix = 0.45, Makeup = 1.0 }

[[master]]  # 4. harmonics, not distortion
plugin = "saturator"
params = { Drive = 4.0, Type = 0.0, OS = 2.0, Mix = 0.3, Output = -1.0 }

[[master]]  # 5. ceiling only
plugin = "limiter"
params = { Input = 0.0, Ceiling = -1.0, Release = 60.0, "True Peak" = 1.0 }
```

Since 2026-09-19 the limiter actually holds its ceiling: a smoothed-gain
engine keeps true peak within 0.1 dB of the setting (it used to overshoot by
up to 1.6 dB). Set `Ceiling` to the number you want on the meter — no more
padding it 1.5 dB low — and expect ~70 samples more latency, which the host
compensates. **Anything mastered before that date may read hotter than its
ceiling: re-measure old renders before re-releasing them.** Two more master
rules paid for in blood: the **master fader stays at 0** (a pulled-down
fader eats the limiter's ceiling downstream and looks exactly like a broken
limiter), and never judge a change by re-rendering non-deterministic synths
— free-running LFOs made two identical renders differ by 9.8 dB per frame.

**Aim for −9 to −11 LUFS, not −7.** Past that point every extra dB comes
straight out of the crest factor: measured on this project, pushing to −7.9 LUFS
flattened three drops to within 0.1 dB of each other and undid the arrangement.
Streaming normalises to −14 anyway, so the loud version is louder nowhere and
flatter everywhere. Keep `True Peak = 1` and the ceiling at −1 dBTP so lossy
encoders have room.

The compressor's attack has to stay **above** the kick's transient (12–15 ms) on
a master, or the chain eats the punch it is supposed to glue.

**Glue is 1.5–3 dB of GR, and that is a number to read, not guess.** A real
master ran at −7.6 dB GR (mix RMS −10 into a −24 threshold at 2:1 — the math
says 7, the meter agreed) and that surplus was both the audible pumping under
the kick and a squashed crest. Set the threshold so the meter shows 1.5–3,
put **Range 2–3 dB on the master glue** as a hard cap (the knob exists now),
and raise SC HPF to 120–300 if an 808 tail is what drives the pumping.

**Chain stages trade work — rebalance in pairs.** Relaxing that glue by 5 dB
sent 5 dB more into the limiter, which promptly ate the crest the relaxation
was meant to restore (9.6 → 8.7). Every time one stage backs off N dB, take
~N dB out of the limiter Input, then re-measure; the second render, not the
first, is the verdict.

**The limiter meters its own output now** (S/I LUFS + true peak, red past
−1 dBTP). Press reset, play the whole track once, and the I readout IS the
mastering verdict — external meters are for cross-checking, not for every
iteration. Two measurement traps: a render started while a parameter is
still landing measures a hybrid of both values (wait a beat after setting,
then render — one "ceiling broken?" scare was exactly this), and a +2.5 dB
master shelf at 12 kHz moved the 6–16 kHz band by 0.1 dB — air lives in
sources (hats, sparkle layers), the master EQ cannot invent it.

**The low-end share is what a DJ waveform shows, not the loudness.** DJ apps
(djay and the like) level-match tracks, so the red mass of a waveform is the
share of energy under ~120 Hz. Measured 2026-10-30: a classic hip-hop single at
−15.4 LUFS with 58 % of its chorus energy in 30–120 Hz looked bigger than the
author's render at −8.6 LUFS with 20 %. Reference points: an AI demo of the same song
52 %, that single 58 %, a current trap hit 65 %. Measure the share (chorus,
30–120 Hz energy over total) before reaching for loudness. What had cut it, in
order of size, and what brought it back (20 → 43 → 53 → 65 %):
- **limiter Input +8 dB** (LRA 2.6) shaving every kick and bass peak → back to
  +5…+9.5;
- **a formant bass** (a kubyz voice: fundamental 28 dB under its 320 Hz formant)
  → a sub layer on the same notes (pooled MIDI copy), Wave "808 Sub", Saturator
  Tape (Drive 9, Mix 0.6) *before* an LP at 200 Hz so its 2nd-3rd harmonics stay
  audible on small speakers, ducked only 3 dB / 100 ms by the kick so it fills
  the space between hits;
- **a 0.5 s attack on the bass voice**: no bass under the kick → 0.01 s;
- for weight on top: a second, low-only kick under the punchy one (in key,
  40-100 Hz body, 250-450 ms decay, HP 30 / LP 150, no side-chain sends).

**Two masters, two numbers.** Streaming ≈ −11 LUFS (LRA ~9, crest ~11 dB).
Club ≈ −9 LUFS: glue → Saturator `Type`=Inflate (`Drive` 6 = unity input,
`Curve` 0) → Limiter Input ~9.5. Beyond that the limiter returned +0.2 LUFS per
+1 dB of input: the rest of a commercial −6 LUFS is clipping (that trap hit
reads +2.3 dBTP — a clipped master), and the song's dynamics pay for it. For an
**mp3 delivery pad the ceiling**: −1.0 read +0.1 dBTP after the encoder,
−1.5 read −0.9.

**Compare shapes with the reference, not levels.** Average the master's bus
spectrum over the chorus (the first master plugin, or the one after the tone EQ),
take the same section of the reference, normalise each to its own total and
compare grouped bands (sub / low / low-mid / mid / presence / 5-10 kHz /
10-20 kHz). Measured: low-mid +5.5 dB, 5-10 kHz −4.7, 10-20 kHz −6.0. The top
came back only with a bright hat layer: jaw-harp and kubyz sounds carry almost
nothing above 5 kHz, so they can never be the hats.

## Symptom → measurement → fix

| It sounds… | Measure | Usually |
|---|---|---|
| dull, muffled | band delta in presence/air | synth hats and voices have no top of their own — add a bright source, don't just EQ air into nothing |
| muddy, boxy | body vs reference, correlation | no high-passes; two parts sharing 200–400 Hz |
| two parts blur into one | `mixmap.py` masking panel / `mix_masking` | a pair within 6 dB in one band most of the time — cut the one that doesn't need it 2–3 dB there |
| doesn't hit | crest, section arc | limiter over-driven; or the build isn't below the drop |
| bass disappears on small speakers | band balance, sub vs kick | all energy under 60 Hz; saturate the bass for harmonics |
| kick and bass fight | peak vs rms in the low band | no sidechain — see move 1 |
| flat, no journey | section arc | every section at one level; automate arrangement density, not just gain |
| harsh | presence delta, soothe meter | resonance, not overall brightness |
| bass gone after "fixing" a droning kick | sub (30–90 Hz) minus mids (250–2000 Hz) over the loud half: club ≥ +1 dB, a tribe/rave reference +6.7 | a tail duck or HP that took the whole sub; keep a short kick **tuned to the key near 50 Hz** instead of an off-key 40 Hz tail, then a low shelf + louder limiter (KUBYZ BREAKER 2 Dec 2026: −1..+3 → +4..+7) |
| bass looks small next to commercial tracks in a DJ app | 30–120 Hz share of the chorus | limiter crushing the low peaks; a formant bass with no sub; slow bass attack — see "low-end share" above |
| no "blue" (top) in a DJ waveform | 5–10 and 10–20 kHz vs the reference | no bright hat source; kubyz and voice layers stop around 5 kHz |

## Rules of thumb worth keeping

- Change **one** thing, re-measure. Two changes and you learn nothing.
- Fix it in the source before the master. A master EQ boosting 8 dB of air is a
  sign the arrangement has no air in it.
- The reference is not a target to match exactly — it is a sanity check for how
  far off you are.
- Loudness last, and lower than you think.

## Reference: Mike Senior, *Mixing Secrets for the Small Studio*

The book this skill leans on for method (Focal Press; no legal free PDF).
**The whole method, step by step, in our words: `references/mixing-method.md`**
— order of work, low end, panning and mono, dynamics, EQ, reverb/delay, master
bus and automation, referencing, each rule with its chapter. Read it before a
full mix, not just for one clash.

If you keep your own notes on the book, use them for detail.

**References by genre and by question**: `references/reference-tracks.md` —
tracks per genre, each tagged with what it is a reference *for* (low end,
vocal, space, brightness, dynamics, loudness), bracket pairs, and which
mixcheck numbers to compare per question. Audio stays local
(your own folder, e.g. `references/<genre>/`, lossless, never committed); compare the same
section, gain-matched: `mixcheck.py mix.wav --start A --end B --ref ref.wav
--ref-start C --ref-end D`; `--json` writes a section's profile.

**Keeping a change honestly**: `references/verify.md` — `sdsp-chain verify
before.toml after.toml --question masking` keeps a move only when the live bus
and the offline render agree on it; one instrument is a reason to look, never
to keep. Its exit code is the answer: 0 KEEP, 1 UNDO, 2 UNKNOWN; 3 means it
never got to one (a wrong flag, a missing file), so fix the call. **Searching for the numbers**: `references/optimize.md` —
`sdsp-chain opt base.toml --vary "gtr.eq.Mid Gain:-12:0" --loss
"ref:ref.wav,masking"` runs a bounded Nelder–Mead over a whitelist of chain
params (0.14 s per evaluation, every step logged); the EQ step after register
and timing are settled, never taste.

The ten that matter most (MS ch):
1. Balance is the goal; process a track only when its fader will not settle (8, 15).
2. Mix the biggest section first (usually the last chorus), then make earlier
   ones smaller — never push the climax to make it bigger (8).
3. Add tracks in order of importance to *this* section; in a clash the
   lower-ranked track gives way (8, 11).
4. Per track: routing → polarity → high-pass in context → pan → fader (8).
5. Below ~100 Hz belongs to kick and bass; strip it from the rest (3).
6. Compress only to steady a level: ~6 dB on peaks to find it, then the least
   that still works (9).
7. EQ with the mix playing; shelves before peaks, cuts before boosts; more than
   one boost or > 6 dB is a warning (11).
8. One reverb per job: blend (10–20 ms predelay, low mids cut) and size
   (50 ms+); delays in tempo, quarter = 60000 / BPM (16, 17).
9. Glue on the bus while mixing: ~2–3 dB at ≤ 2:1, no multiband on the master (19).
10. Reference gain-matched, lossless, same genre and section, many rounds (4, 19).

**Where our meters still fall short of the book** (so do not claim these were
checked): no live mono/correlation meter in the DAW (offline: `mixcheck`'s
correlation and per-band mono loss on a render; live proxy: mute Sides with
Mid/Side on the master and compare per-track levels); no gate or transient
shaper (Vocal's de-esser and Soothe stand in for a de-esser); Soothe's band
bank cannot end below 3 kHz (`Hi` ≥ 3000), so a boxy 200–500 Hz region is
EQ `Dyn Source`=Self or Multiband De-Mud, not Soothe.

The free companion site (3rd edition) is the useful part for agents:
https://cambridge-mt.com/ms3/ — one page of resources per chapter, and the
chapter order is a sane order for a mix: groundwork → timing & tuning →
**comping & arrangement** (before any processing, which is this skill's
"register first") → balance → compression → EQ → frequency-selective dynamics
→ side-chains → reverb/delay → stereo → master buss & referencing →
automation.

**Multitrack library** — https://cambridge-mt.com/ms3/mtk/ (≈640 full
multitracks, ≈550 short "Edited Excerpt" ones, usually the biggest chorus):
- raw WAV, 24/16-bit, 44.1 kHz, every file starting at 0 — import all at the
  same start; each song has a **preview mix** to compare against;
- direct links: `https://multitracks.cambridge-mt.com/<Artist>_<Song>.zip`
  (excerpt) and `…_Full.zip`; beginner picks at `/ms3/mtk-newbies/`, search by
  instrument/track count at `multitracksearch.cambridge-mt.com`;
- **educational use only, never commercial** (usage FAQ: `/ms3/mtk-faq/`) —
  fine for testing our plugins and the agent loop, not for anything released;
- the site sits behind a Cloudflare check: `curl` gets 403, a real browser
  (Playwright) succeeds after a few seconds.

Use it as the benchmark for agent mixing: load an excerpt, put a SuperDuper
plugin on every track, run the measure → change → compare loop, then measure
our render against the preview mix (`mixcheck.py`). An improvement is a
number, not a feeling.
