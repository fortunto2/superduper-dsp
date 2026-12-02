//! SuperDuper DSP — CLAP plugin.
//!
//! M0: Hello CLAP + one `Gain` parameter.
//! M1: Native dylib hot-reload via [`HotReloadSlot`] + file watcher.
//!     Signal flow: input → effect.process() (if loaded) → gain → output.
//!     A panicking effect aborts the host (extern "C" + panic = "abort"; see
//!     `hotreload` module docs) — the poison/passthrough path is not reached.
//!     In-plugin MCP server is opt-in: `SUPERDUPER_DSP_MCP=1`.

#![allow(clippy::missing_safety_doc)]

mod build_pipeline;
mod effect_catalog;
mod hotreload;
mod mcp_registry;
mod mcp_server;
mod watcher;

pub use hotreload::{HotReloadSlot, ProcessFn, SDSP_PROTOCOL_VERSION, SwapError};

use atomic_float::AtomicF32;
use clack_common::utils::ClapId;
use clack_extensions::audio_ports::{
    AudioPortFlags, AudioPortInfo, AudioPortInfoWriter, AudioPortType, PluginAudioPorts,
    PluginAudioPortsImpl,
};
use clack_extensions::params::{
    HostParams, ParamDisplayWriter, ParamInfo, ParamInfoFlags, ParamInfoWriter, ParamRescanFlags,
    PluginAudioProcessorParams, PluginMainThreadParams, PluginParams,
};
use clack_plugin::events::event_types::ParamValueEvent;
use clack_plugin::prelude::*;
use std::ffi::CStr;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use uuid::Uuid;

/// Debug log file (`~/.superduper-dsp/plugin.log`). Plain append-only, not
/// RT-safe — strictly for development. Stderr in a Dock-spawned plugin host
/// disappears, so unified `log stream` won't see our `tracing` output.
static LOG_FILE: std::sync::OnceLock<parking_lot::Mutex<Option<std::fs::File>>> =
    std::sync::OnceLock::new();

fn init_logging() {
    LOG_FILE.get_or_init(|| {
        let path = dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("/tmp"))
            .join(".superduper-dsp")
            .join("plugin.log");
        let _ = std::fs::create_dir_all(path.parent().unwrap());
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .ok();
        parking_lot::Mutex::new(file)
    });
    dbg_log(format_args!("=== plugin loaded ==="));
}

// Number of `dbg_log` calls so far. Tests use it to prove the audio-thread
// paths (`process`, `flush`, `apply_param_events`) never log. Per thread, so
// parallel tests that log from `PluginShared::new` don't count.
thread_local! {
    pub static LOG_CALLS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Takes a mutex and writes a file: main/worker threads only, never from
/// `process()` / `AudioProcessor::flush` / `apply_param_events`.
pub fn dbg_log(args: std::fmt::Arguments<'_>) {
    use std::io::Write;
    LOG_CALLS.with(|c| c.set(c.get() + 1));
    if let Some(slot) = LOG_FILE.get() {
        if let Some(file) = slot.lock().as_mut() {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0);
            let _ = writeln!(file, "[{}] {}", now, args);
        }
    }
}

/// Convenience: same call shape as `dlog!`, but writes to file.
macro_rules! dlog {
    ($($arg:tt)*) => { $crate::dbg_log(format_args!($($arg)*)) };
}

// Bumping the suffix on this id is how we force every CLAP host to evict
// its cached param layout for SuperDuper DSP. Hosts (REAPER included)
// remember per-(plugin_id, FX-slot) which param ids occupy which visible
// sliders. When we add params (Effect ▼, Reload, IS_HIDDEN slots), the
// host happily reports the new count + names but keeps routing UI
// gestures to whatever id sat there at first scan — completely
// undocumented. New id ⇒ new plugin in the host's eyes ⇒ clean state.
pub const PLUGIN_ID: &str = "co.superduperai.dsp.v4";
pub const PLUGIN_NAME: &str = "SuperDuper DSP";
pub const PLUGIN_VENDOR: &str = "SuperDuperAI";
pub const PLUGIN_VERSION: &str = "0.1.0";

pub const PARAM_GAIN_ID: u32 = 0;
pub const PARAM_GAIN_MIN_DB: f64 = -24.0;
pub const PARAM_GAIN_MAX_DB: f64 = 24.0;
pub const PARAM_GAIN_DEFAULT_DB: f64 = 0.0;

/// Maximum effect parameters supported. Effect IDs occupy 1..=MAX_EFFECT_PARAMS
/// (host Gain stays at id 0; Reload occupies MAX_EFFECT_PARAMS + 1).
pub const MAX_EFFECT_PARAMS: usize = 32;

/// "Reload effect dylib" toggle. Flipping this from 0 → 1 forces the plugin
/// to re-`slot.swap()` from the current `effect_dylib_path`, even if the file
/// mtime didn't change (e.g. when the watcher didn't fire). Useful for both
/// debug and when running without a working file watcher.
pub const PARAM_RELOAD_ID: u32 = (MAX_EFFECT_PARAMS as u32) + 1;

/// `Effect ▼` selector. Stepped CLAP param indexing into the on-disk
/// effect catalog. Crank it to load a different compiled effect on the fly.
pub const PARAM_EFFECT_SELECT_ID: u32 = (MAX_EFFECT_PARAMS as u32) + 2;

