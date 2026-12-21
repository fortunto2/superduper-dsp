# soundtrack: OpenSoundtrack 0.1

A tool that writes music for a film and derives the film's cut plan from that music. Every section change and every hit becomes a slot boundary, so shots land on the downbeats. If the film already exists, `fit-music` bends the music to the film, and `fit-cuts` moves proposed cuts onto the grid.

- **Format and CLI guide:** [docs/open-soundtrack.md](../../docs/open-soundtrack.md)
- **Why one renderer, and who uses it:** [docs/soundtrack-engine.md](../../docs/soundtrack-engine.md)
- **Agent skill:** [agent-skills/skills/soundtrack/SKILL.md](../../agent-skills/skills/soundtrack/SKILL.md)
- **Schema:** [schema/opensoundtrack.json](schema/opensoundtrack.json)

## In this folder

| Path | What |
|---|---|
| `src/` | the `soundtrack` and `soundtrack-restem` binaries and the library |
| `templates/` | dramaturgy templates (`ad-15`, `ad-30`, `product-reveal`, `reel-60`, ...) |
| `styles/` | genre styles: instruments, drums, mix chain (`house`, `lofi`, `cinematic`, `folk-kubyz`, ...) |
| `library/` | grooves and chord progressions |
| `schema/` | the OpenSoundtrack JSON schema |
| `examples/`, `tests/` | worked examples and tests |

## Quick start

```bash
cargo run -p soundtrack -- templates
cargo run -p soundtrack -- realise ad-30 --theme theme.json --length 30 --out out/
cargo run -p soundtrack -- rpp export out/arrangement.json        # open the result in REAPER
```

`soundtrack-restem <project.rpp> --length 125 --out DIR` re-arranges an existing REAPER project's stems on bars and mixes them through `sdsp-chain`. It writes `mix.wav`, `mix.toml`, `grid.json` and `grid.otio`.

Rendering goes through the SuperDuper plugins via `sdsp-chain`, so the same instruments and mix chain play in a DAW, in Studio and offline.
