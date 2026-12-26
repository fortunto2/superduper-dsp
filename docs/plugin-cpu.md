# How much CPU does one instance use?

At 48 kHz with a 64-sample buffer, your computer has 1.33 ms to play each block. These percentages show how much of that time one instance typically used at its default settings. Lower means more time for the rest of the mix.

| Plugin | CPU | Plugin | CPU | Plugin | CPU |
|---|---:|---|---:|---|---:|
| NAM | 2.66% | Granular | 0.33% | Chorus | 0.09% |
| Kubyz | 2.17% | Soothe | 0.30% | Tune | 0.08% |
| Wind | 2.12% | Compressor | 0.25% | Space | 0.08% |
| LinEQ | 1.69% | Harmonic | 0.25% | Formant | 0.08% |
| Pad | 1.54% | Sampler | 0.22% | EQ | 0.07% |
| Supermass | 1.02% | Vocal | 0.22% | MidSide | 0.06% |
| Ambient | 1.01% | Morph | 0.20% | Pitch | 0.06% |
| Wave | 0.88% | Filter | 0.18% | Denoise | 0.05% |
| Limiter | 0.74% | Spectrum | 0.18% | Audio2MIDI | 0.05% |
| Drum | 0.67% | Saturator | 0.17% | Stretch | 0.05% |
| Multiband | 0.52% | Piano | 0.12% | Looper | 0.04% |
| Vocoder | 0.52% | Double | 0.12% |  |  |
| Reverb | 0.36% | Delay | 0.10% |  |  |

Measured on a MacBook Pro with a 10-core Apple M5, before release link-time optimization. Each value is the median audio-thread time during stereo music or a repeating chord. The windows were closed. Piano and Sampler used a short synthetic sample, Looper started empty and NAM used its built-in model. Buffer size, presets and sample rate matter. Stretch in particular can take much longer on its first window.
