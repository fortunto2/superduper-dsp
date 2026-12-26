//! SuperDuper DSP SDK — utilities for writing DSP effects.
//!
//! Every user effect crate depends on this and exposes a `process` C-ABI symbol.
//! Parameters declared via `params!` macro are read by the daemon through stable
//! ABI export functions injected by `setup!()`.
//!
//! # Minimal example
//!
//! ```ignore
//! use superduper_dsp_sdk::*;
//!
//! setup!();
//!
//! params! {
//!     DRIVE = param(0.0, 1.0).default(0.5).unit("x"),
//!     TONE  = param(-1.0, 1.0).default(0.0),
//! }
//!
//! #[no_mangle]
//! pub extern "C" fn process(
//!     input: *const f32,
//!     output: *mut f32,
//!     channel_count: u32,
//!     frame_count: u32,
//!     params: *const f32,
//! ) {
//!     let drive = unsafe { *params.add(DRIVE) };
//!     let tone = unsafe { *params.add(TONE) };
//!
//!     for ch in 0..channel_count as usize {
//!         for i in 0..frame_count as usize {
//!             let idx = ch * frame_count as usize + i;
//!             let x = unsafe { *input.add(idx) };
//!             unsafe { *output.add(idx) = (x * (1.0 + drive * 4.0)).tanh() };
//!         }
//!     }
//! }
//! ```

// NOTE: SDK is `std` for now — `f32::exp/tanh/powf` come from `std`. If we ever
// need true `no_std` for embedded targets, pull in `libm` and swap method calls
// for `libm::expf`/`libm::tanhf`. For now, every effect is a normal cdylib that
// already links std, so #![no_std] would buy us nothing.

/// The user's home folder: `HOME`, else `USERPROFILE` (Windows sets no `HOME`), else the temp
/// folder. Never relative: a relative bus path put every plugin and `sdsp-bus` in a different file.
pub fn home_dir() -> std::path::PathBuf {
    home_from(std::env::var_os("HOME"), std::env::var_os("USERPROFILE"))
}

fn home_from(home: Option<std::ffi::OsString>, profile: Option<std::ffi::OsString>) -> std::path::PathBuf {
    [home, profile].into_iter().flatten().map(std::path::PathBuf::from).find(|h| h.is_absolute()).unwrap_or_else(std::env::temp_dir)
}

#[cfg(test)]
#[test]
fn home_falls_back_to_the_windows_profile() {
    let (h, p) = (std::env::temp_dir().join("h"), std::env::temp_dir().join("p"));
    let os = |p: &std::path::Path| Some(p.as_os_str().to_owned());
    assert_eq!(home_from(os(&h), os(&p)), h);
    assert_eq!(home_from(None, os(&p)), p);
    assert_eq!(home_from(Some("".into()), os(&p)), p);
    assert_eq!(home_from(Some("rel".into()), os(&p)), p);
    assert_eq!(home_from(None, None), std::env::temp_dir());
}

pub mod dsp;
pub mod build_meta;
pub mod bus; // shared-memory bus: every instance publishes level + spectrum (+ key); anyone reads
pub mod bus_frames; // the bus spectrum on the song timeline, for keys that must hold in an offline render
pub mod clap_helpers;
pub mod gestures;
pub mod denormals;
pub mod fetch; // the only network door, and only behind a click
pub mod preset_load;
pub mod log;

/// Stamp out the standard `Preset` struct + `from_overrides` const
/// constructor used by ~12 effect plugins. Before this macro every
/// such plugin had its own copy of the same ~25 lines:
///
/// ```ignore
/// pub struct Preset { pub name: &'static str, pub values: [f32; N] }
/// impl Preset { const fn from_overrides(...) -> Self { ... } }
/// ```
///
/// Plugins with a custom preset shape (Kubyz uses `KubyzPreset` with
/// harmonic + formant fields, Wave's preset carries two `WaveFormula`
/// function pointers) keep their hand-written code and don't invoke
/// this macro.
///
/// Usage at the top of each plugin's `presets.rs`:
///
/// ```ignore
/// use crate::PARAMS;
/// superduper_dsp_sdk::define_preset!(PARAMS);
///
/// pub static PRESETS: &[Preset] = &[
///     Preset::from_overrides("Init", &[]),
///     Preset::from_overrides("Crunch", &[(P_DRIVE, 0.8), (P_TONE, 0.3)]),
/// ];
/// ```
#[macro_export]
macro_rules! define_preset {
    ($params:expr) => {
        /// Sparse preset = a name + a full [f32; PARAMS.len()] value
        /// vector. Built from a list of `(param_index, value)` pairs;
        /// unspecified slots fall back to the table default. Typo-proof
        /// vs hand-writing a full array per preset.
        #[derive(Clone, Copy)]
        pub struct Preset {
            pub name: &'static str,
            pub values: [f32; $params.len()],
        }
        impl Preset {
            #[allow(dead_code)]
            pub const fn from_overrides(
                name: &'static str,
                overrides: &[(usize, f32)],
            ) -> Self {
                let mut values = [0.0_f32; $params.len()];
                let mut i = 0;
                while i < $params.len() {
                    values[i] = $params[i].default as f32;
                    i += 1;
                }
                i = 0;
                while i < overrides.len() {
                    values[overrides[i].0] = overrides[i].1;
                    i += 1;
                }
                Self { name, values }
            }
        }
    };
}

