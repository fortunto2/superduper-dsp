# OpenSoundtrack 0.1 and the `soundtrack` tool

One dramaturgy drives both the music and the cuts. A template (or a script)
says what the piece does beat by beat, `soundtrack` writes the music for it,
and the cut plan is derived **from the music**: every section change and every
hit is a slot boundary, so an editor (or Studio) places shots into slots that
already land on the downbeats. When the film comes first, `fit-music` bends
the music to it instead, and `fit-cuts` moves proposed cuts onto the grid.

```bash
cargo run -p soundtrack -- templates
cargo run -p soundtrack -- realise ad-30 --theme theme.json --length 30 --out out/
cargo run -p soundtrack -- sketch theme.json --form "intro:4,verse:8,chorus:8,outro:4" --out out/
cargo run -p soundtrack -- plan out/arrangement.json --shots 12 --old out/plan.json --out out/plan.json
cargo run -p soundtrack -- fit-music --form film.form.json --theme theme.json --out out/
cargo run -p soundtrack -- fit-cuts --grid out/grid.json --cuts cuts.json --tolerance 0.25
cargo run -p soundtrack -- regen out/arrangement.json --layer melody --seed 7
cargo run -p soundtrack -- cmd out/arrangement.json '{"cmd":"set_bpm","bar":8,"bpm":96}'
cargo run -p soundtrack -- undo out/arrangement.json
cargo run -p soundtrack -- rpp export out/arrangement.json      # → out/arrangement.rpp
cargo run -p soundtrack -- rpp diff out/arrangement.rpp         # what was edited in REAPER, as commands
cargo run -p soundtrack -- rpp import out/arrangement.rpp
cargo run -p soundtrack -- midi out/arrangement.json --out score.mid
cargo run -p soundtrack -- midi-import loop.mid --key D --mode minor
cargo run -p soundtrack -- arrange theme.json --length 180 --out out/   # the sdsp-score arranger, note for note
```

`realise`, `sketch` and `fit-music` write the whole set into `--out`:
`arrangement.json`, `grid.json`, `grid.otio`, `plan.json`, `plan.otio`,
`score.mid` (and `fit.json` for fit-music).

## Documents

Every file carries `"opensoundtrack": "0.1"` and a `kind`. Unknown keys are
kept on the way through (each entity has a flattened `extra`), so Studio, an
agent or a newer writer can add fields without this tool dropping them.
Roles, layers, ids and transforms are open strings.

| kind | what | made by |
|---|---|---|
| `brand` | identity (name, key family with `lock`, rhythm cell, palette, loudness), themes, optional arc | a person or an agent |
| `template` / `arc` | sections (role, bars, energy, layers, key move, slot layout), marks, tempo range, length targets | `templates/*.template.json`, `arc --from-script` |
| `arrangement` | the music: tempo map, sections with lanes of clips, patterns, markers, seeds, render key | `realise`, `sketch`, `fit-music`, `rpp import`, `midi-import` |
| `grid` | the music in seconds: bars, downbeats, phrases, chords, hits, motif onsets | derived from an arrangement, never edited |
| `plan` | slots `<section>.<n>` (shot or hold, opens on a hit or not, t0/t1, the shot placed in it) | derived from a grid |

The schema for `brand` (identity + themes + arc, the 0.1 scope) is
`crates/soundtrack/schema/opensoundtrack.json`, with an example in
`crates/soundtrack/examples/brand.opensoundtrack.json`.

**Reading order for an agent.** Read `summary` first: it is at most 80 words
and says what the file is. Then the label beside each number: `bpm` with
`bpm_label` (slow / steady / upbeat / fast), `energy` with `energy_label`
(low / medium / high / peak), a chord's `degree` with its `name` and `label`
(tonic, dominant, borrowed …). The numbers are what the engine reads; the
labels are for whoever reads the file. Patterns carry `abc` beside the
degrees when written by hand; the degrees win.

**Versions.** Same major, other minor: read, warn, keep what is not
understood. Other major: refuse. A field is only ever added in a minor; a
meaning changes only in a major. Engine-specific data goes under
`extensions.<engine>` (e.g. `extensions.speech` from fit-music) and is ignored
by other readers. `render_key` (`seed`, `engine`, `engine_major`,
`sample_rate`, `palette_version`) names what has to match for the same audio.

## The model

- **Pattern**: notes as scale degrees with an accidental (`deg`, `acc`; drums
  use a GM note), or chords as roman numerals for a harmony pattern. Pitch =
  layer base (bass 36, harmony 48, melody 60) + key + degree. A note outside
  the scale is kept as degree + accidental, never rounded. Carries its `seed`,
  a `lock`, its `origin` (generated, hand, midi-import, rpp-import, rpp-edit
  linked to its source, derived with the transform) and `over` (the harmony it
  was written over).
- **Clip**: a pattern placed in a section's lane: `at` (beats), `repeats`,
  diatonic `transpose`, a `variation` (`every` n-th repeat, a transform), and
  `offset` / `length` for an item trimmed in REAPER.
