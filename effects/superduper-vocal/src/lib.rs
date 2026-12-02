//! SuperDuper Vocal — split-band de-esser + ratio-based de-clicker.
//!
//! Two cleanup stages in series. Either can be set to 0 amount to bypass.
//!
//! # De-Esser (split-band)
//! Standard technique used by SSL, FabFilter Pro-DS, Waves Renaissance
//! De-Esser when set to "split" mode.
//!
//! 1. RBJ biquad HPF at the user's sibilance frequency yields the
//!    "sibilance band". The complement (`input - sibilance`) is the
//!    "body band". Both bands sum back to bit-identical input until we
//!    touch the sibilance band — important for transparency on quiet
//!    passages.
//! 2. Envelope detector on `max(|sibilance_L|, |sibilance_R|)` with a
//!    fast attack (0.5 ms) and short release (20 ms) — sibilants are
//!    short bursts of 2-10 kHz energy, longer time constants smear them.
//! 3. Static gain reduction = -min(env_dB - threshold, amount). The
//!    sibilance band is attenuated by this much; the body band passes
//!    untouched.
//!
//! # De-Clicker (ratio detector)
//! Idea borrowed from iZotope's mouth de-click and accusonus De-Clicker:
//! mouth clicks and lip smacks show up as **transient spikes** that have
//! much higher short-term energy than the local average. A clean vocal
//! line keeps the short / long envelope ratio close to unity (~1.5x at
//! consonant onsets); a click pushes it to 3-8x for a few ms.
//!
//! 1. Compute two envelopes of `|x|`: fast (0.1 ms attack / 0.5 ms
//!    release) and slow (5 ms attack / 50 ms release).
//! 2. If `fast / slow > sensitivity_threshold` AND fast above a floor
//!    (so we don't trigger on silence), schedule a duck — target gain
//!    = `10^(-Amount/20)`.
//! 3. Smooth the duck toward target with a fast attack (~0.5 ms) and
//!    `Sensitivity`-controlled release (3 - 30 ms). Apply broadband to
//!    L+R so the click disappears uniformly.
//!
//! This is **not** AR/LSAR-style interpolation (the academic state of
//! the art) — that's offline-only. Real-time de-clicking with a fast
//! ducker is the JST Gain Reduction / accusonus approach and works
//! well for the kind of mouth noise that shows up in rap vocals.

#![allow(clippy::missing_safety_doc)]

pub mod gui;
pub mod key;
pub mod presets;
pub mod rider;

use atomic_float::AtomicF32;
use clack_common::utils::ClapId;
use clack_extensions::audio_ports::{
    AudioPortFlags, AudioPortInfo, AudioPortInfoWriter, AudioPortType, PluginAudioPorts,
    PluginAudioPortsImpl,
};
use clack_extensions::params::{
    ParamDisplayWriter, ParamInfoWriter, PluginAudioProcessorParams, PluginMainThreadParams,
    PluginParams,
};
use clack_common::stream::{InputStream, OutputStream};
use clack_extensions::state::{PluginState, PluginStateImpl};

use clack_plugin::plugin::features::*;
use clack_plugin::prelude::*;
use std::ffi::CStr;
use std::sync::atomic::Ordering;
use superduper_dsp_sdk::clap_helpers::{ParamDef, SidechainSnapshot};
use superduper_dsp_sdk::{build_date, build_num, plugin_display_name, version_string};
use superduper_synth_core::dsp_blocks::{Biquad, EnvelopeDetector, SmoothedParam};

// ---------------------------------------------------------------------------
// Logging
// ---------------------------------------------------------------------------

fn init_logging() { superduper_dsp_sdk::log::init("vocal"); }
use superduper_dsp_sdk::slog;

// ---------------------------------------------------------------------------
// Params — De-Ess section (4) + De-Click section (3) + Output (2)
// ---------------------------------------------------------------------------

pub const PARAMS: &[ParamDef] = &[
    ParamDef { id: 0, name: b"Ess Thr",    min: -60.0, max: 0.0,    default: -24.0, unit: "dB" },
    ParamDef { id: 1, name: b"Ess Freq",   min: 2000.0, max: 10000.0, default: 6000.0, unit: "Hz" },
    ParamDef { id: 2, name: b"Ess Amt",    min: 0.0,   max: 18.0,   default: 6.0,   unit: "dB" },
    ParamDef { id: 3, name: b"Ess Range",  min: 0.0,   max: 1.0,    default: 1.0,   unit: ""   },
    // Ratio threshold — short-env / long-env. Below 1.5 every consonant
    // triggers; above 6 most mouth clicks slip through.
    ParamDef { id: 4, name: b"Clk Sens",   min: 1.5,   max: 8.0,    default: 3.0,   unit: "x"  },
    ParamDef { id: 5, name: b"Clk Amt",    min: 0.0,   max: 24.0,   default: 12.0,  unit: "dB" },
    ParamDef { id: 6, name: b"Clk Floor",  min: -60.0, max: -20.0,  default: -40.0, unit: "dB" },
    ParamDef { id: 7, name: b"Output",     min: -24.0, max: 24.0,   default: 0.0,   unit: "dB" },
    ParamDef { id: 8, name: b"Mix",        min: 0.0,   max: 1.0,    default: 1.0,   unit: ""   },
    // Low-band de-esser — plosives ("p", "t", "b") + low harshness.
    // Same band-split semantics as the primary essing band but tuned
    // around 1 kHz. Default Amt=0 keeps it off until the user dials in.
    ParamDef { id: 9,  name: b"Lo Thr",   min: -60.0,  max: 0.0,     default: -24.0, unit: "dB" },
    ParamDef { id: 10, name: b"Lo Freq",  min: 300.0,  max: 3000.0,  default: 1000.0, unit: "Hz" },
    ParamDef { id: 11, name: b"Lo Amt",   min: 0.0,    max: 18.0,    default: 0.0,   unit: "dB" },
    // External-key selector: 0 = use dry signal (current behaviour),
    // 1 = use the Sidechain input port for the detector. Lets users
    // key the de-esser off a separate EQ'd vocal send.
    ParamDef { id: 12, name: b"Ext Key",  min: 0.0,    max: 1.0,     default: 0.0,   unit: ""   },
    // Plosive Killer — sub-bass transient detector. Watches the
    // <200 Hz band, when energy spikes (a "p", "b", or "t" mouth
    // pop) it briefly attenuates the lows with a dynamic HPF. The
    // user's `Lo Freq` de-esser sits at ~1 kHz and won't catch sub
    // pops; this fills that gap. Off by default — set Plos On = 1
    // and turn up Plos Amt to taste.
    ParamDef { id: 13, name: b"Plos On",  min: 0.0,    max: 1.0,     default: 0.0,   unit: ""   },
    ParamDef { id: 14, name: b"Plos Thr", min: -60.0,  max: 0.0,     default: -24.0, unit: "dB" },
    ParamDef { id: 15, name: b"Plos Amt", min: 0.0,    max: 24.0,    default: 12.0,  unit: "dB" },
    ParamDef { id: 16, name: b"Plos Freq",min: 40.0,   max: 250.0,   default: 120.0, unit: "Hz" },
    // Hum Remover — cascade of narrow biquad notches at 50/60 Hz
    // and its first 5 harmonics. Adaptively rolled off as `Strength`
    // goes from 0 → 1; at 1.0 each notch removes ~10 dB centered on
    // its target frequency.
    ParamDef { id: 17, name: b"Hum On",   min: 0.0,    max: 1.0,     default: 0.0,   unit: ""   },
    ParamDef { id: 18, name: b"Hum Freq", min: 50.0,   max: 60.0,    default: 50.0,  unit: "Hz" },
    ParamDef { id: 19, name: b"Hum Str",  min: 0.0,    max: 1.0,     default: 0.7,   unit: ""   },
    // Stage 2 — frequency-tracking de-esser. When `Ess Track` is on,
    // the de-esser's HPF cutoff is moved between 4.5 kHz ("s" body)
    // and 9 kHz ("sh" high) every sample according to which sub-band
    // has more sibilance energy. Different vocals' sibilants sit at
    // different frequencies (4-9 kHz range); tracking puts the cut
    // right where the actual hiss lives — Sibalance-style behaviour.
    ParamDef { id: 20, name: b"Ess Track", min: 0.0,   max: 1.0,     default: 0.0,   unit: ""   },
    // `Ess Listen` solos the reduced (sibilant-only) band — output
    // contains ONLY what's being cut, so the user can dial threshold
    // and amount precisely without guessing. Mastering workflow:
    // turn on, find the harshest setting, turn off, leave threshold.
    ParamDef { id: 21, name: b"Ess Listen", min: 0.0,  max: 1.0,     default: 0.0,   unit: ""   },
    // Sub mode — when ON, only the de-esser core runs. Plosive Killer,
    // Hum Remover, De-Clicker, and the Lo body cut are bypassed even if
    // their toggles say otherwise. Use when chaining a second Vocal
    // instance as a "Sib 2" band so it doesn't double-process the
    // shared cleanup stages above it.
    ParamDef { id: 22, name: b"Sub Mode", min: 0.0,    max: 1.0,     default: 0.0,   unit: ""   },
    // Vocal rider (Mixing Secrets ch19), keyed by the bus key = the backing
    // (instrumental bus or the master; see rider.rs for keying the master).
    // Rider = how much of the ride to apply (0 = off); Rider Target = the
    // vocal's level over the key's; Rider Max = the most it may move either
    // way. Slow: the key is 50–100 ms late, the gain glides over ~300 ms.
    ParamDef { id: 23, name: b"Rider",        min: 0.0,   max: 1.0,  default: 0.0, unit: ""   },
    ParamDef { id: 24, name: b"Rider Target", min: -12.0, max: 12.0, default: 3.0, unit: "dB" },
    ParamDef { id: 25, name: b"Rider Max",    min: 0.0,   max: 12.0, default: 6.0, unit: "dB" },
];

