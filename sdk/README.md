# superduper-dsp-sdk

[![crates.io](https://img.shields.io/crates/v/superduper-dsp-sdk.svg)](https://crates.io/crates/superduper-dsp-sdk) [![docs.rs](https://img.shields.io/docsrs/superduper-dsp-sdk)](https://docs.rs/superduper-dsp-sdk)

**The plumbing every SuperDuper CLAP plugin shares, on top of [clack](https://github.com/prokopyl/clack).** 36 shipping plugins (reverbs, compressors, pitch, vocoder, synths) are built on it, so the boring parts are already debugged against REAPER, Bitwig and clap-validator:

- **Fixed parameter tables** (`ParamDef`): info, display text, text parsing and event application from one `const` slice.
- **Automation write and gestures**: GUI edits reach the host's automation lanes as value plus begin/end events.
- **State**: params and bypass round-trip through project save with versioned JSON.
- **Sidechain latch**: a silent-between-hits key never hands detection back to the main input.
- **The SuperDuper bus**: every instance publishes its spectrum to a shared memory-mapped file, so an agent (or another plugin) can hear the whole mix and set any parameter by name.
- **Build stamps**: `plugin_display_name!` and `version_string!` with [superduper-dsp-sdk-build](https://crates.io/crates/superduper-dsp-sdk-build).

Part of [SuperDuper DSP](https://github.com/fortunto2/superduper-dsp). MIT.
