# Changelog

Newest first. A line marked **changes the sound of existing mixes** means that the same TOML renders
differently than before.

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
