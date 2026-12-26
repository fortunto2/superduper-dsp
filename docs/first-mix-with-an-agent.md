# Your first mix with an agent

Give an agent that can run local commands a new folder with a copy of your
mix called `song.wav`. For the second request, export two tracks from the same
start point to the same end at the same sample rate. Keep the levels and any leading silence.
Call them `kick.wav` and `bass.wav`. You can do either exercise on its own.

## Install the [agent tools](../INSTALL.md)

- **Mac, Apple Silicon** — Choose Agent tools in the `.pkg`. It links `sdsp-chain` in `/usr/local/bin`.
- **Windows x64** — Choose Agent tools in Setup. If needed, use `& "$env:ProgramFiles\SuperDuperAI\SuperDuper DSP\bin\sdsp-chain.exe"` in PowerShell in place of `sdsp-chain`.
- **Linux x64** — Unpack the release and run `./install.sh`. Check that `~/.local/bin` is on your PATH.

Ask your agent to run `sdsp-chain check --help` in the new folder.
These two jobs use local files and need no running DAW.

## 1. Bring the level up

> Make a separate WAV near −14 LUFS with true peaks below −1 dBTP, keep the beat intact, and show me the loudness, true peak and crest before and after.

Measure first. In this example the original was 1.96 LU below the requested level.

```sh
sdsp-chain check song.wav --json
sdsp-chain --params limiter
```

For `Input`, subtract `lufs_integrated` from your target. **For a mono song,
use `lufs_as_stereo` instead.** The render puts the same sound on two channels,
which usually adds 3 LU. Save the settings as `level.toml`.

```toml
[[stage]]
plugin = "limiter"
params = { Input = 2.0, Ceiling = -1.15, "True Peak" = 1.0 }
```

```sh
sdsp-chain level.toml song.wav take.wav
sdsp-chain check take.wav --ref song.wav --json
```

| Example | Loudness | True peak | Crest |
|---|---:|---:|---:|
| Original | −15.96 LUFS | −2.25 dBTP | 15.73 dB |
| Take | −13.96 LUFS | −1.25 dBTP | 14.74 dB |

Check `true_peak_dbtp`. Lower the ceiling if needed. With one mono and one stereo
file, `--ref` compares both as stereo. Turn the louder take down
by the measured difference for listening (2 dB here). If the kick has lost its
attack, back off Input. To undo, discard `take.wav` and play the original.

## 2. What overlaps my kick?

> Check the kick against the bass, tell me where they overlap and how often, and leave both files alone.

```sh
sdsp-chain clash kick.wav bass.wav
```

Put the part you want to hear first. Add other files like `chords.wav` after the
bass to rank them all at once. The song score determines the ranking.
The band and percentage describe the suggested listening window. The percentage
counts analysis frames, one every 43 ms at 48 kHz.

In our example, listen to the bass from 40.021 s.
In those six seconds the kick and bass overlapped at 47–59 Hz in 9.35% of frames.
To check a particular passage, add `--span 42:48`.

Two parts can share a band and still sound distinct through pitch, timing or stereo position.