/// Params that are discrete: enums, booleans, the preset selector. Declared to
/// the host with IS_STEPPED so it quantises automation instead of sweeping
/// through the intermediate values — a ramp across a preset selector otherwise
/// recalls every kit between the two endpoints.
const STEPPED_PARAMS: &[u32] = &[13, 17, 21, 22];

pub const P_ESS_THR: usize = 0;
pub const P_ESS_FREQ: usize = 1;
pub const P_ESS_AMT: usize = 2;
pub const P_ESS_RANGE: usize = 3;
pub const P_CLK_SENS: usize = 4;
pub const P_CLK_AMT: usize = 5;
pub const P_CLK_FLOOR: usize = 6;
pub const P_OUTPUT: usize = 7;
pub const P_MIX: usize = 8;
pub const P_LO_THR: usize = 9;
pub const P_LO_FREQ: usize = 10;
pub const P_LO_AMT: usize = 11;
pub const P_EXT_KEY: usize = 12;
pub const P_PLOS_ON: usize = 13;
pub const P_PLOS_THR: usize = 14;
pub const P_PLOS_AMT: usize = 15;
pub const P_PLOS_FREQ: usize = 16;
pub const P_HUM_ON: usize = 17;
pub const P_HUM_FREQ: usize = 18;
pub const P_HUM_STR: usize = 19;
pub const P_ESS_TRACK: usize = 20;
pub const P_ESS_LISTEN: usize = 21;
pub const P_SUB_MODE: usize = 22;
pub const P_RIDER: usize = 23;
pub const P_RIDER_TARGET: usize = 24;
pub const P_RIDER_MAX: usize = 25;

// ---------------------------------------------------------------------------
// Shared params
// ---------------------------------------------------------------------------

pub type SharedParams = std::sync::Arc<SharedParamsInner>;

pub struct SharedParamsInner {
    pub params: [AtomicF32; PARAMS.len()],
    pub bypass: std::sync::atomic::AtomicBool,
    pub ab_snapshot: superduper_synth_core::gui::AbSnapshot,
    pub scope: superduper_synth_core::gui::LiveScope,
    pub dirty_params: [std::sync::atomic::AtomicBool; PARAMS.len()],
    pub gesture_begin: [std::sync::atomic::AtomicBool; PARAMS.len()],
    pub gesture_end: [std::sync::atomic::AtomicBool; PARAMS.len()],
    /// Currently-selected preset index — persisted via simple_state
    /// so the dropdown survives project reopens.
    pub active_preset: std::sync::atomic::AtomicU32,
    /// Latest de-ess GR in dB (negative or zero). Block-rate.
    pub ess_gr_db: AtomicF32,
    /// Latest de-click GR in dB (negative or zero). Block-rate.
    pub click_gr_db: AtomicF32,
    /// Frequency the de-esser is currently steering toward (Hz).
    /// With Ess Track off this is the Ess Freq param; with Ess Track
    /// on it follows the 5/7.5 kHz energy ratio. GUI reads this to
    /// paint a vertical pointer over the spectrum strip.
    pub tracked_freq_hz: AtomicF32,
    /// The rider's gain now (dB), block-rate, for the GUI.
    pub rider_gain_db: AtomicF32,
}

pub struct PluginShared {
    pub inner: SharedParams,
}

impl PluginShared {
    pub fn new() -> Self {
        Self {
            inner: std::sync::Arc::new(SharedParamsInner {
                params: std::array::from_fn(|i| AtomicF32::new(PARAMS[i].default as f32)),
                bypass: std::sync::atomic::AtomicBool::new(false),
                dirty_params: std::array::from_fn(|_| std::sync::atomic::AtomicBool::new(false)),
                gesture_begin: std::array::from_fn(|_| std::sync::atomic::AtomicBool::new(false)),
                gesture_end: std::array::from_fn(|_| std::sync::atomic::AtomicBool::new(false)),
                active_preset: std::sync::atomic::AtomicU32::new(0),
                ab_snapshot: superduper_synth_core::gui::AbSnapshot::new(PARAMS.len()),
                scope: superduper_synth_core::gui::LiveScope::new(4096),
                ess_gr_db: AtomicF32::new(0.0),
                click_gr_db: AtomicF32::new(0.0),
                tracked_freq_hz: AtomicF32::new(6000.0),
                rider_gain_db: AtomicF32::new(0.0),
            }),
        }
    }
    pub fn shared_handle(&self) -> SharedParams { std::sync::Arc::clone(&self.inner) }
}

impl Default for PluginShared { fn default() -> Self { Self::new() } }
impl std::ops::Deref for PluginShared {
    type Target = SharedParamsInner;
    fn deref(&self) -> &SharedParamsInner { &self.inner }
}
superduper_synth_core::impl_shared_host!(SharedParamsInner);
impl<'a> clack_plugin::plugin::PluginShared<'a> for PluginShared {}

// ---------------------------------------------------------------------------
// Audio processor
// ---------------------------------------------------------------------------

pub struct PluginMainThread<'a> {
    track_watch: superduper_synth_core::gui::TrackInfoWatch<'a>,
    shared: &'a PluginShared,
    gui_handle: Option<baseview::WindowHandle>,
    gui_resize: gui::ResizeBridge,
}
impl<'a> clack_plugin::plugin::PluginMainThread<'a, PluginShared> for PluginMainThread<'a> {}