- **Section**: id, role, bars, energy, optional key, lanes by layer.
- **Arrangement**: sections in order, the pattern pool, a tempo map, markers.

Generation is layered, harmony first: harmony → bass (the chord root on every
downbeat, an approach note into the next chord) → melody (the theme's motif
restated, varied per statement, a chord tone on beats 1 and 3) → drums (the
style's bar for the energy, a fill on the last repeat before a section
change). Each layer has its own seed and every pattern its own lock; `regen
--layer melody` rewrites the melody and leaves harmony and bass byte for byte,
and skips locked patterns. `set_chords` re-derives the bass and melody over
the new harmony. Styles are data: `crates/soundtrack/styles/{pop,cinematic,lofi}.toml`
(progressions per role and mode, cadences, a borrowed chord, bass rhythms,
melody cells, drum bars per energy); `--style path/to/my.toml` loads another.

Every edit is a typed command (`add_pattern`, `duplicate_section`,
`set_chords`, `regen_layer`, `set_bpm`, `ramp_tempo`, `set_sig`,
`fit_tempo_to_hits`, …). A command that fails or leaves the arrangement
invalid changes nothing. On a file, `cmd` appends to `<file>.history.jsonl`
and `undo` restores the earlier bytes exactly.

Transforms available to variations and `derive_pattern`: `fill`, `thin`,
`densify`, `darken` (major-mode degrees to their minor colour, rhythm kept),
`brighten` (the reverse).

## Two clocks

