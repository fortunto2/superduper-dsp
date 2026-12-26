# SuperDuper Saturator

![SuperDuper Saturator](../../docs/screenshots/saturator.png)

SuperDuper Saturator adds harmonics to a track and rounds off peaks with a choice of four drive curves.
For analog-style warmth, it combines Tape, Tube, Soft (tanh) or Inflate saturation
with Tone tilt and 2×/4× polyphase oversampling.

| | |
|---|---|
| Runs on | CLAP and VST3 on macOS arm64, Windows x64 and Linux x64 · AU on macOS · [Free download](https://github.com/fortunto2/superduper-dsp/releases/latest) |
| Category | Effect (audio-in → audio-out) |
| Stereo | yes (independent per-channel state) |
| Sidechain | yes (port, currently unused — placeholder for future dynamic drive) |
| Latency | 41 samples at every OS setting |

To set a peak ceiling after saturation, add [Limiter](../superduper-limiter/README.md).

## Signal chain (per sample, per channel)

```
in → Drive → saturate(curve) → latency compensation → DC removal
   → Tilt (low and high bands, opposite gains up to 6 dB)
   → Output gain → Mix with dry
```

## Curves

| Curve | Math | Sound |
|---|---|---|
| **Tape** | Algebraic soft-clip, soft top | Subtle, broad-spectrum warmth |
| **Tube** | Asymmetric, strong 2nd harmonic | Glassy / horn-y / vintage |
| **Soft** | tanh | Classic clean limiter-like |
| **Inflate** | Polynomial loudness curve (Curve −50..+50) | Lifts quiet parts, full scale stays full scale. Its input gain is **Drive − 6 dB**, so the default Drive is unity |

## Oversampling

| OS | What |
|---|---|
| 1× | Off — cheap, aliasing at high drive |
| 2× | Polyphase halfband — good for most cases (default) |
| 4× | Cascaded 2× × 2× |

## Parameters

| Param | Range | Default |
|---|---|---|
| Drive | 0..+36 dB (Inflate: Drive − 6 dB into the curve) | +6 |
| Type | Tape / Tube / Soft / Inflate | Tape |
| Curve | −50..+50 (Inflate only) | 0 |
| Tone | -1..+1 (tilt around 1.5 kHz) | 0 |
| Output | -24..+12 dB | 0 |
| Mix | 0..1 | 1 |
| OS | 1× / 2× / 4× | 2× |

## Tips

- **Master bus** — Drive 1-4 dB, OS 4× → adds warmth without
  audible distortion
- **Bass thicken** — Tube curve + Tone -0.3 → low-mid harmonics
- **Drum bus** — Tape + Drive 6-10 dB + Mix 0.5 → parallel saturation
