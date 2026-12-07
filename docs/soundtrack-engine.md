# Soundtrack engine: one renderer, everywhere

Decided 7 Dec 2026 (Rustam, through the Studio and Life2Film sessions).

## What is decided

- **We always render with our own engine.** REAPER never renders. It is only an exchange
  format: `soundtrack rpp export` writes tracks, notes, FX with params, sidechains,
  envelopes and regions. REAPER opens and edits the project, and `rpp import` brings it back.
  Ready when: export → open in REAPER → save unchanged → import gives the same document.
- **The core is pure Rust and goes to iOS (Swift via uniffi/XCFramework), the web
  (wasm32 + AudioWorklet) and the desktop.** That means:
  - offline;
  - deterministic by seed;
  - no plugin loading and no filesystem in the render path.
- **Third-party plugins are a desktop extra.** Our host loads them: clack-host for CLAP,
  then VST3. A style for mobile or web may name only our engines. Loading a style checks
  this (`portable = true` refuses a foreign plugin).
- **Instruments and effects come in through cargo features**, so an app links only what its
  styles use, not all 11.8 MB of sdsp-chain.

## How it is built: the existing single-core rule, finished

`ARCHITECTURE.md` already says: DSP lives in `synth-core`, a plugin crate is a thin
adapter. The voices and blocks are there (PadVoice, wave_osc, drum_voices, kubyz,
supermass, dsp_blocks). Still in each plugin crate:
- the **engine**: how a param set and note events become audio — param ids and ranges,
  presets, voice allocation, the stage order inside the plugin.

That is the part a second renderer would have to copy, so it moves too.

1. **`synth-core::engine`**: one trait for every instrument and effect.
   - `params() -> &[ParamDef]`, `presets()`;
   - `set(id, value)`, `note(on/off)`;
   - `process(in, sidechain, out)` per block;
   - `latency()`.

   Same ids and units as the CLAP params, so a song.toml, a style and a saved REAPER
   FX chain mean the same thing on every target.
2. **Plugins become adapters over the trait**: CLAP plumbing plus GUI, nothing else. One
   plugin at a time, by the ARCHITECTURE extraction pattern.

   Gate per plugin: its sdsp-chain render is unchanged. Measure it as a null test against the
   render from before the move, residual under −90 dBFS.
3. **`sdsp-render`** (library, features per engine): the chain document → audio, in
   process. sdsp-chain becomes a CLI over it; foreign `.clap`/VST3 stages are a desktop
   feature of the CLI only.
4. **soundtrack `render`** calls `sdsp-render` directly (no subprocess). The same call is the
   uniffi/wasm surface: `render(arrangement, style, seed) -> PCM`.

## Order

The Life2Film style is the first style to pass. Move these engines first:
1. wave, pad, drum, kubyz, piano;
2. reverb, delay, filter, saturator, compressor, limiter, space.

Piano needs a sample source that is not the filesystem: bundled bytes or a host
callback. The sampler waits for the same.
