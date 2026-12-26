# Changelog

Newest first. A line marked **changes the sound of existing mixes** means that the same TOML renders
differently than before.

## Unreleased

- Limiter keeps a separate dry delay and takes 5 ms to switch bypass in
  either direction. Previously the next 74 samples could play with up to
  24 dB of extra gain. Seeking clears the delay and keeps loudness and peak
  readings. Non-finite input becomes silence. **Changes the sound of existing mixes**
- Limiter checks four more positions between samples with True Peak on.
  The worst test click went from 0.150 to 0.024 dB above Ceiling. Six dense
  renders changed by less than 0.001 LU. **Changes the sound of existing mixes**
- Delay in Slap keeps the left channel dry even while ducking. The right
  echo starts at 25 ms, including on the first automated block and after a
  seek. Mono uses the same delay. **Changes the sound of existing mixes**
- Stretch includes the first hit. Only the dry share plays for the first half
  window (171 ms at 48 kHz by default). Increasing Window can still leave a
  gap as the new frame fades in. **Changes the sound of existing mixes**
- Stretch records a new live take during bypass and clears live audio on
  seek. Freeze keeps the recording. Non-finite input becomes silence.
  **Changes the sound of existing mixes**
- NAM adds the first stack's output before the next projection and reads the
  final scale from the capture. Three Fender captures gained 3.60–4.73 LU
  on a pluck. Peaks can rise too. WaveNet and LSTM start with a history
  of silence. The wet path removes the settled offset.
  **Changes the sound of existing mixes**
- NAM recalls Warm Tube for missing or unsupported captures, including
  models requiring external conditioning. It keeps failed paths for retry.
  Restoring a project without a path selects Warm Tube. Restoring the same
  loaded capture with unchanged size and modification time preserves its
  history. **Changes the sound of existing mixes**
- Factory recalls and recipes using the presets below can get louder or
  quieter. Louder patches can raise peaks. On one phrase the Sampler 6 to 7
  jump fell from 16.1 to 1.6 LU and the Wave 11 to 12 drop from 11.7 to
  1.7 LU. Pad 10 starts closer to pitch (C4 went from 19.6 cents sharp to
  0.2 cents flat). **Changes the sound of existing mixes**

Parameter defaults, Mix settings and preset zero stay as released.
To restore a preset's previous sound, set its listed control to the old
value after recalling it. Values are in dB except Pad modulation in cents.

| Plugin | # | Preset | Control | Old | New |
|---|---:|---|---|---:|---:|
| Compressor | 4 | Bass Tame | Makeup | 2.5 | 4.4 |
| Compressor | 7 | NY Parallel | Makeup | 8 | 15 |
| Formant | 1 | Vowel A (open) | Output | 0 | 3.6 |
| Formant | 2 | Vowel E | Output | 0 | 3 |
| Formant | 3 | Vowel I (closed) | Output | 0 | 2.6 |
| Formant | 4 | Vowel O | Output | 0 | 4 |
| Formant | 5 | Vowel U (dark) | Output | 0 | 3 |
| Formant | 6 | Bashkir Kubyz | Output | 0 | 2.85 |
| Formant | 7 | Voice → Kubyz | Output | 0 | 4.2 |
| Formant | 8 | Voice Colour | Output | 0 | 3 |
| Formant | 9 | Talking Drone | Output | 0 | 4 |
| Formant | 10 | Wah in Time | Output | 0 | 4.5 |
| Formant | 11 | Wide Mouth | Output | 0 | 3.4 |
| Formant | 12 | Growl | Output | -2 | 4 |
| Granular | 2 | Voice Cloud | Output | 0 | 7.9 |
| Granular | 3 | Shimmer +12 | Output | 0 | 4.7 |
| Granular | 4 | Sub Drone −12 | Output | 0 | 7 |
| Granular | 5 | Pointillist | Output | 0 | 4.7 |
| Granular | 6 | Grid Stutter | Output | 0 | 5.8 |
| Granular | 7 | Reverse Wash | Output | 0 | 7.5 |
| Granular | 8 | Smear | Output | 0 | 8.6 |
| Granular | 9 | Texture Bloom | Output | -3 | 7.9 |
| Space | 1 | Front left | Output | 0 | -3.9 |
| Space | 2 | Front right | Output | 0 | -3.9 |
| Space | 3 | Behind | Output | 0 | -5.6 |
| Space | 4 | Far corner | Output | 0 | 5.9 |
| Space | 5 | Overhead (7.1.4) | Output | 0 | -5.2 |
| Space | 7 | Sub to LFE | Output | 0 | -5.6 |
| Space | 8 | Stereo pan (monitor) | Output | 0 | -4.8 |
| Sampler | 1 | One-Shot | Output | -3 | -5 |
| Sampler | 2 | 808 Long | Output | -2 | -7 |
| Sampler | 3 | Tight Chop | Output | -3 | -3.2 |
| Sampler | 6 | Vinyl Stab | Output | -3 | 6 |
| Sampler | 7 | Sub Bass | Output | -3 | -8.5 |
| Wave | 9 | Reese Bass | Output | -8 | 1 |
| Wave | 12 | Fat Saw Lead | Output | -8 | 2 |
| Wave | 14 | Aulos (Odyssey) | Output | -8 | 0 |
| Wind | 3 | Wind Pad | Output | -2 | -6.5 |
| Wind | 4 | Wind (Howl) | Output | -3 | -10 |
| Wind | 5 | Air Enhancer | Output | -2 | 0 |
| Wind | 6 | Howling Gale | Output | -4 | -11 |
| Ambient | 6 | Solo Drone | Output | -10 | -16 |
| Drum | 2 | Boom Bap | Master | -2 | -4.5 |
| Drum | 5 | Joy Division | Master | -2 | -4 |
| Drum | 6 | Boards of Canada | Master | -4 | -4.5 |
| Pad | 10 | Boards of Canada (Lo-Fi) | Modulation | 28 | 3 |

