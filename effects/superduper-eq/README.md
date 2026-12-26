# SuperDuper EQ

![SuperDuper EQ](../../docs/screenshots/eq.png)

3-band parametric EQ — low shelf + mid peaking + high shelf + HP/LP +
output trim. Classic RBJ biquad cookbook math.

| | |
|---|---|
| Category | Effect (audio-in → audio-out) |
| Stereo | yes (independent per-channel biquads) |
| Sidechain | no |
| Latency | 0 samples |

## Bands

| Band | Type | Range |
|---|---|---|
| Low | Shelf | 30..500 Hz |
| Mid | Peaking | 200..5000 Hz (Q adjustable) |
| High | Shelf | 2..18 kHz |
| HP | High-pass | 0..500 Hz |
| LP | Low-pass | 0..22000 Hz |

## Parameters

| Param | Range | Default |
|---|---|---|
| Low Freq | 30..500 Hz | 120 |
| Low Gain | -15..+15 dB | 0 |
| Mid Freq | 200..5000 Hz | 1000 |
| Mid Gain | -15..+15 dB | 0 |
| Mid Q | 0.3..6 | 0.7 |
| High Freq | 2000..18000 Hz | 8000 |
| High Gain | -15..+15 dB | 0 |
| HP | 0..500 Hz | 0 (off) |
| LP | 0..22000 Hz | 0 (off) |
| Output | -12..+12 dB | 0 |
| Dyn Gain | -18..0 dB | 0 |
| Dyn Range | 6..40 dB | 24 |
| Dyn Source | Bus key / Self | Bus key |

HP and LP are off below 20 Hz. LP also switches off at 45% of the sample rate or above.

## Notes

- Direct Form II Transposed — numerically stable at low Fc / high Q
- No oversampling — colour-correct, minimum-phase, classic EQ
- For linear-phase mastering EQ see [SuperDuper LinEq](../superduper-lineq/README.md)

## Use cases

- Track-level corrective EQ
- Bus carving (mid cut at 250-400 Hz)
- High-shelf air on vocals (+1 dB @ 12 kHz)
- HP 80 Hz on everything that isn't kick/bass