const fn gain_clap_id() -> ClapId {
    // 0 is a valid ClapId — the type only forbids `u32::MAX`.
    ClapId::new(PARAM_GAIN_ID)
}

const fn reload_clap_id() -> ClapId {
    ClapId::new(PARAM_RELOAD_ID)
}

const fn effect_select_clap_id() -> ClapId {
    ClapId::new(PARAM_EFFECT_SELECT_ID)
}

/// `id == 0` → host Gain, `id 1..=MAX_EFFECT_PARAMS` → effect-defined param.
/// Returns the effect param index (0-based) for ids in that range.
fn effect_param_index(id: ClapId) -> Option<usize> {
    let raw = id.get();
    if raw == 0 || raw > MAX_EFFECT_PARAMS as u32 {
        None
    } else {
        Some((raw - 1) as usize)
    }
}

// ============================================================================
// Plugin state — shared between threads (audio + main)
// ============================================================================

/// State shared between the audio thread and the main thread.
///
/// `AtomicF32` so the audio thread can read with `Relaxed` ordering while the
/// main thread updates it from CLAP `flush()` / `process()` events.
///
/// `slot` is the hot-reload slot for the user effect. Reads from audio thread,
/// writes from the file-watcher thread (worker).
pub struct PluginShared {
    pub gain_db: AtomicF32,
    pub bypass: AtomicBool,
    pub slot: Arc<HotReloadSlot>,
    pub instance_id: Uuid,
    pub effect_dylib_path: PathBuf,
    /// Per-effect parameter values, indexed by id-1 (id 0 is host Gain).
    /// Written by the host via `ParamValueEvent`, read by the audio thread
    /// via snapshot into a stack array each `process()` call.
    pub effect_params: [AtomicF32; MAX_EFFECT_PARAMS],
    /// Set when a CLAP Reload event arrives; the main thread observes it and
    /// re-`slot.swap()`s from `effect_dylib_path`. Clear-on-handle.
    pub reload_requested: AtomicBool,
    /// On-disk catalog of compiled effects (Effect ▼ dropdown).
    pub catalog: arc_swap::ArcSwap<Vec<effect_catalog::CatalogEntry>>,
    /// Current selected index into `catalog`. -1 = "use whatever effect.dylib
    /// already lives in the instance dir" (the legacy behaviour).
    pub effect_select_index: std::sync::atomic::AtomicI32,
    /// Set when a new `Effect ▼` value arrives. Main thread drains it and
    /// switches to the catalog entry at that index.
    pub effect_load_pending: std::sync::atomic::AtomicI32,
    /// Debug counters: number of times the audio thread entered `process()`
    /// and number of ParamValueEvents we observed. Logged periodically so we
    /// can see in REAPER's stderr whether events ever arrive.
    pub process_calls: AtomicU64,
    pub events_seen: AtomicU64,
    /// File watcher RAII guard, populated lazily by `ensure_watcher()` on the
    /// first `activate()` call. Dropped when PluginShared is dropped → watcher
    /// thread exits.
    _watcher: parking_lot::Mutex<Option<watcher::WatcherHandle>>,
}

impl PluginShared {
    pub fn new() -> Self {
        let instance_id = Uuid::new_v4();
        let slot = Arc::new(HotReloadSlot::new());

        // Per-instance directory: ~/.superduper-dsp/instances/<uuid>/effect.dylib
        let instance_dir = dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("/tmp"))
            .join(".superduper-dsp")
            .join("instances")
            .join(instance_id.to_string());

        // Best-effort: create the directory. If it fails we still start; watcher
        // just won't see anything until it exists.
        let _ = std::fs::create_dir_all(&instance_dir);

        let effect_dylib_path = instance_dir.join("effect.dylib");

        // Eager-load logic: by the time REAPER calls our get_info() in the
        // initial scan, `slot.meta()` MUST be non-empty if we want the host
        // to cache real param names in slots 1..N. Otherwise REAPER caches
        // "all slots IS_HIDDEN" forever and switching effects later won't
        // surface their params in the FX panel. So:
        //
        // 1. If there's already a dylib at the per-instance path (session
        //    restore, manual cp), load it.
        // 2. Otherwise grab the first effect in the catalog and install it
        //    as the default. This gives REAPER something real to scan.
        let initial = if effect_dylib_path.exists() {
            Some(effect_dylib_path.clone())
        } else {
            let catalog = effect_catalog::scan();
            catalog.first().map(|e| {
                let _ = std::fs::copy(&e.dylib, &effect_dylib_path);
                effect_dylib_path.clone()
            })
        };
        if let Some(path) = initial {
            match slot.swap(&path) {
                Ok(()) => dlog!("initial swap loaded {:?}", path),
                Err(e) => dlog!("initial swap of {:?} failed: {}", path, e),
            }
        }

        // NOTE: watcher init is still deferred to `ensure_watcher()` called
        // from `activate()`. `notify::recommended_watcher` can block briefly
        // while initialising FSEvents on macOS, and during CLAP plugin scan
        // that latency made REAPER's main thread unresponsive to subsequent
        // API calls. By deferring, scan stays cheap.
        let s = Self {
            gain_db: AtomicF32::new(PARAM_GAIN_DEFAULT_DB as f32),
            bypass: AtomicBool::new(false),
            slot,
            instance_id,
            effect_dylib_path,
            effect_params: std::array::from_fn(|_| AtomicF32::new(0.0)),
            reload_requested: AtomicBool::new(false),
            catalog: arc_swap::ArcSwap::from_pointee(effect_catalog::scan()),
            effect_select_index: std::sync::atomic::AtomicI32::new(-1),
            effect_load_pending: std::sync::atomic::AtomicI32::new(-1),
            process_calls: AtomicU64::new(0),
            events_seen: AtomicU64::new(0),
            _watcher: parking_lot::Mutex::new(None),
        };

