# superduper-dsp-sdk-build

[![crates.io](https://img.shields.io/crates/v/superduper-dsp-sdk-build.svg)](https://crates.io/crates/superduper-dsp-sdk-build) [![docs.rs](https://img.shields.io/docsrs/superduper-dsp-sdk-build)](https://docs.rs/superduper-dsp-sdk-build)

**Know which build the DAW actually loaded.** A one-line `build.rs` that stamps a build number and date into the compile, so `superduper_dsp_sdk::plugin_display_name!("My Reverb")` reads `My Reverb [b48213]` in the host's plugin list. No more guessing whether the rescan picked up your fix.

```rust
// build.rs
fn main() { superduper_dsp_sdk_build::emit_build_meta(); }
```

Emits `SDSP_BUILD_NUM`, `SDSP_BUILD_DATE` and `SDSP_BUILD_UNIX`. Part of [SuperDuper DSP](https://github.com/fortunto2/superduper-dsp). MIT.
