# OpenSoundtrack 0.1

**Status:** draft, version 0.1 (2026-12-21). **Reference implementation:**
the `opensoundtrack` crate (binaries `soundtrack`, `soundtrack-restem`).
**Schema:** [`schema/opensoundtrack.json`](schema/opensoundtrack.json).
**License:** MIT, like the code.

OpenSoundtrack is a set of JSON documents that describe music for a film so
that the music and the cut plan come from one source: a dramaturgy (the arc)
says what each part of the piece does, the music is written for it, and the
plan's slots are derived from the music. This file is the format; the CLI
guide is [docs/open-soundtrack.md](../../docs/open-soundtrack.md).

The key words MUST, SHOULD and MAY are used as in RFC 2119.

## Conformance

- A writer MUST put `"opensoundtrack": "<major>.<minor>"` and a `kind` on
  every document (a `brand` MAY omit `kind`; `identity` marks it).
- A reader MUST refuse another major version, MUST read another minor with a
  warning, and MUST keep every key it does not understand, at every level, and
  write it back unchanged.
- A minor version only adds optional fields. A meaning changes, or a field is
  renamed or removed, only in a major version.
- Engine-specific data MUST go under `extensions.<engine>`; other readers
  ignore it and keep it.
- Ids, roles, layers and transforms are open strings: a reader MUST NOT reject
  an unknown one.

## Documents

Five kinds. In the reference implementation every entity keeps unknown keys
in a flattened `extra`, which is how the Conformance rule is met.

| kind | what | made by |
|---|---|---|
| `brand` | identity (name, key family with `lock`, rhythm cell, palette, loudness), themes, optional arc | a person or an agent |
| `template` / `arc` | sections (role, bars, energy, layers, key move, slot layout), marks, tempo range, length targets | `templates/*.template.json`, `arc --from-script` |
| `arrangement` | the music: tempo map, sections with lanes of clips, patterns, markers, seeds, render key | `realise`, `sketch`, `fit-music`, `rpp import`, `midi-import` |
| `grid` | the music in seconds: bars, downbeats, phrases, chords, hits, motif onsets | derived from an arrangement, never edited |
| `plan` | slots `<section>.<n>` (shot or hold, opens on a hit or not, t0/t1, the shot placed in it) | derived from a grid |

The JSON Schema covers `brand` and `template` / `arc` (the 0.1 scope):
[`schema/opensoundtrack.json`](schema/opensoundtrack.json), the document root
for a brand and `#/$defs/arc` for a template or an arc. `arrangement`, `grid`
and `plan` are defined in 0.1 by the reference implementation's types
(`src/model.rs`, `src/grid.rs`, `src/plan.rs`) and get a schema in 0.2.
`tests/schema.rs` validates [`examples/brand.opensoundtrack.json`](examples/brand.opensoundtrack.json)
and every `templates/*.template.json` against it on every test run, and
`soundtrack validate <file>` checks any document of any kind.

**Reading order for an agent.** Read `summary` first: it is at most 80 words
and says what the file is. Then the label beside each number: `bpm` with
`bpm_label` (slow < 70 ≤ moderate < 100 ≤ upbeat < 130 ≤ fast), `energy` with `energy_label`
(low < 0.35 ≤ medium < 0.65 ≤ high < 0.9 ≤ peak), a chord's `degree` with its `name` and `label`
(tonic, dominant, borrowed …). The numbers are what the engine reads; the
labels are for whoever reads the file. Patterns carry `abc` beside the
degrees when written by hand; the degrees win.

**Render key.** `extensions.speech` (written by fit-music) is an example of
engine data. `render_key` (`seed`, `engine`, `engine_major`,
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
