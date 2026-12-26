# Free multiband compressor that ducks one band under another track

SuperDuper Multiband lets you compress or expand 2–4 bands. Each band can react to the same key track on the SuperDuper bus without sidechain routing in the DAW.
To make room for a singer, put SuperDuper Spectrum on the vocal (it leaves the sound unchanged). On the guitar, load **Duck Under Key** and pick the vocal as the key track. The mid band drops by up to 6 dB while the voice is loud. The key lags 50–100 ms, so use it for phrases and not for a kick.

![SuperDuper Multiband](../../docs/screenshots/multiband.png)

| | |
|---|---|
| Runs on | CLAP and VST3 on macOS arm64, Windows x64 and Linux x64 · AU on macOS · [Free download](https://github.com/fortunto2/superduper-dsp/releases/latest) |

For one gain curve across the whole track, use [Compressor](../superduper-compressor/README.md).

## How it is transparent

The audio never passes through a crossover. Band gains are applied as a
chain of 8th-order low shelves sitting at the crossover frequencies; a
shelf whose two neighbours want the same gain is skipped. At unity
gain in all bands and at the output, with Solo off, the signal passes
unchanged. Linkwitz-Riley crossovers feed the detectors and Solo.
Because shelves overlap, a Newton solver on the exact shelf response finds
the shelf gains that put each band's *measured* gain where its detector asks
(−12 dB requested on a ½-octave band measures −11.99); the meter reports the
gain the audio got, not the detector's wish.

## Parameters

| Param | Range | What |
|---|---|---|
| Bands | 2–4 | band count; crossovers (draggable on the spectrum) keep ≥ ½ octave apart (was ⅓: at ⅓ octave the shelves could not deliver a fifth of ordinary 4-band gain combinations) |
| Xover 1–3 | 20..20000 Hz | Crossover frequencies |
| Per band — Threshold, Ratio, Attack, Release, Knee, Makeup, Range | Ratio 0.5..20 | Ratios below 1:1 raise levels above Threshold. Range sets the limit. At Range 0, expansion is capped at +12 dB. |
| Per band — Key | 0..100% | Blend the detector between the band and the bus key. |
| per band: Solo, Bypass | | listen to one band; leave one band untouched |
| Mix, Output | | parallel blend, trim |

Zero latency. Solo and Bands changes crossfade (5 ms); envelopes of a
re-enabled band restart at 0.

## The bus key

Pick a key track (`key:` in the GUI, or `plugin_set(track, "Multiband",
"key", {"track": "Голос"})` from an agent). Each band reads the key's level
over its own frequency range, so one band can duck under the vocal while the
others compress the track's own signal. The bus lags 50–100 ms: slow ducking,
not kick pumping (that is a side-chain compressor's job).

## Agent access (MCP-first)

Every parameter: `plugin_params` / `plugin_set_params(track, "Multiband",
{"B2 Threshold": -24})` (names as `plugin_params` lists them). Meter doc:
`plugin_get(track, "Multiband", "meter")` → per band GR now, max over ~0.7 s,
detector and key level.

## Presets

Default · Mastering Glue · De-Mud Low-Mid · Vocal De-Harsh · Duck Under Key · Bass Control

## Tests

`cargo test --release -p superduper-multiband`: crossover reconstruction,
one band only touches its band, narrow bands get the gain they ask for and
the meter matches, keyed band reacts to the key with a quiet input, unsolo
and band-count changes do not click, no allocation in `process()`, quality
snapshot.
