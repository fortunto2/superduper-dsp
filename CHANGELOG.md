# Changelog

Newest first. A line marked **changes the sound of existing mixes** means that the same TOML renders
differently than before.

## 0.24.0 (2027-01-01)

- Chorus hisses less. A delay between two samples was read on the wrong side
  of the sample: the noise above 15.5 kHz goes from −66 to −117 dB on our
  test tone (the source has −113). Delay, Harmonic, Reverb and Compressor's
  lookahead read the same way. **Changes the sound of existing mixes**
- The filter that removes a constant offset cuts at 38 Hz at every rate above
  48 kHz. At 192 kHz it cut at 153 Hz and took 8.7 dB from a 60 Hz bass, now
  1.5 dB. Chorus, Delay, Granular, Kubyz, NAM, Reverb, Supermass and Wind.
  In Granular it sits in the feedback only.
  Nothing moves at 48 kHz and below.
  **Changes the sound of existing mixes** above 48 kHz.
- Stretch: only Freeze ends a frozen loop. Raising Length or Window past the
  recording used to drop the take and record over it. Now Length loops all
  there is, and Window plays as the largest size that fits. The loop no longer
  reads past its own end.
  **Changes the sound of existing mixes** that do this.
- Stretch: changing Window hands over from the old size to the new one
  without a gap. A larger one is reached one size per frame and can repeat
  the last hit on the way. At full Tonal the level still dips for a moment.
  **Changes the sound of existing mixes** that automate Window.
- EQ: a moving Output is the same left and right. In stereo the right channel
  used to start where the left had ended, and the knob arrived twice as fast,
  with a small jump at every block. **Changes the sound of existing mixes** that
  automate Output.
- `sdsp-mash`: a stretched stem no longer fades in twice. The stretch added a
  23 ms fade under the 22 ms one that every stem gets against clicks. And
  its search no longer moves a hit that follows digital silence 12 ms late.
  **Changes the sound of existing mixes** when you render again.
- SFZ packs written in Latin-1 load. One é or © in that encoding, in a
  comment or a sample name, stopped the whole pack.
- A WAV with a tag after the audio loads. A damaged sample file that claims
  billions of frames no longer takes the DAW down with it.
- `sdsp-runner` refuses `--block 0` and an empty WAV. `soundtrack` reports a
  MIDI file that is cut short; it crashed before.
- The macOS installer's anonymous count now says which agent apps got the
  MCP server, as the Windows and Linux ones do. The server itself was
  registered before too; only the count was lost.

## 0.23.0 (2026-12-28)

- `sdsp-chain opt` and `check --ref` compare a mono file and a stereo file
  as they play back on two speakers. With a mono loudness reference, our
  test mix came out 3 LU louder than in v0.22.0. Recreate mono JSON profiles
  without `lufs_as_stereo` using `sdsp-chain check song.wav --json`.
  **Changes the sound of existing mixes** when you run the optimiser again.
- Double and Vocoder now start from the current settings when you seek.
  A bypass fade interrupted by a seek used to carry into the next passage.
  **Changes the sound of existing mixes** at that transition.
- All 37 plugins keep edits in order per knob. Other knobs can go first.
  Quick clicks on one knob join into one move and keep only the last value;
  a drag keeps its steps. A full queue can skip drag steps. Presets, A/B
  switches and agent edits signal the start and end of a move. Loading
  clears pending edits. Drum and Audio2MIDI send notes first. Automatic pad
  and sample changes no longer start a recording gesture.
- REAPER’s Touch mode returns to the old line about 200 ms after release.
  v0.22.0 held the last value. You hear edits immediately. The DAW gets the
  first value at least 50 ms after the start signal (Begin). Later values
  can follow immediately. REAPER 7.80 on macOS recorded 438 of 440 Touch
  and Latch edits (EQ, Drum, Wave, 512–4096 samples). REAPER’s clock had
  stopped for the other two. Other DAWs are untested.
- LinEQ used 1.69% of the time available per block, down from 13.99%.
  NAM with its built-in amp went from 3.06% to 2.66%, Wind from 2.29% to
  2.12%. These are medians on an Apple M5 at 48 kHz with a 64-sample buffer.
- Stretch spreads the work across blocks without adding latency. In a minute
  with Glacier, 87 blocks missed the 1.33 ms deadline before and none after.
  The first wet block and moving several controls together still cost more.
  Pitch tracking skips silent windows, including an unused sidechain in Tune.
