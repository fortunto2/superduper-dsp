---
name: game-audio
description: "Make the music and sound effects for a game with SuperDuper DSP: seamless background loops for menu and levels, short stings for win and game over, and SFX (coin, jump, hit, checkpoint) shaped from a sample pack, all rendered locally and checked for loudness, then brought into Roblox Studio or Unreal Engine. Use when the user says \"music for my game\", \"level music\", \"menu theme\", \"a boss track\", \"sound for the coin\", \"jump sound\", \"sound effects\", \"make it loop\", \"звук для игры\", \"музыка для уровня\", or a game needs audio. Do NOT use for mixing a finished song (sdsp-mix) or music for a film or ad (soundtrack)."
---

# game-audio: loops, stings and SFX for a game

> **Needs** `soundtrack` and `sdsp-chain` on PATH (built from a `superduper-dsp` checkout:
> `cargo build --release -p opensoundtrack -p sdsp-chain`). A sample pack is optional but makes
> SFX far better: the sampler scans `$HOME/Music/SuperDuper Samples/` (on Windows set `HOME`,
> or list folders in `$HOME/.superduper-dsp/sampler-config.json` as `{"sample_roots": ["D:/Samples"]}`,
> forward slashes). Everything renders locally; nothing is uploaded.

## 1. List the cues before making any

A game needs few pieces, reused a lot. Write the list into the project (e.g. `audio/cues.md`)
and make them one at a time:

| cue | length | loops? | notes |
|---|---|---|---|
| menu | 8–16 bars | yes | calm, the theme's motif clearly |
| level | 8–16 bars | yes | the same motif, more drive; one per world at most |
| boss / danger | 8 bars | yes | same key, minor or faster |
| win sting | 2 bars | no | resolves to the tonic, ends with a tail |
| game over sting | 2 bars | no | falls, short |
| SFX | 0.1–1.5 s | no | coin, jump, hit, checkpoint, click |

One theme (key, tempo, motif) for the whole game: every cue is a variation of it, so the game
sounds like one game.

## 2. Music: a theme, then a loop

Write the theme as a one-theme brand file (the format: `docs/open-soundtrack.md`):

```json
{"opensoundtrack": "0.1", "kind": "brand",
 "identity": {"name": "Coin Run", "key_family": {"tonic": "C", "mode": "major", "lock": true}},
 "themes": [{"name": "Main", "key": "C", "mode": "major", "bpm": 128,
   "motif": [{"deg": 1, "beats": 1}, {"deg": 3, "beats": 1}, {"deg": 5, "beats": 1}, {"deg": 6, "beats": 1}]}]}
```

```bash
soundtrack styles                                   # pick by the game's mood
soundtrack sketch theme.json --form "loop:8" --style synthwave --out audio/level
soundtrack render audio/level/arrangement.json --style synthwave --out audio/level
```

**Make it loop.** `render` writes `song.toml` with `tail_s = 3.0`, so reverb rings past the last
bar and the loop would jump. For a loop set `tail_s = 0` in `song.toml` and re-render with
`sdsp-chain song.toml`: the file is then exactly the bars (8 bars at 128 bpm = 15.00 s). Check the
length: it must be whole bars. Stings keep the tail.

Style by genre: `synthwave` (arcade, racing), `techno-drive` (action, speedrun), `pop` / `house`
(happy platformer), `lofi` (cosy, tycoon), `cinematic` / `epic-trailer` (boss, story),
`ambient` (puzzle, exploration), `folk-kubyz` (fantasy, adventure). Same theme, other style:
`soundtrack restyle arrangement.json <style>`. Redo only one layer: `soundtrack regen
arrangement.json --layer melody --seed 7`.

## 3. SFX: a sample, shaped

Find a source by folder and file name in the sample pack (`Video_Game_FX`, `Impacts`, `Foley`,
`Sweeps`, `Stabs`); listen-by-name first, never invent a path. Shape it with a chain:

```toml
# sfx.toml — sdsp-chain sfx.toml <in.wav> <out.wav>
tail_s = 0.3

[[stage]]
plugin = "pitch"          # Pitch in semitones: up = smaller, cuter; down = bigger
params = { Pitch = 5.0 }

[[stage]]
plugin = "reverb"
params = { Mix = 0.15 }

[[stage]]
plugin = "limiter"
params = { Ceiling = -1.0 }
```

Params are by name in real units: `sdsp-chain --params <plugin>` lists them. Variations (three
coins at Pitch 4, 5, 7) stop a repeated sound from getting annoying. Layer two sources with
`[[track]]`s when one is too thin (a click on top of a body).

## 4. Check before it goes in the game

`sdsp-chain check <file.wav>`: music loops near **-16 to -18 LUFS**, SFX peaks at or under
**-1 dBTP**; music sits under SFX so a coin is always heard. A loop: length is whole bars. Name
files by cue (`music_level1_loop.wav`, `sfx_coin_01.wav`), keep them in `audio/` in the repo.

## 5. Into the engine

- **Roblox**: audio is uploaded as an asset (Studio: Asset Manager / Bulk Import, or Creator Hub);
  the account has a monthly upload limit, so upload finished files only. The `rbxassetid://` goes
  into a `Sound` (`Looped = true` for music) under `SoundService` or the part that makes the noise.
  The upload is the player's step in Studio; say it in one line.
- **Unreal**: import the WAV into `Content/Audio/` (Python `unreal.AssetImportTask` or the editor's
  MCP tools), set `Looping` on the SoundWave for music, play SFX with `PlaySound2D`/`PlaySoundAtLocation`
  or a MetaSound; use a Sound Class for music vs SFX volume.

## Rights

Royalty-free sample packs may be used inside a game, never shipped or uploaded as raw samples
on their own. Music made with `soundtrack` is yours.