pub struct PluginAudioProcessor<'a> {
    shared: &'a PluginShared,
    // De-Ess (high band — sibilance)
    ess_hpf_l: Biquad,
    ess_hpf_r: Biquad,
    ess_env: EnvelopeDetector,
    /// Last freq the HPF was set up at; re-coefficient the biquad when the
    /// smoothed knob value drifts more than the perception-threshold so
    /// dragging the freq slider doesn't pop.
    ess_freq_state: f32,
    /// Centre the ess peaking CUT was last set at. Separate from
    /// `ess_freq_state` (the HPF's), which is updated first every sample, so
    /// comparing against it never saw a frequency move.
    ess_cut_freq_state: f32,
    // De-Ess (low band — plosives)
    lo_hpf_l: Biquad,
    lo_hpf_r: Biquad,
    lo_env: EnvelopeDetector,
    lo_freq_state: f32,
    /// Centre the lo peaking cut was last set at (see `ess_cut_freq_state`).
    lo_cut_freq_state: f32,
    smooth_lo_thr: SmoothedParam,
    smooth_lo_freq: SmoothedParam,
    smooth_lo_amt: SmoothedParam,
    // External-key scratch + routed latch (sized at activate).
    sc: SidechainSnapshot,
    // De-Click — two envelopes per channel + one shared duck-gain state
    click_fast_l: EnvelopeDetector,
    click_fast_r: EnvelopeDetector,
    click_slow_l: EnvelopeDetector,
    click_slow_r: EnvelopeDetector,
    click_gain: f32,
    // Smoothed knobs
    smooth_ess_thr: SmoothedParam,
    smooth_ess_freq: SmoothedParam,
    smooth_ess_amt: SmoothedParam,
    smooth_ess_range: SmoothedParam,
    smooth_clk_sens: SmoothedParam,
    smooth_clk_amt: SmoothedParam,
    smooth_clk_floor: SmoothedParam,
    smooth_output: SmoothedParam,
    smooth_mix: SmoothedParam,
    sample_rate: f32,

    // -------------------------------------------------------------
    // Stage 1 additions — Plosive Killer + Hum Remover + Lookahead.
    // -------------------------------------------------------------
    /// Plosive Killer — sub-bass envelope follower drives a
    /// dynamic low-cut HPF when the band detects a transient pop.
    plos_lpf_l: Biquad,
    plos_lpf_r: Biquad,
    plos_hpf_l: Biquad,
    plos_hpf_r: Biquad,
    plos_env: EnvelopeDetector,
    plos_freq_state: f32,
    /// Hum Remover — cascade of 6 narrow biquad notches (fundamental
    /// + 5 harmonics). One bank per channel; coefficients re-set
    /// when the smoothed `Hum Freq` or `Hum Str` knob moves enough.
    hum_notches_l: [Biquad; 6],
    hum_notches_r: [Biquad; 6],
    hum_freq_state: f32,
    hum_str_state: f32,
    /// Smoothed Stage-1 knobs.
    smooth_plos_thr: SmoothedParam,
    smooth_plos_amt: SmoothedParam,
    smooth_plos_freq: SmoothedParam,
    smooth_hum_str: SmoothedParam,

    /// Stage 2 — frequency-tracking sub-band envelope followers.
    /// Two bandpass biquads + envelope detectors split the sibilance
    /// region into "mid sib" (4.5-6 kHz, the body of "s") and "high
    /// sib" (6-9 kHz, the harsh "sh"). Ratio of their energies steers
    /// the de-esser's HPF cutoff between them.
    track_bp_mid_l: Biquad,
    track_bp_mid_r: Biquad,
    track_bp_high_l: Biquad,
    track_bp_high_r: Biquad,
    track_env_mid: EnvelopeDetector,
    track_env_high: EnvelopeDetector,
    /// One-pole smoother on the tracked frequency so the HPF cutoff
    /// doesn't pitch-zipper as the energy ratio jitters per sample.
    track_freq_smoothed: f32,

    /// Stage 2 — peaking-EQ cut biquads. The OLD architecture was
    /// `body = dry - HPF(dry); output = body + sib·gain` which
    /// suffered from phase mismatch at the crossover (body and the
    /// gain-reduced sib interfere constructively in some bands,
    /// partially undoing the cut — `vocal-inspect` measured only
    /// 0.17 dB reduction where ~3 dB was expected on a sustained
    /// 7.5 kHz sine). The NEW architecture replaces the band-split
    /// with a peaking-EQ notch whose gain tracks the envelope —
    /// single minimum-phase filter, no phase mismatch.
    ess_cut_l: Biquad,
    ess_cut_r: Biquad,
    lo_cut_l: Biquad,
    lo_cut_r: Biquad,
    /// Cached peaking-EQ "current gain" so we only re-coefficient
    /// the biquads when the gain reduction actually moves more than
    /// a small threshold — saves ~10 trig calls per sample.
    ess_cut_gain_db: f32,
    lo_cut_gain_db: f32,
    /// Vocal rider against the bus key (rider.rs).
    rider: rider::Rider,
}

fn apply_param_events(shared: &PluginShared, events: &InputEvents) {
    superduper_dsp_sdk::clap_helpers::apply_param_events(&shared.params, events);
}

