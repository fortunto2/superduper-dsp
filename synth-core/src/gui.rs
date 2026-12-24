//! Shared GUI infrastructure for SuperDuper effect plugins.
//!
//! Every effect plugin needs the same skeleton:
//!   - host-driven resize bridge (Arc<(AtomicU32, AtomicU32)>)
//!   - egui style (font sizes, slider width, item spacing)
//!   - "section" header rendering
//!   - parameter row (label + slider + unit)
//!   - preset dropdown
//!
//! Pulling this into one place means a new effect's `gui.rs` only declares
//! per-plugin specifics (title, default size, parameter layout, preset list)
//! and calls into these helpers.
//!
//! Enabled via the `gui` feature so test-only consumers of `synth-core`
//! don't pull in `egui`.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use atomic_float::AtomicF32;
use superduper_dsp_sdk::clap_helpers::ParamDef;

// ---------------------------------------------------------------------------
// MIDI Learn — bind any MIDI CC to any plugin param at runtime via a
// right-click context menu, instead of needing a hard-coded CC table.
//
// Storage: per-plugin `MidiLearnState` sitting on `Shared`.  GUI
// thread arms a learn by storing the target param index into `pending`;
// the audio thread's `handle_cc()` consumes the next CC, stores the
// mapping, and clears `pending`.  Subsequent CC events look up the
// mapping table and write directly into the param atomic.
// ---------------------------------------------------------------------------

pub struct MidiLearnState {
    /// CC number 0..=127 → param index, `-1` = unmapped. Lock-free: the
    /// audio thread reads (and, for a pending Learn, writes) one atomic per
    /// CC; no mutex, no allocation on the audio path.
    pub mappings: [std::sync::atomic::AtomicI32; 128],
    /// Currently-pending learn target.  `-1` = idle; `>=0` = arm: next CC
    /// will bind to that param index.
    pub pending: std::sync::atomic::AtomicI32,
}

impl Default for MidiLearnState {
    fn default() -> Self {
        Self::new()
    }
}

impl MidiLearnState {
    pub fn new() -> Self {
        Self {
            mappings: std::array::from_fn(|_| std::sync::atomic::AtomicI32::new(-1)),
            pending: std::sync::atomic::AtomicI32::new(-1),
        }
    }
    /// Process an incoming CC event (audio thread: atomics only). Returns:
    /// - `Some(idx)` if this CC is bound to a param — caller writes the
    ///   normalised value into that param atomic.
    /// - `None` if the CC was consumed by a pending Learn (don't apply
    ///   the value), OR if the CC has no mapping (caller may fall back
    ///   to a hardcoded mapping table or ignore it).
    pub fn handle_cc(&self, cc: u8) -> Option<usize> {
        let slot = &self.mappings[(cc & 0x7f) as usize];
        if self.pending.load(Ordering::Relaxed) >= 0 {
            let pending = self.pending.swap(-1, Ordering::AcqRel);
            if pending >= 0 {
                slot.store(pending, Ordering::Release);
                return None;
            }
        }
        let v = slot.load(Ordering::Acquire);
        (v >= 0).then_some(v as usize)
    }
    pub fn arm(&self, param_idx: usize) {
        self.pending.store(param_idx as i32, Ordering::Relaxed);
    }
    pub fn cancel(&self) {
        self.pending.store(-1, Ordering::Relaxed);
    }
    pub fn clear_for_param(&self, param_idx: usize) {
        for m in &self.mappings {
            let _ = m.compare_exchange(param_idx as i32, -1, Ordering::AcqRel, Ordering::Relaxed);
        }
    }
    pub fn is_learning(&self, param_idx: usize) -> bool {
        self.pending.load(Ordering::Relaxed) == param_idx as i32
    }
    /// Lowest CC bound to `param_idx`, if any.
    pub fn bound_cc(&self, param_idx: usize) -> Option<u8> {
        self.mappings
            .iter()
            .position(|m| m.load(Ordering::Relaxed) == param_idx as i32)
            .map(|cc| cc as u8)
    }
    /// Snapshot the mappings as a (cc, param_idx) pair vec — for state
    /// serialisation and Restore.
    pub fn snapshot(&self) -> Vec<(u8, usize)> {
        self.mappings
            .iter()
            .enumerate()
            .filter_map(|(cc, m)| {
                let v = m.load(Ordering::Acquire);
                (v >= 0).then_some((cc as u8, v as usize))
            })
            .collect()
    }
    pub fn replace(&self, pairs: &[(u8, usize)]) {
        for m in &self.mappings {
            m.store(-1, Ordering::Release);
        }
        for &(cc, idx) in pairs {
            if let Ok(v) = i32::try_from(idx) {
                self.mappings[(cc & 0x7f) as usize].store(v, Ordering::Release);
            }
        }
    }
}

/// Param row with right-click "MIDI Learn" + "Clear MIDI" entries.
/// Same drag behaviour as `dirty_param_row`; the only difference is the
/// context menu and a tiny status badge if this param is currently
/// armed for Learn.
pub fn learn_param_row(
    ui: &mut egui::Ui,
    atom: &AtomicF32,
    def: &ParamDef,
    dirty: &AtomicBool,
    learn: &MidiLearnState,
    param_idx: usize,
) {
    let before = atom.load(Ordering::Relaxed);
    let name = std::str::from_utf8(def.name)
        .unwrap_or("?")
        .trim_end_matches('\0');
    let learning = learn.is_learning(param_idx);
    let bound_cc = learn.bound_cc(param_idx);

    let label_text = if learning {
        format!("{name}  · LEARN")
    } else if let Some(cc) = bound_cc {
        format!("{name}  · CC{cc}")
    } else {
        name.to_string()
    };

    let response = ui.horizontal(|ui| {
        let colour = if learning { GREEN_BRIGHT } else { GREEN };
        let label_resp = ui.add_sized(
            [104.0, 18.0],
            egui::Label::new(
                egui::RichText::new(&label_text).color(colour).monospace(),
            )
            .sense(egui::Sense::click()),
        );
        let mut value = before;
        let slider = egui::Slider::new(&mut value, (def.min as f32)..=(def.max as f32))
            .show_value(true)
            .clamping(egui::SliderClamping::Always)
            .suffix(if def.unit.is_empty() {
                String::new()
            } else {
                format!(" {}", def.unit)
            });
        let slider_resp = ui.add(slider);
        if slider_resp.changed() {
            atom.store(value, Ordering::Relaxed);
            dirty.store(true, Ordering::Relaxed);
        }
        label_resp.union(slider_resp)
    });
    response.inner.context_menu(|ui| {
        if ui.button("MIDI Learn (assign next CC)").clicked() {
            learn.arm(param_idx);
            ui.close_kind(egui::UiKind::Menu);
        }
        if bound_cc.is_some() {
            if ui.button("Clear MIDI mapping").clicked() {
                learn.clear_for_param(param_idx);
                ui.close_kind(egui::UiKind::Menu);
            }
        }
        if learning {
            if ui.button("Cancel learn").clicked() {
                learn.cancel();
                ui.close_kind(egui::UiKind::Menu);
            }
        }
    });
}

/// Same as `learn_param_row` but also fires CLAP gesture begin/end events.
/// Use in plugins that opted-in to gesture reporting — Wave / Kubyz so far.
pub fn learn_param_row_g(
    ui: &mut egui::Ui,
    atom: &AtomicF32,
    def: &ParamDef,
    dirty: &AtomicBool,
    learn: &MidiLearnState,
    param_idx: usize,
    gesture: GestureBridge<'_>,
) {
    let name = std::str::from_utf8(def.name)
        .unwrap_or("?")
        .trim_end_matches('\0');
    let learning = learn.is_learning(param_idx);
    let bound_cc = learn.bound_cc(param_idx);

    let label_text = if learning {
        format!("{name}  · LEARN")
    } else if let Some(cc) = bound_cc {
        format!("{name}  · CC{cc}")
    } else {
        name.to_string()
    };

    let response = ui.horizontal(|ui| {
        let colour = if learning { GREEN_BRIGHT } else { GREEN };
        let label_resp = ui.add_sized(
            [104.0, 18.0],
            egui::Label::new(
                egui::RichText::new(&label_text).color(colour).monospace(),
            )
            .sense(egui::Sense::click()),
        );
        let mut value = atom.load(Ordering::Relaxed);
        let slider = egui::Slider::new(&mut value, (def.min as f32)..=(def.max as f32))
            .show_value(true)
            .clamping(egui::SliderClamping::Always)
            .suffix(if def.unit.is_empty() {
                String::new()
            } else {
                format!(" {}", def.unit)
            });
        let slider_resp = ui.add(slider);
        if slider_resp.drag_started() {
            if let Some(b) = gesture.begin.get(param_idx) {
                b.store(true, Ordering::Relaxed);
            }
        }
        if slider_resp.changed() {
            atom.store(value, Ordering::Relaxed);
            dirty.store(true, Ordering::Relaxed);
        }
        if slider_resp.drag_stopped() {
            if let Some(e) = gesture.end.get(param_idx) {
                e.store(true, Ordering::Relaxed);
            }
        }
        label_resp.union(slider_resp)
    });
    response.inner.context_menu(|ui| {
        if ui.button("MIDI Learn (assign next CC)").clicked() {
            learn.arm(param_idx);
            ui.close_kind(egui::UiKind::Menu);
        }
        if bound_cc.is_some() {
            if ui.button("Clear MIDI mapping").clicked() {
                learn.clear_for_param(param_idx);
                ui.close_kind(egui::UiKind::Menu);
            }
        }
        if learning {
            if ui.button("Cancel learn").clicked() {
                learn.cancel();
                ui.close_kind(egui::UiKind::Menu);
            }
        }
    });
}

