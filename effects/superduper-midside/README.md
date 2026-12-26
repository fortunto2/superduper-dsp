# SuperDuper MidSide

![SuperDuper MidSide](../../docs/screenshots/midside.png)

SuperDuper MidSide adjusts the centre and sides of a stereo mix separately and can bring the bass into mono.
The Mid/Side L-R sum/difference matrix controls stereo width and per-channel gain
in three modes (in-place Width, Encode and Decode).

| | |
|---|---|
| Runs on | CLAP and VST3 on macOS arm64, Windows x64 and Linux x64 · AU on macOS · [Free download](https://github.com/fortunto2/superduper-dsp/releases/latest) |
| Category | Effect (audio-in → audio-out) |
| Stereo | yes |
| Sidechain | no |
| Latency | 0 samples |

To place a track in a surround mix, use [Space](../superduper-space/README.md).

## Modes

| Mode | Input | Output | Use |
|---|---|---|---|
| **Width** | L/R stereo | L/R stereo | In-place — change width / mid gain / side gain on a stereo signal |
| **Encode →** | L/R | L=Mid, R=Side | Insert before a mastering chain — let stereo plugins act on M/S |
| **← Decode** | L=Mid, R=Side | L/R | Insert after Encode — convert back to normal L/R |

## Width

```
Mid  = (L + R) × 0.5
Side = (L - R) × 0.5
L'   = Mid × MidGain + Side × SideGain × Width
R'   = Mid × MidGain - Side × SideGain × Width
```

- **Width = 0** → mono (Side suppressed)
- **Width = 1** → original stereo
- **Width = 2** → exaggerated stereo (Side doubled)

## Parameters

| Param | Range | Default |
|---|---|---|
| Mode | Width / Encode / Decode | Width |
| Width | 0..2 | 1 |
| Mid Gain | -24..+24 dB | 0 |
| Sid Gain | -24..+24 dB | 0 |
| Output | -24..+12 dB | 0 |
| Mono Below | 0..400 Hz | 0 (off) |
| MB Slope | 12 / 24 dB per octave | 12 |

## Encode/Decode workflow

```
[Audio In]
   │
   ├─ MidSide Mode=Encode →
   │     L (Mid)  →  EQ / Comp on the centre
   │     R (Side) →  EQ / Comp on the sides
   │
   └─ MidSide Mode=Decode ←
   │
[Audio Out]
```

The processors between Encode and Decode see L=Mid and R=Side
channels, so any plugin operating on L/R independently effectively
operates on M/S.
