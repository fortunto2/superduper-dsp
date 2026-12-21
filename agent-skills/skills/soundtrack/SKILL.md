---
name: soundtrack
description: "Write music for a film or an ad, or a film's cut plan from music, with the `soundtrack` CLI (crates/soundtrack in superduper-dsp; formerly sdsp-score). Use when the user says \"music for this 30-second ad\", \"score this film\", \"make the cuts land on the beat\", \"fit the music to these cuts\", \"a template for a reel\", \"sketch a theme into a song\", \"regenerate only the melody\", \"open it in REAPER and bring my edits back\", or hands over a theme.json, form.json, OTIO timeline or a REAPER project to arrange. Covers templates (ad-15, ad-30, reel-60, product-reveal), realise / sketch / plan, fit-music, fit-cuts, layered regen with locks, typed commands with undo, MIDI and .rpp round trips. Do NOT use for mixing a finished render (sdsp-mix) or for rendering stems (sdsp-chain)."
---

# soundtrack — one dramaturgy for the music and the cuts

> **Needs** a `superduper-dsp` checkout and Rust: `cargo build --release -p opensoundtrack`, then
> `~/.cargo-target/release/soundtrack` (or `cargo run -p opensoundtrack -- …`). REAPER is never required: `.rpp` files
> are written and read as text. The format: `crates/soundtrack/SPEC.md`; the commands and every rule below: `docs/open-soundtrack.md`.

## Reuse an existing score

Start with `soundtrack themes` and `soundtrack templates`. If those commands list
a matching local brand or arc, pass the listed `lib:soundtrack/…` references to
`realise` or Studio. The user library lives at
`~/.local/share/superduper/library/soundtrack/{themes,templates}/`. Add a JSON
file per document. Check the original tempo, key, motif and rights before
making a variation. For a finished recording with an exact cue use
`studio library` and the track's sidecar. Keep recording offsets separate
from the tempo of a new arrangement.

## Pick the direction first

| the user has | run | out |
|---|---|---|
| a brief, no footage | `soundtrack realise ad-30 --theme theme.json --length 30 --out out/` | music + grid + cut plan |
| a theme, wants a song | `soundtrack sketch theme.json --form "intro:4,verse:8,chorus:8,outro:4" --out out/` | same set |
| a script | `soundtrack arc --from-script script.md --out arc.json`, then `realise arc.json …` | same set |
| a cut film (form.json / .otio) | `soundtrack fit-music --form film.otio --theme theme.json --out out/` | music bent to the cuts (±8% tempo), speech ducked, `fit.json` |
| music + proposed cuts | `soundtrack fit-cuts --grid out/grid.json --cuts cuts.json --tolerance 0.25` | each cut moved or kept, with the reason |

`out/` holds `arrangement.json` (the music), `grid.json` / `grid.otio` (bars, downbeats, phrases, hits in seconds),
`plan.json` / `plan.otio` (slots `<section>.<n>` for shots), `score.mid`. Read each file's `summary` first.

## Change it without losing anything

- `soundtrack regen out/arrangement.json --layer melody --seed 7`: only that layer changes; locked patterns stay.
- `soundtrack cmd out/arrangement.json '{"cmd":"lock","pattern":"chorus-melody"}'`; any command (`set_chords`,
  `set_key`, `set_bpm`, `ramp_tempo`, `fit_tempo_to_hits`, `duplicate_section`, …); `soundtrack undo` restores the bytes.
- After a tempo or form change: `soundtrack plan out/arrangement.json --old out/plan.json --out out/plan.json` (from the
  arrangement, not an old grid.json, which a command does not rewrite).
  Slot ids and placed shots stay; the report says which slots moved. Tell the editor which ones moved.
- REAPER: `soundtrack rpp export out/arrangement.json`, the person edits, then `soundtrack rpp diff` (say what they changed,
  in their words) and `soundtrack rpp import`. Quote the import's interpretation lines to the user (unpooled items, trims,
  out-of-scale notes): nothing is dropped, but they should know how it was read.

## Rules

- Seconds come only from the tempo map. Never hand-edit `t0`/`t1` or a grid: change the arrangement and re-derive.
- A brand file (`kind: brand`) with a locked key family refuses off-family themes: report the refusal, do not override it.
- `fit-music` keeps every tempo within ±8% of the base. When a cut cannot be reached, say so with the number from the
  report; do not widen the range silently.
- Exit code 2 is a refusal with a reason on stderr; pass it on verbatim.
- Audio: render the MIDI through the SuperDuper instruments with `sdsp-chain` (its skill), then check the mix with `sdsp-mix`.
  The old `sdsp-score` (tools/sdsp-score) still does stems/mix/check for song and film forms and prints a deprecation line.

## Pick the style

`soundtrack styles` lists them with what each is for; `--style <id>` on `realise`, `sketch`, `fit-music`, `render`.
Every style has a full palette, so every one renders. The theme's tempo decides the speed: the range below is where it sounds right.

| style | sound | use it for | bpm |
|---|---|---|---|
| `pop` | four-chord loops, backbeat, saw lead, pad, plucked arp | general ads, default | 100-125 |
| `corporate` | bright plucks, soft clap, clean bass, I-V-vi-IV | explainers, product tours, SaaS | 100-120 |
| `piano-warm` | solo piano, Alberti left hand, strings, no drums | calm, human, personal films | 60-90 |
| `lofi` | swung kick and snare, tape-warbled keys, sub | study, chill, slow product shots | 70-90 |
| `hiphop` | boom-bap groove, dusty keys, sub bass | street, documentary, fashion | 85-95 |
| `house` | four-on-the-floor, offbeat bass, pumping pad, stabs | launches, travel, a city at night | 120-126 |
| `techno-drive` | acid ostinato, detuned waves, risers, hard pump | fast cuts, tech, sport | 126-140 |
| `synthwave` | 80s pads, arpeggiated bass, big snare | retro tech, night drive, gaming | 100-118 |
| `afro` | afrobeat drummer feel, bouncing bass, bright plucks | travel, food, summer | 100-112 |
| `cinematic` | slow modal harmony, strings, low hits, ostinato | story, brand film | 70-95 |
| `epic-trailer` | low strings, boom hits, riser and a big impact | reveals, teasers, dramatic titles | 80-100 |
| `ambient` | pads, drone, wind, no drums, no pulse | nature, science, a long calm shot | 55-75 |
| `folk-kubyz` | our kubyz as the lead, wind, drone, soft pulse | heritage, places, stories with roots | 80-100 |

A style can also be a path to your own `.toml`; the format is in `crates/soundtrack/styles/` (start from the closest stock one).