// ---------------------------------------------------------------------------
// Live oscilloscope — a tiny lock-free ring buffer for the audio thread
// to deposit recent samples in, and the GUI to read for visualisation.
// Per-slot atomic so we never need a Mutex: audio thread bumps `head`
// and stores into the slot; GUI walks backwards from head reading the
// snapshot. Inconsistencies under load look like a slight wiggle, not
// like dropouts — perfectly acceptable for a meter.
// ---------------------------------------------------------------------------

pub struct LiveScope {
    pub buf: Box<[AtomicF32]>,
    pub head: std::sync::atomic::AtomicUsize,
    /// For the bus publisher: the rate the pushed samples are at (plugins
    /// set it in activate; 48 kHz until they do) and the host's track name
    /// with its `bus::TRACK_*` kind.
    pub sample_rate: AtomicF32,
    pub track: parking_lot::Mutex<(String, u32)>,
    /// Bus key: the track this plugin reacts to ("" = none), and that track's
    /// latest 32-band spectrum in dB, copied by the publisher thread. The
    /// audio thread reads only the atomics (`key_db_at`).
    pub key_track: parking_lot::Mutex<String>,
    pub key_bands: [AtomicF32; superduper_dsp_sdk::bus::BANDS],
    /// The same spectrum on the song timeline, for keys that must hold in a
    /// faster-than-real-time render (`crate::bus_timeline`).
    pub timeline: crate::bus_timeline::Timeline,
}

/// Ends a scope block on drop (`LiveScope::block`).
pub struct BlockEnd<'a>(&'a LiveScope);

impl Drop for BlockEnd<'_> {
    fn drop(&mut self) { self.0.end_block(); }
}

impl LiveScope {
    pub fn new(capacity: usize) -> Self {
        // Room for every key-frame window of a large render block.
        let capacity = capacity.max(crate::bus_timeline::MIN_RING);
        let buf: Vec<AtomicF32> = (0..capacity).map(|_| AtomicF32::new(0.0)).collect();
        Self {
            buf: buf.into_boxed_slice(),
            head: std::sync::atomic::AtomicUsize::new(0),
            sample_rate: AtomicF32::new(48_000.0),
            track: parking_lot::Mutex::new((String::new(), 0)),
            key_track: parking_lot::Mutex::new(String::new()),
            key_bands: std::array::from_fn(|_| AtomicF32::new(-120.0)),
            timeline: crate::bus_timeline::Timeline::new(),
        }
    }

    /// Audio thread, first thing in `process()`: key frames for the last
    /// block, this block's song time, and the bus key for this block.
    pub fn begin_block(&self, transport: Option<&clack_plugin::events::event_types::TransportEvent>) {
        self.timeline.begin_block(self, transport);
    }

    /// Audio thread, after the block's samples are pushed: its key frames now
    /// rather than at the next block.
    pub fn end_block(&self) { self.timeline.end_block(self); }

    /// For a plugin that pushes its own samples (instruments): begin the
    /// block now and end it when the guard drops, on every return path.
    #[must_use = "hold it for the whole process(): let _block = scope.block(..)"]
    pub fn block(&self, transport: Option<&clack_plugin::events::event_types::TransportEvent>) -> BlockEnd<'_> {
        self.begin_block(transport);
        BlockEnd(self)
    }

    /// The end half of [`Self::block`], for a plugin whose block was begun
    /// by `effect::begin_events` but which pushes samples itself.
    #[must_use = "hold it for the whole process(): let _block_end = scope.block_end()"]
    pub fn block_end(&self) -> BlockEnd<'_> { BlockEnd(self) }

    /// The key track's level (dB) at `hz`, interpolated between band centres
    /// on a log axis. Atomics only — safe on the audio thread. −120 when no
    /// key is set or the key track is silent.
    pub fn key_db_at(&self, hz: f32) -> f32 {
        use superduper_dsp_sdk::bus::BANDS;
        // Band b spans 20·1000^(b/32) .. 20·1000^((b+1)/32); its centre is at
        // position b + 0.5 on that log scale.
        let pos = ((hz.max(20.0) / 20.0).ln() / 1000f32.ln() * BANDS as f32 - 0.5).clamp(0.0, (BANDS - 1) as f32);
        let (i, f) = (pos.floor() as usize, pos.fract());
        let a = self.key_bands[i].load(Ordering::Relaxed);
        let b = self.key_bands[(i + 1).min(BANDS - 1)].load(Ordering::Relaxed);
        let v = a + (b - a) * f;
        // Whatever reached the bus, the audio thread gets a finite level.
        if v.is_finite() { v } else { -120.0 }
    }

    pub fn set_sample_rate(&self, sr: f32) { self.sample_rate.store(sr, Ordering::Relaxed); }
    /// Audio-thread: push one sample (mono). Lock-free.
    #[inline]
    pub fn push(&self, x: f32) {
        let cap = self.buf.len();
        if cap == 0 {
            return;
        }
        let h = self.head.fetch_add(1, Ordering::Relaxed) % cap;
        self.buf[h].store(x, Ordering::Relaxed);
    }
    /// GUI-thread: copy the last `out.len()` samples in chronological order.
    pub fn snapshot(&self, out: &mut [f32]) {
        let cap = self.buf.len();
        if cap == 0 || out.is_empty() {
            return;
        }
        let head = self.head.load(Ordering::Relaxed);
        let start = head.wrapping_sub(out.len());
        for (i, slot) in out.iter_mut().enumerate() {
            *slot = self.buf[start.wrapping_add(i) % cap].load(Ordering::Relaxed);
        }
    }
}

// ---------------------------------------------------------------------------
// Bus publisher — puts what a plugin's LiveScope holds on the shared bus
// (`superduper_dsp_sdk::bus`): level, peak and a 32-band spectrum, ~20×/s,
// from a background thread. The audio thread is not involved beyond the
// `push` it already does for the GUI.
// ---------------------------------------------------------------------------

/// Ask the host for this instance's track name (CLAP track-info) and keep it
/// on the scope for the bus. Main thread; hosts without track-info leave it
/// empty.
/// Keeps the host handle so the CLAP track-info `changed()` can re-read the
/// track name and kind. Reading them once at creation left an FX added through
/// the API (REAPER creates it before it sits on a track) and every renamed
/// track publishing an empty or stale name on the bus.
pub struct TrackInfoWatch<'a> {
    host: std::cell::RefCell<clack_plugin::host::HostMainThreadHandle<'a>>,
    scope: &'a LiveScope,
}

impl<'a> TrackInfoWatch<'a> {
    pub fn new(mut host: clack_plugin::host::HostMainThreadHandle<'a>, scope: &'a LiveScope) -> Self {
        bus_track_from_host(&mut host, scope);
        Self { host: std::cell::RefCell::new(host), scope }
    }