        // Force a CLAP param rescan on the first main-thread tick so the host
        // re-asks count()/get_info() with the new layout (including the new
        // `Effect ▼` param at id 34). Without this, REAPER keeps the layout
        // it cached at the previous plugin version's first scan and sends UI
        // gestures to whatever param happened to be at that visual index —
        // which is why cranking `Effect ▼` was writing to the previously-
        // loaded effect's DRIVE knob.
        s.slot.rescan_needed.store(true, Ordering::Release);
        // Defaults now, not "when the audio thread wins a race": count() at
        // scan time clears rescan_needed before process() ever runs.
        sync_effect_param_defaults(&s);
        s
    }

    /// Lazy-init watcher on first audio activation. Idempotent.
    pub fn ensure_watcher(&self) {
        // Register as MCP primary now that we have a stable host-owned address
        // for this PluginShared. `new_shared` saw a stack-local copy that got
        // moved on return — registering its address there gave the registry
        // a dangling pointer.
        mcp_registry::register_first(self);

        let mut guard = self._watcher.lock();
        if guard.is_some() {
            return;
        }
        dlog!("ensure_watcher: starting notify watcher");

        // Catch any dylib that landed between `new_shared` and `activate()`.
        if self.effect_dylib_path.exists() && !self.slot.is_loaded() {
            match self.slot.swap(&self.effect_dylib_path) {
                Ok(()) => dlog!("activate-time swap loaded {:?}", self.effect_dylib_path),
                Err(e) => dlog!("activate-time swap failed: {}", e),
            }
        }

        match watcher::start(self.slot.clone(), self.effect_dylib_path.clone()) {
            Ok(handle) => {
                *guard = Some(handle);
                dlog!("watcher started");
            }
            Err(e) => dlog!("file watcher did not start ({}); hot-reload disabled", e),
        }
    }

    // ensure_mcp moved into the `mcp_registry` module which manages a
    // process-global server bound to the primary instance — see that module
    // for the safety rationale.

    #[inline]
    pub fn gain_linear(&self) -> f32 {
        let db = self.gain_db.load(Ordering::Relaxed);
        10f32.powf(db / 20.0)
    }
}

impl Default for PluginShared {
    fn default() -> Self {
        Self::new()
    }
}

impl<'a> clack_plugin::plugin::PluginShared<'a> for PluginShared {}

impl Drop for PluginShared {
    fn drop(&mut self) {
        // The MCP server holds a raw pointer to the primary instance.
        mcp_registry::unregister(self);
    }
}

// ============================================================================
// Main thread state
// ============================================================================

pub struct PluginMainThread<'a> {
    shared: &'a PluginShared,
    host: HostMainThreadHandle<'a>,
}

impl<'a> PluginMainThread<'a> {
    /// If a fresh swap landed since the last call, ask the host to refresh
    /// param info. We use `INFO` (not `ALL`) because the spec forbids `ALL`
    /// while the plugin is active — REAPER silently ignores active-state
    /// `ALL`. `INFO` covers name/module/range changes, which is what we
    /// actually need (count stays stable thanks to the IS_HIDDEN layout).
    fn maybe_rescan(&mut self) {
        if !self
            .shared
            .slot
            .rescan_needed
            .swap(false, Ordering::AcqRel)
        {
            return;
        }
        // A swap landed (watcher / Reload / new()): the new effect starts at
        // its declared defaults, synced here before the host re-reads VALUES.
        sync_effect_param_defaults(self.shared);
        let Some(host_params) = self.host.shared().get_extension::<HostParams>() else {
            return;
        };
        host_params.rescan(
            &mut self.host,
            ParamRescanFlags::INFO | ParamRescanFlags::TEXT | ParamRescanFlags::VALUES,
        );
        dlog!("requested host params.rescan(INFO|TEXT|VALUES)");
    }

    /// If the user changed the `Effect ▼` selector, install the matching
    /// dylib from the catalog into the live instance dir and swap.
    fn maybe_load_selected_effect(&mut self) {
        let pending = self.shared.effect_load_pending.swap(-1, Ordering::AcqRel);
        if pending < 0 {
            return;
        }
        // Refresh the catalog every time we honour a switch — picks up newly
        // compiled effects without requiring a plugin restart.
        let catalog = std::sync::Arc::new(effect_catalog::scan());
        self.shared.catalog.store(catalog.clone());
        let idx = pending as usize;
        let Some(entry) = catalog.get(idx) else {
            dlog!(
                "effect_select: index {} out of range (catalog len = {})",
                pending,
                catalog.len()
            );
            return;
        };

        let dest = &self.shared.effect_dylib_path;
        if let Some(parent) = dest.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Err(e) = build_pipeline::install_dylib(&entry.dylib, dest) {
            dlog!("effect_select: install {:?} failed: {}", entry.dylib, e);
            return;
        }
        self.shared
            .effect_select_index
            .store(pending, Ordering::Release);
        dlog!(
            "effect_select: switched to {} ({:?})",
            entry.name,
            entry.dylib
        );
        if let Err(e) = self.shared.slot.swap(dest) {
            dlog!("effect_select: explicit slot.swap failed: {}", e);
        }
        // The new effect must not run with the old effect's values.
        sync_effect_param_defaults(self.shared);
        // Two-step refresh: INFO rescan (always safe), AND request a
        // deactivate→reactivate cycle. REAPER won't refresh visible param
        // names from INFO alone — it keeps the labels it pulled at the
        // last activate(). request_restart forces it to deactivate the
        // plugin, re-query the full param layout (count + names + ranges),
        // and reactivate. There's a sub-100ms audio pause; acceptable for
        // a manual effect switch and far better than the UI lying about
        // which knob does what.
        if let Some(host_params) = self.host.shared().get_extension::<HostParams>() {
            host_params.rescan(
                &mut self.host,
                ParamRescanFlags::INFO | ParamRescanFlags::TEXT | ParamRescanFlags::VALUES,
            );
        }
        self.host.shared().request_restart();
        self.shared
            .slot
            .rescan_needed
            .store(false, Ordering::Release);
        dlog!("effect_select: rescan(INFO) + request_restart");
    }

