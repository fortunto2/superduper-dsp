# OpenSoundtrack

[![crates.io](https://img.shields.io/crates/v/opensoundtrack.svg)](https://crates.io/crates/opensoundtrack) [![docs.rs](https://img.shields.io/docsrs/opensoundtrack)](https://docs.rs/opensoundtrack)

**Music that knows where the cuts are.** Describe what your film does (intro, build, hit, drop, outro) and OpenSoundtrack writes the music for it. The cut plan comes straight out of that music, so every shot lands on a downbeat. Already have a cut? It bends the music to fit the film.

![How OpenSoundtrack works: plan, music, cuts](../../docs/opensoundtrack-flow.svg)

- **Cuts on the beat, by construction.** Every section change and every hit is a slot boundary. Change the tempo or double a chorus, and the plan follows: slot ids stay, times move, your shots stay in their slots.
- **Film first works too.** `fit-music` solves the tempo so named beats land on your seconds: the reveal, the logo, the last frame. `fit-cuts` snaps rough cuts onto the grid.
- **Edit in REAPER, keep the plan.** Export a `.rpp`, change it in REAPER, import it back: your edits come back as typed commands. REAPER edits, our engine renders.
- **Your own track, any length.** `soundtrack-restem` takes a finished REAPER project and re-arranges its stems on bars to a new length, mixed through the SuperDuper plugins.
- **Built for agents.** Every file opens with a plain-language summary and a label beside every number. Every edit is a command that either applies cleanly or changes nothing, and `undo` restores the exact bytes.
- **Same seed, same audio.** Layers are generated harmony → bass → melody → drums, each with its own seed. Regenerate just the melody and the rest stays byte for byte.

Outputs: `mix.wav`, `score.mid`, `arrangement.json`, `grid.otio` / `plan.otio` for any OpenTimelineIO editor, and `.rpp` for REAPER.

## Try it

```bash
cargo install opensoundtrack                                         # the soundtrack CLI
git clone https://github.com/fortunto2/superduper-dsp && cd superduper-dsp
cargo run -p opensoundtrack -- templates                                   # ad-15, ad-30, product-reveal, reel-60
cargo run -p opensoundtrack -- realise ad-30 --theme theme.json --length 30 --out out/
cargo run -p opensoundtrack -- rpp export out/arrangement.json             # open it in REAPER
```

13 styles ship as plain TOML: house, techno-drive, lofi, hiphop, afro, pop, cinematic, epic-trailer, synthwave, ambient, corporate, piano-warm, folk-kubyz. Each one sets the progressions, bass rhythms, melody cells, drum bars per energy level and a mix chain with a pump keyed by the kick. To add a style, write another file.

## Learn more

- **The format, OpenSoundtrack 0.1:** [SPEC.md](SPEC.md), with its [JSON schema](schema/opensoundtrack.json)
- **Every command:** [docs/open-soundtrack.md](../../docs/open-soundtrack.md)
- **Why we use one renderer everywhere (desktop, iOS, web):** [docs/soundtrack-engine.md](../../docs/soundtrack-engine.md)
- **Agent skill:** [agent-skills/skills/soundtrack/SKILL.md](../../agent-skills/skills/soundtrack/SKILL.md)
- **Project page:** [rustman.org/projects/project-opensoundtrack](https://rustman.org/projects/project-opensoundtrack/)

| Folder | What |
|---|---|
| `src/` | the `soundtrack` and `soundtrack-restem` binaries and the library |
| `templates/` | dramaturgy templates |
| `styles/` | genre styles |
| `library/` | grooves and chord progressions |
| `SPEC.md`, `schema/`, `examples/` | the format, its JSON schema, a worked brand |
| `tests/` | tests (`tests/schema.rs` checks every example against the schema) |

The package is `opensoundtrack` and its library is imported as `soundtrack`; the binaries are `soundtrack` and `soundtrack-restem`. MIT. Renders on [SuperDuper DSP](../../README.md), 37 free audio plugins in Rust.
