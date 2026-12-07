# Chord progressions as data

Used by `soundtrack` (`src/progressions.rs`); compiled in, no IO at run time.

| File | What |
|---|---|
| `common.toml` | ~27 hand-written, well-known progressions: id, name, numerals (one per bar, in the section's key), mode, mood tags, suited roles, note. Only numerals and generic names. |
| `billboard.ngram.json` | Chord-per-bar transition counts (order 2 and 1, plus section openings) per mode and section role, and a role-agnostic table `_any`. Counts below 2 are dropped. |
| `billboard.loops.json` | The most common aligned 4-bar loops per mode and role: candidates for new entries in `common.toml`, reviewed by a person. Not read by the generator. |

## Where the counts come from

The McGill Billboard annotations 2.0 (`salami_chords`, CC0), 890 songs from the
Billboard Hot 100 sample, with section labels and a tonic. `tools/progressions/build.py`
turns every bar into a roman numeral against the tonic of its section, maps the
section label to a soundtrack role (verse, chorus, intro, outro, bridge, pre,
interlude), counts transitions, and writes only those aggregate counts. The raw
dataset is not in this repo; no title, artist or recording is either.

Simplifications (all counted by the script): sevenths and extensions collapse to
the triad; a power chord or unison takes the diatonic quality of its degree;
suspended chords read as major; a bar with two chords takes the one held longer
(the first on a tie); `N` and `*` bars break the sequence; a line marked `x8`
counts twice, so a held pedal does not drown the statistics. The mode (major or
minor) of a tonic is read from the quality of the tonic chord, else from the
scale the chords fit.

Rebuild: `uv run tools/progressions/build.py --src <dir holding 0003/, 0004/, …>`.

## Cite

J. A. Burgoyne, J. Wild, I. Fujinaga, "An expert ground truth set for audio chord
recognition and music analysis", Proceedings of the 12th ISMIR Conference, 2011.
Data: https://ddmal.music.mcgill.ca/research/The_McGill_Billboard_Project_(Chord_Analysis_Dataset)/
(CC0).