    /// If the user toggled the Reload param since last check, force-swap the
    /// current effect dylib (mtime change not required). Lets the user
    /// recover when the file watcher didn't fire.
    fn maybe_reload(&mut self) {
        if !self
            .shared
            .reload_requested
            .swap(false, Ordering::AcqRel)
        {
            return;
        }
        let path = &self.shared.effect_dylib_path;
        if !path.exists() {
            dlog!("Reload pressed but {:?} doesn't exist; nothing to do", path);
            return;
        }
        match self.shared.slot.swap(path) {
            Ok(()) => dlog!("manual reload swap OK from {:?}", path),
            Err(e) => dlog!("manual reload swap failed: {}", e),
        }
    }
}

impl<'a> clack_plugin::plugin::PluginMainThread<'a, PluginShared> for PluginMainThread<'a> {
    fn on_main_thread(&mut self) {
        // Audio thread asked us (via host.request_callback) to do main-thread
        // work — namely: pending reload swap or param rescan.
        self.maybe_load_selected_effect();
        self.maybe_reload();
        self.maybe_rescan();
    }
}

// ============================================================================
// Audio processor state
// ============================================================================

/// Channels per port the effect is called with in one planar block.
const SCRATCH_CHANNELS: usize = 2;

pub struct PluginAudioProcessor<'a> {
    shared: &'a PluginShared,
    host: HostAudioProcessorHandle<'a>,
    /// Planar effect input/output, `SCRATCH_CHANNELS * max_frames`, sized in
    /// activate() so process() never allocates.
    scratch_in: Box<[f32]>,
    scratch_out: Box<[f32]>,
}

/// Apply param_value events to `shared`. Routes by `param_id`:
/// - id 0 → host Gain (`gain_db`)
/// - id 1..=MAX_EFFECT_PARAMS → effect param at index `id - 1`
///
/// Used by both the audio processor (process + flush) and the main thread (flush).
/// Runs on the audio thread: no logging, no locks (`dbg_log` takes a mutex and
/// writes a file).
fn apply_param_events(shared: &PluginShared, events: &InputEvents) {
    for event in events {
        let Some(pv) = event.as_event::<ParamValueEvent>() else {
            continue;
        };
        let Some(id) = pv.param_id() else { continue };
        let value = pv.value() as f32;
        if id == gain_clap_id() {
            shared.gain_db.store(value, Ordering::Relaxed);
            shared.events_seen.fetch_add(1, Ordering::Relaxed);
        } else if id == reload_clap_id() {
            // Treat any non-zero value as "user pressed the button".
            // Main thread will pick up the flag and call slot.swap().
            if value > 0.5 {
                shared.reload_requested.store(true, Ordering::Release);
            }
        } else if id == effect_select_clap_id() {
            let idx = value.round() as i32;
            shared.effect_load_pending.store(idx, Ordering::Release);
        } else if let Some(idx) = effect_param_index(id) {
            shared.effect_params[idx].store(value, Ordering::Relaxed);
        }
    }
}

/// Reset every effect param atomic to the loaded effect's declared default.
/// Main thread only, right after a swap lands (never from `process()`: it
/// clones and may drop the last `Arc<EffectMeta>`). Slots past the effect's
/// param count go to 0.
fn sync_effect_param_defaults(shared: &PluginShared) {
    let meta = shared.slot.meta();
    for (idx, atom) in shared.effect_params.iter().enumerate() {
        let v = meta.params.get(idx).map_or(0.0, |p| p.default);
        atom.store(v, Ordering::Relaxed);
    }
}

