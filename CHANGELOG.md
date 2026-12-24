# Changelog

Newest first. A line marked **changes the sound of existing mixes** means that the same TOML renders
differently than before.

## Unreleased

- `sdsp-chain`, `sdsp-mash`: a stage gets its settings before it is activated. LinEq plays its curve (it
  rendered flat), a compressor with its own Lookahead, Ceiling or OS stays aligned, smoothed knobs start at
  their value instead of gliding from the default, Piano plays the asked pack from the first note.
  **Changes the sound of existing mixes.**
- `sdsp-chain`: automating LinEq, or a parameter that moves a plugin's latency, is an error.