    pub fn with_host(&self, f: impl FnOnce(&mut clack_plugin::host::HostMainThreadHandle<'a>)) {
        f(&mut self.host.borrow_mut());
    }

    /// Main thread, at the end of a state `load()`: CLAP wants
    /// `host.params.rescan(VALUES)` once a load has changed parameter values,
    /// and clap-validator 0.4 fails every state test without it (34 of 34
    /// plugins, 2026-10-21). The host handle lives here, so this is the one
    /// place every plugin can call.
    pub fn rescan_param_values(&self) {
        let mut host = self.host.borrow_mut();
        if let Some(p) = host.shared().get_extension::<clack_extensions::params::HostParams>() {
            p.rescan(&mut host, clack_extensions::params::ParamRescanFlags::VALUES);
        }
    }

    /// Main thread, from `PluginTrackInfoImpl::changed`.
    pub fn refresh(&self) {
        if let Ok(mut host) = self.host.try_borrow_mut() { bus_track_from_host(&mut host, self.scope); }
    }
}

pub fn bus_track_from_host(host: &mut clack_plugin::host::HostMainThreadHandle<'_>, scope: &LiveScope) {
    use clack_extensions::track_info::{HostTrackInfo, TrackInfoBuffer};
    let Some(ext) = host.get_extension::<HostTrackInfo>() else { return };
    let mut buf = TrackInfoBuffer::new();
    if let Some(info) = ext.get(host, &mut buf) {
        use clack_extensions::track_info::TrackInfoFlags as F;
        use superduper_dsp_sdk::bus::{TRACK_BUS, TRACK_MASTER, TRACK_RETURN};
        let f = info.flags();
        let kind = [(F::IS_FOR_MASTER, TRACK_MASTER), (F::IS_FOR_BUS, TRACK_BUS), (F::IS_FOR_RETURN_TRACK, TRACK_RETURN)]
            .iter().filter(|(h, _)| f.contains(*h)).fold(0, |k, (_, b)| k | b);
        let mut name = info.name().map(|n| String::from_utf8_lossy(n).trim_end_matches('\0').trim().to_string()).unwrap_or_default();
        // REAPER gives the master no name; label it for people, the kind bits
        // are what tools go by.
        if name.is_empty() && kind & TRACK_MASTER != 0 { name = "Master".into(); }
        *scope.track.lock() = (name, kind);
    }
}

/// Bands + level of the scope's last `n` samples. Allocates; publisher thread.
pub fn scope_spectrum(scope: &LiveScope, n: usize) -> (f32, f32, [f32; superduper_dsp_sdk::bus::BANDS]) {
    let n = n.min(scope.buf.len()).max(64);
    let mut x = vec![0f32; n];
    scope.snapshot(&mut x);
    let sr = scope.sample_rate.load(Ordering::Relaxed).max(8000.0);
    let rms = (x.iter().map(|v| v * v).sum::<f32>() / n as f32).sqrt();
    let peak = x.iter().fold(0f32, |m, v| m.max(v.abs()));
    let db = |v: f32| 20.0 * v.max(1e-6).log10();
    for (i, v) in x.iter_mut().enumerate() {
        *v *= 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / (n - 1) as f32).cos();
    }
    let mut planner = realfft::RealFftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(n);
    let mut spec = fft.make_output_vec();
    let _ = fft.process(&mut x, &mut spec);
    let bands = crate::bus_timeline::bands_from_spectrum(&spec, n, sr);
    (db(rms), db(peak), bands)
}

/// Spawn the thread that keeps this instance's bus slot current. It ends by
/// itself when the plugin instance (`shared`) is dropped. No-op if the bus
/// cannot be opened (read-only home, every slot taken).
pub fn spawn_bus_publisher<T: Send + Sync + 'static>(plugin: &'static str, shared: &std::sync::Arc<T>, scope: fn(&T) -> &LiveScope) {
    spawn_bus_publisher_with_mail(plugin, shared, scope, None);
}

/// Answers an agent's request for one of the plugin's documents
/// (`crate::bus_mail`): `(state, doc, op, value)`, with op "list"/"get"/"set".
/// Runs on the publisher thread, never the audio thread.
pub type MailHandler<T> = fn(&T, &str, &str, serde_json::Value) -> Result<serde_json::Value, String>;

/// `spawn_bus_publisher` plus a mailbox: requests addressed to this
/// instance's bus slot are answered by `mail` between publishes.
pub fn spawn_bus_publisher_with_mail<T: Send + Sync + 'static>(
    plugin: &'static str,
    shared: &std::sync::Arc<T>,
    scope: fn(&T) -> &LiveScope,
    mail: Option<MailHandler<T>>,
) {
    spawn_bus_publisher_mcp(plugin, shared, scope, None, mail);
}

/// What the bus needs to read and set a plugin's parameters, so an agent can
/// drive any plugin through the bus alone (MCP-first): the defs, the live
/// values, and the dirty flags that make the host see the change.
pub struct ParamsAccess<T> {
    pub defs: &'static [superduper_dsp_sdk::clap_helpers::ParamDef],
    pub values: fn(&T) -> &[AtomicF32],
    pub dirty: Option<fn(&T) -> &[std::sync::atomic::AtomicBool]>,
}

/// The full form: bus slot, bus key, the generic "params" and "key"
/// documents, and the plugin's own documents (`mail`).
pub fn spawn_bus_publisher_mcp<T: Send + Sync + 'static>(
    plugin: &'static str,
    shared: &std::sync::Arc<T>,
    scope: fn(&T) -> &LiveScope,
    params: Option<ParamsAccess<T>>,
    mail: Option<MailHandler<T>>,
) {
    let weak = std::sync::Arc::downgrade(shared);
    let _ = std::thread::Builder::new().name("sdsp-bus".into()).spawn(move || {
        let Some(publisher) = superduper_dsp_sdk::bus::Publisher::open(plugin) else { return };
        let mut track = (String::new(), 0);
        let mut last_head = usize::MAX;
        let mut last_moved = std::time::Instant::now();
        let mut reader: Option<superduper_dsp_sdk::bus::Reader> = None;
        let mut keyed = false;
        let mut attached = false;
        let mut key_blocks = 0u64;
        loop {
            let Some(inner) = weak.upgrade() else { break };
            let sc = scope(&inner);
            if !attached {
                // Key frames share the bus slot's index and owner id.
                if let Some(fr) = superduper_dsp_sdk::bus_frames::Frames::open() {
                    sc.timeline.attach(fr, publisher.slot(), publisher.instance());
                }
                attached = true;
            }
            sc.timeline.tick(superduper_dsp_sdk::bus::now_ms());
            let t = sc.track.lock().clone();
            if t != track { publisher.set_track(&t.0, t.1); track = t; }
            // A bypassed or stopped plugin is not called, so its scope keeps
            // the last audio it heard; publishing that froze a disabled Drum
            // on the bus as its track's loudest instance. No new samples for
            // half a second = silence. Not one publish period: a host that
            // stalls a block (or the bus test, holding the audio thread 200 ms)
            // is still playing.
            let head = sc.head.load(Ordering::Relaxed);
            if head != last_head { last_moved = std::time::Instant::now(); }
            let (rms, peak, bands) = if last_moved.elapsed() > std::time::Duration::from_millis(500) {
                (-120.0, -120.0, [-120.0; superduper_dsp_sdk::bus::BANDS])
            } else {
                scope_spectrum(sc, 4096)
            };
            last_head = head;
            publisher.publish(sc.sample_rate.load(Ordering::Relaxed), rms, peak, &bands);
            let key = sc.key_track.lock().clone();
            if !key.is_empty() {
                if reader.is_none() { reader = superduper_dsp_sdk::bus::Reader::open(); }
                let own = publisher.instance();
                // The key track's loudest instance, never this one.
                let best = reader.as_ref().and_then(|r| {
                    r.read_all().into_iter()
                        .filter(|s| s.instance != own && s.track == key)
                        .max_by(|a, b| a.rms_db.total_cmp(&b.rms_db))
                });
                sc.timeline.set_key_source(best.as_ref().map(|s| (s.slot, s.instance)));
                // While the audio thread keys from frames on the song
                // timeline, this wall-clock copy would only overwrite it.
                let from_frames = sc.timeline.key_blocks() != key_blocks;
                key_blocks = sc.timeline.key_blocks();
                if !from_frames {
                    let src = best.map_or([-120.0; superduper_dsp_sdk::bus::BANDS], |s| s.bands_db);
                    for (a, v) in sc.key_bands.iter().zip(src) { a.store(v, Ordering::Relaxed); }
                }
                keyed = true;
            } else if keyed {
                sc.timeline.set_key_source(None);
                for a in sc.key_bands.iter() { a.store(-120.0, Ordering::Relaxed); }
                keyed = false;
            }
            if let Some(req) = crate::bus_mail::take_request(publisher.instance()) {
                // A panic in a handler must not take this thread with it: the
                // slot would go stale and key_bands would freeze at their last value.
                let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match (req.doc.as_str(), mail) {
                    ("key", _) => key_doc(sc, &req.op, req.value),
                    ("params", _) => match &params {
                        Some(p) => params_doc(p, &inner, &req.op, req.value),
                        None => Err("this plugin does not expose its parameters on the bus".into()),
                    },
                    ("", m) if req.op == "list" => {
                        let own = match m { Some(handle) => handle(&inner, "", "list", req.value), None => Ok(serde_json::json!([])) };
                        own.map(|v| generic_docs_list(v, params.is_some()))
                    }
                    (_, Some(handle)) => handle(&inner, &req.doc, &req.op, req.value),
                    (d, None) => Err(format!("this plugin has only the \"key\" and \"params\" documents; got {d:?}")),
                })).unwrap_or_else(|_| Err("the plugin's mail handler panicked; nothing was changed".into()));
                crate::bus_mail::reply(publisher.instance(), req.id, out);
            }
            drop(inner);
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    });
}