impl<'a> clack_plugin::plugin::PluginAudioProcessor<'a, PluginShared, PluginMainThread<'a>>
    for PluginAudioProcessor<'a>
{
    fn activate(
        _host: HostAudioProcessorHandle<'a>,
        _main_thread: &mut PluginMainThread<'a>,
        shared: &'a PluginShared,
        audio_config: PluginAudioConfiguration,
    ) -> Result<Self, PluginError> {
        shared.scope.set_sample_rate(audio_config.sample_rate as f32);
        let sr = audio_config.sample_rate as f32;
        slog!("activate sr={}", sr);
        let load = |i: usize| shared.params[i].load(Ordering::Relaxed);

        let mut ess_hpf_l = Biquad::default();
        let mut ess_hpf_r = Biquad::default();
        let initial_freq = load(P_ESS_FREQ);
        ess_hpf_l.set_hpf(sr, initial_freq, 0.707);
        ess_hpf_r.set_hpf(sr, initial_freq, 0.707);

        let initial_lo_freq = load(P_LO_FREQ);
        let mut lo_hpf_l = Biquad::default();
        let mut lo_hpf_r = Biquad::default();
        lo_hpf_l.set_hpf(sr, initial_lo_freq, 0.707);
        lo_hpf_r.set_hpf(sr, initial_lo_freq, 0.707);

        let buf_cap = audio_config.max_frames_count as usize;

        Ok(Self {
            shared,
            ess_hpf_l,
            ess_hpf_r,
            ess_env: EnvelopeDetector::default(),
            ess_freq_state: initial_freq,
            ess_cut_freq_state: initial_freq,
            lo_hpf_l,
            lo_hpf_r,
            lo_env: EnvelopeDetector::default(),
            lo_freq_state: initial_lo_freq,
            lo_cut_freq_state: initial_lo_freq,
            smooth_lo_thr: SmoothedParam::new(load(P_LO_THR)),
            smooth_lo_freq: SmoothedParam::new(load(P_LO_FREQ)),
            smooth_lo_amt: SmoothedParam::new(load(P_LO_AMT)),
            sc: SidechainSnapshot::new(buf_cap),
            click_fast_l: EnvelopeDetector::default(),
            click_fast_r: EnvelopeDetector::default(),
            click_slow_l: EnvelopeDetector::default(),
            click_slow_r: EnvelopeDetector::default(),
            click_gain: 1.0,
            smooth_ess_thr: SmoothedParam::new(load(P_ESS_THR)),
            smooth_ess_freq: SmoothedParam::new(load(P_ESS_FREQ)),
            smooth_ess_amt: SmoothedParam::new(load(P_ESS_AMT)),
            smooth_ess_range: SmoothedParam::new(load(P_ESS_RANGE)),
            smooth_clk_sens: SmoothedParam::new(load(P_CLK_SENS)),
            smooth_clk_amt: SmoothedParam::new(load(P_CLK_AMT)),
            smooth_clk_floor: SmoothedParam::new(load(P_CLK_FLOOR)),
            smooth_output: SmoothedParam::new(load(P_OUTPUT)),
            smooth_mix: SmoothedParam::new(load(P_MIX)),
            sample_rate: sr,

            plos_lpf_l: { let mut b = Biquad::default(); b.set_lpf(sr, load(P_PLOS_FREQ).max(40.0), 0.707); b },
            plos_lpf_r: { let mut b = Biquad::default(); b.set_lpf(sr, load(P_PLOS_FREQ).max(40.0), 0.707); b },
            plos_hpf_l: { let mut b = Biquad::default(); b.set_hpf(sr, load(P_PLOS_FREQ).max(40.0), 0.707); b },
            plos_hpf_r: { let mut b = Biquad::default(); b.set_hpf(sr, load(P_PLOS_FREQ).max(40.0), 0.707); b },
            plos_env: EnvelopeDetector::default(),
            plos_freq_state: load(P_PLOS_FREQ).max(40.0),
            hum_notches_l: build_hum_bank(sr, load(P_HUM_FREQ), load(P_HUM_STR)),
            hum_notches_r: build_hum_bank(sr, load(P_HUM_FREQ), load(P_HUM_STR)),
            hum_freq_state: load(P_HUM_FREQ),
            hum_str_state: load(P_HUM_STR),
            smooth_plos_thr: SmoothedParam::new(load(P_PLOS_THR)),
            smooth_plos_amt: SmoothedParam::new(load(P_PLOS_AMT)),
            smooth_plos_freq: SmoothedParam::new(load(P_PLOS_FREQ)),
            smooth_hum_str: SmoothedParam::new(load(P_HUM_STR)),

            track_bp_mid_l: {
                let mut b = Biquad::default();
                b.set_bandpass(sr, 5250.0, 1.5);
                b
            },
            track_bp_mid_r: {
                let mut b = Biquad::default();
                b.set_bandpass(sr, 5250.0, 1.5);
                b
            },
            track_bp_high_l: {
                let mut b = Biquad::default();
                b.set_bandpass(sr, 7500.0, 1.5);
                b
            },
            track_bp_high_r: {
                let mut b = Biquad::default();
                b.set_bandpass(sr, 7500.0, 1.5);
                b
            },
            track_env_mid: EnvelopeDetector::default(),
            track_env_high: EnvelopeDetector::default(),
            track_freq_smoothed: 6000.0,

            ess_cut_l: { let mut b = Biquad::default(); b.set_peaking(sr, load(P_ESS_FREQ), 2.5, 0.0); b },
            ess_cut_r: { let mut b = Biquad::default(); b.set_peaking(sr, load(P_ESS_FREQ), 2.5, 0.0); b },
            lo_cut_l: { let mut b = Biquad::default(); b.set_peaking(sr, load(P_LO_FREQ), 2.0, 0.0); b },
            lo_cut_r: { let mut b = Biquad::default(); b.set_peaking(sr, load(P_LO_FREQ), 2.0, 0.0); b },
            ess_cut_gain_db: 0.0,
            lo_cut_gain_db: 0.0,
            rider: rider::Rider::default(),
        })
    }

    fn process(
        &mut self,
        process: Process,
        mut audio: Audio,
        mut events: Events,
    ) -> Result<ProcessStatus, PluginError> {
        // Events, dirty/gesture flags, bypass (which still feeds the bus
        // scope) and the port walk live in synth-core::effect.
        let shared = self.shared;
        let _denormals = superduper_synth_core::effect::begin_events(&**shared, &process, &mut events);

        let sr = self.sample_rate;

        let ess_thr_t = shared.params[P_ESS_THR].load(Ordering::Relaxed);
        let ess_freq_t = shared.params[P_ESS_FREQ].load(Ordering::Relaxed);
        let ess_amt_t = shared.params[P_ESS_AMT].load(Ordering::Relaxed);
        let ess_range_t = shared.params[P_ESS_RANGE].load(Ordering::Relaxed);
        let lo_thr_t = shared.params[P_LO_THR].load(Ordering::Relaxed);
        let lo_freq_t = shared.params[P_LO_FREQ].load(Ordering::Relaxed);
        let lo_amt_t = shared.params[P_LO_AMT].load(Ordering::Relaxed);
        let clk_sens_t = shared.params[P_CLK_SENS].load(Ordering::Relaxed);
        let clk_amt_t = shared.params[P_CLK_AMT].load(Ordering::Relaxed);
        let clk_floor_t = shared.params[P_CLK_FLOOR].load(Ordering::Relaxed);
        let output_t = shared.params[P_OUTPUT].load(Ordering::Relaxed);
        let mix_t = shared.params[P_MIX].load(Ordering::Relaxed);
        let ext_key_on = shared.params[P_EXT_KEY].load(Ordering::Relaxed) >= 0.5;
        let plos_on = shared.params[P_PLOS_ON].load(Ordering::Relaxed) >= 0.5;
        let plos_thr_t = shared.params[P_PLOS_THR].load(Ordering::Relaxed);
        let plos_amt_t = shared.params[P_PLOS_AMT].load(Ordering::Relaxed);
        let plos_freq_t = shared.params[P_PLOS_FREQ].load(Ordering::Relaxed);
        let hum_on = shared.params[P_HUM_ON].load(Ordering::Relaxed) >= 0.5;
        let hum_freq_t = shared.params[P_HUM_FREQ].load(Ordering::Relaxed);
        let hum_str_t = shared.params[P_HUM_STR].load(Ordering::Relaxed);
        let ess_track = shared.params[P_ESS_TRACK].load(Ordering::Relaxed) >= 0.5;
        let ess_listen = shared.params[P_ESS_LISTEN].load(Ordering::Relaxed) >= 0.5;
        // Sub mode masks everything except the de-esser core. Done in
        // the audio thread so the user's actual param values are left
        // intact (toggling Sub off restores their previous setup).
        let sub_mode = shared.params[P_SUB_MODE].load(Ordering::Relaxed) >= 0.5;
        let (plos_on, hum_on, lo_amt_t, clk_amt_t) = if sub_mode {
            (false, false, 0.0, 0.0)
        } else {
            (plos_on, hum_on, lo_amt_t, clk_amt_t)
        };

        // Snapshot the sidechain (port 1) if the user wants external
        // keying. Never routed → fall back to the dry signal inside
        // step_sample; once routed, key silence means "no keying", never a
        // silent mid-song revert to dry.
        let n_frames = (audio.frames_count() as usize).min(self.sc.l.len());
        let sc_present = if ext_key_on {
            self.sc.capture(&mut audio, 1)?
        } else {
            self.sc.routed()
        };
        let use_ext = ext_key_on && sc_present;
        self.update_rider(sr);

        let mut max_ess_gr_db: f32 = 0.0;
        let mut max_click_gr_db: f32 = 0.0;

        superduper_synth_core::effect::run_main_port(&**shared, &mut audio, |l_read, l_write, r| {
            let sc_slice: Option<(&[f32], &[f32])> = if use_ext {
                Some((&self.sc.l[..n_frames], &self.sc.r[..n_frames]))
            } else {
                None
            };

            match r {
                Some((r_read, r_write)) => {
                    // sc_slice borrows self immutably; we need mutable
                    // self for process_stereo. Release the borrow by
                    // re-acquiring slices via raw pointers.
                    let sc_kk = sc_slice.map(|(a, b)| (a.as_ptr(), b.as_ptr()));
                    let owned_sc: Option<(&[f32], &[f32])> = sc_kk.map(|(ap, bp)| unsafe {
                        (
                            core::slice::from_raw_parts(ap, n_frames),
                            core::slice::from_raw_parts(bp, n_frames),
                        )
                    });
                    process_stereo(
                        self, l_read, l_write, r_read, r_write, sr,
                        ess_thr_t, ess_freq_t, ess_amt_t, ess_range_t,
                        lo_thr_t, lo_freq_t, lo_amt_t,
                        clk_sens_t, clk_amt_t, clk_floor_t, output_t, mix_t,
                        plos_on, plos_thr_t, plos_amt_t, plos_freq_t,
                        hum_on, hum_freq_t, hum_str_t,
                        ess_track, ess_listen,
                        owned_sc,
                        &mut max_ess_gr_db, &mut max_click_gr_db,
                    );
                }
                None => {
                    let sc_l_ptr = sc_slice.map(|(a, _)| a.as_ptr());
                    let owned_sc: Option<&[f32]> = sc_l_ptr.map(|p| unsafe {
                        core::slice::from_raw_parts(p, n_frames)
                    });
                    process_mono(
                        self, l_read, l_write, sr,
                        ess_thr_t, ess_freq_t, ess_amt_t, ess_range_t,
                        lo_thr_t, lo_freq_t, lo_amt_t,
                        clk_sens_t, clk_amt_t, clk_floor_t, output_t, mix_t,
                        plos_on, plos_thr_t, plos_amt_t, plos_freq_t,
                        hum_on, hum_freq_t, hum_str_t,
                        ess_track, ess_listen,
                        owned_sc,
                        &mut max_ess_gr_db, &mut max_click_gr_db,
                    );
                }
            }
        })?;

        self.shared.ess_gr_db.store(max_ess_gr_db, Ordering::Relaxed);
        self.shared.click_gr_db.store(max_click_gr_db, Ordering::Relaxed);
        self.shared
            .tracked_freq_hz
            .store(self.track_freq_smoothed, Ordering::Relaxed);
        self.shared.rider_gain_db.store(self.rider.gain_db(), Ordering::Relaxed);

        Ok(ProcessStatus::Continue)
    }
}

