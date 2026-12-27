# Is that an S, steady hiss or a ringing note?

Play the word that bothers you, then let it run into the pause. Does the sound stop with the consonant, carry on like a fan, or hang there at one pitch? If the ringing note belongs to the song, leave it in.

No terminal? Skip to the fixes. Put the plugin on the vocal in your DAW, set the same knobs by name and compare with bypass.

## A one-minute listen

[Install the agent tools](../INSTALL.md) and put a copy of the vocal in a new folder as `voice.wav`. In any audio editor note the start and end, in seconds, of the sound, two pauses and the last half second of your longest note. Give the times to your agent, or open a terminal in that folder (on Windows `sdsp-chain` may need its [full path](first-mix-with-an-agent.md)).

> Use sdsp-chain to compare those spots in voice.wav. Try one fix on a copy. Show me what changed at the sound and on the long note. I'll listen to both.

Run this once per spot. Under `band_rms_db` a number closer to zero means louder.

```sh
sdsp-chain check voice.wav --start 0.19 --end 0.26 --json
```

Here’s what we heard and measured on a synthetic take with all three sounds.

| What you hear | Where to look | Before | After one fix |
|---|---|---|---|
| An S that spits at the edge of a word | `air` jumps briefly | −26.1 dB at 0.19–0.26 s, then −49.2 on the vowel at 0.50–0.70 s | Vocal → −28.4 dB on the S |
| Hiss that stays between words | `air` holds steady across pauses | −49.7 dB at 1.80–1.94 s and −49.8 at 2.05–2.19 s | Denoise → −57.8 dB in the first pause |
| A whistle that trails off after the word | Here it’s in `mid` | −30.7 dB at 3.82–3.93 s against −57.5 in the first pause | EQ → −36.8 dB on the whistle |

These are clues. A loud band alone can't tell you what's making the sound or give you its pitch.

## Save one fix as `fix.toml`

**S — [Vocal](../effects/superduper-vocal/README.md).** Sub Mode leaves the other cleanup off. If the S doesn't drop, lower Ess Thr 5 dB at a time and stop when it softens.
```toml
[[stage]]
plugin = "vocal"
params = { "Ess Track" = 1, "Sub Mode" = 1, "Ess Thr" = -30, "Ess Amt" = 6 }
```
**Hiss — [Denoise](../effects/superduper-denoise/README.md).** It can take a note held longer than about 1.5 seconds for noise. If the end of your longest note drops and the take opens with half a second of pause, add `automate = { Learn = [[0.0, 1], [0.5, 1], [0.51, 0]] }` under `params` (in a DAW: Learn on over a pause, then off). No such pause? Skip Denoise.
```toml
[[stage]]
plugin = "denoise"
params = { Reduction = 9 }
```
**Ring — [EQ](../effects/superduper-eq/README.md).** Ours is at 2350 Hz. To find yours, set Mid Gain to 12 at low volume and move Mid Freq (200–5000 Hz) until the whistle jumps out. Then cut there. Can't find it? Skip the cut.
```toml
[[stage]]
plugin = "eq"
params = { "Mid Freq" = 2350, "Mid Q" = 6, "Mid Gain" = -6 }
```
## Keep the voice
```sh
sdsp-chain fix.toml voice.wav take.wav
sdsp-chain check take.wav --start 0.19 --end 0.26 --json
```
Repeat the check at the same times. Did the sound drop in its band (a whistle at 900 Hz shows in `mid`, at 5 kHz in `presence`)? Compare `rms_db` on the voice too: our vowel went from −25.8 dB to −25.8 with Vocal and Denoise and −26.5 with EQ.

Match the level by ear and play the whole word both ways. If it lisps, warbles or sounds thinner, back off or keep the original.