/// Every plugin's "key" document: which bus track it reacts to.
fn key_doc(sc: &LiveScope, op: &str, value: serde_json::Value) -> Result<serde_json::Value, String> {
    match op {
        "get" => {
            let peak = sc.key_bands.iter().map(|a| a.load(Ordering::Relaxed)).fold(-120.0f32, f32::max);
            Ok(serde_json::json!({"track": sc.key_track.lock().clone(), "loudest_band_db": peak}))
        }
        "set" => {
            let t = value.get("track").and_then(|v| v.as_str()).ok_or("set needs {track: \"name\"} (\"\" clears)")?.trim();
            // The consumer matches the bus name exactly, so resolve what the
            // agent typed to a real track now: "vocal" set as-is used to
            // report success and never duck.
            let name = if t.is_empty() { String::new() } else { resolve_key_track(sc, t)? };
            *sc.key_track.lock() = name.clone();
            Ok(serde_json::json!({"track": name}))
        }
        "list" => Ok(key_doc_list(serde_json::json!([]))),
        _ => Err(format!("key: list/get/set, got {op:?}")),
    }
}

/// Every plugin's "params" document: its CLAP parameters by name.
fn params_doc<T>(p: &ParamsAccess<T>, inner: &T, op: &str, value: serde_json::Value) -> Result<serde_json::Value, String> {
    let name = |d: &superduper_dsp_sdk::clap_helpers::ParamDef| String::from_utf8_lossy(d.name).trim_end_matches('\0').to_string();
    let values = (p.values)(inner);
    match op {
        "get" | "list" => Ok(serde_json::Value::Array(p.defs.iter().zip(values).map(|(d, v)| serde_json::json!({
            "name": name(d), "value": v.load(Ordering::Relaxed), "min": d.min, "max": d.max, "default": d.default, "unit": d.unit,
        })).collect())),
        "set" => {
            let obj = value.as_object().ok_or("set needs {\"Param Name\": value, …} (names from get)")?;
            // Resolve every name and value first: one bad entry means nothing
            // is applied (it used to stop half-way through, alphabetically).
            let mut plan = Vec::with_capacity(obj.len());
            for (k, v) in obj {
                let x = v.as_f64().ok_or(format!("{k}: a number"))?;
                let i = p.defs.iter().position(|d| name(d).eq_ignore_ascii_case(k.trim()))
                    .ok_or_else(|| format!("no parameter {k:?}; have: {}", p.defs.iter().map(&name).collect::<Vec<_>>().join(", ")))?;
                plan.push((i, x));
            }
            let mut done = serde_json::Map::new();
            for (i, x) in plan {
                let d = &p.defs[i];
                let x = x.clamp(d.min, d.max) as f32;
                values[i].store(x, Ordering::Relaxed);
                // The host hears it on the next process() (automation, save).
                if let Some(dirty) = p.dirty { dirty(inner)[i].store(true, Ordering::Relaxed); }
                done.insert(name(d), serde_json::json!(x));
            }
            Ok(serde_json::Value::Object(done))
        }
        _ => Err(format!("params: list/get/set, got {op:?}")),
    }
}

fn generic_docs_list(plugin_docs: serde_json::Value, has_params: bool) -> serde_json::Value {
    let mut v = key_doc_list(plugin_docs).as_array().cloned().unwrap_or_default();
    if has_params {
        v.push(serde_json::json!({
            "doc": "params",
            "get": "every CLAP parameter: name, value, min, max, default, unit",
            "set": "{\"Param Name\": value, …} — clamped to the range; the host sees it (automation, project save)",
        }));
    }
    serde_json::Value::Array(v)
}

/// A track on the bus matching `want`: exact, then case-insensitive, then a
/// unique case-insensitive substring. This plugin's own track is never a key.
fn resolve_key_track(sc: &LiveScope, want: &str) -> Result<String, String> {
    let own = sc.track.lock().0.clone();
    let mut names: Vec<String> = superduper_dsp_sdk::bus::Reader::open()
        .map(|r| r.read_all().into_iter().map(|s| s.track).filter(|n| !n.is_empty() && *n != own).collect())
        .unwrap_or_default();
    names.sort();
    names.dedup();
    let w = want.to_lowercase();
    if let Some(n) = names.iter().find(|n| *n == want).or_else(|| names.iter().find(|n| n.to_lowercase() == w)) {
        return Ok(n.clone());
    }
    let hits: Vec<&String> = names.iter().filter(|n| n.to_lowercase().contains(&w)).collect();
    match hits.as_slice() {
        [one] => Ok((*one).clone()),
        [] => Err(format!("no track {want:?} on the bus; have: {}", names.join(", "))),
        many => Err(format!("{want:?} matches {}: name one exactly", many.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", "))),
    }
}

fn key_doc_list(plugin_docs: serde_json::Value) -> serde_json::Value {
    let mut v = plugin_docs.as_array().cloned().unwrap_or_default();
    v.push(serde_json::json!({
        "doc": "key",
        "get": "track this plugin reacts to (bus key), and that track's loudest band now (dB)",
        "set": "{track: \"name as bus_list shows it\"} — \"\" clears; what the plugin does with it depends on the plugin (Soothe: spectral ducking)",
    }));
    serde_json::Value::Array(v)
}

/// Render the live scope inside `rect` — green polyline + centre line.
pub fn draw_scope(ui: &mut egui::Ui, scope: &LiveScope, rect: egui::Rect, samples: usize) {
    crate::displays::scope_trail(ui, scope, rect, samples);
}

/// Live magnitude-spectrum strip — log-frequency X-axis, dB Y-axis.
/// Far more informative on synths than the raw waveform: you see exactly
/// which harmonics are loud, where the filter is, and how unison spread
/// pulls the partials into clusters.
/// One-line BS.1770 loudness readout — `M / S / I` LUFS plus true peak,
/// with TP turning red above −1 dBTP. The same row the Limiter and
/// Spectrum meters used to hand-roll separately. `momentary: None` skips
/// the M slot (a limiter answers S/I); `reset: Some(flag)` draws a reset
/// button that raises the flag for the audio thread.
pub fn loudness_row(
    ui: &mut egui::Ui,
    momentary: Option<f32>,
    short_term: f32,
    integrated: f32,
    true_peak_dbtp: f32,
    reset: Option<&std::sync::atomic::AtomicBool>,
) {
    let fmt = |v: f32| {
        if !v.is_finite() || v <= -99.0 { "  −∞".to_string() } else { format!("{v:>5.1}") }
    };
    ui.horizontal_wrapped(|ui| {
        if let Some(m) = momentary {
            ui.label(egui::RichText::new(format!("M {} LUFS", fmt(m))).color(crate::ui_kit::tokens().text2).monospace());
            ui.add_space(8.0);
        }
        ui.label(egui::RichText::new(format!("S {} LUFS", fmt(short_term))).color(crate::ui_kit::tokens().text2).monospace());
        ui.add_space(8.0);
        ui.label(
            egui::RichText::new(format!("I {} LUFS", fmt(integrated))).color(GREEN_BRIGHT).monospace(),
        );
        ui.add_space(12.0);
        let tp_col = if true_peak_dbtp.is_finite() && true_peak_dbtp > -1.0 {
            egui::Color32::from_rgb(255, 90, 70)
        } else {
            GREEN_BRIGHT
        };
        ui.label(
            egui::RichText::new(format!("TP {} dBTP", fmt(true_peak_dbtp))).color(tp_col).monospace(),
        );
        if let Some(r) = reset {
            if ui.button(egui::RichText::new("reset").monospace()).clicked() {
                r.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        }
    });
}

pub fn draw_spectrum_strip(
    ui: &mut egui::Ui,
    scope: &LiveScope,
    rect: egui::Rect,
    sr: f32,
) {
    // Now a Winamp-style analyzer with peak hold, same call for every plugin.
    // `sr` is a hint; the scope knows the real rate.
    let real = scope.sample_rate.load(Ordering::Relaxed);
    crate::displays::analyzer(ui, scope, rect, if real > 1000.0 { real } else { sr });
}

// ---------------------------------------------------------------------------
// User file-presets — save/load arbitrary parameter snapshots to
// ~/.superduper-dsp/<plugin>/presets/<name>.json. Plugins call into
// these helpers from their GUI; the JSON format is intentionally simple
// (just the param vector + optional extra section for plugin-specific
// blobs the simple_state helper can't serialise alone).
// ---------------------------------------------------------------------------

/// `~/.superduper-dsp` (Windows: `%USERPROFILE%\.superduper-dsp`) — where
/// every plugin keeps its user files, same root as the bus and the logs.
pub fn superduper_home() -> std::path::PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join(".superduper-dsp")
}

