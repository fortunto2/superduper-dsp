# Free vocal de-esser for sharp S sounds

SuperDuper Vocal helps singers and podcasters reduce esses, plosives, hum and mouth clicks on a vocal track. For esses, turn **Ess Track** on, leave **Ess Amt** at 6 dB and lower **Ess Thr** from −24 dB until they soften. In a test of the de-esser alone with **Ess Thr** at −30 dB, three synthetic esses fell 2.4–2.6 dB at 6–16 kHz while the held vowel changed by less than 0.01 dB.
The full vocal cleanup chain adds a plosive killer, hum remover, de-clicker and body cut to the de-esser with frequency-tracking sibilance detection. Sub Mode turns the other stages off, for a second instance in a two-band setup.

![SuperDuper Vocal](../../docs/screenshots/vocal.png)

| | |
|---|---|
| Runs on | CLAP and VST3 on macOS arm64, Windows x64 and Linux x64 · AU on macOS · [Free download](https://github.com/fortunto2/superduper-dsp/releases/latest) |
| Category | Effect (audio-in → audio-out) |
| Stereo | yes |
| Sidechain | yes (Ext Key input on port 1) |
| Latency | 0 samples |

[Is that an S, steady hiss or a ringing note?](../../docs/s-hiss-or-ring.md)

For constant hiss between phrases, try Spectral mode in [Denoise](../superduper-denoise/README.md).

## What it does

Five cleanup stages and a level rider.

1. **De-Esser** — peaking cut at Ess Freq with Q 2.5. Ess Range
   scales the cut depth. When Ess Track is on, the
   centre frequency steers between 4.5 kHz (`s`) and 9 kHz (`sh`)
   based on which sub-band carries more energy (Sibalance-style).
2. **Plosive Killer** — turns down the low band when its level exceeds
   Plos Thr. Plos Freq sets the split from 40 to 250 Hz.
3. **Hum Remover** — six notches at Hum Freq (50–60 Hz) and its
   next five harmonics.
4. **De-Clicker** — short/long envelope ratio detector for mouth
   noise between phrases.
5. **Lo body cut** — peaking-EQ in the 300-3000 Hz region for
   plosive/body resonance reduction.

## Parameters

26 parameters in these groups.

| Group | Params |
|---|---|
| De-Esser | Ess Thr, Ess Freq, Ess Amt, Ess Range, Ess Track, Ess Listen |
| Lo Band | Lo Thr, Lo Freq, Lo Amt |
| Plosive | Plos On, Plos Thr, Plos Amt, Plos Freq |
| Hum | Hum On, Hum Freq, Hum Str |
| De-Click | Clk Sens, Clk Amt, Clk Floor |
| Sidechain | Ext Key |
| Bus key | Rider, Rider Target, Rider Max |
| Output | Output, Mix, Sub Mode |

## Workflow

1. Turn on **Ess Listen** to hear the cuts. Set Lo Amt to 0 to isolate the de-esser.
2. Set **Ess Freq** to the centre of the harshness (4-9 kHz).
3. Lower **Ess Thr** until the GR meter ducks 4-8 dB on loud `s`.
4. Turn Ess Listen off to hear the result.
5. **Ess Range** scales the cut from zero to full depth. Q stays at 2.5.

## Sub Mode (2-band de-esser)

Sub Mode bypasses the plosive, hum, click and Lo stages. The rider
can still run. Use this as the
**2nd instance in a 2-band chain**:

- First instance: full Vocal, any preset (e.g. `Bright Vocal`).
- Second instance below: select preset `Sib 2 (sh)` — Sub Mode ON,
  Ess Freq locked at 8 kHz.

This is FabFilter Pro-DS-style multi-band de-essing — two narrow
peaking-EQ cuts at different sibilance centres, without
double-processing the shared cleanup stages.

## Presets

- **Init** — default settings
- **Rap Vocal** — moderate de-ess at 6 kHz, light de-click
- **Bright Vocal** — pop/female, sibilance at 7 kHz
- **Heavy De-Ess** — aggressive for over-bright recordings
- **Click Only** — clean dry takes without touching tone
- **Podcast** — gentle transparent cleanup
- **Sib 1 (s)** — 5.5 kHz, Ess Range 0.3
- **Sib 2 (sh)** — 8 kHz, Ess Range 0.3, Sub Mode
- **Sib Master** — Ess Track and Sub Mode on

## Spectrum overlays

The spectrum strip shows colour-coded markers for each stage:

- **Green** dashed line — de-esser cut (Ess Freq, tracked or static),
  with shading driven by Ess Range. The shading does not show filter bandwidth.
- Red — Plos Freq and the band below it
- **Violet** — Hum fundamental + 5 harmonic markers
- **Cyan** — Lo band centre (only when Lo Amt > 0)

## Sidechain (Ext Key)

When `Ext Key` is on, the de-esser detector listens to the sidechain
input (second input, index 1) instead of the dry signal. Route a separate trigger
track via REAPER's pin connector — useful when the lead vocal is
already heavily processed and the unprocessed take is on a hidden
track.