Music lives in **beats** (quarter notes), film in **seconds**. The tempo map
is the only bridge: `beats_to_secs` and `secs_to_beats` are the only
functions that convert, and they are exact inverses (tested to 1e-9 over
ramps, curves and 7/8). Points sit on a bar and beat, with a shape: `step`,
`linear` (the tempo rises linearly in time, REAPER's linear), `curve`
(linear in beats), and an optional time signature per bar (a 7/8 bar is 3.5
quarter notes).

- A **musical** marker (♪) is pinned to a beat: a tempo change moves it in
  seconds. Section starts, hits, motif statements are musical.
- A **film** marker (▶) is pinned to a second: a cut, a reveal, the logo.
  A tempo change moves the music under it, never the marker.
- Plans re-derive after any change: slot ids and order stay, times move, and
  the shot placed in a slot stays in it (`plan --old`). Doubling a chorus adds
  slots for the new section and keeps every old id.
- `fit_tempo_to_hits` solves the tempo so named beats land on given seconds:
  a constant tempo per span, or linear ramps continuing the previous span,
  never further than ±8% from the base; beyond that it refuses and says which
  hit and by how much.

## Templates

Four stock templates ship inside the binary (`soundtrack templates`):

| id | sections (bars at the template's scale) | length targets |
|---|---|---|
| `ad-15` | hook 2, reveal 4, cta 2 | 15 s, 30 s |
| `ad-30` | hook 2, problem 4, reveal 4, proof 4, cta 2 | 30 s, 60 s |
| `reel-60` | intro 4, verse 8, chorus 8, drop 8, outro 4 | 60 s, 30 s, 120 s |
| `product-reveal` | build 4, hit 1, hold 3 | 15 s, 30 s |

`--length S` scales the bars by a whole multiplier (or ½ when every section
has even bars) and picks the tempo in the template's range nearest its
preferred bpm, so the piece lasts exactly S seconds. Slot layouts (count,
holds, hits) and marks scale with it. Two themes on one template give the
same slot plan, so a storyboard can be cut before the music is chosen.
`arc --from-script` reads a script: JSON `{beats|scenes: [{role, seconds,
energy?, text?}]}` or markdown headings with durations (`## Hook (3s)`).
Studio's `sky-film` / `life-film` presets can later point at a template id
instead of carrying their own section lists.

## Shared themes and templates

`soundtrack themes` lists available brand and theme files. `soundtrack templates`
lists built-in templates followed by local arcs. Place plain JSON files directly
in `~/.local/share/superduper/library/soundtrack/themes/` or
`~/.local/share/superduper/library/soundtrack/templates/`. An optional
`$STUDIO_LIBRARY` with the same layout takes precedence. Use the listed
`lib:` reference in either Studio or OpenSoundtrack. File paths and stock
template IDs continue to work. For a brand with multiple themes,
`--theme-name` selects the theme and its default style.

```sh
soundtrack realise lib:soundtrack/templates/my-cut --theme lib:soundtrack/themes/my-brand --out out
```

## Film first: fit-music and fit-cuts

`fit-music` reads a `form.json` (the sdsp-score format: sections on a time
line, cuts, speech windows, holes, marks) or an OTIO timeline (clips become
sections, markers become marks). Each span between a section change or a
mark gets whole bars at a tempo within ±8% of the base; if no whole bar count
fits, whole beats with a shorter last bar (a 3/4 bar). Every section change
lands within a beat of its cut or mark (in practice within milliseconds).
Speech windows go into `extensions.speech`: under speech the melody is
silent and every other part plays at velocity ≤ 48 (−9 dB in the report).

`fit-cuts` moves each proposed cut onto the nearest phrase start, else the
nearest downbeat, within the tolerance (0.25 s by default). A cut further
than that stays where it is, with the reason (which downbeat, how far).
Section changes nobody cut on get a cut proposed. Out come the moves and the
resulting shots with their length in bars.

## REAPER

`rpp export` writes a project; `rpp import` reads it back after a person
worked in it; `rpp diff` lists what they did as our commands.

| ours | REAPER |
|---|---|
| the meaning (whole arrangement JSON) | project `<NOTES>` |
| tempo map: step / linear / curve, time signature | `TEMPO` + `<TEMPOENVEX>` `PT` lines, shape 1 / 0 / 2, sig code `den<<16 \| num` |
| section | region (`MARKER n start "id" 1 colour` … `MARKER n end "" 1`) |
| musical marker | marker named `♪name` |
| film marker | marker named `▶name` |
| layer | folder track (`ISBUS 1 1`) |
| section × layer lane | child track `<section>-<layer>` (last one closes the folder, `ISBUS 2 -1`) |
| clip | `<ITEM>` with `POSITION` / `LENGTH` in seconds from the tempo map, `LOOP 1`, `SOFFS` for an offset, `<NOTES>` holding the clip's meaning |
| pattern | MIDI pool: `<SOURCE MIDIPOOL>`, `POOLEDEVTS {guid}`, 960 PPQ `E` events; a pattern used in another key gets its own pool |
| harmony chords | written as root-position triads; read back as chords while the triads are unchanged, as notes once edited |
| REAPER ids | `reaper.guid` / `reaper.iguid` on the entity |

Everything we do not model survives byte for byte: each chunk is stored as a
template with our fields as `@SLOT` lines, plus the raw bytes and our own
rendering of each slot at import time. On export a slot whose value did not
change is written as REAPER wrote it; FX chains, fades, mutes, render
settings and foreign tracks are untouched. Edits come back as commands: a
moved item → `move_clip`, an edited pooled note → `set_pattern_notes` (every
use of the pool hears it), a copied item → `place_clip`, an item un-pooled
and edited → a new pattern `<id>.2` with origin `rpp-edit` linked to the
source, a trimmed item → a clip with `length` / `offset`. A project that
never saw soundtrack imports too: one section per region (or one for all), a
lane per track, a pattern per MIDI pool.

## MIDI

`midi` writes type 1, 480 PPQ: the tempo track first (ramps as a tempo per
beat), then a track per layer, GM programs, drums on channel 10. `midi-import`
reads any MIDI file and finds, per track, the 1–4 bar window that repeats
most; identical windows share one pattern, so a 2-bar loop played 8 times
becomes one pattern and clips that repeat it 8 times.

## The sdsp-score arranger

`soundtrack arrange` is the Rust twin of `tools/sdsp-score`'s arrange core
(form → phrases → textures → notes, drums, 808 subs) with a Python-compatible
Mersenne Twister, so the same theme, form and seed give the same notes.
Seven fixtures (song and film forms, two themes with a hole, a tempo map) are
written by `tools/sdsp-score/scripts/parity_fixtures.py` and checked from both
sides. sdsp-score keeps stems, mix, check and fit until they are ported, and
prints a deprecation line.

## Credits

The music-first workflow borrows from tools that put harmony before notes:
Hooktheory / Hookpad (roman numerals and degrees as the working language),
Scaler, Captain Chords, ChordChord and AutoChords (chords first, then a bass
and a melody derived from them). The format ideas from PMF 1.0 and the
brand-level ideas from Motif are credited in [THIRD_PARTY.md](../THIRD_PARTY.md).
No code was taken from any of them.

## Next

Deliberately not in 0.1, with the reason:

- **Analysis of foreign tracks** (key, tempo, form of an existing song). Needs
  the audio side (beat tracking, chroma) to be trusted first; `midi-import`
  and `rpp import` cover material that already has notes.
- **Sounds, beds and the logo vocabulary** (sonic logo, stingers, beds as
  first-class objects). They need the render path (instruments, presets per
  brand palette), which belongs with the port of sdsp-score's mix.
- **Macros** (one control moving many parameters: tension, size, warmth). They
  only mean something once the render exists; on notes alone they would be
  three transforms under one name.
- **Emotion-arc gate** (refuse an arrangement whose energy or valence curve
  breaks the arc). The valence measure exists for darken/brighten; a gate
  needs thresholds measured on real cuts, not guessed.
- **Derivations beyond darken / brighten** (lighter, heavier, sparser as brand
  rules). Each needs a definition that keeps the identity; two are enough to
  prove the mechanism.
- **`.dawproject` export.** REAPER first because that is where the work
  happens; dawproject has no pooled MIDI, so the pattern model would flatten.
- **The rest of sdsp-score**: check, mix, fit, drum audio. Audio paths with
  their own tests (91 in pytest); ported one at a time with parity, as
  arrange was.
- **FM-1 import** (`Origin::Fm1` is reserved). Waits for a pattern dump to
  test against.