impl PluginAudioProcessor<'_> {
    /// Once per block: the rider's knobs and the bus key's level.
    fn update_rider(&mut self, sr: f32) {
        let load = |i: usize| self.shared.params[i].load(Ordering::Relaxed);
        let (ride, target, max) = (load(P_RIDER), load(P_RIDER_TARGET), load(P_RIDER_MAX));
        self.rider.update(&self.shared.scope, ride, target, max, sr);
    }
}

/// Build the 6-stage hum-notch bank — fundamental + first 5 harmonics
/// (50→300 Hz or 60→360 Hz). `strength` 0..1 controls notch Q so the
/// notches widen / narrow with the knob; 1.0 = surgical Q=30, 0.0 =
/// effectively-disabled wide bandwidth. Re-build whenever Hum Freq or
/// Hum Str moves more than a small threshold.
#[inline]
pub(crate) fn finite_or_zero(x: f32) -> f32 {
    if x.is_finite() { x } else { 0.0 }
}

fn build_hum_bank(sr: f32, fundamental: f32, strength: f32) -> [Biquad; 6] {
    let mut bank = [Biquad::default(); 6];
    retune_hum_bank(&mut bank, sr, fundamental, strength);
    bank
}

/// Re-coefficient the notch bank IN PLACE. Rebuilding it from `Biquad::default()`
/// zeroed every filter's state, so each Hum Freq / Hum Str step let the hum
/// back in for one pass and decayed it out again — a thump per drag step.
fn retune_hum_bank(bank: &mut [Biquad; 6], sr: f32, fundamental: f32, strength: f32) {
    let q = (5.0 + strength.clamp(0.0, 1.0) * 25.0).max(0.5);
    for (i, b) in bank.iter_mut().enumerate() {
        let f = fundamental * (i as f32 + 1.0);
        if f < sr * 0.49 {
            b.set_notch(sr, f, q);
        } else {
            // Unity (0 dB peaking), state kept.
            b.set_peaking(sr, sr * 0.25, 1.0, 0.0);
        }
    }
}

