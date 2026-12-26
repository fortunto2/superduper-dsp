# SuperDuper Soothe

![SuperDuper Soothe](../../docs/screenshots/soothe.png)

Dynamic resonance suppressor — automatically tames spectral peaks
that pop out of vocals, instruments, or full mixes (sibilance, mud,
harsh rolled-r resonances, plosive ring). Like [oeksound Soothe2](https://oeksound.com/plugins/soothe2/), it reduces resonances automatically.

| | |
|---|---|
| Runs on | CLAP and VST3 on macOS arm64, Windows x64 and Linux x64 · AU on macOS · [Free download](https://github.com/fortunto2/superduper-dsp/releases/latest) |
| Category | Effect (audio-in → audio-out) |
| Stereo | yes (mid-spectrum analysis, per-channel cuts) |
| Sidechain | Bus key only, no audio sidechain port |
| Latency | 0 samples |

To hear what the de-esser removes, use Ess Listen in [Vocal](../superduper-vocal/README.md).

## What it does

The detector compares the mid signal in 1/12-octave bands with the
trimmed mean power over 1.5 octaves. Peaks above the Sens threshold
drive 24 log-spaced stereo EQ cuts. Amount caps each cut. Overlapping
filters can reduce a frequency by more than that.

## Parameters

| Param | Range | Default | What |
|---|---|---|---|
| Amount | 0..24 dB | 1.5 | Maximum resonance cut. At 0 the bus key can still cut. |
| Sens | -24..0 dB | -6 | Trigger: a band must stand \|Sens\| dB above baseline (closer to 0 = more aggressive) |
| Q | 2..12 | 11 | Peaking-EQ Q. Higher = narrower / surgical |
| Lo | 100..2000 Hz | 1000 | Lowest band centre |
| Hi | 700..16000 Hz | 8000 | Highest band centre, at least 1 Hz above Lo and at most 45% of the sample rate |
| Attack | 0.5..30 ms | 4 | Time for cuts to deepen |
| Release | 10..500 ms | 50 | Time for cuts to recover |
| Mix | 0..1 | 0.7 | Wet/dry blend |
| Output | -24..+24 dB | 0 | Post-stage gain |
| Mode | Soft / Sharp / Hard | Sharp | Suppression ratio (1.71 / 3 / 4.29) |
| Key Depth | 0..24 dB | 0 | Bus key (Trackspacer): each band is cut by up to this as the key track gets loud in it. 0 = off |
| Key Range | 6..40 dB | 24 | How far above −50 dB the key must be in a band for the full depth |

Key Depth compensates for overlap between the 24 bells. Spacing
depends on Lo and Hi and is about 0.130 octave at the defaults.

## Modes

Soft, Sharp and Hard request 12/7, 3 and 30/7 dB per dB over threshold.
All factory settings use Sharp. Changing Mode leaves Q and timing alone.

## Presets

- **Init** — 1–8 kHz
- **Vocal Resonance** — 2000–11000 Hz, Amount 4.5 dB, Mix 80%
- **Low Mud** — 150–700 Hz, Amount 5 dB, Mix 85%
- **Russian Voice** — 1200–9000 Hz, Amount 5 dB, Mix 85%
- **Tame Anything** — 700–12000 Hz, Amount 8 dB, Mix 100%
- **Master Polish** — 800–12000 Hz, Amount 1.5 dB, Mix 40%
- **Ring Hunter** — 1000–8000 Hz, Amount 7 dB, Mix 100%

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

- A 42.67 ms Hann window advances every 5 ms. The detector trims the two
  highest and lowest powers from 19 points. Low Mud has limited resolution near 200 Hz.
- Resonance detection waits 45 ms and ramps to full strength at 100 ms.
  The key path starts immediately. Both feed one attack and release follower.
- Gain updates run at 3 kHz. Each channel runs 24 peaking filters on the
  undelayed audio. Stored settings can sound different with this detector.