impl<'a> clack_plugin::plugin::PluginAudioProcessor<'a, PluginShared, PluginMainThread<'a>>
    for PluginAudioProcessor<'a>
{
    fn activate(
        host: HostAudioProcessorHandle<'a>,
        _main_thread: &mut PluginMainThread<'a>,
        shared: &'a PluginShared,
        audio_config: PluginAudioConfiguration,
    ) -> Result<Self, PluginError> {
        // Lazy-start the file watcher now that the plugin is actually being
        // used (not just scanned). Idempotent. We don't do this in
        // `new_shared` because notify init can block briefly and would stall
        // REAPER's CLAP scan path.
        shared.ensure_watcher();
        let frames = (audio_config.max_frames_count as usize).max(1);
        let scratch = SCRATCH_CHANNELS * frames;
        Ok(Self {
            shared,
            host,
            scratch_in: vec![0.0; scratch].into_boxed_slice(),
            scratch_out: vec![0.0; scratch].into_boxed_slice(),
        })
    }

    fn process(
        &mut self,
        _process: Process,
        mut audio: Audio,
        events: Events,
    ) -> Result<ProcessStatus, PluginError> {
        // Effect-param defaults are synced on the main thread at swap time
        // (`sync_effect_param_defaults`); the audio thread only reads atomics.
        // Counter only; no logging here (dbg_log locks a mutex + writes a file).
        self.shared.process_calls.fetch_add(1, Ordering::Relaxed);
        apply_param_events(self.shared, events.input);

        // If a Reload / Effect-select / watcher swap is pending, poke the
        // host to schedule on_main_thread() ASAP. We can't do dlopen on the
        // audio thread.
        if self.shared.reload_requested.load(Ordering::Acquire)
            || self.shared.slot.rescan_needed.load(Ordering::Acquire)
            || self.shared.effect_load_pending.load(Ordering::Acquire) >= 0
        {
            self.host.shared().request_callback();
        }

        if self.shared.bypass.load(Ordering::Relaxed) {
            for mut port_pair in &mut audio {
                if let Some(channel_pairs) = port_pair.channels()?.into_f32() {
                    for channel_pair in channel_pairs {
                        if let ChannelPair::InputOutput(input, output) = channel_pair {
                            for (i, o) in input.iter().zip(output) {
                                *o = *i;
                            }
                        }
                    }
                }
            }
            return Ok(ProcessStatus::Continue);
        }

        let gain = self.shared.gain_linear();
        let slot = &*self.shared.slot;

        // Atomic snapshot of effect params into a stack array. Audio thread
        // sees a coherent set within this block — no half-old/half-new reads
        // mid-callback while automation crank-races us.
        let mut params_snap = [0.0_f32; MAX_EFFECT_PARAMS];
        for (i, atom) in self.shared.effect_params.iter().enumerate() {
            params_snap[i] = atom.load(Ordering::Relaxed);
        }
        let params_ptr = params_snap.as_ptr();

        // The effect ABI is planar `channel_count * frame_count`, one call per
        // port so a stateful effect sees L and R together (not L then R
        // through the same state). Input is gathered into a scratch buffer
        // allocated in activate(), which also makes in-place buffers work.
        let max = self.scratch_out.len() / SCRATCH_CHANNELS;
        for mut port_pair in &mut audio {
            let Some(mut chans) = port_pair.channels()?.into_f32() else {
                continue;
            };
            let count = chans.channel_pair_count();
            let nch = count.min(SCRATCH_CHANNELS);
            let total = chans.frames_count() as usize;
            let mut start = 0;
            while start < total && max > 0 {
                let len = (total - start).min(max);
                for ch in 0..nch {
                    let dst = &mut self.scratch_in[ch * len..(ch + 1) * len];
                    let src = match chans.channel_pair(ch) {
                        Some(ChannelPair::InputOutput(i, _)) | Some(ChannelPair::InputOnly(i)) => {
                            i.get(start..start + len)
                        }
                        Some(ChannelPair::InPlace(b)) => b.get(start..start + len),
                        _ => None,
                    };
                    match src {
                        Some(src) => dst.copy_from_slice(src),
                        None => dst.fill(0.0),
                    }
                }
                let effect_ran = unsafe {
                    slot.call(
                        self.scratch_in.as_ptr(),
                        self.scratch_out.as_mut_ptr(),
                        nch as u32,
                        len as u32,
                        params_ptr,
                    )
                }
                .is_ok();
                // No effect / poisoned → passthrough of the gathered input.
                let result: &[f32] = if effect_ran {
                    &self.scratch_out
                } else {
                    &self.scratch_in
                };
                for ch in 0..nch {
                    let src = &result[ch * len..(ch + 1) * len];
                    let out = match chans.channel_pair(ch) {
                        Some(ChannelPair::InputOutput(_, o)) => o.get_mut(start..start + len),
                        Some(ChannelPair::InPlace(b)) => b.get_mut(start..start + len),
                        Some(ChannelPair::OutputOnly(o)) => o.get_mut(start..start + len),
                        _ => None,
                    };
                    if let Some(out) = out {
                        for (o, s) in out.iter_mut().zip(src) {
                            *o = *s * gain;
                        }
                    }
                }
                start += len;
            }
            // Channels beyond the scratch width: gain only.
            for ch in nch..count {
                match chans.channel_pair(ch) {
                    Some(ChannelPair::InputOutput(i, o)) => {
                        for (o, i) in o.iter_mut().zip(i.iter()) {
                            *o = *i * gain;
                        }
                    }
                    Some(ChannelPair::InPlace(b)) => b.iter_mut().for_each(|s| *s *= gain),
                    Some(ChannelPair::OutputOnly(o)) => o.fill(0.0),
                    _ => {}
                }
            }
        }

        Ok(ProcessStatus::Continue)
    }
}

// ============================================================================
// Plugin marker + factory
// ============================================================================

pub struct SuperDuperDsp;

impl Plugin for SuperDuperDsp {
    type AudioProcessor<'a> = PluginAudioProcessor<'a>;
    type Shared<'a> = PluginShared;
    type MainThread<'a> = PluginMainThread<'a>;