/// Per-sample DSP for one (L, R) sample pair. Returns the GR values so the
/// caller can track per-block maxima for the GUI meters. Updated state
/// (filters, envelopes, smoothed knobs, click gain) lives on `p`.
#[allow(clippy::too_many_arguments)]
#[inline]
// External key (key_l/key_r) — if Some, replaces dry signal as the
// detector source. Lets users key the de-esser from an EQ'd send.
fn step_sample(
    p: &mut PluginAudioProcessor<'_>,
    dry_l_in: f32, dry_r_in: f32,
    key_l: Option<f32>, key_r: Option<f32>,
    sr: f32,
    ess_thr_t: f32, ess_freq_t: f32, ess_amt_t: f32, ess_range_t: f32,
    lo_thr_t: f32, lo_freq_t: f32, lo_amt_t: f32,
    clk_sens_t: f32, clk_amt_t: f32, clk_floor_t: f32,
    output_t: f32, mix_t: f32,
    plos_on: bool, plos_thr_t: f32, plos_amt_t: f32, plos_freq_t: f32,
    hum_on: bool, hum_freq_t: f32, hum_str_t: f32,
    ess_track: bool, ess_listen: bool,
) -> (f32, f32, f32, f32) {
    // One NaN/Inf from upstream would live forever in the recursive biquad
    // and envelope state below (NaN·coef stays NaN) — sanitise at entry.
    let dry_l_in = finite_or_zero(dry_l_in);
    let dry_r_in = finite_or_zero(dry_r_in);
    let key_l = key_l.map(finite_or_zero);
    let key_r = key_r.map(finite_or_zero);
    // ----- Stage 1: Hum Remover -----
    // Reset coefficients if Hum Freq or Strength moves enough. Coef
    // recomputation is cheap (6 biquads worth of trig) but we only do
    // it on real change to avoid per-sample work.
    if hum_on {
        if (hum_freq_t - p.hum_freq_state).abs() > 0.1
            || (hum_str_t - p.hum_str_state).abs() > 0.02
        {
            retune_hum_bank(&mut p.hum_notches_l, sr, hum_freq_t, hum_str_t);
            retune_hum_bank(&mut p.hum_notches_r, sr, hum_freq_t, hum_str_t);
            p.hum_freq_state = hum_freq_t;
            p.hum_str_state = hum_str_t;
        }
    }
    let mut dry_l = dry_l_in;
    let mut dry_r = dry_r_in;
    if hum_on {
        for n in p.hum_notches_l.iter_mut() { dry_l = n.process(dry_l); }
        for n in p.hum_notches_r.iter_mut() { dry_r = n.process(dry_r); }
    }

    // ----- Stage 1: Plosive Killer -----
    // Sub-bass LPF isolates the <Plos Freq band where pops live;
    // envelope follower watches for transient spikes. When over
    // threshold, low-end gain reduction kicks in (subtracts the
    // sub-bass component scaled by the attenuation amount).
    let plos_freq = p.smooth_plos_freq.step(plos_freq_t, sr).clamp(40.0, 250.0);
    let plos_thr_db = p.smooth_plos_thr.step(plos_thr_t, sr);
    let plos_amt_db = p.smooth_plos_amt.step(plos_amt_t, sr);
    if plos_on && (plos_freq - p.plos_freq_state).abs() > 2.0 {
        p.plos_lpf_l.set_lpf(sr, plos_freq, 0.707);
        p.plos_lpf_r.set_lpf(sr, plos_freq, 0.707);
        p.plos_hpf_l.set_hpf(sr, plos_freq, 0.707);
        p.plos_hpf_r.set_hpf(sr, plos_freq, 0.707);
        p.plos_freq_state = plos_freq;
    }
    if plos_on {
        // Watch the low band: clone the LPF state by running it
        // forward — sample x → sub_l. Same biquad updates state.
        let sub_l = p.plos_lpf_l.process(dry_l);
        let sub_r = p.plos_lpf_r.process(dry_r);
        let sc = sub_l.abs().max(sub_r.abs());
        let env = p.plos_env.process(sc, sr, 0.3, 35.0);
        let env_db = 20.0 * env.max(1e-9).log10();
        let over = env_db - plos_thr_db;
        let plos_gr_db = if over > 0.0 && plos_amt_db > 0.05 {
            -(over.min(plos_amt_db))
        } else { 0.0 };
        let lo_gain = 10f32.powf(plos_gr_db / 20.0);
        // Reconstruct from band-split: dry = (above + lo_gain * sub).
        let above_l = dry_l - sub_l;
        let above_r = dry_r - sub_r;
        // Run the HPF through to keep biquad state moving even when
        // Plos On isn't transitioning, so toggling on doesn't pop.
        let _ = p.plos_hpf_l.process(dry_l);
        let _ = p.plos_hpf_r.process(dry_r);
        dry_l = above_l + sub_l * lo_gain;
        dry_r = above_r + sub_r * lo_gain;
    }

    let ess_thr = p.smooth_ess_thr.step(ess_thr_t, sr);
    let ess_freq = p.smooth_ess_freq.step(ess_freq_t, sr);
    let ess_amt = p.smooth_ess_amt.step(ess_amt_t, sr);
    let ess_range = p.smooth_ess_range.step(ess_range_t, sr).clamp(0.0, 1.0);
    let lo_thr = p.smooth_lo_thr.step(lo_thr_t, sr);
    let lo_freq = p.smooth_lo_freq.step(lo_freq_t, sr);
    let lo_amt = p.smooth_lo_amt.step(lo_amt_t, sr);
    let clk_sens = p.smooth_clk_sens.step(clk_sens_t, sr);
    let clk_amt = p.smooth_clk_amt.step(clk_amt_t, sr);
    let clk_floor_db = p.smooth_clk_floor.step(clk_floor_t, sr);
    let output_db = p.smooth_output.step(output_t, sr);
    let mix = p.smooth_mix.step(mix_t, sr);

    // ---- Stage 2: frequency-tracking de-esser cutoff ------------------
    // When tracking is on, sample the energy in two sibilance sub-bands
    // (5.25 kHz "s" core + 7.5 kHz "sh" core) and steer the HPF cutoff
    // between 4.5 kHz (mostly "s") and 9 kHz (mostly "sh") based on
    // the energy ratio. Smoothed with a per-sample one-pole to avoid
    // pitch-zipper artefacts when the ratio jitters.
    let effective_ess_freq = if ess_track {
        let band_mid =
            (p.track_bp_mid_l.process(dry_l) + p.track_bp_mid_r.process(dry_r)) * 0.5;
        let band_high =
            (p.track_bp_high_l.process(dry_l) + p.track_bp_high_r.process(dry_r)) * 0.5;
        let env_mid = p.track_env_mid.process(band_mid.abs(), sr, 1.0, 20.0);
        let env_high = p.track_env_high.process(band_high.abs(), sr, 1.0, 20.0);
        let ratio = env_high / (env_mid + env_high + 1e-9);
        let target = 4500.0 + 4500.0 * ratio.clamp(0.0, 1.0);
        // One-pole smoother ~ 8 ms — fast enough to lock onto a "s"
        // attack, slow enough to not chirp.
        let coef = (-1.0 / (0.008 * sr)).exp();
        p.track_freq_smoothed = target + (p.track_freq_smoothed - target) * coef;
        p.track_freq_smoothed
    } else {
        // Tracking off — pull the smoother toward the static knob so
        // the GUI pointer animates instead of jumping when tracking is
        // re-enabled, and so a static "where is the cut" readout still
        // reflects the param.
        let coef = (-1.0 / (0.008 * sr)).exp();
        p.track_freq_smoothed = ess_freq + (p.track_freq_smoothed - ess_freq) * coef;
        p.track_freq_smoothed
    };
    if (effective_ess_freq - p.ess_freq_state).abs() > 5.0 {
        p.ess_hpf_l.set_hpf(sr, effective_ess_freq, 0.707);
        p.ess_hpf_r.set_hpf(sr, effective_ess_freq, 0.707);
        p.ess_freq_state = effective_ess_freq;
    }
    if (lo_freq - p.lo_freq_state).abs() > 5.0 {
        p.lo_hpf_l.set_hpf(sr, lo_freq, 0.707);
        p.lo_hpf_r.set_hpf(sr, lo_freq, 0.707);
        p.lo_freq_state = lo_freq;
    }

    // Detector source: external key if routed, otherwise the dry signal.
    let det_l = key_l.unwrap_or(dry_l);
    let det_r = key_r.unwrap_or(dry_r);

    // Detector path — HPFs ONLY isolate the sibilance/plosive bands
    // for envelope estimation. They no longer feed the audio output
    // (which used to do `body = dry - sib; out = body + sib·gain`
    // and suffered from phase mismatch at the crossover, partially
    // cancelling the cut). The detected sibilance now drives a
    // peaking-EQ notch on the dry signal instead — single
    // minimum-phase filter, no body/sib summation.
    let det_sib_l = p.ess_hpf_l.process(det_l);
    let det_sib_r = p.ess_hpf_r.process(det_r);
    let sc = det_sib_l.abs().max(det_sib_r.abs());
    let env = p.ess_env.process(sc, sr, 0.5, 20.0);
    let env_db = 20.0 * env.max(1e-9).log10();
    let over = env_db - ess_thr;
    let ess_gr_db = if over > 0.0 && ess_amt > 0.05 {
        -(over.min(ess_amt))
    } else {
        0.0
    };
    // Apply: peaking-EQ notch at `effective_ess_freq` with gain
    // `ess_gr_db × range`. Recompute coefficients when gain or freq
    // moves enough (cheap — every few samples on transient).
    let target_ess_cut = ess_gr_db * ess_range;
    if (target_ess_cut - p.ess_cut_gain_db).abs() > 0.05
        || (effective_ess_freq - p.ess_cut_freq_state).abs() > 5.0
    {
        p.ess_cut_l.set_peaking(sr, effective_ess_freq, 2.5, target_ess_cut);
        p.ess_cut_r.set_peaking(sr, effective_ess_freq, 2.5, target_ess_cut);
        p.ess_cut_gain_db = target_ess_cut;
        p.ess_cut_freq_state = effective_ess_freq;
    }
    let after_ess_l = p.ess_cut_l.process(dry_l);
    let after_ess_r = p.ess_cut_r.process(dry_r);

    // Lo-band detector — same band-isolation HPF (detector only).
    let det_lo_l = p.lo_hpf_l.process(det_l);
    let det_lo_r = p.lo_hpf_r.process(det_r);
    let lo_sc = det_lo_l.abs().max(det_lo_r.abs());
    let lo_env = p.lo_env.process(lo_sc, sr, 0.5, 30.0);
    let lo_env_db = 20.0 * lo_env.max(1e-9).log10();
    let lo_over = lo_env_db - lo_thr;
    let lo_gr_db = if lo_over > 0.0 && lo_amt > 0.05 {
        -(lo_over.min(lo_amt))
    } else {
        0.0
    };
    if (lo_gr_db - p.lo_cut_gain_db).abs() > 0.05
        || (lo_freq - p.lo_cut_freq_state).abs() > 5.0
    {
        p.lo_cut_l.set_peaking(sr, lo_freq, 2.0, lo_gr_db);
        p.lo_cut_r.set_peaking(sr, lo_freq, 2.0, lo_gr_db);
        p.lo_cut_gain_db = lo_gr_db;
        p.lo_cut_freq_state = lo_freq;
    }
    let proc_l = p.lo_cut_l.process(after_ess_l);
    let proc_r = p.lo_cut_r.process(after_ess_r);
    // Compute the "sib" used by Listen mode (dry minus processed —
    // i.e. exactly what was cut).
    let sib_l = dry_l - proc_l;
    let sib_r = dry_r - proc_r;
    let ess_gain_lin = 10f32.powf(ess_gr_db * ess_range / 20.0);

    let fast_l = p.click_fast_l.process(proc_l.abs(), sr, 0.1, 0.5);
    let fast_r = p.click_fast_r.process(proc_r.abs(), sr, 0.1, 0.5);
    let slow_l = p.click_slow_l.process(proc_l.abs(), sr, 5.0, 50.0);
    let slow_r = p.click_slow_r.process(proc_r.abs(), sr, 5.0, 50.0);
    let fast = fast_l.max(fast_r);
    let slow = slow_l.max(slow_r).max(1e-6);
    let ratio = fast / slow;
    let fast_db = 20.0 * fast.max(1e-9).log10();

    let target_gain = if ratio > clk_sens && fast_db > clk_floor_db && clk_amt > 0.05 {
        10f32.powf(-clk_amt / 20.0)
    } else {
        1.0
    };
    let release_ms = 3.0 + (clk_sens - 1.5) * (27.0 / 6.5);
    let attack_ms = 0.5_f32;
    let atk_coef = (-1.0 / (attack_ms * 0.001 * sr)).exp();
    let rel_coef = (-1.0 / (release_ms * 0.001 * sr)).exp();
    let coef = if target_gain < p.click_gain { atk_coef } else { rel_coef };
    p.click_gain = target_gain + (p.click_gain - target_gain) * coef;
    let click_gain_db = 20.0 * p.click_gain.max(1e-9).log10();

    let cleaned_l = proc_l * p.click_gain;
    let cleaned_r = proc_r * p.click_gain;
    let out_gain = 10f32.powf(output_db / 20.0);
    let wet_l = cleaned_l * out_gain;
    let wet_r = cleaned_r * out_gain;
    // Listen mode — solo the band that's being reduced (sibilant
    // content × the gain reduction). Lets the user tune Ess Thr / Ess
    // Amt by ear instead of by guessing where the harshness sits.
    if ess_listen {
        // What's actually being cut = dry - processed. This is the
        // signal the peaking-EQ notch removed from the dry input.
        let listen_l = sib_l * out_gain;
        let listen_r = sib_r * out_gain;
        return (listen_l, listen_r, ess_gr_db.min(lo_gr_db), click_gain_db);
    }
    // Suppress dead_code warning on the legacy ess_gain_lin (kept
    // for backwards-compatible interpretation of A/B snapshots).
    let _ = ess_gain_lin;
    let final_l = dry_l * (1.0 - mix) + wet_l * mix;
    let final_r = dry_r * (1.0 - mix) + wet_r * mix;

    // Meter wants the most-negative GR from either band so the user
    // sees activity regardless of which band fired.
    let total_gr_db = ess_gr_db.min(lo_gr_db);
    (final_l, final_r, total_gr_db, click_gain_db)
}