- `sdsp-chain clash kick.wav bass.wav chords.wav` ranks overlapping tracks
  by song score and gives a listening window, band and frame percentage for
  each. It reads the exported levels and leaves the files untouched.
- `sdsp-chain check --json` adds `band_rms_db`, the level of each band in the
  selected seconds. The older `bands_db` only shows balance: when hiss fell
  7.66 dB in a pause it read 0 in both files.
- Both `sdsp-chain` and `sdsp-bus` accept `--version`. The updated agent
  skills and [first mix guide](docs/first-mix-with-an-agent.md) cover
  loudness matching and finding overlap without a DAW.
- `sdsp-mash` and `vocal-inspect` include true peaks at the end of a file.
  The last two samples of one test moved the reading from −0.9 to +1.1 dBTP.

## 0.22.0 (2026-12-26)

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
  seek. Freeze keeps the loop only after the full Length, and at least two
  windows, has been recorded. Non-finite input becomes silence.
  **Changes the sound of existing mixes**
- NAM adds the first stack's output before the next projection and reads the
  final scale from the capture. Three Fender captures gained 3.60–4.73 LU
  on a pluck. Peaks can rise too. WaveNet and LSTM start with a history
  of silence. The wet path removes the settled offset.
  **Changes the sound of existing mixes**
- NAM recalls Warm Tube for missing or unsupported captures, including
  models requiring external conditioning. It keeps failed paths for retry.
  A missing model_path field still allows the library default on activation,
  also after the project is saved again before the plugin starts.
  An explicit null selects Warm Tube even during playback. A capture with
  non-finite output after warm-up is refused. Restoring the same
  loaded capture with unchanged size and modification time preserves its
  history. **Changes the sound of existing mixes**
- Factory recalls and recipes using the presets below can get louder or
  quieter. Louder patches can raise peaks. On one phrase the Sampler 6 to 7
  jump fell from 16.1 to 1.6 LU and the Wave 11 to 12 drop from 11.7 to
  1.7 LU. **Changes the sound of existing mixes**

Parameter defaults, Mix settings and preset zero stay as released.
To restore a preset's previous sound, set its listed control to the old
value after recalling it. Values are in dB.
For raised levels the last columns give the highest sample and true peaks
on the test material. Effects used drums, a melody and speech-like noise
at −14 LUFS. Instruments used C4 and C2 at velocity 100 and four-note
chords at velocity 127. Other inputs can peak higher.