    fn declare_extensions(
        builder: &mut PluginExtensions<Self>,
        _shared: Option<&Self::Shared<'_>>,
    ) {
        builder
            .register::<PluginAudioPorts>()
            .register::<PluginParams>()
            .register::<clack_extensions::state::PluginState>();
    }
}

impl DefaultPluginFactory for SuperDuperDsp {
    fn get_descriptor() -> PluginDescriptor {
        use clack_common::plugin::features::{AUDIO_EFFECT, STEREO, UTILITY};
        PluginDescriptor::new(PLUGIN_ID, PLUGIN_NAME)
            .with_vendor(PLUGIN_VENDOR)
            .with_version(PLUGIN_VERSION)
            .with_description("AI-authored DSP via Claude Code — M0 gain stub")
            .with_features([AUDIO_EFFECT, UTILITY, STEREO])
    }

    fn new_shared(_host: HostSharedHandle<'_>) -> Result<PluginShared, PluginError> {
        init_logging();
        let s = PluginShared::new();
        dlog!("new_shared: instance {} ready", s.instance_id);
        // NB: do NOT register the MCP primary here — `s` lives on the stack
        // and is `Ok(s)`-moved out of this fn, so its address changes.
        // Deferred to `ensure_watcher()` which sees `&self` at the final
        // host-owned address.
        Ok(s)
    }

    fn new_main_thread<'a>(
        host: HostMainThreadHandle<'a>,
        shared: &'a PluginShared,
    ) -> Result<PluginMainThread<'a>, PluginError> {
        Ok(PluginMainThread { shared, host })
    }
}

// ============================================================================
// Params extension — main thread side
// ============================================================================

impl PluginMainThreadParams for PluginMainThread<'_> {
    fn count(&mut self) -> u32 {
        // Drain any pending main-thread work before reporting param count.
        self.maybe_load_selected_effect();
        self.maybe_rescan();
        self.maybe_reload();
        // STABLE layout: always advertise the same number of param slots so
        // CLAP IDs never shift. CLAP `rescan(INFO)` (allowed while the plugin
        // is active) lets us rename slots into hidden/unused safely; in
        // contrast, count changes require `rescan(ALL)` which the spec forbids
        // while processing — REAPER will simply ignore it and keep its old
        // UI labels. So: hide unused slots, keep count rock solid.
        //   0          → Gain
        //   1..=N      → effect params (IS_HIDDEN when current meta has fewer)
        //   N+1        → Reload
        //   N+2        → Effect ▼
        1 + MAX_EFFECT_PARAMS as u32 + 1 + 1
    }

    fn get_info(&mut self, param_index: u32, info: &mut ParamInfoWriter) {
        if param_index == 0 {
            info.set(&ParamInfo {
                id: gain_clap_id(),
                flags: ParamInfoFlags::IS_AUTOMATABLE,
                cookie: Default::default(),
                name: b"Gain",
                module: b"",
                min_value: PARAM_GAIN_MIN_DB,
                max_value: PARAM_GAIN_MAX_DB,
                default_value: PARAM_GAIN_DEFAULT_DB,
            });
            return;
        }
        let meta = self.shared.slot.meta();
        let effect_slots = MAX_EFFECT_PARAMS as u32; // stable layout — see count()
        if param_index <= effect_slots {
            // Effect params: ids 1..=MAX_EFFECT_PARAMS, always advertised so
            // the layout is stable across swaps. Slots beyond the current
            // effect's declared count are marked `IS_HIDDEN` so REAPER tucks
            // them away in the FX panel.
            let idx = (param_index - 1) as usize;
            let id = ClapId::new(param_index);
            if let Some(p) = meta.params.get(idx) {
                info.set(&ParamInfo {
                    id,
                    flags: ParamInfoFlags::IS_AUTOMATABLE,
                    cookie: Default::default(),
                    name: p.name.as_bytes(),
                    module: b"Effect",
                    min_value: p.min as f64,
                    max_value: p.max as f64,
                    default_value: p.default as f64,
                });
            } else {
                // Empty slot — make it invisible and ignored.
                info.set(&ParamInfo {
                    id,
                    flags: ParamInfoFlags::IS_HIDDEN | ParamInfoFlags::IS_READONLY,
                    cookie: Default::default(),
                    name: b"",
                    module: b"",
                    min_value: 0.0,
                    max_value: 1.0,
                    default_value: 0.0,
                });
            }
            return;
        }
        // Reload toggle — always at param_index = MAX_EFFECT_PARAMS + 1.
        if param_index == effect_slots + 1 {
            info.set(&ParamInfo {
                id: reload_clap_id(),
                flags: ParamInfoFlags::IS_AUTOMATABLE | ParamInfoFlags::IS_STEPPED,
                cookie: Default::default(),
                name: b"Reload",
                module: b"",
                min_value: 0.0,
                max_value: 1.0,
                default_value: 0.0,
            });
            return;
        }
        // Effect ▼ selector — fixed last slot, never moves.
        if param_index == effect_slots + 2 {
            let catalog = self.shared.catalog.load();
            let max = catalog.len().saturating_sub(1).max(0) as f64;
            info.set(&ParamInfo {
                id: effect_select_clap_id(),
                flags: ParamInfoFlags::IS_AUTOMATABLE | ParamInfoFlags::IS_STEPPED,
                cookie: Default::default(),
                name: b"Effect",
                module: b"",
                min_value: 0.0,
                max_value: max,
                default_value: 0.0,
            });
        }
    }

    fn get_value(&mut self, param_id: ClapId) -> Option<f64> {
        if param_id == gain_clap_id() {
            return Some(self.shared.gain_db.load(Ordering::Relaxed) as f64);
        }
        if param_id == reload_clap_id() {
            // Always reports 0 — the param is a momentary trigger, not state.
            return Some(0.0);
        }
        if param_id == effect_select_clap_id() {
            let idx = self.shared.effect_select_index.load(Ordering::Acquire);
            return Some(idx.max(0) as f64);
        }
        let idx = effect_param_index(param_id)?;
        Some(self.shared.effect_params[idx].load(Ordering::Relaxed) as f64)
    }

    fn value_to_text(
        &mut self,
        param_id: ClapId,
        value: f64,
        writer: &mut ParamDisplayWriter,
    ) -> core::fmt::Result {
        use core::fmt::Write;
        if param_id == gain_clap_id() {
            return write!(writer, "{:+.1} dB", value);
        }
        if param_id == reload_clap_id() {
            return write!(writer, "{}", if value > 0.5 { "RELOAD" } else { "idle" });
        }
        if param_id == effect_select_clap_id() {
            let catalog = self.shared.catalog.load();
            let i = (value.round() as usize).min(catalog.len().saturating_sub(1));
            if let Some(entry) = catalog.get(i) {
                return write!(writer, "{}", entry.name);
            }
            return write!(writer, "(no effects)");
        }
        let Some(idx) = effect_param_index(param_id) else {
            return Ok(());
        };
        let meta = self.shared.slot.meta();
        let unit = meta.params.get(idx).map(|p| p.unit.as_str()).unwrap_or("");
        if unit.is_empty() {
            write!(writer, "{:.3}", value)
        } else {
            write!(writer, "{:.3} {}", value, unit)
        }
    }

    fn text_to_value(&mut self, param_id: ClapId, text: &CStr) -> Option<f64> {
        let s = text.to_str().ok()?.trim();
        if param_id == gain_clap_id() {
            let s = s.strip_suffix("dB").unwrap_or(s).trim();
            return s
                .parse::<f64>()
                .ok()
                .map(|v| v.clamp(PARAM_GAIN_MIN_DB, PARAM_GAIN_MAX_DB));
        }
        if param_id == effect_select_clap_id() {
            let catalog = self.shared.catalog.load();
            if let Some(pos) = catalog.iter().position(|e| e.name == s) {
                return Some(pos as f64);
            }
            return s.parse::<f64>().ok();
        }
        let idx = effect_param_index(param_id)?;
        let meta = self.shared.slot.meta();
        let p = meta.params.get(idx)?;
        // Strip the unit suffix if present.
        let s = if !p.unit.is_empty() {
            s.strip_suffix(&p.unit).unwrap_or(s).trim()
        } else {
            s
        };
        s.parse::<f64>()
            .ok()
            .map(|v| v.clamp(p.min as f64, p.max as f64))
    }

    fn flush(&mut self, input_events: &InputEvents, _output_events: &mut OutputEvents) {
        // Called when audio thread is inactive (offline param changes).
        dlog!("MainThread::flush: {} events", input_events.len());
        apply_param_events(self.shared, input_events);
    }
}