#[allow(clippy::too_many_arguments)]
fn process_stereo(
    p: &mut PluginAudioProcessor<'_>,
    l_read: &[f32], l_write: &mut [f32],
    r_read: &[f32], r_write: &mut [f32],
    sr: f32,
    ess_thr_t: f32, ess_freq_t: f32, ess_amt_t: f32, ess_range_t: f32,
    lo_thr_t: f32, lo_freq_t: f32, lo_amt_t: f32,
    clk_sens_t: f32, clk_amt_t: f32, clk_floor_t: f32,
    output_t: f32, mix_t: f32,
    plos_on: bool, plos_thr_t: f32, plos_amt_t: f32, plos_freq_t: f32,
    hum_on: bool, hum_freq_t: f32, hum_str_t: f32,
    ess_track: bool, ess_listen: bool,
    ext_key: Option<(&[f32], &[f32])>,
    max_ess_gr_db: &mut f32, max_click_gr_db: &mut f32,
) {
    let n = l_read.len().min(r_read.len());
    for i in 0..n {
        let (kl, kr) = ext_key
            .map(|(a, b)| (Some(a.get(i).copied().unwrap_or(0.0)),
                           Some(b.get(i).copied().unwrap_or(0.0))))
            .unwrap_or((None, None));
        let (fl, fr, ess_gr, click_gr) = step_sample(
            p, l_read[i], r_read[i], kl, kr, sr,
            ess_thr_t, ess_freq_t, ess_amt_t, ess_range_t,
            lo_thr_t, lo_freq_t, lo_amt_t,
            clk_sens_t, clk_amt_t, clk_floor_t, output_t, mix_t,
            plos_on, plos_thr_t, plos_amt_t, plos_freq_t,
            hum_on, hum_freq_t, hum_str_t,
            ess_track, ess_listen,
        );
        // The rider listens to the input, before any processing.
        let ride = p.rider.step(l_read[i], r_read[i]);
        let (fl, fr) = (fl * ride, fr * ride);
        l_write[i] = fl;
        r_write[i] = fr;
        if ess_gr < *max_ess_gr_db { *max_ess_gr_db = ess_gr; }
        if click_gr < *max_click_gr_db { *max_click_gr_db = click_gr; }
    }
}

#[allow(clippy::too_many_arguments)]
fn process_mono(
    p: &mut PluginAudioProcessor<'_>,
    l_read: &[f32], l_write: &mut [f32],
    sr: f32,
    ess_thr_t: f32, ess_freq_t: f32, ess_amt_t: f32, ess_range_t: f32,
    lo_thr_t: f32, lo_freq_t: f32, lo_amt_t: f32,
    clk_sens_t: f32, clk_amt_t: f32, clk_floor_t: f32,
    output_t: f32, mix_t: f32,
    plos_on: bool, plos_thr_t: f32, plos_amt_t: f32, plos_freq_t: f32,
    hum_on: bool, hum_freq_t: f32, hum_str_t: f32,
    ess_track: bool, ess_listen: bool,
    ext_key: Option<&[f32]>,
    max_ess_gr_db: &mut f32, max_click_gr_db: &mut f32,
) {
    let n = l_read.len();
    for i in 0..n {
        let s = l_read[i];
        let k = ext_key.and_then(|a| a.get(i).copied());
        let (fl, _fr, ess_gr, click_gr) = step_sample(
            p, s, s, k, k, sr,
            ess_thr_t, ess_freq_t, ess_amt_t, ess_range_t,
            lo_thr_t, lo_freq_t, lo_amt_t,
            clk_sens_t, clk_amt_t, clk_floor_t, output_t, mix_t,
            plos_on, plos_thr_t, plos_amt_t, plos_freq_t,
            hum_on, hum_freq_t, hum_str_t,
            ess_track, ess_listen,
        );
        let fl = fl * p.rider.step(s, s);
        l_write[i] = fl;
        if ess_gr < *max_ess_gr_db { *max_ess_gr_db = ess_gr; }
        if click_gr < *max_click_gr_db { *max_click_gr_db = click_gr; }
    }
}

// ---------------------------------------------------------------------------
// CLAP extensions
// ---------------------------------------------------------------------------

impl PluginAudioPortsImpl for PluginMainThread<'_> {
    fn count(&mut self, is_input: bool) -> u32 { if is_input { 2 } else { 1 } }
    fn get(&mut self, index: u32, is_input: bool, writer: &mut AudioPortInfoWriter) {
        match (index, is_input) {
            (0, _) => writer.set(&AudioPortInfo {
                id: ClapId::new(0),
                name: if is_input { b"Input" } else { b"Output" },
                channel_count: 2,
                flags: AudioPortFlags::IS_MAIN,
                port_type: Some(AudioPortType::STEREO),
                // No in-place: the host must hand us separate input and output
                // buffers. With in-place allowed, split_io had to return a
                // &[f32] and a &mut [f32] over the SAME memory to keep the
                // "read x[i], write y[i]" style working — two noalias slices
                // aliasing each other, which is undefined behaviour whatever
                // the access order. The host's own copy costs the same as the
                // scratch buffer we would otherwise keep per plugin.
                in_place_pair: None,
            }),
            (1, true) => writer.set(&AudioPortInfo {
                id: ClapId::new(1),
                name: b"Sidechain",
                channel_count: 2,
                // No IS_MAIN — secondary input the host can route a key
                // signal through. When the user routes a separate vocal
                // track here, that drives the de-esser detector instead
                // of the dry signal itself.
                flags: AudioPortFlags::empty(),
                port_type: Some(AudioPortType::STEREO),
                in_place_pair: None,
            }),
            _ => {}
        }
    }
}

