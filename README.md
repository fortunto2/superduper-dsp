# SuperDuper DSP

**37 free, open-source audio plugins** for your DAW. Turn the knobs yourself, or let Claude or Codex find clashing tracks over MCP, adjust the plugins and measure again. [Browse plugins](#the-plugins)

**Download**<br>
[macOS (Apple silicon)](https://github.com/fortunto2/superduper-dsp/releases/latest/download/SuperDuperDSP-macos-arm64.pkg) · [Windows x64](https://github.com/fortunto2/superduper-dsp/releases/latest/download/SuperDuperDSP-windows-x64-Setup.exe) · [Linux x64](https://github.com/fortunto2/superduper-dsp/releases/latest/download/SuperDuperDSP-linux-x64.tar.gz)<br>
CLAP and VST3 on all three, plus AU on Mac. [Unsigned installer help](INSTALL.md#the-system-refuses-to-open-the-installer)

Put [Spectrum](effects/superduper-spectrum/README.md) on your kick and bass. Press play. Click **mix** to see both tracks.<br>
[Connect Claude or Codex](#mix-with-an-ai-agent) and ask “Is the bass masking my kick?” · [Watch an agent mix (30 s)](https://youtu.be/EyTziTSyjjc?t=272)

**Hear it, 10 seconds each** (off, then on, same loudness; opens the page with sound)

| [![Plate reverb, off then on](docs/examples/hear/plate.jpg)](https://rustman.org/projects/project-superduper-dsp/#hear-it) | [![Sidechain compressor, off then on](docs/examples/hear/pump.jpg)](https://rustman.org/projects/project-superduper-dsp/#hear-it) | [![EQ and Saturator, off then on](docs/examples/hear/open.jpg)](https://rustman.org/projects/project-superduper-dsp/#hear-it) |
|---|---|---|
| Plate reverb: the plucks ring into the gaps | Sidechain: the chord dips after each kick | EQ and Saturator: brighter hi-hats |

<p align="center"><a href="effects/superduper-spectrum/README.md"><img src="docs/screenshots/spectrum.png" width="600" alt="Spectrum in Split view with mix switched off"></a></p>

The collection includes a [vocal chain](effects/superduper-vocal/README.md) with a de-esser, a BS.1770 [LUFS meter](effects/superduper-spectrum/README.md), a [resonance suppressor](effects/superduper-soothe/README.md), a jaw-harp synth and a polyphonic sampler. Built in Rust with custom egui GUIs, a retro phosphor-green theme and CLAP state persistence.

**Install from a terminal**

```bash
brew install --cask fortunto2/tap/superduper-dsp      # macOS
curl -fsSL https://raw.githubusercontent.com/fortunto2/superduper-dsp/main/installer/linux/install.sh | bash   # Linux
```

[All downloads](https://github.com/fortunto2/superduper-dsp/releases/latest) · [Install instructions](INSTALL.md) · [Project notes](CLAUDE.md)

## Mix with an AI agent

Every plugin publishes its track's level and a 32-band spectrum while the song plays, and lets every parameter be read and
set by name. `sdsp-bus` serves that as a local MCP server (`superduper-bus`), so an agent works from measurements.

**See it on a real song (30 s):** [an agent reads the mix, names the two tracks that clash, lowers one by 3 dB and
measures again](https://youtu.be/EyTziTSyjjc?t=272).

1. Install with **Agent tools** ticked (the default). It registers the server in Claude Code, Claude Desktop, Cursor, Windsurf and
   Codex, whichever you have. Windows and Linux have it from 0.21.3.
2. Put a SuperDuper plugin on each track the agent should hear. Spectrum is enough to measure; to fix something it needs a plugin
   that can, such as EQ, Compressor or Soothe (`duck_under` drives Soothe). Restart the agent app and press play.
3. Ask: *"Which tracks mask each other? Make room for the vocal, then check it helped."* In Claude Code the same methods are
   prompts: `mix-check`, `make-room-for-vocal`, `duck-under`, `fix-mud`, `master-to-target`.

| The agent can | Tool |
|---|---|
| find track pairs that clash, in which band, and what is buried | `mix_masking`, then `mix_compare` for before and after |
| find bands where parts cancel when summed | `mix_phase` |
| read levels, peaks and spectra | `bus_list`, `track_spectrum` |
| read and set any knob; your DAW sees the change | `plugin_params`, `plugin_set_params` |
| duck one track under another only in the bands where they fight | `duck_under` |

**Questions people ask**

- **Can I see all this and adjust it myself?** Yes. They are normal plugins with their own windows, and the agent is optional. The
  same mix map (every track as a curve) opens in any plugin window, full size in Spectrum.
- **Isn't it just sidechaining the bass to the kick?** That is one of the moves, and the Compressor has the sidechain port for it.
  The agent first measures which bands clash, so the fix can also be a narrow cut or a duck in those bands only.
- **Can I combine it with a DAW's own MCP server, such as Ableton's or REAPER's?** Yes, register both. A DAW server moves clips, tracks
  and faders; this one hears the mix and sets our plugins. We work this way with REAPER; the Ableton pairing we have not tested.
- **I only have an mp3, no stems.** The `track-teardown` skill splits it with demucs on your machine and measures the parts.
- **Does my audio leave the computer?** The gateway is local and sends no audio. What the agent reads (levels, spectra, parameter
  values, track names) goes to whichever model you run it with.

**Agent skills.** Eleven skills for Claude Code that write music and game audio, mix and master by measurement, build songs in REAPER on these instruments,
render plugin chains headlessly, turn audio into MIDI, and more. They install as a plugin:

```bash
/plugin marketplace add fortunto2/superduper-dsp
/plugin install superduper-dsp@superduper-dsp
```

[Try your first mix with an agent](docs/first-mix-with-an-agent.md) using your own WAV or two stems. [Is that an S, steady hiss or a ringing note?](docs/s-hiss-or-ring.md) The [skills](agent-skills/README.md) supply instructions and scripts. The [installer](INSTALL.md) supplies the audio tools.
Write-ups: [project page](https://rustman.org/projects/project-superduper-dsp/), [making music with an AI assistant](https://rustman.org/wiki/creative-music-with-claude/).
Other agents: `npx skills add fortunto2/superduper-dsp --all` (not re-tested since the move to `agent-skills/`).

## SuperDuper Studio

Open an agent-written sdsp-chain mix or soundtrack-restem folder, hear the arrangement, and switch between gain-matched takes without losing your place. The [Studio guide](docs/agent-daw.md) covers the two-take demo, live MCP controls, JSON inspection and screenshots.

![SuperDuper Studio playing demo take B](docs/agent-daw.png)

## Screenshots

**Trailer (2 min):** every window live on a real track. [Watch on YouTube](https://youtu.be/jGLsLQpI0Oo)

[![SuperDuper DSP trailer](https://img.youtube.com/vi/jGLsLQpI0Oo/maxresdefault.jpg)](https://youtu.be/jGLsLQpI0Oo)

| [![Soothe](docs/screenshots/soothe.png)](effects/superduper-soothe/README.md) | [![Denoise](docs/screenshots/denoise.png)](effects/superduper-denoise/README.md) | [![Compressor](docs/screenshots/compressor.png)](effects/superduper-compressor/README.md) | [![EQ](docs/screenshots/eq.png)](effects/superduper-eq/README.md) |
|---|---|---|---|
| [![Wave](docs/screenshots/wave.png)](effects/superduper-wave/README.md) | [![Kubyz](docs/screenshots/kubyz.png)](effects/superduper-kubyz/README.md) | [![Vocoder](docs/screenshots/vocoder.png)](effects/superduper-vocoder/README.md) | [![Reverb](docs/screenshots/reverb.png)](effects/superduper-reverb/README.md) |

## The plugins

Each plugin has its own README with parameters, workflow, and tips —
click the name to read.

### Effects

| Plugin | Use | Highlights |
|---|---|---|
| [**EQ**](effects/superduper-eq/README.md) | tone shaping | 3-band parametric (low shelf + mid peak + high shelf) + HP/LP. RBJ biquad math. |
| [**LinEq**](effects/superduper-lineq/README.md) | mastering EQ | Linear-phase 3-band FIR (~21 ms latency reported to host PDC). Same RBJ biquad target curve, then iFFT-designed symmetric 2048-tap kernel + circular-history convolution. |
| [**Compressor**](effects/superduper-compressor/README.md) | dynamics | Soft-knee feed-forward, 2 ms lookahead, sidechain HPF, external sidechain port, Clean / Pump / Smooth curves, oversampled ceiling clipper, live GR meter + oscilloscope. |
| [**Saturator**](effects/superduper-saturator/README.md) | warmth | Tape / Tube / Soft-tanh with Tone tilt + 2×/4× polyphase oversampling. |
| [**Delay**](effects/superduper-delay/README.md) | rhythm/space | 3rd-order Lagrange interpolation, tape-style feedback saturation, Stereo / Ping-Pong / Slap modes, sidechain ducking. |
| [**Reverb**](effects/superduper-reverb/README.md) | space | Dattorro figure-of-eight plate with modulated allpasses, Lagrange-3 fractional taps for click-free SIZE sweeps. Sidechain ducking. |
| [**Supermass**](effects/superduper-supermass/README.md) | wash | Valhalla-style cascade (reverb → stereo chorus → reverb, 28 s tail), sidechain ducking. |
| [**Limiter**](effects/superduper-limiter/README.md) | mastering | Lookahead brickwall with 8× true-peak detection, TPDF dither, live GR meter. |
| [**Spectrum**](effects/superduper-spectrum/README.md) | metering | Pass-through analyzer + BS.1770 LUFS-M/S/I + dBTP true-peak. Spectrum / Spectrogram / Split view, three colour palettes. |
| [**Vocal**](effects/superduper-vocal/README.md) | restoration | Peaking-EQ de-esser (phase-coherent) with frequency tracker + Plosive Killer + Hum Remover + De-Clicker + Sub Mode for 2-band chains. |
| [**Chorus**](effects/superduper-chorus/README.md) | modulation | Multi-tap modulated delay with band-named factory presets (Joy Division Atmosphere → Cocteau Twins shimmer → Vangelis Blade Runner CS-80 lushness). |
| [**Looper**](effects/superduper-looper/README.md) | live performance | Mobius-style 4-track live looper, 60 s/track, host-BPM sync with bar-aligned quantize, per-track Feedback for tape-style overdub decay, MIDI CC control. |
| [**Filter**](effects/superduper-filter/README.md) | sweep / motion | Multi-mode resonant (LP/HP/BP/Notch) + Drive (Tanh/Tape/Tube) + LFO (free + tempo sync) + Env Follow. Daft-Punk style filter sweeps on the master bus. |
| [**MidSide**](effects/superduper-midside/README.md) | stereo width | L/R ↔ M/S encode/decode + per-channel Mid/Side gain + Width. Three modes: in-place Width, Encode →, ← Decode for inserting M/S processors. |
| [**Space**](effects/superduper-space/README.md) | spatial panner | A track's place in the room: VBAP to stereo, quad, 5.1, 7.1 or 7.1.4 (stereo by default; a 12-speaker port configuration the host can switch to, kept by projects that used it), height, spread, distance cues (level + air), LFE send, a draggable map, Monitor fold for stereo; the `position` MCP document places it from an agent. |
| [**Soothe**](effects/superduper-soothe/README.md) | resonance suppressor | 24-band dynamic resonance suppressor. Tames rolled-r, harsh `s`/`sh`, mud peaks via baseline-relative peaking-EQ cuts. Soft/Sharp/Hard modes. |
| [**Multiband**](effects/superduper-multiband/README.md) | multiband compressor | 2–4 bands, bit-exact when idle, per-band bus key (duck one band under the vocal), upward below 1:1. Presets: Mastering Glue, De-Mud, Vocal De-Harsh, Duck Under Key. |
| [**Morph**](effects/superduper-morph/README.md) | timbre morph | Move any sound's timbre toward any other while pitch, timing and consonants stay: Harmonic / Envelope modes, target from side-chain, capture or the Kubyz model. |
| [**Double**](effects/superduper-double/README.md) | vocal doubler | Up to 4 doubles that drift in time and pitch like real takes (PSOLA, formants kept); Tuned / Tuned Lead snap to a scale; Key Open follows the bus. |
| [**NAM**](effects/superduper-nam/README.md) | neural amp modeler | Pure-Rust port of Steven Atkinson's [Neural Amp Modeler](https://github.com/sdatkinson/NeuralAmpModelerCore) inference. Loads community `.nam` files (WaveNet / LSTM / Linear) with in-plugin library browser: drag-and-drop, URL download, filter, delete, in-app links to [ToneHunt](https://tonehunt.org) / [Tone3000](https://tone3000.com) / [NAM Hub](https://nam.parametric.audio). |
| [**Vocoder**](effects/superduper-vocoder/README.md) | robot voice | Classic channel vocoder (Daft Punk / Kraftwerk / talkbox), switchable 11/16/20 bands. Mel-spaced constant-Q analysis + stereo synthesis banks. Carrier is internal band-limited oscillators (Saw / Square / Pulse / Saw+Sub, detuned + stereo-wide) pitched by YIN **or MIDI chords (6-voice, play a keyboard)** or a sidechain synth. Formant Shift, noise-excited Unvoiced for natural sibilants, tanh Drive. Zero-latency, live-ready. |
| [**Pitch**](effects/superduper-pitch/README.md) | pitch / formant | Pitch + independent formant shifter, **dual engine**. **Voice** (TD-PSOLA): solo voice with independent formant — raise pitch with formant fixed (not chipmunk) or move formant at Pitch 0 (gender/size). **Track** (phase vocoder): transpose **polyphony** — whole mixes, chords, songs (change a track's key). Presets: Chipmunk / Masyanya / Bass / Demon / Gender Flip / Deeper + Key ±2/±5. Latency reported for PDC. |
| [**Harmonic**](effects/superduper-harmonic/README.md) | restoration / cleanup | Pitch-locked harmonic comb denoiser for a piezo / electric kubyz (jaw-harp): keep the harmonics AND the plucks, reject the between-harmonic contact rustle. Time-domain, **zero-latency** — YIN tracks f0, a period-synchronous comb (taps at `T, 2T…`) combined by **median** (rejects transient echo) drops noise while an onset detector re-opens the comb on attacks so plucks stay razor-sharp. Amount / Bandwidth / Transient / Mix / Output / Range / Mode. |
| [**Wind**](effects/superduper-wind/README.md) | breath / wind instrument | Kurai / nay / low Bashkir flute — **or actual howling wind**. Spectral Modeling Synthesis: additive tone through a 3-band formant, plus a noise "wind bed" that cross-fades (via **Howl**) between gentle formant-bandpassed breath and a procedural Andy Farnell howling-wind engine (3 high-Q resonant bandpasses swept 200 Hz-2 kHz by LFO+random-walk). **Gust** drives a shared slow surge that swells the bed. Jitter/Shimmer add organic 1/f wobble, Chiff adds a note-on breath burst. **Mode**: Instrument (8-voice poly synth, played note transposes the howl) or Overlay (wind-bed keyed to input envelope + the same gust ducks a resonant lowpass on the dry signal — obvious sidechain-style effect on neighbouring tracks). Presets: Kurai (Low Wind), Nay, Wind Pad, Wind (Howl), Air Enhancer. |
| [**Formant**](effects/superduper-formant/README.md) | formant filter / articulator | Three vocal-tract resonances (F1/F2/F3) imposed on any sound — a *mouth* for your drone. Articulated three ways (**Mode**): **Manual** (IPA vowel pad — F2 across, F1 down; also automatable and gesture-CC driven), **Follow** (a formant tracker reads the vowels out of a voice on the `Voice` sidechain and imposes them on the input), **Motion** (a trajectory walks the pad by itself — free or host-synced, `Stereo` runs L/R anti-phase). Unlike a vocoder it models the mechanism, so it articulates with **nobody singing** — and when the singing stops the tracker gates and the **last vowel freezes**, handing a sung phrase over to the instrument. Width / Shift / Glide / Drive / Mix / Output. Presets: 5 vowels, Bashkir Kubyz, Voice → Kubyz, Talking Drone, Wah in Time, Wide Mouth, Growl. |
| [**Granular**](effects/superduper-granular/README.md) | granular cloud / texture | Chops the incoming audio into hundreds of short windowed grains and reassembles them as a living texture — our Emergence. Per-grain pitch, pan, direction and window (Hann / Tukey / Perc); Density × Size sets the overlap (level-compensated by √overlap). **Freeze** stops the capture so the cloud chews the last seconds forever — sing one note, freeze it, get an endless pad (map it to a sustain pedal, CC 64). **Feedback** granulates its own output. **Sync** locks the spawn rate to the host grid for beat-repeat stutter. Presets: Freeze Pad, Voice Cloud, Shimmer +12, Sub Drone −12, Pointillist, Grid Stutter, Reverse Wash, Smear, Texture Bloom. |
| [**Stretch**](effects/superduper-stretch/README.md) | extreme time-stretch / ambient | PaulStretch, live: long-window FFT, magnitudes kept, **phases randomised**, overlap-added at a bigger hop than they were read with — which is why 20× sounds glassy instead of metallic. **Tonal** blends the phase back toward the original, covering everything from a plain slow-down to a full wash. **Window** (85 ms…1.37 s) is the "how smeared" control; **Smooth** blurs timbre, **Pitch** shifts the spectrum ±24 st. **Freeze** circles the last Length seconds forever. Reports zero latency by design. Presets: Paulstretch Classic, Freeze Pad, Voice → Pad, Slow Motion, Glacier, Octave Wash, Sub Bed. |
| [**Denoise**](effects/superduper-denoise/README.md) | noise / room removal | Three modes on one latency: Spectral (STFT gating on an adaptive floor, or a Learned noise profile that keeps held tones), Dereverb (late-reverb subtraction with an RT60 knob), Neural (RNNoise, pure Rust, 48 kHz). Learned profile saved with the project. |
| **Tune** | autotune / pitch correction | Snap to a key and scale, to notes played on MIDI, or to the pitch of a sidechain voice. Retune 0 ms = hard tune, higher = natural glide; formant kept. Auto engine: PSOLA on voiced material, phase vocoder on smooth or breathy material. |
| **Audio2MIDI** | audio to MIDI | Play or sing into it and get MIDI notes out (local Basic Pitch port); notes are saved as `.mid` and published to agents. |

### Instruments

| Plugin | Use | Highlights |
|---|---|---|
| [**Pad**](effects/superduper-pad/README.md) | polyphonic pad | 8-voice MIDI synth, TPT/ZDF SVF + tanh, click-free voice steal, soft-fade choke, MIDI CC + pitch-bend. |
| [**Ambient**](effects/superduper-ambient/README.md) | autonomous drone | No-input chord-drone generator that plays on its own. |
| [**Wave**](effects/superduper-wave/README.md) | wavetable bass / lead | Mouse-editable curve, multi-frame storage (1..16), 11 wavetable transforms, smart WAV import, Serum-compatible export. |
| [**Kubyz**](effects/superduper-kubyz/README.md) | jaw-harp / khomus | 16-harmonic additive + 3-band formant + IPA vowel pad + tempo-sync mouth trajectory + Bashkir / Khomus / Real-D2 presets. |
| [**Drum**](effects/superduper-drum/README.md) | drum machine | 6 analog-synthesis voices on consecutive white keys C-A. MIDI passthrough so one clip can drive Drum + bass synth together. |
| [**Sampler**](effects/superduper-sampler/README.md) | polyphonic WAV player | Recursive sample folder scan + Pack picker, per-voice SVF filter, Reverse, Velocity→Amp/Cutoff, YIN pitch detection. |
| [**Piano**](effects/superduper-piano/README.md) | SFZ multisample player | Samples not bundled. [One command](#piano-samples) fetches Salamander Grand V3 by Alexander Holm (CC-BY 3.0, ~715 MB); [5 more free packs](effects/superduper-piano/README.md#more-free-packs) in [`packs/piano.json`](packs/piano.json). Supports SFZ packs in `~/Music/SFZ/` with velocity layers, sustain pedal, release samples, keyswitches. Matches sfizz within 0.3 dB. |

All 37 share:

- **Sidechain ports** wherever it makes sense (Reverb, Supermass, Delay,
  Saturator, Compressor). Classic use case — route plugin on an aux/send,
  feed dry vocal into the Sidechain port, plugin wet ducks under vocal
  phrases for a clear, modern mix.
- **One design** on every window: knobs with live readouts, a live
  display per plugin, dark and daylight themes; 33 of them carry the
  shared preset bar (search, categories, favourites, user presets as
  files, A/B, undo/redo, Init), while Wave, Kubyz, Drum and Spectrum keep
  their own preset rows. Windows follow the host's size and open inside
  a laptop screen.
- **`[bNNNNN]` build-number suffix** in the display name so you always
  know which build is loaded.
- **Three formats** — CLAP (REAPER, Bitwig, Studio One, FL Studio,
  Logic 11+, MultitrackStudio), VST3 (DaVinci Resolve, Cubase,
  Ableton, FL, Studio One), Audio Unit v2 (Logic Pro, GarageBand,
  MainStage, any AU host). VST3 + AU are clap-wrapper bridges; they
  dynamically load the matching `.clap` at runtime.
- **Automation write** — every GUI knob move shows up in the host's FX
  automation lane, including pad drags, harmonic-bar editing and preset
  picks.
- **CLAP state extension** — project save / FX-chain preset round-trips
  all params + bypass; Wave preserves the drawn frame_a curve, Kubyz
  preserves the 16 harmonics + formant bandwidths/gains.
- **A/B compare + Initialize** — standard DAW workflow with the four-
  button bar in every plugin.
- **Live spectrum strip** — log Hz × dB magnitude under the A/B bar.
- **Pitch bend + MIDI CC** (synths only) for live expressive control
  without touching the automation lane.
- **Tempo sync** — Wave LFO Rate and Kubyz Mouth Rate lock to host BPM
  with musical divisions (1/1 ↔ 1/16t, dotted + triplet).

### How much CPU does one plugin use?

On an Apple M5 at 48 kHz with a 64-sample buffer, seven plugins used more than 1% of the time available per block at default settings.
These are medians for one instance. [The other 30 were below 1%](docs/plugin-cpu.md). Individual blocks can take longer, especially the first Stretch window.

| NAM | Kubyz | Wind | LinEQ | Pad | Supermass | Ambient |
|---:|---:|---:|---:|---:|---:|---:|
| 2.66% | 2.17% | 2.12% | 1.69% | 1.54% | 1.02% | 1.01% |

## OpenSoundtrack: music that knows where the cuts are

Describe what your film does, and [OpenSoundtrack](crates/soundtrack/README.md) writes the music on these plugins and derives the cut plan from it, so every shot lands on a downbeat. Already have a cut? It bends the music to fit. REAPER and OpenTimelineIO in and out.

[![OpenSoundtrack: one plan, music and cuts](docs/opensoundtrack-flow.svg)](crates/soundtrack/README.md)

## Quick start

### Install

| Platform | Installer | Formats |
|---|---|---|
| macOS (Apple Silicon) | [SuperDuperDSP-macos-arm64.pkg](https://github.com/fortunto2/superduper-dsp/releases/latest/download/SuperDuperDSP-macos-arm64.pkg) | CLAP, VST3, AU |
| Windows x64 | [SuperDuperDSP-windows-x64-Setup.exe](https://github.com/fortunto2/superduper-dsp/releases/latest/download/SuperDuperDSP-windows-x64-Setup.exe) | CLAP, VST3 |
| Linux x64 | [SuperDuperDSP-linux-x64.tar.gz](https://github.com/fortunto2/superduper-dsp/releases/latest/download/SuperDuperDSP-linux-x64.tar.gz), then `./install.sh` | CLAP, VST3 |

From a terminal instead:

```bash
brew install --cask fortunto2/tap/superduper-dsp      # macOS
curl -fsSL https://raw.githubusercontent.com/fortunto2/superduper-dsp/main/installer/linux/install.sh | bash   # Linux, into ~/.clap and ~/.vst3
```

Then rescan plugins in your DAW. The installers are not signed yet: if macOS or Windows
refuses to open one, see [how to open it](INSTALL.md#the-system-refuses-to-open-the-installer).
Per-plugin zips, uninstall and troubleshooting: [INSTALL.md](INSTALL.md).

### Piano samples

Samples are not bundled. One command fetches [Salamander Grand V3](https://github.com/sfzinstruments/SalamanderGrandPiano)
by Alexander Holm ([CC-BY 3.0](https://creativecommons.org/licenses/by/3.0/), ~715 MB).

**macOS and Linux**

```bash
curl -fsSL https://raw.githubusercontent.com/fortunto2/superduper-dsp/main/scripts/get-piano-pack.sh | bash
```

**Windows PowerShell**

```powershell
irm https://raw.githubusercontent.com/fortunto2/superduper-dsp/main/scripts/get-piano-pack.ps1 | iex
```

In an open Piano instance, click **Rescan** and select **Salamander Grand Piano V3**.

### What we count

No plugin connects on its own. Only **Download** or **Refresh list** in **Get piano**,
NAM's **Download**, and **Check for updates** can connect when clicked. An explicit
Piano download request over the agent mailbox also counts as a click. Plugins send no analytics.

The installers, the command-line piano-sample downloaders and
`sdsp-bus setup` each send one anonymous request to our own counter
([superduper-analytics](https://github.com/fortunto2/superduper-analytics)), so we know how many
people install and which parts they use:

| Sent by | Event | What it carries |
|---|---|---|
| macOS `.pkg`, Windows `Setup.exe`, Linux `install.sh` | `install_completed` | OS, version, chosen formats (CLAP/VST3/AU), piano samples yes/no, agent tools yes/no |
| `get-piano-pack.sh` / `.ps1` | `pack_downloaded` | OS, pack name, ok / already present / failed |
| `sdsp-bus setup` | `mcp_registered` | OS, version, which agent apps got the MCP server (e.g. `cursor,codex`) |

We send no id of any kind, no name, no path, no machine name, and nothing is stored on your
computer to recognise you later. The server notes the country and, as for every visitor to our
sites, a salted hash of IP and user agent that changes at midnight UTC; the IP itself is not kept.
The request has a 3 s timeout and its answer is ignored, so offline installs work the same.

**Opting out:** untick "Send an anonymous install count" in the macOS or Windows installer
(silent Windows install: `/MERGETASKS="!stats"`), or set `SDSP_NO_STATS=1` for any script
(`SDSP_NO_STATS=1 ./install.sh`, or `./install.sh --no-stats`). With it set, nothing is sent.

### Vocal-send-ducked pattern

The "Vocal Send Ducked" preset (available on Reverb, Supermass, and
Delay) is the classic pop-vocal trick:

1. On the vocal track: dry vocal only (maybe EQ → Compressor first).
2. New aux/send track: insert SuperDuper Reverb (or Delay/Supermass).
3. In REAPER: right-click plugin → **Pin Connector** → route the
   vocal track's signal into the plugin's **Sidechain** port (pins 3-4).
4. Pick the **"Vocal Send Ducked"** preset.
5. The reverb wet now ducks down whenever the vocal speaks — vocal
   stays clear, reverb fills the silences.

## Building from source

Prerequisites:
- Rust stable (`rustup install stable`)
- Apple Silicon Mac, Windows x64 or Linux x64
- CMake ≥ 3.21 (for the VST3 and AU wrappers; AU is macOS only)

### Quick path — Makefile

```bash
make all              # CLAP + VST3 + AU, installed to ~/Library/Audio/Plug-Ins/
make clap             # Just the .clap bundles, every plugin
make wrappers         # VST3 + AU (depends on clap)
make wave             # One plugin (the name matches the crate)
make test             # cargo test --release --workspace
make test-fast        # Skip slow clack-host audits (smoke + lib tests only)
make release VERSION=0.11.0   # Versioned signed zips in ./dist/
make clean            # Wipe cargo + cmake outputs
```

`make` (no args) is the same as `make all`. Plain-shell equivalents
below if you'd rather skip make:

```bash
# Every plugin in one go:
./scripts/build_all_bundles.sh
# Or one plugin at a time (short name, or `make kubyz`):
./scripts/build_plugin_bundle.sh kubyz
./scripts/build_plugin_bundle.sh reverb sampler piano
```

Per-plugin scripts compile the Rust cdylib, package the `.clap`
bundle (macOS: directory with `Contents/MacOS/` + `Info.plist`,
Windows: single `.clap` file), ad-hoc sign on macOS, and install into
`~/Library/Audio/Plug-Ins/CLAP/`.

The combined `scripts/build_release.sh <version>` produces signed
zips ready to ship.

### CLAP + VST3 + AU — full path (macOS arm64)

```bash
# 1. CLAP bundles first (the wrappers need them on disk at runtime):
./scripts/build_all_bundles.sh

# 2. Pull the clap-wrapper submodule + build VST3 + AU wrappers:
git submodule update --init --recursive
./scripts/build_wrappers.sh --install
```

The wrapper script applies local clap-wrapper patches needed for the
macOS 26 SDK, runs CMake against the submodule, builds a `.vst3` and a
`.component` for every plugin in `cmake/plugin_list.cmake`, and with `--install` drops them into
`~/Library/Audio/Plug-Ins/VST3/` and `~/Library/Audio/Plug-Ins/Components/`.

VST3 and AU wrappers are pure CLAP loaders — they dynamically `dlopen`
the matching `.clap` from the system CLAP folder at runtime. Don't
delete the `.clap` after building the wrapper.

### Running tests

```bash
make test                                                          # everything
make test-fast                                                     # skip slow audits
cargo test --release -p superduper-wave --test mod_matrix_audit -- --nocapture   # e2e WAV audit
cargo test --release -p superduper-reverb --test spectrum -- --nocapture         # ASCII spectrum
cargo test --release -p superduper-compressor --test quality_audit -- --nocapture # THD + aliasing
```

Several plugins ship realistic end-to-end tests that boot the plugin
through `clack-host`, send MIDI / CC / param events, and write a WAV
to `/tmp/` for human listening — `afplay /tmp/wave_modmatrix_active.wav`
on macOS, for example.

## Standalone runner

`tools/sdsp-runner` is a tiny CLAP host that loads any `.clap` bundle
and plays a WAV file through it to your speakers via cpal. Useful
during DSP development — much faster iteration than restart-REAPER.

```bash
cargo run --release -p sdsp-runner -- \
    ~/Library/Audio/Plug-Ins/CLAP/SuperDuperReverb.clap test-vocal.wav
```

## DSP highlights (research-driven)

- **Reverb** — Dattorro 1997 "Effect Design Part 1" figure-of-eight
  topology. Modulated allpasses + cross-feedback for true stereo.
- **Compressor** — Giannoulis-Massberg-Reiss "Digital Dynamic Range
  Compressor Design" (JAES 2012). Quadratic soft-knee, peak+LP detector.
- **EQ** — Robert Bristow-Johnson "Cookbook formulae for audio EQ
  biquad filter coefficients" (W3C TR). Symmetric peaking
  (boost N dB + cut N dB at same f/Q = unity).
- **Delay** — 3rd-order Lagrange fractional delay (J.O. Smith,
  Physical Audio Signal Processing). 2-pole slew for tape doppler.
- **Limiter** — FabFilter Pro-L style architecture: lookahead delay
  through Lagrange interpolation, 4× FIR upsampler for true-peak ISP
  detection, asymmetric attack/release envelope.

## Workspace layout

```
sdk/                  — CLAP plumbing helpers (ParamDef, apply_param_events,
                        emit_param_edits,
                        save/load_simple_state, output_slice, …)
sdk-build/            — build.rs helper that injects SDSP_BUILD_NUM / DATE
sdk-macros/           — proc-macro params!{} (M2)
synth-core/           — shared DSP blocks (Biquad, DelayLine, Ducker,
                        EnvelopeDetector, SmoothedParam, PadVoice, AdsrEnvelope,
                        Oversampler2x, SlewLimiter2Pole, …) + analysis
                        (FFT, ASCII spectrogram, sine sweep, THD/IMD/aliasing
                        measurement) + GUI helpers (theme, section, param_row,
                        ui_kit::Ctl, MidiLearnState, LiveScope,
                        AbSnapshot, top_bar, ab_init_bar, presets)
effects/superduper-*/ — 37 plugins (30 effects + 7 instruments)
cmake/                — plugin_list.cmake (VST3/AU build manifest)
CMakeLists.txt        — drives the clap-wrapper VST3/AU build
Makefile              — single entry point: `make all` / `make wave` / `make test`
scripts/
  build_plugin_bundle.sh — build + install any plugin by name (`--all` for every one)
  build_all_bundles.sh — every plugin in cmake/plugin_list.cmake
  build_release.sh    — versioned signed release zips
  build_wrappers.sh   — VST3 + AU wrappers via clap-wrapper (macOS)
tools/sdsp-runner/    — standalone CLAP host (effects only, file → cpal)
tools/clap-wrapper/   — git submodule (free-audio/clap-wrapper)
tools/clap-wrapper-patches/ — local patches for macOS 26 SDK compat
tools/kubyz_analyser/ — Python FFT analyser for fitting new Kubyz presets
.github/workflows/    — release CI (macos-15 builds CLAP + VST3 + AU,
                        windows-latest and ubuntu-24.04 build CLAP + VST3)
```

## License

MIT. See [LICENSE](LICENSE).