- NAM reads the capture rate at the file root for its warning. Playback
  still runs at the host rate. Library scans skip warm-up. The picker loads
  on a worker while the current amp plays.
- Spectrum and the sdsp-chain render report gate long pauses correctly.
  A 20-second gap had put the reading 3.08 LU high. The check command
  counts mono once and checks overlapping short-term windows.
- Compressor and Limiter show reductions past the end of the bar. The
  reading decays from the transient at the same rate at different host
  block sizes. Limiter counts one channel for mono loudness.

## 0.21.3 (2026-12-26)

- `sdsp-chain`, `sdsp-mash`: a stage gets its settings before it is activated. LinEq plays its curve (it
  rendered flat), a compressor with its own Lookahead, Ceiling or OS stays aligned, smoothed knobs start at
  their value instead of gliding from the default, Piano plays the asked pack from the first note.
  **Changes the sound of existing mixes.**
- `sdsp-chain`: automating LinEq, or a parameter that moves a plugin's latency, is an error, also when the curve
  ends where it began.
- `sdsp-chain`: `params = { Instrument = 0 }` on a `piano` track plays pack 0; it played Salamander wherever that
  was. An index with no pack is an error, and an automated `Instrument` changes the pack at the block the curve
  names, not when the disk is done. **Changes the sound of existing mixes** with these settings.
- `sdsp-chain`: an unknown or misplaced key in the TOML is an error that names it (it was ignored). A `[studio]`
  table and a stage's `name`, which SuperDuper Studio writes into its recipes, are still accepted. `[[stage]]`
  next to `[[track]]`, and `notes`, `preset`, `params`, `automate` or `duration_s` on a WAV track, are errors
  too.
- `sdsp-chain`: `preset = <index>` works on an effect stage. `params = { Preset = N }` there never recalled
  anything and is now an error that says so. `ui-gallery film` draws the stage's preset too.
- `sdsp-chain`: `params = { Preset = "Choir" }` on an instrument track recalls that preset; it played the default
  patch. An unknown name is an error. **Changes the sound of existing mixes** that carried a name.
- `sdsp-chain`: `duck_db` is the depth of the duck in dB. It was used as a ratio, so a loud key ducked far
  deeper than asked (`duck_db = 5` under a kick at 0 dBFS took about 21 dB). Raise `duck_db` where the old
  depth was wanted. **Changes the sound of existing mixes.**
- `sdsp-chain`: until its key first sounds, a keyed stage stays idle; it used to compress its own input.
  **Changes the sound of existing mixes.**
