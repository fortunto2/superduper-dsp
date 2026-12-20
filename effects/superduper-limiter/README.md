# SuperDuper Limiter

![SuperDuper Limiter](../../docs/screenshots/limiter.png)

Lookahead brickwall limiter with 4× true-peak detection, dithering,
and live GR meter. Final stage of a mastering chain.

| | |
|---|---|
| Category | Effect (audio-in → audio-out) |
| Stereo | yes (linked detector) |
| Sidechain | no |
| Latency | 74 samples (1.54 ms at 48 kHz), reported via CLAP |

## What it does

Input drives the signal into a fixed lookahead window. Both channels share
one gain curve. Release controls how quickly the gain recovers after a peak.

## True peak

With **True Peak** on, the detector checks raw samples and three fractional
positions per sample with 24-tap FIR filters at two bandwidths. The
0.92-Nyquist filter uses the same Hann window as the loudness meter. A
full-band filter also checks bright attacks. The limiter reserves 0.1 dB
on interpolated peaks for gain changes across the filter window. Switching True
Peak off keeps the same latency and limits sample peaks only.

## TPDF dither

**Dither** ON adds ±0.5 LSB triangular-PDF noise at the 16-bit
quantisation level. A final clamp keeps dithered samples within the ceiling.
Use when bouncing to 16-bit WAV — kills truncation
distortion on quiet tails.

## Parameters

| Param | Range | Default |
|---|---|---|
| Input | -12..+24 dB | 0 |
| Ceiling | -6..0 dBTP | -0.3 |
| Release | 1..500 ms | 50 |
| Lookahead (legacy, inactive) | 0.5..10 ms | 2 |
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
