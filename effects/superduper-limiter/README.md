# SuperDuper Limiter

![SuperDuper Limiter](../../docs/screenshots/limiter.png)

SuperDuper Limiter catches peaks on a mix and can check for peaks between samples.
For the final stage of a mastering chain, this lookahead brickwall limiter offers
8× true-peak detection, dithering and a live GR meter.

| | |
|---|---|
| Runs on | CLAP and VST3 on macOS arm64, Windows x64 and Linux x64 · AU on macOS · [Free download](https://github.com/fortunto2/superduper-dsp/releases/latest) |
| Category | Effect (audio-in → audio-out) |
| Stereo | yes (linked detector) |
| Sidechain | no |
| Latency | 74 samples (1.54 ms at 48 kHz), reported via CLAP |

Check loudness and true peak after limiting with [Spectrum](../superduper-spectrum/README.md).

## What it does

Input drives the signal into a fixed lookahead window. Both channels share
one gain curve. Release controls how quickly the gain recovers after a peak.

## True peak

With **True Peak** on, the detector checks the original sample and seven
positions between samples. Two 24-tap filters check quarter positions at
different bandwidths, with the existing 0.1 dB margin. A full-band filter
checks the four odd eighths without extra gain reduction elsewhere.
Switching True Peak off keeps the same latency and limits sample peaks only.

## TPDF dither

**Dither** ON adds ±0.5 LSB triangular-PDF noise at the 16-bit
quantisation level. A final clamp keeps dithered samples within the ceiling.
Use when bouncing to 16-bit WAV — kills truncation
distortion on quiet tails.

Bypass blends to and from the unprocessed signal over 5 ms. Both paths
have the same delay. Seeking clears the audio delay and keeps the loudness
readings and peak hold until you reset the meters.

## Parameters

| Param | Range | Default |
|---|---|---|
| Input | -12..+24 dB | 0 |
| Ceiling | -6..0 dB | -0.3 |
| Release | 1..500 ms | 50 |
| Lookahead (legacy, inactive) | 0.5..10 ms | 3 |
| True Peak | bool | on |
| Dither | bool | off |

## Workflow

1. Set **Ceiling** to -1 dBTP (Spotify/streaming standard)
2. **Input** to push the signal up into the limiter
3. Watch the GR meter — 2-4 dB peak GR is mastering-clean, 6+ dB
   pumps audibly
4. Adjust **Release** to match the song's pulse (faster on drums,
   slower on ballads)
5. Enable **Dither** if rendering 16-bit