/// What a project saves for this plugin. The effect is stored by catalog
/// NAME (indices shift when effects are added). Fields default so a future
/// version can add more without breaking old projects.
#[derive(serde::Serialize, serde::Deserialize, Debug, Default, PartialEq)]
pub struct SavedState {
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub gain_db: f32,
    #[serde(default)]
    pub bypass: bool,
    #[serde(default)]
    pub effect: Option<String>,
    #[serde(default)]
    pub effect_params: Vec<f32>,
}

impl SavedState {
    pub const VERSION: u32 = 1;

    pub fn capture(shared: &PluginShared) -> Self {
        let idx = shared.effect_select_index.load(Ordering::Acquire);
        let effect = (idx >= 0)
            .then(|| shared.catalog.load().get(idx as usize).map(|e| e.name.clone()))
            .flatten();
        Self {
            version: Self::VERSION,
            gain_db: shared.gain_db.load(Ordering::Relaxed),
            bypass: shared.bypass.load(Ordering::Relaxed),
            effect,
            effect_params: shared
                .effect_params
                .iter()
                .map(|a| a.load(Ordering::Relaxed))
                .collect(),
        }
    }

    /// Store gain, bypass and effect params (the effect itself is switched by
    /// the caller first, because a switch resets params to defaults).
    pub fn apply_values(&self, shared: &PluginShared) {
        let g = if self.gain_db.is_finite() {
            self.gain_db.clamp(PARAM_GAIN_MIN_DB as f32, PARAM_GAIN_MAX_DB as f32)
        } else {
            PARAM_GAIN_DEFAULT_DB as f32
        };
        shared.gain_db.store(g, Ordering::Relaxed);
        shared.bypass.store(self.bypass, Ordering::Relaxed);
        for (atom, v) in shared.effect_params.iter().zip(&self.effect_params) {
            if v.is_finite() {
                atom.store(*v, Ordering::Relaxed);
            }
        }
    }
}