impl PluginMainThread<'_> {
    /// What a parameter value reads as — the one place for it, so the host's
    /// text entry (`text_to_value`) accepts exactly what the display shows.
    fn display_text<W: core::fmt::Write>(&mut self, id: ClapId, v: f64, w: &mut W) -> core::fmt::Result {
        if id.get() as usize == P_EXT_KEY {
            return write!(w, "{}", if v >= 0.5 { "On" } else { "Off" });
        }
        ParamDef::write_display(PARAMS, id, v, w)
    }
}

impl PluginMainThreadParams for PluginMainThread<'_> {
    fn count(&mut self) -> u32 { PARAMS.len() as u32 }
    fn get_info(&mut self, idx: u32, info: &mut ParamInfoWriter) {
        ParamDef::write_info_stepped(PARAMS, idx, info, STEPPED_PARAMS);
    }
    fn get_value(&mut self, id: ClapId) -> Option<f64> {
        let i = id.get() as usize;
        self.shared.params.get(i).map(|a| a.load(Ordering::Relaxed) as f64)
    }
    fn value_to_text(&mut self, id: ClapId, v: f64, w: &mut ParamDisplayWriter) -> core::fmt::Result {
        self.display_text(id, v, w)
    }
    fn text_to_value(&mut self, id: ClapId, t: &CStr) -> Option<f64> {
        superduper_dsp_sdk::clap_helpers::ParamDef::text_to_value_by_display(PARAMS, id, t, |v, s| self.display_text(id, v, s))
    }
    fn flush(&mut self, ev: &InputEvents, _out: &mut OutputEvents) {
        apply_param_events(self.shared, ev);
    }
}

impl PluginAudioProcessorParams for PluginAudioProcessor<'_> {
    fn flush(&mut self, ev: &InputEvents, _out: &mut OutputEvents) {
        apply_param_events(self.shared, ev);
    }
}

// ---------------------------------------------------------------------------
// CLAP state — params + bypass through the shared SDK helper. Without this
// REAPER drops everything when saving the project / FX chain preset.
// ---------------------------------------------------------------------------

superduper_dsp_sdk::simple_state_impl!(PluginMainThread<'_>);


use clack_extensions::gui::{
    AspectRatioStrategy, GuiApiType, GuiConfiguration, GuiResizeHints, GuiSize, PluginGuiImpl,
    Window as ClapGuiWindow,
};
use std::sync::atomic::Ordering as AtomicOrdering;

impl PluginGuiImpl for PluginMainThread<'_> {
    fn is_api_supported(&mut self, c: GuiConfiguration) -> bool {
        if c.is_floating { return false; }
        c.api_type == GuiApiType::COCOA || c.api_type == GuiApiType::WIN32 || c.api_type == GuiApiType::X11
    }
    fn get_preferred_api(&mut self) -> Option<GuiConfiguration<'_>> {
        let api_type = if cfg!(target_os = "macos") { GuiApiType::COCOA }
            else if cfg!(target_os = "windows") { GuiApiType::WIN32 } else { GuiApiType::X11 };
        Some(GuiConfiguration { api_type, is_floating: false })
    }
    fn create(&mut self, _: GuiConfiguration) -> Result<(), PluginError> { Ok(()) }
    fn destroy(&mut self) { self.gui_handle = None; }
    fn set_scale(&mut self, _: f64) -> Result<(), PluginError> { Ok(()) }
    fn get_size(&mut self) -> Option<GuiSize> {
        Some(GuiSize {
            width: self.gui_resize.0.load(AtomicOrdering::Relaxed),
            height: self.gui_resize.1.load(AtomicOrdering::Relaxed),
        })
    }
    fn can_resize(&mut self) -> bool { true }
    fn get_resize_hints(&mut self) -> Option<GuiResizeHints> {
        Some(GuiResizeHints {
            can_resize_horizontally: true,
            can_resize_vertically: true,
            strategy: AspectRatioStrategy::Disregard,
        })
    }
    fn adjust_size(&mut self, s: GuiSize) -> Option<GuiSize> {
        Some(GuiSize {
            width: s.width.clamp(gui::MIN_WIDTH, gui::MAX_WIDTH),
            height: s.height.clamp(gui::MIN_HEIGHT, gui::MAX_HEIGHT),
        })
    }
    fn set_size(&mut self, s: GuiSize) -> Result<(), PluginError> {
        let w = s.width.clamp(gui::MIN_WIDTH, gui::MAX_WIDTH);
        let h = s.height.clamp(gui::MIN_HEIGHT, gui::MAX_HEIGHT);
        self.gui_resize.0.store(w, AtomicOrdering::Relaxed);
        self.gui_resize.1.store(h, AtomicOrdering::Relaxed);
        Ok(())
    }
    fn set_parent(&mut self, window: ClapGuiWindow) -> Result<(), PluginError> {
        let handle = gui::open_window(&window, self.shared.shared_handle(), self.gui_resize.clone());
        self.gui_handle = Some(handle);
        Ok(())
    }
    fn set_transient(&mut self, _: ClapGuiWindow) -> Result<(), PluginError> { Ok(()) }
    fn show(&mut self) -> Result<(), PluginError> { Ok(()) }
    fn hide(&mut self) -> Result<(), PluginError> { Ok(()) }
}

// ---------------------------------------------------------------------------
// Factory
// ---------------------------------------------------------------------------

pub struct SuperDuperVocal;

impl Plugin for SuperDuperVocal {
    type AudioProcessor<'a> = PluginAudioProcessor<'a>;
    type Shared<'a> = PluginShared;
    type MainThread<'a> = PluginMainThread<'a>;
    fn declare_extensions(builder: &mut PluginExtensions<Self>, _: Option<&Self::Shared<'_>>) {
        builder
            .register::<PluginAudioPorts>()
            .register::<PluginParams>()
            .register::<PluginState>()
            .register::<clack_extensions::gui::PluginGui>()
            .register::<clack_extensions::track_info::PluginTrackInfo>();
    }
}

impl DefaultPluginFactory for SuperDuperVocal {
    fn get_descriptor() -> PluginDescriptor {
        PluginDescriptor::new(
            "co.superduperai.vocal",
            plugin_display_name!("SuperDuper Vocal"),
        )
        .with_vendor("SuperDuperAI")
        .with_version(version_string!("0.1"))
        .with_description("Vocal cleanup — de-esser + mouth de-clicker for rap and spoken word")
        // De-esser + mouth-click cleanup → RESTORATION is the right CLAP
        // bucket; keep AUDIO_EFFECT as the main category so REAPER groups it
        // under FX rather than as an instrument.
        .with_features([AUDIO_EFFECT, STEREO, RESTORATION, FILTER])
    }
    fn new_shared(_host: HostSharedHandle<'_>) -> Result<PluginShared, PluginError> {
        init_logging();
        slog!("new_shared: Vocal — build {} ({})", build_num!(), build_date!());
        let shared = PluginShared::new();
        superduper_synth_core::gui::spawn_bus_publisher_mcp("SuperDuper Vocal", &shared.inner, |s| &s.scope, Some(superduper_synth_core::gui::ParamsAccess { defs: PARAMS, values: |s| &s.params, dirty: Some(|s| &s.dirty_params) }), None);
        Ok(shared)
    }
    fn new_main_thread<'a>(
        host: HostMainThreadHandle<'a>,
        shared: &'a PluginShared,
    ) -> Result<PluginMainThread<'a>, PluginError> {
        let track_watch = superduper_synth_core::gui::TrackInfoWatch::new(host, &shared.scope);
        Ok(PluginMainThread {
            track_watch,
            shared,
            gui_handle: None,
            gui_resize: gui::new_resize_bridge(),
        })
    }
}

clack_export_entry!(SinglePluginEntry<SuperDuperVocal>);

impl clack_extensions::track_info::PluginTrackInfoImpl for PluginMainThread<'_> {
    fn changed(&self) {
        self.track_watch.refresh();
    }
}