| Plugin | # | Preset | Control | Old | New | Peak dBFS | Peak dBTP |
|---|---:|---|---|---:|---:|---:|---:|
| Compressor | 4 | Bass Tame | Makeup | 2.5 | 4.4 | -1.10 | -1.10 |
| Compressor | 7 | NY Parallel | Makeup | 8 | 15 | -4.67 | -4.55 |
| Formant | 1 | Vowel A (open) | Output | 0 | 3.6 | -1.23 | -1.23 |
| Formant | 2 | Vowel E | Output | 0 | 3 | -1.66 | -1.62 |
| Formant | 3 | Vowel I (closed) | Output | 0 | 2.6 | -1.29 | -1.24 |
| Formant | 4 | Vowel O | Output | 0 | 4 | -1.72 | -1.72 |
| Formant | 5 | Vowel U (dark) | Output | 0 | 3 | -1.28 | -1.28 |
| Formant | 6 | Bashkir Kubyz | Output | 0 | 2.85 | -1.10 | -1.09 |
| Formant | 7 | Voice → Kubyz | Output | 0 | 4.2 | -1.55 | -1.46 |
| Formant | 8 | Voice Colour | Output | 0 | 3 | -2.05 | -2.05 |
| Formant | 9 | Talking Drone | Output | 0 | 4 | -1.79 | -1.77 |
| Formant | 10 | Wah in Time | Output | 0 | 4.5 | -1.37 | -1.32 |
| Formant | 11 | Wide Mouth | Output | 0 | 3.4 | -1.21 | -1.20 |
| Formant | 12 | Growl | Output | -2 | 4 | -2.40 | -2.39 |
| Granular | 2 | Voice Cloud | Output | 0 | 7.9 | -1.86 | -1.84 |
| Granular | 3 | Shimmer +12 | Output | 0 | 4.7 | -3.34 | -3.31 |
| Granular | 4 | Sub Drone −12 | Output | 0 | 7 | -2.71 | -2.68 |
| Granular | 5 | Pointillist | Output | 0 | 4.7 | -1.24 | -1.24 |
| Granular | 6 | Grid Stutter | Output | 0 | 5.8 | -1.57 | -1.16 |
| Granular | 7 | Reverse Wash | Output | 0 | 7.5 | -3.63 | -3.63 |
| Granular | 8 | Smear | Output | 0 | 8.6 | -2.13 | -2.12 |
| Granular | 9 | Texture Bloom | Output | -3 | 7.9 | -1.64 | -1.60 |
| Sampler | 1 | One-Shot | Output | -3 | -5 | — | — |
| Sampler | 2 | 808 Long | Output | -2 | -7 | — | — |
| Sampler | 3 | Tight Chop | Output | -3 | -3.2 | — | — |
| Sampler | 6 | Vinyl Stab | Output | -3 | 6 | -0.62 | -0.61 |
| Sampler | 7 | Sub Bass | Output | -3 | -8.5 | — | — |
| Wave | 9 | Reese Bass | Output | -8 | 1 | -6.53 | -6.53 |
| Wave | 12 | Fat Saw Lead | Output | -8 | 2 | -5.18 | -5.18 |
| Wave | 14 | Aulos (Odyssey) | Output | -8 | 0 | -5.33 | -5.33 |
| Wind | 3 | Wind Pad | Output | -2 | -6.5 | — | — |
| Wind | 4 | Wind (Howl) | Output | -3 | -10 | — | — |
| Wind | 5 | Air Enhancer | Output | -2 | 0 | -32.81 | -32.73 |
| Wind | 6 | Howling Gale | Output | -4 | -11 | — | — |
| Ambient | 6 | Solo Drone | Output | -10 | -16 | — | — |
| Drum | 2 | Boom Bap | Master | -2 | -4.5 | — | — |
| Drum | 5 | Joy Division | Master | -2 | -4 | — | — |
| Drum | 6 | Boards of Canada | Master | -4 | -4.5 | — | — |

- NAM reads the capture rate at the file root for its warning. Playback
  still runs at the host rate. Library scans skip warm-up. Choosing a
  capture can pause the window while it warms up.
- Spectrum and the sdsp-chain render report gate long pauses correctly.
  A 20-second gap had put the reading 3.08 LU high. Under 400 ms there is
  no complete gate for integrated loudness. These meters report −100 LUFS.
  The check command uses overlapping short-term windows. Both check and
  opt count mono once. Optimising against a mono reference can change the
  resulting mix. **Changes the sound of existing mixes**
- Compressor and Limiter show reductions past the end of the bar. The
  reading decays from the transient at the same rate at different host
  block sizes. Limiter counts one channel for mono loudness.
- Bypass switches fade between the effect and the dry signal over 48 samples
  (1 ms at 48 kHz) in both directions. Before, 30 plugins could click with
  raised gain. Plugins with latency fade against the input delayed by the
  same amount. **Changes the sound of existing mixes**
- Seek, stop and render start clear old sound in 20 plugins that went on
  playing: Granular for 1.2 s, Tune with a peak of +2.1 dBFS, instruments
  with a held note. Finished loops, frozen takes, Looper tracks and the
  player's controller settings in Piano stay.
  **Changes the sound of existing mixes**
- A bypassed instrument other than Ambient goes on playing silently, so
  notes are in place on return. With four held notes one core spends 0.19 %
  on a bypassed Piano (0.03 % before) and 1.71 % on Wave (0.01 % before).
- NAM: an old session opened over another amp gets the library model it was
  saved with. **Changes the sound of existing mixes**
- Mash keeps the last partial block and lines up stages by their reported
  delay. **Changes the sound of existing mixes**
- Sampler never replaces a missing file with a neighbour: the slot is marked
  missing and the old sound stays until the next pick or project load. Next
  pressed twice while a file decodes moves two files on.
- LinEQ no longer allocates on the audio thread while its controls move.
- `sdsp-chain check` prints the true peak in dBTP beside the sample peak. With
  `--json` it returns the reference comparison and the bars as well.
- `sdsp-chain` publishes track names, so `bus_list` shows them during a render.
- Soundtrack finds `sdsp-chain` on Windows when HOME is not set.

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