/// Folder where a plugin keeps its user presets. Auto-created on first save.
pub fn user_preset_dir(plugin_slug: &str) -> std::path::PathBuf {
    superduper_home().join(plugin_slug).join("presets")
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct UserPreset {
    pub version: u32,
    pub name: String,
    pub params: Vec<f32>,
    /// Optional plugin-specific blob (Wave's frame_a curve, Kubyz harmonics,
    /// etc) — serialised as opaque JSON so each plugin can stash its own
    /// shape without breaking the shared loader.
    #[serde(default)]
    pub extra: serde_json::Value,
}

pub const USER_PRESET_VERSION: u32 = 1;

/// "Save as": a new file named after `name` (`user_preset::sanitise_name`).
/// A preset that is already there is never replaced: the error is
/// `ErrorKind::AlreadyExists`. [`replace_user_preset`] is the deliberate one.
pub fn save_user_preset(
    plugin_slug: &str,
    name: &str,
    params: &[AtomicF32],
    extra: serde_json::Value,
) -> std::io::Result<std::path::PathBuf> {
    let safe = crate::user_preset::sanitise_name(name);
    let stem = if safe.is_empty() { "preset" } else { safe.as_str() };
    let path = user_preset_dir(plugin_slug).join(format!("{stem}.json"));
    if path.exists() {
        return Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, format!("\"{stem}\" already exists")));
    }
    write_user_preset(path, stem, params, extra)
}

/// "Save" on a loaded user preset: overwrite the file it came from. `stem` is
/// its name as [`list_user_presets`] found it, used as it is.
pub fn replace_user_preset(
    plugin_slug: &str,
    stem: &str,
    params: &[AtomicF32],
    extra: serde_json::Value,
) -> std::io::Result<std::path::PathBuf> {
    write_user_preset(user_preset_dir(plugin_slug).join(format!("{stem}.json")), stem, params, extra)
}

fn write_user_preset(
    path: std::path::PathBuf,
    name: &str,
    params: &[AtomicF32],
    extra: serde_json::Value,
) -> std::io::Result<std::path::PathBuf> {
    let preset = UserPreset {
        version: USER_PRESET_VERSION,
        name: name.to_string(),
        params: live_values(params),
        extra,
    };
    crate::user_preset::write_file(&path, &serde_json::to_vec_pretty(&preset)?)?;
    Ok(path)
}

pub fn list_user_presets(plugin_slug: &str) -> Vec<std::path::PathBuf> {
    let dir = user_preset_dir(plugin_slug);
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(&dir) else { return out };
    for e in entries.flatten() {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) == Some("json") {
            out.push(p);
        }
    }
    out.sort();
    out
}

pub fn load_user_preset(
    path: &std::path::Path,
    params: &[AtomicF32],
    dirty: &[AtomicBool],
) -> std::io::Result<UserPreset> {
    let file = std::fs::File::open(path)?;
    let preset: UserPreset = serde_json::from_reader(file)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
    if preset.version != USER_PRESET_VERSION {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "preset version mismatch",
        ));
    }
    recall_params(params, &preset.params, dirty);
    Ok(preset)
}

/// A/B snapshot pair — each slot is a frozen copy of every param.
/// `current` points at which slot the user is editing right now.
/// A slot is empty until something was saved into it.
#[derive(Default)]
pub struct AbSnapshot {
    pub a: std::sync::Mutex<Vec<f32>>,
    pub b: std::sync::Mutex<Vec<f32>>,
    pub current_is_b: std::sync::atomic::AtomicBool,
}

impl AbSnapshot {
    pub fn new(n: usize) -> Self {
        Self {
            a: std::sync::Mutex::new(Vec::with_capacity(n)),
            b: std::sync::Mutex::new(Vec::with_capacity(n)),
            current_is_b: std::sync::atomic::AtomicBool::new(false),
        }
    }
}

/// Snapshot the live params into the currently-inactive slot (A or B,
/// whichever the user isn't editing). The user stays on the slot they are
/// on: `ab_swap` is the switch.
pub fn ab_copy_to_other(snap: &AbSnapshot, params: &[AtomicF32], _dirty: &[AtomicBool]) {
    let was_b = snap.current_is_b.load(Ordering::Relaxed);
    let target = if was_b { &snap.a } else { &snap.b };
    *target.lock().unwrap() = live_values(params);
}

/// Swap A↔B: snapshot live into current, then load the other slot back
/// into the live params. Raises dirty on every param so REAPER records
/// the switch into automation. The first switch to a slot nobody filled
/// keeps the live values: B starts as a copy of A, and the host hears nothing.
pub fn ab_swap(snap: &AbSnapshot, params: &[AtomicF32], dirty: &[AtomicBool]) {
    let was_b = snap.current_is_b.load(Ordering::Relaxed);
    let current = if was_b { &snap.b } else { &snap.a };
    let other = if was_b { &snap.a } else { &snap.b };
    *current.lock().unwrap() = live_values(params);
    // Load other slot into live + mark every param dirty (empty: a no-op).
    recall_params(params, &other.lock().unwrap(), dirty);
    snap.current_is_b.store(!was_b, Ordering::Relaxed);
}

fn live_values(params: &[AtomicF32]) -> Vec<f32> {
    params.iter().map(|a| a.load(Ordering::Relaxed)).collect()
}

/// Write a stored set of values (a preset, an A/B slot) into the live params
/// and mark each one dirty, so the host records the recall and its envelopes
/// do not pull the old values back. Params past the end of `values` keep theirs.
pub fn recall_params(params: &[AtomicF32], values: &[f32], dirty: &[AtomicBool]) {
    for (i, (atom, v)) in params.iter().zip(values).enumerate() {
        atom.store(*v, Ordering::Relaxed);
        if let Some(d) = dirty.get(i) {
            d.store(true, Ordering::Relaxed);
        }
    }
}

/// Restore every param to its declared default. Marks every param dirty
/// so REAPER records the init.
pub fn init_params(params: &[AtomicF32], defs: &[ParamDef], dirty: &[AtomicBool]) {
    for (i, atom) in params.iter().enumerate() {
        if let Some(def) = defs.get(i) {
            atom.store(def.default as f32, Ordering::Relaxed);
        }
        if let Some(d) = dirty.get(i) {
            d.store(true, Ordering::Relaxed);
        }
    }
}

/// Render an A/B/Copy/Init row. Returns nothing — buttons act on the
/// shared state passed in.
pub fn ab_init_bar(
    ui: &mut egui::Ui,
    snap: &AbSnapshot,
    params: &[AtomicF32],
    defs: &[ParamDef],
    dirty: &[AtomicBool],
) {
    ui.horizontal(|ui| {
        let on_b = snap.current_is_b.load(Ordering::Relaxed);
        let a_label = if on_b { "A" } else { "[A]" };
        let b_label = if on_b { "[B]" } else { "B" };
        if ui.button(a_label).clicked() && on_b {
            ab_swap(snap, params, dirty);
        }
        if ui.button(b_label).clicked() && !on_b {
            ab_swap(snap, params, dirty);
        }
        if ui.button("copy →").on_hover_text("copy current to the other slot").clicked() {
            ab_copy_to_other(snap, params, dirty);
        }
        if ui.button("init").on_hover_text("reset every param to its default").clicked() {
            init_params(params, defs, dirty);
        }
    });
}

