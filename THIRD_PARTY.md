# Third-party ideas and code

## Ideas adopted (no code copied)

### Motif — github.com/mcp-tool-shop-org/motif (MIT, TypeScript)

`crates/soundtrack` (OpenSoundtrack 0.1) takes these ideas from Motif's schema
(`packages/schema/src/types.ts`, music-theory, score-map). Shipped now:

- **The family lock**: a brand's key family (`identity.key_family`, `lock`);
  a theme or an external track outside the key and its relative is refused
  (`OpenSoundtrack::validate`, `admit`).
- **Named derivations**: patterns derived from a source with a named
  transform and an `origin: derived {from, transform}` link; `darken` and
  `brighten` ship, the others (intensify, resolve, simplify, elaborate,
  reharmonize) are listed under Next in `docs/open-soundtrack.md`.
- **Emotion tags + arc**: energy per section with a label, sections following
  an arc (the template); the emotion-arc gate is under Next.

Read and planned, not built (Next): the four macros (intensity, tension,
brightness, space), stingers with priority / duck / cooldown, transition
modes between sections, and section envelopes.

Copyright (c) the Motif authors, MIT License.

### PMF 1.0 — the Procedural Music Format (simplyliz.github.io/pmf-spec)

Ideas only; PMF itself is not read or written:

- a natural-language `summary` (≤ 80 words) at the top of every file, fields
  ordered from intent to detail, a suggested reading order for agents;
- number + label pairs (`bpm` + `bpm_label`, `energy` + `energy_label`, chord
  degree + name + function label);
- `render_key`: what must stay equal for the same output;
- melody also as text (`abc` beside the scale degrees; the degrees win);
- an `extensions.<engine>` namespace and semver rules (a minor adds optional
  fields, a major renames or removes; readers warn on a minor mismatch and
  refuse another major).

### Chord-first tools

Hooktheory / Hookpad, Scaler, Captain Chords, ChordChord and AutoChords: the
order harmony → bass → melody and chords written as roman numerals by
function. Read for the workflow; no data or code taken.
