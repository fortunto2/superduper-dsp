# SuperDuper Looper

![SuperDuper Looper](../../docs/screenshots/looper.png)

Mobius-style 4-track live looper. 30 s/track, host-BPM sync with
bar-length quantization, per-track Feedback for tape-style overdub
decay, MIDI CC control for hands-free hardware triggering.

| | |
|---|---|
| Runs on | CLAP and VST3 on macOS arm64, Windows x64 and Linux x64 · AU on macOS · [Free download](https://github.com/fortunto2/superduper-dsp/releases/latest) |
| Category | Effect (audio-in → audio-out) |
| Stereo | yes (4 stereo tracks) |
| Sidechain | no |
| Latency | 0 samples |

For a loop you can play from a MIDI keyboard, use [Sampler](../superduper-sampler/README.md).

## Tracks

Four independent loop tracks. Each has its own state machine:
**Empty → Recording → Playing → Overdubbing → Stopped**. Track strips
show:

- Title + colour-coded state (REC red, Play green, Overdub yellow, Stop grey)
- Loop position progress bar
- Level, Feedback, Mute knobs/toggles

## Sync

Recording starts when triggered. With Sync on, Bars sets the length in
four-beat bars. Auto (0) rounds the stop up to a bar from the start of
the take. Values 1–16 set a fixed length up to the buffer limit.
With Sync off, stop recording to set the length.

## Per-track Feedback

Like a tape loop — every overdub pass multiplies the existing audio
by `Feedback`. 1.0 = perfect retain, 0.95 = slow decay (classic tape
echo wear), 0.5 = fast fade (each new layer dominates).

## MIDI CC map (any channel)

| Action | CC range |
|---|---|
| Rec | 20-23 (T1-T4) |
| Play/Stop | 24-27 |
| Overdub | 28-31 |
| Undo | 32-35 |
| Clear | 60-63 |

Press = value ≥ 64. Wire a hardware foot controller or any DAW MIDI
clip to control loops hands-free.

## Parameters

| Group | Params |
|---|---|
| Master | Sync, Bars, Dry, Master |
| Per-track (×4) | Level, Feedback, Mute |