/// Same as [`param_row`] but also raises a dirty flag whenever the user
/// changes the value, so the audio thread can emit a CLAP `ParamValue`
/// event into the host's output queue. That tells the DAW (REAPER /
/// Bitwig / etc) to record the move into its automation lane —
/// without this, GUI knob moves are invisible to the host.
pub fn dirty_param_row(
    ui: &mut egui::Ui,
    atom: &AtomicF32,
    def: &ParamDef,
    dirty: &AtomicBool,
) {
    let before = atom.load(Ordering::Relaxed);
    param_row(ui, atom, def);
    let after = atom.load(Ordering::Relaxed);
    if (after - before).abs() > 1e-9 {
        dirty.store(true, Ordering::Relaxed);
    }
}

/// Bridge to the audio thread for emitting CLAP gesture begin/end events.
/// Holds two parallel flag arrays — one for "user just started dragging",
/// one for "user just released". Audio thread swaps both during `process()`
/// and pushes the appropriate events into the host's output queue.
///
/// The GUI doesn't care about the audio thread's read pattern — it only
/// needs to flip the bit on `drag_started` / `drag_stopped`. The audio
/// thread holds the only consumer view.
#[derive(Copy, Clone)]
pub struct GestureBridge<'a> {
    pub begin: &'a [AtomicBool],
    pub end: &'a [AtomicBool],
}

/// Same as `dirty_param_row` but also fires CLAP gesture begin/end events
/// when the user touches and releases the slider. Inlines the slider so we
/// can read `drag_started` / `drag_stopped` — those fire even on a no-op
/// click, which is exactly the semantic CLAP touch automation expects.
pub fn dirty_param_row_g(
    ui: &mut egui::Ui,
    atom: &AtomicF32,
    def: &ParamDef,
    dirty: &AtomicBool,
    gesture: GestureBridge<'_>,
    param_idx: usize,
) {
    ui.horizontal(|ui| {
        let name = std::str::from_utf8(def.name)
            .unwrap_or("?")
            .trim_end_matches('\0');
        ui.add_sized(
            [104.0, 18.0],
            egui::Label::new(
                egui::RichText::new(name).color(crate::ui_kit::tokens().text2).monospace(),
            ),
        );
        let mut value = atom.load(Ordering::Relaxed);
        let slider = egui::Slider::new(&mut value, (def.min as f32)..=(def.max as f32))
            .show_value(true)
            .clamping(egui::SliderClamping::Always)
            .suffix(if def.unit.is_empty() {
                String::new()
            } else {
                format!(" {}", def.unit)
            });
        let resp = ui.add(slider);
        if resp.drag_started() {
            if let Some(b) = gesture.begin.get(param_idx) {
                b.store(true, Ordering::Relaxed);
            }
        }
        if resp.changed() {
            atom.store(value, Ordering::Relaxed);
            dirty.store(true, Ordering::Relaxed);
        }
        if resp.drag_stopped() {
            if let Some(e) = gesture.end.get(param_idx) {
                e.store(true, Ordering::Relaxed);
            }
        }
    });
}

/// Toggle row: LED-style on/off button instead of a slider, for params
/// that are really booleans (Ess Listen, Plos On, Hum On, ...). Atomic
/// holds 0.0 = off, 1.0 = on. `def.name` is used as the row label.
///
/// Variants:
/// - `toggle_row` — paint only, no host plumbing
/// - `dirty_toggle_row` — mark dirty on click so host automation records
/// - `dirty_toggle_row_g` — also fires CLAP gesture Begin/End
pub fn toggle_row(ui: &mut egui::Ui, atom: &AtomicF32, def: &ParamDef) -> egui::Response {
    let name = crate::ui_kit::param_name(def);
    let on = atom.load(Ordering::Relaxed) >= 0.5;
    let resp = ui
        .horizontal(|ui| {
            crate::ui_kit::row_label(ui, name);
            crate::ui_kit::switch(ui, on, if on { "ON" } else { "OFF" })
        })
        .inner;
    if resp.clicked() {
        atom.store(if on { 0.0 } else { 1.0 }, Ordering::Relaxed);
    }
    resp
}

pub fn dirty_toggle_row(
    ui: &mut egui::Ui,
    atom: &AtomicF32,
    def: &ParamDef,
    dirty: &AtomicBool,
) {
    let before = atom.load(Ordering::Relaxed);
    toggle_row(ui, atom, def);
    let after = atom.load(Ordering::Relaxed);
    if (after - before).abs() > 1e-9 {
        dirty.store(true, Ordering::Relaxed);
    }
}

pub fn dirty_toggle_row_g(
    ui: &mut egui::Ui,
    atom: &AtomicF32,
    def: &ParamDef,
    dirty: &AtomicBool,
    gesture: GestureBridge<'_>,
    param_idx: usize,
) {
    let before = atom.load(Ordering::Relaxed);
    let resp = toggle_row(ui, atom, def);
    let after = atom.load(Ordering::Relaxed);
    if (after - before).abs() > 1e-9 {
        dirty.store(true, Ordering::Relaxed);
        // Toggle is a discrete step — pulse begin+end on the same frame
        // so touch-automation latches close instantly.
        if let Some(b) = gesture.begin.get(param_idx) {
            b.store(true, Ordering::Relaxed);
        }
        if let Some(e) = gesture.end.get(param_idx) {
            e.store(true, Ordering::Relaxed);
        }
    }
    let _ = resp;
}

/// Choice row: radio buttons in a horizontal strip, one per option.
/// Atomic stores the option index as f32 (0.0, 1.0, 2.0, ...).
/// `options` labels are displayed left-to-right; the index is clamped
/// to `options.len() - 1`. Use for enum-style params (Type, Mode, Curve,
/// OS, Wave) instead of an opaque numeric slider.
pub fn choice_row(
    ui: &mut egui::Ui,
    atom: &AtomicF32,
    def: &ParamDef,
    options: &[&str],
) -> bool {
    let current = atom.load(Ordering::Relaxed).round().max(0.0) as usize;
    let picked = ui
        .horizontal_wrapped(|ui| {
            crate::ui_kit::row_label(ui, crate::ui_kit::param_name(def));
            crate::ui_kit::chips(ui, current, options)
        })
        .inner;
    if let Some(i) = picked {
        atom.store(i as f32, Ordering::Relaxed);
        true
    } else {
        false
    }
}

pub fn dirty_choice_row(
    ui: &mut egui::Ui,
    atom: &AtomicF32,
    def: &ParamDef,
    options: &[&str],
    dirty: &AtomicBool,
) {
    if choice_row(ui, atom, def, options) {
        dirty.store(true, Ordering::Relaxed);
    }
}

pub fn dirty_choice_row_g(
    ui: &mut egui::Ui,
    atom: &AtomicF32,
    def: &ParamDef,
    options: &[&str],
    dirty: &AtomicBool,
    gesture: GestureBridge<'_>,
    param_idx: usize,
) {
    if choice_row(ui, atom, def, options) {
        dirty.store(true, Ordering::Relaxed);
        if let Some(b) = gesture.begin.get(param_idx) {
            b.store(true, Ordering::Relaxed);
        }
        if let Some(e) = gesture.end.get(param_idx) {
            e.store(true, Ordering::Relaxed);
        }
    }
}

/// Render a clickable text "link" that opens `url` in the OS default
/// browser. Best-effort — failures are silent (the URL is shown in the
/// label so the user can copy it manually).
pub fn link_button(ui: &mut egui::Ui, label: &str, url: &str) -> egui::Response {
    let resp = ui.selectable_label(
        false,
        egui::RichText::new(label).color(GREEN_BRIGHT).monospace().underline(),
    );
    if resp.clicked() {
        open_url(url);
    }
    resp.on_hover_text(url)
}

pub(crate) fn open_url(url: &str) {
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(url).spawn();
    }
    #[cfg(target_os = "windows")]
    {
        // Not `cmd /C start`: that flashes a console over the DAW.
        let _ = std::process::Command::new("rundll32")
            .args(["url.dll,FileProtocolHandler", url]).spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = std::process::Command::new("xdg-open").arg(url).spawn();
    }
}

/// Render a collapsible Help block. Pass a list of `(heading, body)`
/// sections — each renders as a sub-heading inside the collapsing area.
/// Use this for in-plugin documentation so the user never has to leave
/// the DAW to read a manual.
///
/// `id` must be unique across the plugin (it's the egui persistent ID
/// salt for the open/closed state).
pub fn help_block(ui: &mut egui::Ui, id: &str, sections: &[(&str, &str)]) {
    egui::CollapsingHeader::new(
        egui::RichText::new("? help").color(GREEN_BRIGHT).monospace(),
    )
    .id_salt(id)
    .default_open(false)
    .show(ui, |ui| {
        for (heading, body) in sections {
            if !heading.is_empty() {
                ui.label(
                    egui::RichText::new(*heading)
                        .color(GREEN_BRIGHT)
                        .monospace()
                        .strong(),
                );
            }
            ui.label(
                egui::RichText::new(*body)
                    .color(GREEN)
                    .monospace()
                    .small(),
            );
            ui.add_space(4.0);
        }
    });
}