impl clack_extensions::state::PluginStateImpl for PluginMainThread<'_> {
    fn save(&mut self, output: &mut clack_common::stream::OutputStream) -> Result<(), PluginError> {
        serde_json::to_writer(output, &SavedState::capture(self.shared))
            .map_err(|_| PluginError::Message("state JSON write error"))
    }

    fn load(&mut self, input: &mut clack_common::stream::InputStream) -> Result<(), PluginError> {
        let state: SavedState = serde_json::from_reader(input)
            .map_err(|_| PluginError::Message("state JSON read error"))?;
        if let Some(name) = &state.effect {
            let catalog = effect_catalog::scan();
            match catalog.iter().position(|e| &e.name == name) {
                Some(pos) => {
                    self.shared
                        .effect_load_pending
                        .store(pos as i32, Ordering::Release);
                    self.maybe_load_selected_effect();
                }
                None => dlog!("state load: effect {:?} not in catalog", name),
            }
        }
        state.apply_values(self.shared);
        Ok(())
    }
}

impl PluginAudioPortsImpl for PluginMainThread<'_> {
    fn count(&mut self, _is_input: bool) -> u32 {
        // One stereo port on each side.
        1
    }

    fn get(&mut self, index: u32, is_input: bool, writer: &mut AudioPortInfoWriter) {
        if index != 0 {
            return;
        }
        let name: &[u8] = if is_input { b"Input" } else { b"Output" };
        writer.set(&AudioPortInfo {
            id: ClapId::new(0),
            name,
            channel_count: 2,
            flags: AudioPortFlags::IS_MAIN,
            port_type: Some(AudioPortType::STEREO),
            // Paired with the same-id port on the opposite side — enables
            // in-place processing optimisation in the host.
            in_place_pair: Some(ClapId::new(0)),
        });
    }
}

impl PluginAudioProcessorParams for PluginAudioProcessor<'_> {
    fn flush(&mut self, input_events: &InputEvents, _output_events: &mut OutputEvents) {
        apply_param_events(self.shared, input_events);
    }
}

// ============================================================================
// CLAP entry point
// ============================================================================

clack_export_entry!(SinglePluginEntry<SuperDuperDsp>);

// ============================================================================
// Unit tests (pure-Rust, no CLAP host)
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_default_gain_is_unity() {
        let s = PluginShared::new();
        let g = s.gain_linear();
        assert!((g - 1.0).abs() < 1e-6);
    }

    #[test]
    fn plus_6db_doubles() {
        let s = PluginShared::new();
        s.gain_db.store(6.0, Ordering::Relaxed);
        let g = s.gain_linear();
        assert!((g - 1.995).abs() < 0.01, "+6 dB ≈ 2.0, got {g}");
    }

    #[test]
    fn minus_24db_attenuates() {
        let s = PluginShared::new();
        s.gain_db.store(-24.0, Ordering::Relaxed);
        let g = s.gain_linear();
        assert!(g < 0.07 && g > 0.06, "-24 dB ≈ 0.063, got {g}");
    }

    #[test]
    fn apply_param_events_never_logs() {
        use clack_common::events::Pckn;
        use clack_common::events::event_types::ParamValueEvent;
        use clack_common::utils::Cookie;
        let s = PluginShared::new();
        let ev = |id: u32, v: f64| {
            ParamValueEvent::new(0, ClapId::new(id), Pckn::new(0u16, 0u16, 0u16, 0u32), v, Cookie::empty())
        };
        let evs = [
            ev(PARAM_GAIN_ID, -3.0),
            ev(1, 0.25),
            ev(reload_clap_id().get(), 1.0),
            ev(effect_select_clap_id().get(), 0.0),
        ];
        let before = LOG_CALLS.with(|c| c.get());
        apply_param_events(&s, &InputEvents::from_buffer(&evs));
        let after = LOG_CALLS.with(|c| c.get());
        assert_eq!(after, before, "apply_param_events logged on the audio path");
        assert_eq!(s.gain_db.load(Ordering::Relaxed), -3.0);
        assert_eq!(s.effect_params[0].load(Ordering::Relaxed), 0.25);
    }

    #[test]
    fn effect_params_start_at_declared_defaults() {
        let s = PluginShared::new();
        let meta = s.slot.meta();
        for (i, atom) in s.effect_params.iter().enumerate() {
            let want = meta.params.get(i).map_or(0.0, |p| p.default);
            assert_eq!(atom.load(Ordering::Relaxed), want, "param {i}");
        }
        // A user value must survive until the next swap: nothing on the
        // audio path resets it any more.
        s.effect_params[0].store(0.123, Ordering::Relaxed);
        assert_eq!(s.effect_params[0].load(Ordering::Relaxed), 0.123);
    }

    #[test]
    fn state_round_trips_gain_bypass_and_params() {
        let a = PluginShared::new();
        a.gain_db.store(-7.5, Ordering::Relaxed);
        a.bypass.store(true, Ordering::Relaxed);
        a.effect_params[3].store(0.42, Ordering::Relaxed);
        let json = serde_json::to_string(&SavedState::capture(&a)).unwrap();
        let b = PluginShared::new();
        let st: SavedState = serde_json::from_str(&json).unwrap();
        st.apply_values(&b);
        assert_eq!(b.gain_db.load(Ordering::Relaxed), -7.5);
        assert!(b.bypass.load(Ordering::Relaxed));
        assert_eq!(b.effect_params[3].load(Ordering::Relaxed), 0.42);
        // Unknown/missing fields: an empty object loads as defaults.
        let empty: SavedState = serde_json::from_str("{}").unwrap();
        assert_eq!(empty.effect, None);
    }

    #[test]
    fn gain_id_is_zero() {
        assert_eq!(gain_clap_id().get(), 0);
    }
}
