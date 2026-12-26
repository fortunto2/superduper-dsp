# SuperDuper Piano

SFZ multisample player, built for pianos (velocity layers, sustain pedal,
release samples, keyswitches). Some SFZ opcodes are unsupported.
On Salamander Grand, relative levels at velocities 20, 60, 100 and 127
matched sfizz within 0.3 dB after accounting for a 7.35 dB level offset.

| | |
|---|---|
| Runs on | CLAP and VST3 on macOS arm64, Windows x64 and Linux x64 · AU on macOS · [Free download](https://github.com/fortunto2/superduper-dsp/releases/latest) |
| Category | Instrument (MIDI-in → audio-out) |
| Stereo | yes |
| Samples | not bundled: see below |

To play a single WAV without an SFZ pack, use [Sampler](../superduper-sampler/README.md).

## Packs

Piano reads every pack in `~/Music/SFZ/` (Windows: `%USERPROFILE%\Music\SFZ`).
Each pack is a folder holding an `.sfz` file. Drop one in, click **Rescan**, and
it appears in the pack menu. When **Salamander Grand Piano V3** is installed it
is the default. Otherwise Piano opens the first pack it finds.

### The default: one command

[Salamander Grand V3](https://github.com/sfzinstruments/SalamanderGrandPiano)
is a Yamaha C5 recorded by Alexander Holm with 16 velocity layers
([CC-BY 3.0](https://creativecommons.org/licenses/by/3.0/), ~715 MB).

```bash
# macOS and Linux
curl -fsSL https://raw.githubusercontent.com/fortunto2/superduper-dsp/main/scripts/get-piano-pack.sh | bash
```

```powershell
# Windows PowerShell
irm https://raw.githubusercontent.com/fortunto2/superduper-dsp/main/scripts/get-piano-pack.ps1 | iex
```

The installers offer the same download as an optional step.

### More free packs

Open **Get piano** below Instruments and click **Download**. Piano verifies the
archive and selects the installed instrument. **Cancel** keeps the partial
file; the next attempt resumes it only where the server allows (GitHub archives start over). **Refresh list** updates the cached [catalog](../../packs/piano.json)
without a plugin release. Opening the window works offline.

Every pack below can be redistributed. Each comes from the
[sfzinstruments](https://github.com/sfzinstruments) collection and was checked
on 2026-12-20. By hand: download the archive, unpack it into `~/Music/SFZ/` and click
**Rescan**. Each link points to a fixed commit, so the files cannot change
under you.

| Pack | What it is | Size | License | Download |
|---|---|---|---|---|
| [Headroom Piano](https://github.com/sfzinstruments/BengtNilsson.HeadroomPiano) | Yamaha C3 grand, Bengt Nilsson | ~134 MB | CC-BY 4.0 | [tar.gz](https://codeload.github.com/sfzinstruments/BengtNilsson.HeadroomPiano/tar.gz/2a7df3f7252227a3484202c1d61bc1bfe352a971) |
| [Osiris Piano](https://github.com/sfzinstruments/Osiris_Piano) | Versilian Studios and Karoryfer Samples | ~437 MB | CC0 | [tar.gz](https://codeload.github.com/sfzinstruments/Osiris_Piano/tar.gz/18c6afccb60cff458edbf7c394571783e074e1e9) |
| [Scary Piano](https://github.com/sfzinstruments/karoryfer.scarypiano) | Karoryfer, from the University of Iowa piano samples | ~340 MB | CC0 | [tar.gz](https://codeload.github.com/sfzinstruments/karoryfer.scarypiano/tar.gz/46305e8cb71239bfa861fbe8487dd12b8d8de40c) |
| [E-Pianos](https://github.com/sfzinstruments/GregSullivan.E-Pianos) | Yamaha CP80, Hohner Pianet T, Wurlitzer EP200, Greg Sullivan | ~18 MB | CC-BY 3.0 | [tar.gz](https://codeload.github.com/sfzinstruments/GregSullivan.E-Pianos/tar.gz/8c3e581acda3594b553948ff0222d4f84a698376) |
| [jRhodes 3c](https://github.com/sfzinstruments/jlearman.jRhodes3c) | 1977 Rhodes Mark I Stage 73, short loops, jlearman | ~17 MB | CC-BY 4.0 | [tar.gz](https://codeload.github.com/sfzinstruments/jlearman.jRhodes3c/tar.gz/a61459a0cbf9c8f20d269b68693c656ff352de78) |

```bash
# example: E-Pianos into its own folder (strip the archive's commit-named top folder)
mkdir -p ~/Music/SFZ/E-Pianos && curl -fL https://codeload.github.com/sfzinstruments/GregSullivan.E-Pianos/tar.gz/8c3e581acda3594b553948ff0222d4f84a698376 | tar -xz --strip-components=1 -C ~/Music/SFZ/E-Pianos
```

A CC-BY pack asks you to credit its author when you publish music made with it.
CC0 packs ask nothing.