/// Stamp out the standard `PluginStateImpl` block for a plugin whose
/// state is exactly "all CLAP params + the bypass flag" — i.e. it
/// doesn't carry any custom non-param data (no harmonic curves, no
/// drawn waveforms, no MIDI-learn map).
///
/// Before this macro every such plugin (~13 of them) copy-pasted the
/// same 15-line `impl PluginStateImpl for PluginMainThread<'_> { save,
/// load }` block. Call sites now collapse to:
///
/// ```ignore
/// superduper_dsp_sdk::simple_state_impl!(PluginMainThread<'_>);
/// ```
///
/// Plugins with custom state (Kubyz, Wave) keep their hand-rolled
/// JSON impl and just don't invoke the macro.
#[macro_export]
macro_rules! simple_state_impl {
    ($ty:ty $(, $loaded:path)?) => {
        impl ::clack_extensions::state::PluginStateImpl for $ty {
            fn save(
                &mut self,
                output: &mut ::clack_common::stream::OutputStream,
            ) -> Result<(), ::clack_plugin::prelude::PluginError> {
                let preset = self
                    .shared
                    .active_preset
                    .load(::std::sync::atomic::Ordering::Relaxed);
                // The bus key track rides along, so a keyed plugin (Soothe
                // ducking under the vocal) still knows its key on reopen.
                let key = self.shared.scope.key_track.lock().clone();
                $crate::clap_helpers::save_simple_state_keyed(
                    &self.shared.params,
                    self.shared.bypass.load(::std::sync::atomic::Ordering::Relaxed),
                    preset,
                    &key,
                    output,
                )
            }
            fn load(
                &mut self,
                input: &mut ::clack_common::stream::InputStream,
            ) -> Result<(), ::clack_plugin::prelude::PluginError> {
                let state = $crate::clap_helpers::read_simple_state(input)?;
                self.shared.dirty_params.restore(|| state.restore_params(&self.shared.params))
                    .map_err(::clack_plugin::prelude::PluginError::Message)?;
                *self.shared.scope.key_track.lock() = state.key_track;
                self.shared
                    .bypass
                    .store(state.bypass, ::std::sync::atomic::Ordering::Relaxed);
                self.shared
                    .active_preset
                    .store(state.active_preset, ::std::sync::atomic::Ordering::Relaxed);
                $( $loaded(&self.shared); )?
                // The values changed under the host: tell it (CLAP state contract).
                self.track_watch.rescan_param_values();
                Ok(())
            }
        }
    };
}

// ============================================================================
// ABI types for daemon ↔ dylib metadata exchange
// ============================================================================

/// Parameter metadata as exposed to the daemon through stable C ABI.
/// All string pointers are null-terminated C strings with `'static` lifetime
/// (owned by the dylib's static data).
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ParamMeta {
    pub name: *const u8,
    pub min: f32,
    pub max: f32,
    pub default: f32,
    /// Null pointer if no unit.
    pub unit: *const u8,
}

// Safety: ParamMeta is only ever read, and the strings it points to are static.
unsafe impl Sync for ParamMeta {}

// ============================================================================
// Builder used inside params! macro
// ============================================================================

pub struct ParamBuilder {
    pub min: f32,
    pub max: f32,
    pub default: f32,
    pub unit: Option<&'static str>,
}

impl ParamBuilder {
    pub const fn default(mut self, v: f32) -> Self {
        self.default = v;
        self
    }

    pub const fn unit(mut self, u: &'static str) -> Self {
        self.unit = Some(u);
        self
    }
}

/// Start a parameter declaration. Used inside `params! { ... }`.
pub const fn param(min: f32, max: f32) -> ParamBuilder {
    ParamBuilder {
        min,
        max,
        default: 0.0,
        unit: None,
    }
}

// ============================================================================
// Macros
// ============================================================================

/// Inject the stable ABI export functions that the daemon reads.
/// Call once at the top of your effect crate's `process.rs`.
#[macro_export]
macro_rules! setup {
    () => {
        #[no_mangle]
        pub extern "C" fn sdsp_protocol_version() -> u32 {
            1
        }

        #[no_mangle]
        pub extern "C" fn sdsp_param_count() -> u32 {
            __PARAM_METAS.len() as u32
        }

        #[no_mangle]
        pub extern "C" fn sdsp_param_meta(idx: u32) -> $crate::ParamMeta {
            if (idx as usize) < __PARAM_METAS.len() {
                __PARAM_METAS[idx as usize]
            } else {
                $crate::ParamMeta {
                    name: core::ptr::null(),
                    min: 0.0,
                    max: 0.0,
                    default: 0.0,
                    unit: core::ptr::null(),
                }
            }
        }
    };
}

/// Declare effect parameters with metadata.
///
/// Proc-macro form (M2) — emits:
/// - `pub const <NAME>: usize = <index>` for each param
/// - `pub const __PARAM_COUNT: usize = N`
/// - `static __PARAM_NAME_i: &[u8]` (null-terminated)
/// - `static __PARAM_UNIT_i: &[u8]` (null-terminated, empty if no unit)
/// - `static __PARAM_METAS: [ParamMeta; N]` (consumed by `setup!()`)
///
/// Usage:
/// ```ignore
/// params! {
///     GAIN  = param(-24.0, 24.0).default(0.0).unit("dB"),
///     DRIVE = param(0.0, 1.0).default(0.5),
/// }
/// ```
pub use superduper_dsp_sdk_macros::params;