- `sdsp-chain`: `bpm` at the top level sets the tempo that synced parameters follow (they always ran at
  120 BPM). A synced parameter without it still plays at 120 and prints a warning.
- `sdsp-chain`: a parameter outside its range is clamped, as the warning always said; NaN and infinity are
  errors. The raw value used to reach the plugin (limiter `Ceiling = 1` peaked at +1 dBFS).
  **Changes the sound of existing mixes** that carried such a value.
- `sdsp-chain`: `gain_automate` points may come in any order; out of order they played as one held value.
  A track with both `gain_db` and `gain_automate` prints a note that the curve is the whole level.
  **Changes the sound of existing mixes** with unordered points.
- `sdsp-chain`: a `kubyz` track with a `preset` starts from the factory state, so it renders the same on every
  machine. Settings from the last edit in the plugin window (Tongue ST and others a preset does not write) used
  to leak in. Without a preset it still plays that last edit and prints a note.
  **Changes the sound of existing mixes** rendered where Kubyz had been edited.
- `sdsp-chain`: `morph` with Source 0 (Sidechain) and no sidechain, or with Source 1 (Captured), is an error, also
  where a ramp only passes through 1.
  It passed the voice through dry and reported success.
- `sdsp-chain verify`: a usage error or an unreadable file exits 3. It exited 1, which means UNDO.
- `sdsp-chain`: repeated notes on one key that touch or overlap all sound; the end of the first used to
  silence the second. **Changes the sound of existing mixes** with such notes.
- `sdsp-chain`: `vocal` gets its `sidechain`, so `Ext Key = 1` listens to it. The chain ignored the key and the
  de-esser followed the voice. **Changes the sound of existing mixes** that set both.
- `sdsp-chain`: a `piano` track whose pack cannot be read, has no regions or misses every sample is an error, and
  so is a `piano` track with no pack installed. All of these rendered silence and reported success. A pack that
  misses some samples prints a warning.
- `sdsp-chain`: a sample that is not a number or is infinite, in a track, a key, a stage's output or the mix, is an
  error that names the place. It was written to the file and reported as success.
- `sdsp-chain opt`: masking and level measure each part at the length of the mix, so reverb tails count and a part
  that ends early is no longer scored as clashing all the time.
- `sdsp-mash`: a setting written as an integer (`-12`) works; it was ignored. **Changes the sound of existing
  mixes** that carried one.
- `sdsp-tune`: `fix --apply` no longer rewrites the edited note list, `edit N=+0.5` keeps the fraction, and the last
  samples of a take are no longer replaced with silence.
- Plugins: every window reports an edit to the host as gesture begin, value, end, instruments included. A value
  outside a parameter's range is never sent to the host. In Wave and Kubyz, saving under the loaded preset's name
  updates it.
- Plugins: one NaN or infinite input sample no longer silences or disables Formant, Space, Pitch (Track), Tune,
  Harmonic or Denoise until the plugin is reactivated.
- NAM: a `.nam` file with an unsupported layer shape is refused at load instead of crashing the host.
- Audio2MIDI: looping no longer grows memory without limit, Clear during an analysis sticks, and the recording after
  a Clear keeps its beginning.
- Installers: Windows and Linux carry the agent tools (`sdsp-bus`, `sdsp-chain`, the skills) and register the MCP
  gateway in the agent apps they find, as the macOS one does. The Linux `install.sh --uninstall` takes them out.
- Windows: the plugins, `sdsp-bus` and `sdsp-chain` keep the bus, presets and logs in one folder, the user profile,
  when `HOME` is not set. The gateway could not hear the plugins there.
- `sdsp-bus setup`: a config it edits keeps its permissions. Up to 0.21.2 `~/.claude.json` came out readable by every
  account of the computer (0600 became 0644). **If you installed the agent tools before, run
  `chmod 600 ~/.claude.json`.** A config it cannot read is left alone, and a symlinked one stays a symlink.
- Piano: a "Get piano" button in the window downloads a sample pack.
- Every plugin window shows the release version and checks for an update when clicked, never by itself.
- Installers, the piano pack scripts and `sdsp-bus setup` each send one anonymous count. What is sent and how to turn
  it off: "What we count" in INSTALL.md.