/// Same as `help_block` but each section can also carry a list of
/// `(label, url)` link buttons rendered under its body — useful for
/// the NAM plugin where the help text points at community sites the
/// user can click straight into.
pub fn help_block_with_links(
    ui: &mut egui::Ui,
    id: &str,
    sections: &[(&str, &str, &[(&str, &str)])],
) {
    egui::CollapsingHeader::new(
        egui::RichText::new("? help").color(GREEN_BRIGHT).monospace(),
    )
    .id_salt(id)
    .default_open(false)
    .show(ui, |ui| {
        for (heading, body, links) in sections {
            if !heading.is_empty() {
                ui.label(
                    egui::RichText::new(*heading)
                        .color(GREEN_BRIGHT)
                        .monospace()
                        .strong(),
                );
            }
            if !body.is_empty() {
                ui.label(
                    egui::RichText::new(*body)
                        .color(GREEN)
                        .monospace()
                        .small(),
                );
            }
            if !links.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    for (label, url) in *links {
                        link_button(ui, label, url);
                    }
                });
            }
            ui.add_space(4.0);
        }
    });
}

/// Vertical pointer overlay for an existing spectrum strip. Draws a
/// dashed vertical line at `freq_hz` (log-mapped to the strip's rect)
/// with a caption above showing the frequency and a gain-reduction
/// reading. Use after `draw_spectrum_strip` so it paints on top.
///
/// Frequency mapping mirrors `draw_spectrum_strip` (20 Hz .. 20 kHz log).
pub fn draw_spectrum_marker(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    label: &str,
    freq_hz: f32,
    gr_db: f32,
) {
    draw_spectrum_marker_colored(ui, rect, label, freq_hz, gr_db, GREEN_BRIGHT, true);
}

fn freq_to_x(freq_hz: f32, rect: egui::Rect) -> f32 {
    let f = freq_hz.clamp(20.0, 20_000.0);
    let t = (f.log10() - 20f32.log10()) / (20_000f32.log10() - 20f32.log10());
    rect.left() + t * rect.width()
}

/// Same as `draw_spectrum_marker` but with explicit colour + optional readout.
/// Set `show_db = false` when the marker is just a position indicator
/// (e.g. plosive HPF cutoff or hum harmonics) without a live GR value.
pub fn draw_spectrum_marker_colored(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    label: &str,
    freq_hz: f32,
    gr_db: f32,
    color: egui::Color32,
    show_db: bool,
) {
    let x = freq_to_x(freq_hz, rect);
    let painter = ui.painter_at(rect);
    // Dashed line
    let dash_h = 6.0;
    let gap = 4.0;
    let mut y = rect.top();
    while y < rect.bottom() {
        let y2 = (y + dash_h).min(rect.bottom());
        painter.line_segment(
            [egui::pos2(x, y), egui::pos2(x, y2)],
            egui::Stroke::new(1.5, color),
        );
        y = y2 + gap;
    }
    // Caption above the line, anchored so it doesn't fall off the edge
    let f_text = if show_db {
        if freq_hz >= 1000.0 {
            format!("{} {:.1}k · {:.1} dB", label, freq_hz / 1000.0, gr_db)
        } else {
            format!("{} {:.0} Hz · {:.1} dB", label, freq_hz, gr_db)
        }
    } else if freq_hz >= 1000.0 {
        format!("{} {:.1}k", label, freq_hz / 1000.0)
    } else {
        format!("{} {:.0} Hz", label, freq_hz)
    };
    let caption = painter.layout_no_wrap(f_text, egui::FontId::monospace(11.0), color);
    let width = caption.size().x;
    let left = if x + 4.0 + width <= rect.right() { x + 4.0 } else { x - 4.0 - width };
    painter.galley(egui::pos2(left.max(rect.left()), rect.top() + 2.0), caption, color);
}

/// Highlight a frequency band on a spectrum strip — translucent fill from
/// `f_lo` to `f_hi`, useful for visualising EQ cut zones (Ess Range,
/// Plos HPF, Lo body cut). Paint BEFORE `draw_spectrum_marker_colored`
/// so the line + caption render on top.
pub fn draw_spectrum_band_overlay(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    f_lo: f32,
    f_hi: f32,
    fill: egui::Color32,
) {
    let x_lo = freq_to_x(f_lo, rect);
    let x_hi = freq_to_x(f_hi, rect);
    if x_hi <= x_lo {
        return;
    }
    let painter = ui.painter_at(rect);
    let band = egui::Rect::from_min_max(
        egui::pos2(x_lo, rect.top()),
        egui::pos2(x_hi, rect.bottom()),
    );
    painter.rect_filled(band, 0.0, fill);
}

// ---------------------------------------------------------------------------
// Resize bridge — main thread (CLAP `set_size`) → GUI thread (`resize_to`)
// ---------------------------------------------------------------------------

pub type ResizeBridge = Arc<(AtomicU32, AtomicU32)>;

pub fn new_resize_bridge(default_w: u32, default_h: u32) -> ResizeBridge {
    Arc::new((AtomicU32::new(default_w), AtomicU32::new(default_h)))
}

/// Resize the plugin window to the host's size, given in logical points (what
/// CLAP `set_size` hands over). Goes through `ViewportCommand::InnerSize`, which
/// egui-baseview turns into `Window::resize`: the native view changes size and
/// the scale factor is applied by the resize event. `Queue::resize` is the wrong
/// call here: it only changes egui's render surface and takes physical pixels, so
/// on a Retina screen the UI drew at half size in the corner of a stale view
/// (seen in REAPER 2026-12-20 when the FX window was dragged larger).
pub fn resize_to(ctx: &egui::Context, size: (u32, u32)) {
    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(size.0 as f32, size.1 as f32)));
}

pub fn read_bridge(bridge: &ResizeBridge) -> (u32, u32) {
    (
        bridge.0.load(Ordering::Relaxed),
        bridge.1.load(Ordering::Relaxed),
    )
}

pub fn write_bridge(bridge: &ResizeBridge, w: u32, h: u32) {
    bridge.0.store(w, Ordering::Relaxed);
    bridge.1.store(h, Ordering::Relaxed);
}

// ---------------------------------------------------------------------------
// Theme
// ---------------------------------------------------------------------------

// ===========================================================================
// Theme — retro phosphor-CRT / hacker terminal: pure black background,
// bright green text/lines, monospace font, tight spacing. Inspired by old
// Tek scopes and the original VST plugins that came on Atari ST.
// ===========================================================================

// Phosphor green calibrated to look like a Tek scope or vintage VT220 — NOT
// pure-bright neon. Saturated but with enough yellow-warm to be readable
// without burning the eyes.
pub const BG: egui::Color32 = egui::Color32::from_rgb(10, 14, 12);
pub const PANEL_BG: egui::Color32 = egui::Color32::from_rgb(16, 22, 18);
pub const TRACK_BG: egui::Color32 = egui::Color32::from_rgb(34, 44, 38);
pub const GREEN_BRIGHT: egui::Color32 = egui::Color32::from_rgb(120, 220, 140);
pub const GREEN: egui::Color32 = egui::Color32::from_rgb(90, 180, 110);
pub const GREEN_DIM: egui::Color32 = egui::Color32::from_rgb(60, 130, 80);
pub const GREEN_FAINT: egui::Color32 = egui::Color32::from_rgb(36, 80, 50);
/// Bright accent — same as GREEN_BRIGHT but the name is referenced from old
/// per-plugin code.
pub const SECTION_COLOR: egui::Color32 = GREEN_BRIGHT;

/// Apply SuperDuper's shared egui theme. Compact (12 px body), monospace,
/// green-on-black "old terminal" look. One-shot — call from the
/// egui-baseview `build` closure.
pub fn install_default_style(ctx: &egui::Context) {
    // The design system lives in `ui_kit`; the header re-applies it with the
    // plugin's family once it knows the title.
    crate::ui_kit::apply_style(ctx, crate::ui_kit::family(ctx));
}

// ---------------------------------------------------------------------------
// Layout helpers
// ---------------------------------------------------------------------------

