# SuperDuper NAM

![SuperDuper NAM](../../docs/screenshots/nam.png)

Neural Amp Modeler — neural-network emulation of guitar amps, tube preamps,
and stompboxes. Loads community `.nam` files (WaveNet / LSTM / Linear)
through a pure-Rust inference port of [Steven Atkinson's NeuralAmpModelerCore](https://github.com/sdatkinson/NeuralAmpModelerCore).

| | |
|---|---|
| Runs on | CLAP and VST3 on macOS arm64, Windows x64 and Linux x64 · AU on macOS · [Free download](https://github.com/fortunto2/superduper-dsp/releases/latest) |
| Category | Effect (audio-in → audio-out) |
| Stereo | Stereo dry path, mono wet path |
| Sidechain | no |
| Latency | 0 samples (causal inference) |

For a plate tail after the amp, add [Reverb](../superduper-reverb/README.md).

## What it does

The network processes the average of left and right once per sample.
Both wet channels use that result. A trained `.nam` file
captures the non-linear behaviour of a hardware preamp, tube amp, or
overdrive pedal. Drop one on the plugin window or paste its URL — the
plugin loads it on the fly. Built-in tube preamp default model if no
`.nam` is selected.

## Parameters

| Param | Range | Default | What |
|---|---|---|---|
| Input | -24..+24 dB | 0 | Pre-network gain |
| Drive | 0..12 dB | 3 | Pushes the network further into non-linear range |
| Output | -24..+24 dB | 0 | Post-network gain |
| Mix | 0..1 | 1 | Wet/dry blend |
| Tone | -1..+1 | 0 | Post-network tone tilt (opposing low and high gains up to 6 dB) |

## Where to find models

| Site | Notes |
|---|---|
| [ToneHunt](https://tonehunt.org) | Biggest library, free account required to download |
| [Tone3000](https://tone3000.com) | NAM + AIDA-X models, direct download links |
| [NAM Hub](https://nam.parametric.audio) | Curator picks |
| [GitHub example_models](https://github.com/sdatkinson/NeuralAmpModelerCore/tree/main/example_models) | Reference models from sdatkinson |

## How to load

1. **Drag-and-drop** — pull a `.nam` file from your browser or Finder
   onto the plugin window. Auto-copies into `~/.superduper-dsp/nam/`
   and auto-loads.
2. **URL paste** — drop a direct `.nam` URL into the `url:` field,
   press Enter or `[download]`. Background `curl` worker, never blocks
   the GUI.
3. **Manual** — drop files into `~/.superduper-dsp/nam/` and hit
   `[reload]`. `[open folder]` opens the directory in your file
   manager.

The library list shows architecture badges (`WaveNet` / `LSTM` /
`Linear`) and tags unsupported models in dim/orange. Prev/next arrows
skip unsupported entries. `[×]` deletes a file from disk with a confirm
prompt.

## Supported architectures

- **WaveNet** — Standard (including two stacks), Lite and Nano.
  The second stack receives the previous head before projection.
  Gating modes None / Gated /
  Blended (Sigmoid or other secondary activation). head1x1, layer1x1.
  Softsign added on top of Tanh / ReLU / Sigmoid / Hardtanh.
- **LSTM** — any number of layers, any hidden size.
- **Linear** — `receptive_field`-tap FIR with optional bias.

## Not supported (explicitly rejected)

- **FiLM** modulation (`conv_pre_film`, `input_mixin_post_film`, etc.) —
  no community models use it.
- **Grouped / depthwise convolutions** (`groups_input != 1`).
- **Condition DSP** (`condition_dsp`) — a second network for the conditioning signal.
- **Post-stack head** (multi-conv1d cascade after the layer arrays).

Rejected files stay in the library, marked `(unsupported)` with a
tooltip explaining why.

## Autotest

```bash
cargo run --release -p nam-test
```

Loads every `.nam` in the library, runs silence / DC / 1 kHz sine /
50 Hz→8 kHz log sweep probes, asserts finite + non-trivial RMS. Exit
code non-zero on failure so CI can gate on it.

## DSP details

- The wet path subtracts the model’s settled output on silence.
- WaveNet and LSTM start with a history of silence. The player reads the
  final head scale from the capture weights when present.
- Verified: `wavenet_a1_standard.nam` (13802 params) and
  `lstm_example.nam` (70 params) load + run identity-checks
  successfully.
- Inference is sample-by-sample with per-layer ring-buffer history —
  no batched matmuls, no allocations in `process()`.
- The audio thread uses `try_lock` and defers a model swap if the lock is busy.

If a saved capture cannot load, Warm Tube plays instead. The window
distinguishes a missing file from an unsupported capture. Saving again
keeps the path so the project can find the file later. States without a
`model_path` field still try `~/.superduper-dsp/nam/wavenet_a1_standard.nam`
on activation. An explicit null selects Warm Tube even during playback.
Restoring the same loaded file preserves its history if its size and
modification time are unchanged. Library scans skip warm-up. Choosing a
capture loads and warms it on the window thread, which can pause the
window. A non-finite result after warm-up rejects the capture.

## Sample rate

The network runs at the project's sample rate with no resampling. NAM captures
use the top-level `sample_rate`, then `metadata.sample_rate`, then 48 kHz.
At 44.1 kHz a 48 kHz capture's tone shifts about 8 %, at 96 kHz
its receptive field halves and the CPU cost doubles. The plugin window shows a
warning when the two rates differ; run the project at the capture's rate for the
sound the capture was made with.
