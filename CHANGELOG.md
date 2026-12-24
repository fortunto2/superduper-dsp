# Changelog

Newest first. A line marked **changes the sound of existing mixes** means that the same TOML renders
differently than before.

## Unreleased

- `sdsp-chain`, `sdsp-mash`: a stage gets its settings before it is activated. LinEq plays its curve (it
  rendered flat), a compressor with its own Lookahead, Ceiling or OS stays aligned, smoothed knobs start at
  their value instead of gliding from the default, Piano plays the asked pack from the first note.
  **Changes the sound of existing mixes.**
- `sdsp-chain`: automating LinEq, or a parameter that moves a plugin's latency, is an error.
- `sdsp-chain`: an unknown or misplaced key in the TOML is an error that names it (it was ignored). `[[stage]]`
  next to `[[track]]`, and `notes`, `preset`, `params`, `automate` or `duration_s` on a WAV track, are errors too.
- `sdsp-chain`: `preset = <index>` works on an effect stage. `params = { Preset = N }` there never recalled
  anything and is now an error that says so.