/// A section: bevelled panel with a caps title (see `ui_kit::card`).
pub fn section<R>(ui: &mut egui::Ui, title: &str, body: impl FnOnce(&mut egui::Ui) -> R) -> R {
    crate::ui_kit::card(ui, title, body)
}

/// Render one parameter row: monospace label (90 px) + slider + value + unit.
/// Reads `atom` atomically, writes back on change.
pub fn param_row(ui: &mut egui::Ui, atom: &AtomicF32, def: &ParamDef) {
    let mut value = atom.load(Ordering::Relaxed);
    let name = std::str::from_utf8(def.name)
        .unwrap_or("?")
        .trim_end_matches('\0');

    ui.horizontal(|ui| {
        ui.add_sized(
            [104.0, 18.0],
            egui::Label::new(egui::RichText::new(name).color(crate::ui_kit::tokens().text2).monospace()),
        );
        let slider = egui::Slider::new(&mut value, (def.min as f32)..=(def.max as f32))
            .show_value(true)
            .clamping(egui::SliderClamping::Always)
            .suffix(if def.unit.is_empty() {
                String::new()
            } else {
                format!(" {}", def.unit)
            });
        if ui.add(slider).changed() {
            atom.store(value, Ordering::Relaxed);
        }
    });
}

/// Preset selector dropdown. Updates `selected` if user picks a new preset
/// and returns `true` on change.
pub fn preset_combo(
    ui: &mut egui::Ui,
    combo_id: &str,
    preset_names: &[&'static str],
    selected: &mut Option<usize>,
) -> bool {
    let mut clicked: Option<usize> = None;
    let current_name = selected.and_then(|i| preset_names.get(i).copied()).unwrap_or("—");
    egui::ComboBox::from_id_salt(combo_id)
        .selected_text(current_name)
        .width(180.0)
        .show_ui(ui, |ui| {
            for (i, name) in preset_names.iter().enumerate() {
                if ui
                    .selectable_label(*selected == Some(i), *name)
                    .clicked()
                {
                    clicked = Some(i);
                }
            }
        });
    if let Some(i) = clicked {
        *selected = Some(i);
        true
    } else {
        false
    }
}

/// Title bar: `sdsp> TITLE  v0.X.NNNNN  ──────  [preset] [bypass]`.
/// Returns the newly selected preset index, if any.
#[allow(clippy::too_many_arguments)]
pub fn top_bar(
    ui: &mut egui::Ui,
    title: &str,
    build_num: &str,
    build_date: &str,
    bypass: &AtomicBool,
    combo_id: &str,
    preset_names: &[&'static str],
    selected_preset: &mut Option<usize>,
) -> Option<usize> {
    top_bar_inner(None, ui, title, build_num, build_date, bypass, combo_id, preset_names, selected_preset)
}

/// `top_bar` plus the `[ ] mix` toggle: the whole mix from the bus in a
/// floating window, focused on this plugin's own track (`scope`).
#[allow(clippy::too_many_arguments)]
pub fn top_bar_mix(
    scope: &LiveScope,
    ui: &mut egui::Ui,
    title: &str,
    build_num: &str,
    build_date: &str,
    bypass: &AtomicBool,
    combo_id: &str,
    preset_names: &[&'static str],
    selected_preset: &mut Option<usize>,
) -> Option<usize> {
    top_bar_inner(Some(scope), ui, title, build_num, build_date, bypass, combo_id, preset_names, selected_preset)
}

#[allow(clippy::too_many_arguments)]
fn top_bar_inner(
    scope: Option<&LiveScope>,
    ui: &mut egui::Ui,
    title: &str,
    build_num: &str,
    _build_date: &str,
    bypass: &AtomicBool,
    combo_id: &str,
    preset_names: &[&'static str],
    selected_preset: &mut Option<usize>,
) -> Option<usize> {
    // Older call shape (title + combo); `preset_bar::preset_header` is the
    // full bar with search, user presets, A/B and undo.
    let fam = crate::ui_kit::Family::of(title);
    crate::ui_kit::apply_style(ui.ctx(), fam);
    crate::preset_bar::title_row(ui, scope, title, build_num, bypass, fam);
    let mut new_selection = None;
    ui.horizontal(|ui| {
        let n = preset_names.len();
        if n > 0 {
            let step = |d: isize, sel: &Option<usize>| -> usize {
                sel.map(|i| (i as isize + d).rem_euclid(n as isize) as usize).unwrap_or(0)
            };
            if ui.button("◀").on_hover_text("previous preset").clicked() {
                let i = step(-1, selected_preset);
                *selected_preset = Some(i);
                new_selection = Some(i);
            }
            if ui.button("▶").on_hover_text("next preset").clicked() {
                let i = step(1, selected_preset);
                *selected_preset = Some(i);
                new_selection = Some(i);
            }
        }
        if preset_combo(ui, combo_id, preset_names, selected_preset) {
            new_selection = *selected_preset;
        }
    });
    if let Some(scope) = scope {
        crate::mix_view::mix_strip(ui, scope);
    }
    ui.add_space(4.0);
    new_selection
}

#[cfg(test)]
pub(crate) mod ab_tests;

#[cfg(test)]
mod key_tests {
    use super::*;

    #[test]
    fn params_doc_sets_by_name_clamps_and_tells_the_host() {
        use superduper_dsp_sdk::clap_helpers::ParamDef;
        static DEFS: &[ParamDef] = &[
            ParamDef { id: 0, name: b"Key Depth", min: 0.0, max: 24.0, default: 0.0, unit: "dB" },
            ParamDef { id: 1, name: b"Mix", min: 0.0, max: 1.0, default: 1.0, unit: "" },
        ];
        struct S { v: [AtomicF32; 2], d: [std::sync::atomic::AtomicBool; 2] }
        let s = S { v: [AtomicF32::new(0.0), AtomicF32::new(1.0)], d: Default::default() };
        let p = ParamsAccess::<S> { defs: DEFS, values: |s| &s.v, dirty: Some(|s| &s.d) };
        let out = params_doc(&p, &s, "set", serde_json::json!({"key depth": 30.0})).expect("set");
        assert_eq!(out["Key Depth"], 24.0, "case-insensitive, clamped to max");
        assert_eq!(s.v[0].load(Ordering::Relaxed), 24.0);
        assert!(s.d[0].load(Ordering::Relaxed) && !s.d[1].load(Ordering::Relaxed), "only the changed one is dirty");
        let e = params_doc(&p, &s, "set", serde_json::json!({"Depth": 1.0})).unwrap_err();
        assert!(e.contains("Key Depth, Mix"), "{e}");
        let got = params_doc(&p, &s, "get", serde_json::Value::Null).expect("get");
        assert_eq!(got[1]["name"], "Mix");
    }

    #[test]
    fn key_level_reads_the_band_at_its_centre_and_interpolates_between() {
        let sc = LiveScope::new(64);
        for (b, a) in sc.key_bands.iter().enumerate() { a.store(b as f32, Ordering::Relaxed); }
        let e = superduper_dsp_sdk::bus::band_edges();
        let centre = |b: usize| (e[b] * e[b + 1]).sqrt();
        assert!((sc.key_db_at(centre(10)) - 10.0).abs() < 1e-3);
        assert!((sc.key_db_at((centre(10) * centre(11)).sqrt()) - 10.5).abs() < 1e-3, "halfway on a log axis");
        assert_eq!(sc.key_db_at(5.0), 0.0, "below the first centre: clamped");
        assert_eq!(sc.key_db_at(30_000.0), 31.0);
    }
}

#[cfg(test)]
mod midi_learn_tests {
    use super::*;

    #[test]
    fn learn_binds_next_cc_and_lookups_are_lock_free() {
        let l = MidiLearnState::new();
        assert_eq!(l.handle_cc(74), None);
        l.arm(5);
        assert!(l.is_learning(5));
        assert_eq!(l.handle_cc(74), None, "the learning CC is consumed");
        assert!(!l.is_learning(5));
        assert_eq!(l.handle_cc(74), Some(5));
        assert_eq!(l.handle_cc(1), None);
        assert_eq!(l.bound_cc(5), Some(74));
        // A CC number with the high bit set must not index out of bounds.
        assert_eq!(l.handle_cc(74 | 0x80), Some(5));
        l.replace(&[(1, 2), (11, 3)]);
        assert_eq!(l.snapshot(), vec![(1, 2), (11, 3)]);
        assert_eq!(l.handle_cc(74), None);
        l.clear_for_param(2);
        assert_eq!(l.snapshot(), vec![(11, 3)]);
    }
}
