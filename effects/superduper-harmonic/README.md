# SuperDuper Harmonic Clean

![SuperDuper Harmonic Clean](../../docs/screenshots/harmonic.png)

SuperDuper Harmonic Clean reduces noise between the harmonics of a single note while letting the initial pluck through.
This pitch-locked harmonic comb denoiser keeps the musical harmonics and plucks of a piezo or electric kubyz (jaw harp, khomus)
while reducing a layer of inharmonic micro-rustle from the metal reed and contact pickup
(finger contact noise, reed buzz and pickup hiss).

| | |
|---|---|
| Runs on | CLAP and VST3 on macOS arm64, Windows x64 and Linux x64 · AU on macOS · [Free download](https://github.com/fortunto2/superduper-dsp/releases/latest) |

For steady hiss on a recording with chords, try Spectral mode in [Denoise](../superduper-denoise/README.md).

Put Harmonic Clean first in the chain, right after the pickup.

## How it works

A pitched signal repeats every period `T = sr / f0`. Its harmonic content is
(near) identical period to period; inharmonic noise is uncorrelated period to
period. So the plugin:

1. **Tracks f0** on the mono sum with a YIN pitch tracker
   (`synth_core::pitch::YinPitchTracker`, range 40–600 Hz).
2. Runs a period-synchronous comb per channel. In Mean mode it averages
   the input with taps at T, 2T, …, (K-1)T.
   `h[n] = (x[n] + x[n-T] + … + x[n-(K-1)T]) / K`. Periodic content adds
   coherently (`h ≈ x` at every harmonic), noise averages down (÷√K). The
   output subtracts a fraction of the between-harmonic residual:
   `out = x − Amount·(x − h)`. **Time-domain, zero added latency — no FFT**, so
   it's fit for a live instrument.
3. **Preserves plucks** with an onset detector (fast vs slow envelope): on an
   attack the comb depth drops so the raw transient passes through clean and
   fast instead of being smeared. On silence/unvoiced the comb is bypassed.
4. **Combines the taps by MEDIAN (default), not mean.** A *mean* comb re-injects
   each pluck one period later (the tap at `T` still holds it, where there's no
   onset to protect it) — an inharmonic echo at `T, 2T…` that on transient-heavy
   contact-pickup material (piezo rustle *is* clicks) actually *adds*
   between-harmonic noise. The **median** discards that single-tap outlier — the
   pluck lives in one tap, the periodic content is the median across taps — so it
   reduces pluck echoes. Mean can remove more steady hiss.

## Parameters

| Param | What it does |
|---|---|
| **Amount** | Between-harmonic rejection depth (0 = no cut, 1 = max noise cut). |
| **Bandwidth** | Keep-width around each harmonic → comb tap count `K` (Median 3..8, Mean 2..8). Low = narrow = **aggressive**; high = wide = **gentle**. |
| **Transient** | Attack preservation — how far the comb re-opens on plucks. Up = sharper plucks. |
| **Mix** | Dry/Wet. |
| **Output** | Output trim (dB). |
| **Range** | Lower limit for the comb frequency, 40..200 Hz (default 60). |
| **Mode** | Median (default) or Mean. |

The GUI shows the live detected **f0**, a **noise-cut meter**, and the output
spectrum so you can watch the harmonics stand out from the lowered noise floor.

## Presets

Init · Kubyz Clean · Gentle / Transparent · Aggressive · Transient Max.

## Measured

On a synthetic kubyz scene (90 Hz drone + broadband noise + plucks): stationary
between-harmonic noise **−8.5 dB** via `sdsp-chain` (median mode) at Amount 0.9 / Bandwidth 0.3,
harmonic energy essentially untouched (**Δ −0.1 dB**), pluck peak preserved
**100 %** at Transient 1. On the 73 Hz single-pluck test, echo energy
was 15.7 dB lower in Median than in Mean at Transient 0.

## Build

```bash
./scripts/build_plugin_bundle.sh harmonic          # builds + installs the .clap
cargo test --release -p superduper-harmonic  # dsp_smoke + clap_e2e + denoise
```
