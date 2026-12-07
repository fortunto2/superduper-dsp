# Drum grooves as data

Two files, both compiled into the crate (`src/grooves/`, no IO at run time):

* `common.toml` — 27 hand-written classics (house, techno, breakbeat, boom-bap,
  trap, garage, dnb, dembow, afrobeat, bossa, shuffle, rock, motorik, disco,
  funk, lo-fi, one-drop, jazz swing, 6/8, 12/8, 3/4, a two-bar backbeat …) as
  step strings. Generic names, no audio, no sample behind any of them.
* `gmd.stats.json` — per-style averages from the Groove MIDI Dataset (below),
  built by `tools/grooves/build.py`. Each style loads as `gmd:<style>`
  (`gmd:funk`, `gmd:jazz`, `gmd:funk-fill` …).

## The data model

A groove is `bars` bars of `steps` steps (16 or 32 for straight feels, 12 or 24
for triplet ones, 12 for 6/8 and 3/4 as sixteenths), a meter, a swing (0..0.5 of
a step, how late the odd steps fall) and tags (genre, energy low|mid|high, feel
straight|swing|shuffle). Per part (kick snare clap rim hat open ride crash perc
tom) and per step, three numbers: **p** hit probability, **v** velocity 0..1,
**t** microtiming in steps (+ = late).

Operations (`soundtrack::grooves`, pure, deterministic by seed):

| | |
|---|---|
| `realise(g, bars, seed, density)` | hits `(beat, part, vel)`; density 0.5 = the numbers as written, 1 = every step with p > 0, 0 = nothing; below 0.5 ghosts and maybes go first |
| `realise_filled(…, fill_every)` | the last beat of every N-th bar becomes a snare roll |
| `mix(a, b, t)` | morph; different grids go onto their common grid, swing is baked into the offsets |
| `with_part(a, b, "hat")`, `layer(a, b)` | the kick from A and the hats from B; both at once |
| `euclid(k, n, rotate)`, `euclid_part` | euclidean rhythms |
| `apply_feel(hits, feel)` | groove quantize: the feel's swing, microtiming and accents on any hits |

A step string (`common.toml`): `.` rest, `X` accent, `x` hit, `o` soft, `g` ghost
(plays 6 in 10), `?` maybe (1 in 2), `1`-`9` a certain hit of that velocity.
`{ steps = "…", push = 0.12 }` moves every hit of a part late (a lazy snare).

## In a style or a theme

```toml
[drums.high]
groove = "techno-drive"                    # a library id, or gmd:funk
mix = { with = "breakbeat", t = 0.3 }      # optional morph
density = 0.7                              # optional; default by level: low 0.4, mid 0.5, high 0.7
feel = "boom-bap"                          # optional: its swing and push on the hits
```

Explicit `kick = [0.0, 1.0]` lists still work and are laid down as written; a
level with both plays both. A theme's `"groove": "<id>"` replaces the style's
drums on every level (the style's `density`, `mix`, `feel` still apply). A groove
longer or shorter than the section's bar (6/8 in a 4/4 arc) plays as it is: match
the arc's meter to the groove.

`soundtrack grooves [--tag T]`, `grooves show <id>`, `grooves sample <id>
[--with <id2> --t 0.5] --bars 4 --seed 3 [--density d] [--feel id] [--fill n]`.

## About the statistics

`gmd:<style>` is the mean over every take of that style: a step's `p` is the share
of bars with an onset there. A mean over many drummers and songs smears (a kick
that is on 1 in every take and on 3 in half of them gets p 1 and 0.5), so these
are a prior, and best as a mix partner or a feel: `mix("house-four-floor",
"gmd:funk", 0.3)`, `feel = "gmd:jazz"` (its offsets carry the swing). Only 4/4
takes, quantised to sixteenths; styles with fewer than 20 bars are dropped.

## Attribution (CC BY 4.0)

`gmd.stats.json` is derived from the **Groove MIDI Dataset** by Magenta, released
under CC BY 4.0 (https://magenta.tensorflow.org/datasets/groove):

> Jon Gillick, Adam Roberts, Jesse Engel, Douglas Eck, David Bamman.
> "Learning to Groove with Inverse Sequence Transformations." ICML 2019.

The file holds aggregate numbers only (no take, drummer or recording). Rebuild:
download `groove-v1.0.0-midionly.zip`, unpack it, then
`uv run tools/grooves/build.py --src <dir with info.csv>`.
