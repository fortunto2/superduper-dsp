# SuperDuper Space

![SuperDuper Space](../../docs/screenshots/space.png)

SuperDuper Space pans a track across stereo or surround speakers and places sounds overhead in a 7.1.4 mix.
Drag a mono or stereo source on the room map to place it on a 5.1 or 7.1 bus, use Monitor as a wide stereo panner,
or feed up to 12 channels (same order as REAPER, Logic and the ITU tables) to a Dolby Atmos renderer
for Apple Spatial delivery (ADM BWF master via Dolby’s tools).

| | |
|---|---|
| Runs on | CLAP and VST3 on macOS arm64, Windows x64 and Linux x64 · AU on macOS · [Free download](https://github.com/fortunto2/superduper-dsp/releases/latest) |
| Channel order | `L R C LFE Ls Rs Lb Rb Tfl Tfr Tbl Tbr` |
| Output | Speaker placement only, no Atmos rendering |

To adjust stereo width or put the bass in mono, use [MidSide](../superduper-midside/README.md).

## How

Vector-base amplitude panning (Pulkki 1997) on the layout's bed ring: the
source azimuth picks the two speakers either side of it and their gains are
the inverse of that pair's base, equal-power normalised — a source exactly on
a speaker is only that speaker, a source between two is the same loudness
everywhere. 7.1.4 adds a height ring that `Z` blends in (sin² law). `Spread`
pulls the point towards a little of every speaker; `Distance` takes level
(−12 dB at the far end) and air (a one-pole down to 4 kHz). A stereo input
places L and R `Width × 15°` either side of the position. Every gain is
smoothed, so a move never clicks. No latency.

## Layouts

Stereo (L −30°, R +30°) · Quad (±45°, ±135°) · 5.1 (L R C LFE Ls Rs ±110°) ·
7.1 (Ls ±90°, Lb ±150°) · 7.1.4 (+ Tfl Tfr ±45°, Tbl Tbr ±135° overhead).
The default stereo output folds every layout onto channels 1–2 automatically.
In hosts supporting CLAP audio-ports-config, select **12 speakers** and turn
Monitor off to route individual speakers. Smaller layouts leave unused channels silent.
Space saves the output choice with the project. Projects saved before this
choice existed reopen with 12 outputs to preserve speaker routing.

## Parameters

Layout · X (−1 left … 1 right) · Y (−1 back … 1 front) · Z (0 … 1 overhead,
7.1.4 only) · Spread · Distance · Width · LFE (send, off at −60 dB) · Output ·
Monitor (Off / Stereo fold: every speaker folded onto channels 1–2 by its
azimuth, to hear the placement on headphones or a stereo track).

## Agent access (MCP-first)

`plugin_get(track, "Space", "position")` → `{x, y, z, spread, distance,
azimuth_deg, layout, layouts[], speakers[{channel, name, azimuth_deg, height,
gain}]}` — the gain for each speaker averages its left and right panning
targets. `plugin_set(track, "Space", "position", {"x": 0.6, "y":
-0.3, "layout": "7.1.4", "z": 0.5})` moves it; `plugin_params` /
`plugin_set_params` reach every parameter. The bus scope carries the stereo
fold, so the mix map still shows the track.

## Tests

`cargo test --release -p superduper-space`: a source on a speaker is only
that speaker (every layout); between two is equal-power and only those two;
height moves energy to the top ring and nowhere else on 7.1; Spread 1 is every
speaker alike; distance cues; azimuth from the map; the `position` document
round-trips. With 12 outputs and Monitor off, the front-centre test uses
Width 0 to isolate the centre speaker. At the default Width 1 a stereo
input also feeds left and right.
