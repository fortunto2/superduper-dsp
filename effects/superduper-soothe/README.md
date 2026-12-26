# SuperDuper Soothe

![SuperDuper Soothe](../../docs/screenshots/soothe.png)

Dynamic resonance suppressor — automatically tames spectral peaks
that pop out of vocals, instruments, or full mixes (sibilance, mud,
harsh rolled-r resonances, plosive ring). Filter-bank approximation
of [oeksound Soothe2](https://oeksound.com/plugins/soothe2/) without
FFT.

| | |
|---|---|
| Runs on | CLAP and VST3 on macOS arm64, Windows x64 and Linux x64 · AU on macOS · [Free download](https://github.com/fortunto2/superduper-dsp/releases/latest) |
| Category | Effect (audio-in → audio-out) |
| Stereo | yes (mid-summed envelope, per-channel cuts) |
| Sidechain | Bus key only, no audio sidechain port |
| Latency | 0 samples |

To hear what the de-esser removes, use Ess Listen in [Vocal](../superduper-vocal/README.md).

## What it does

24 log-spaced bandpass filters (300 Hz..10 kHz by default) measure
the energy in each band. For each band, the baseline is the **mean
of up to 4 neighbours' envelopes in dB** — representing how loud this
slice of the spectrum *should* be relative to its surroundings. When
a band's envelope exceeds baseline by more than |Sens| dB, the plugin drops a
dynamic peaking-EQ cut at that band's centre. The requested cut in dB
is excess × mode ratio × Amount / 12, capped at Amount.

## Parameters

| Param | Range | Default | What |
|---|---|---|---|
| Amount | 0..24 dB | 6 | Maximum resonance cut. At 0 the bus key can still cut. |
| Sens | -24..0 dB | -6 | Trigger: a band must stand \|Sens\| dB above baseline (closer to 0 = more aggressive) |
| Q | 2..12 | 5 | Peaking-EQ Q. Higher = narrower / surgical |
| Lo | 100..2000 Hz | 300 | Lowest band centre |
| Hi | 3000..16000 Hz | 10000 | Highest band centre |
| Attack | 0.5..30 ms | 5 | Time for cuts to deepen |
| Release | 10..500 ms | 80 | Time for cuts to recover |
| Mix | 0..1 | 1 | Wet/dry blend |
| Output | -24..+24 dB | 0 | Post-stage gain |
| Mode | Soft / Sharp / Hard | Sharp | Suppression ratio (0.4 / 0.7 / 1.0) |
| Key Depth | 0..24 dB | 0 | Bus key (Trackspacer): each band is cut by up to this as the key track gets loud in it. 0 = off |
| Key Range | 6..40 dB | 24 | How far above −50 dB the key must be in a band for the full depth |

Key Depth compensates for overlap between the 24 bells. Spacing
depends on Lo and Hi and is about 0.220 octave at the defaults.

## Modes

- **Soft** — ratio 0.4
- **Sharp** — ratio 0.7 (default)
- **Hard** — ratio 1.0

All three use the same threshold. At Amount 12, Hard requests 1 dB
of cut per dB above the threshold until it reaches the cap.

## Presets

- **Init** — 300 Hz to 10 kHz
- **Vocal Resonance** — 2–11 kHz
- **Low Mud** — stores 150–700 Hz. `sdsp-chain` clamps Hi to its minimum of 3000 Hz.
- **Russian Voice** — wider band 1.2-9 kHz, sharper Q, tuned for rolled `r` and hard sibilants
- **Tame Anything** — Hard, 200 Hz to 14 kHz
- **Master Polish** — Soft, 200 Hz to 14 kHz

## Spectrum readout

Red bars hanging from the top of the spectrum strip show per-band cut
depth in real time. The hottest band gets a floating `Cut <freq> ·
<dB>` label so you can see exactly which frequency is being suppressed
right now.

## Tuning recipe

1. Start with the `Russian Voice` or `Vocal Resonance` preset.
2. If too much body is being shaved → narrow the Lo/Hi range or lower
   Sens toward -24 (less aggressive trigger).
3. If resonances still leak through → raise Sens toward 0 (more
   aggressive trigger) or raise Amount (deeper cuts).
4. Higher Q = surgical narrow cuts; lower Q = wider transparent cuts.

## DSP details

- 24 constant-peak bandpasses measure the stereo mid signal.
- The detector uses 1 ms attack and 20 ms release.
- The baseline averages envelopes in dB at offsets −2, −1, +1 and +2.
  Indices stop at the edges and the measured band is excluded.
- Cut smoothing and EQ coefficient updates run every 16 samples.
  Each channel runs 24 peaking filters every sample.
