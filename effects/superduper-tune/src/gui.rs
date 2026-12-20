//! egui_baseview GUI for SuperDuper Tune.

use baseview::{Size, WindowHandle, WindowOpenOptions, WindowScalePolicy};
use egui_baseview::{EguiWindow, GraphicsConfig};
use raw_window_handle::HasRawWindowHandle;
use superduper_synth_core::gui as core_gui;
use superduper_synth_core::ui_kit::{card, Ctl};

use crate::presets::PRESETS;
use crate::scale;
use crate::{
    SharedParams, ENGINE_NAMES, MODEL_NAMES, P_AMOUNT, P_ENGINE, P_FORMANT, P_KEY, P_MIX,
    P_MODEL, P_OUTPUT, P_RETUNE, P_SCALE, TARGET_NAMES,
    P_TARGET, PARAMS,
};

pub const DEFAULT_WIDTH: u32 = 700;
pub const DEFAULT_HEIGHT: u32 = 800;
pub const MIN_WIDTH: u32 = 360;
pub const MIN_HEIGHT: u32 = 340;
pub const MAX_WIDTH: u32 = 1200;
pub const MAX_HEIGHT: u32 = 1000;

pub type ResizeBridge = core_gui::ResizeBridge;
pub fn new_resize_bridge() -> ResizeBridge {
    core_gui::new_resize_bridge(DEFAULT_WIDTH, DEFAULT_HEIGHT)
}

struct GuiState {
    shared: SharedParams,
    resize: ResizeBridge,
    applied_size: (u32, u32),
    selected_preset: Option<usize>,
    preset_names: Vec<&'static str>,
    bar: Option<superduper_synth_core::preset_bar::PresetBar>,
}

pub fn open_window<P: HasRawWindowHandle>(
    parent: &P,
    shared: SharedParams,
    resize: ResizeBridge,
) -> WindowHandle {
    let (initial_w, initial_h) = core_gui::read_bridge(&resize);
    let settings = WindowOpenOptions {
        title: "SuperDuper Tune".to_string(),
        size: Size::new(initial_w as f64, initial_h as f64),
        scale: WindowScalePolicy::SystemScaleFactor,
        gl_config: Some(Default::default()),
    };
    let initial_preset_idx = (shared.active_preset.load(std::sync::atomic::Ordering::Relaxed)
        as usize)
        .min(PRESETS.len().saturating_sub(1));
    let state = GuiState {
        shared,
        resize,
        applied_size: (initial_w, initial_h),
        selected_preset: Some(initial_preset_idx),
        bar: None,
        preset_names: PRESETS.iter().map(|p| p.name).collect(),
    };
    EguiWindow::open_parented(
        parent,
        settings,
        GraphicsConfig::default(),
        state,
        |ctx, _, _| core_gui::install_default_style(ctx),
        |ctx, _queue, state| {
            let want = core_gui::read_bridge(&state.resize);
            if want != state.applied_size {
                core_gui::resize_to(ctx, want);
                state.applied_size = want;
            }
            draw(ctx, state);
            ctx.request_repaint();
        },
    )
}

/// The plugin window without a host, for ui-gallery.
pub struct Headless(GuiState);
impl Headless {
    pub fn new(shared: SharedParams) -> Self {
        let preset = shared
            .active_preset
            .load(std::sync::atomic::Ordering::Relaxed) as usize;
        Self(GuiState {
            shared,
            resize: new_resize_bridge(),
            applied_size: Self::size(),
            selected_preset: Some(preset),
            bar: None,
            preset_names: PRESETS.iter().map(|p| p.name).collect(),
        })
    }
    pub fn size() -> (u32, u32) { (DEFAULT_WIDTH, DEFAULT_HEIGHT) }
    pub fn style(ctx: &egui::Context) { core_gui::install_default_style(ctx) }
    pub fn draw(&mut self, ctx: &egui::Context) { draw(ctx, &mut self.0) }
}

fn draw(ctx: &egui::Context, state: &mut GuiState) {
    let scale_names: Vec<&str> = scale::SCALES.iter().map(|s| s.0).collect();
    egui::CentralPanel::default().show(ctx, |ui| {
        if let Some(i) = superduper_synth_core::preset_bar::header_compat(ui, Some(&state.shared.scope), "SuperDuper Tune", env!("SDSP_BUILD_NUM"), &mut state.bar, &state.preset_names, &mut state.selected_preset, superduper_synth_core::preset_bar::PresetIo { params: &state.shared.params, defs: PARAMS, dirty: &state.shared.dirty_params, ab: &state.shared.ab_snapshot, bypass: &state.shared.bypass, ignore: &[] }) {
            apply_preset(state, i);
        }

        let sh = &state.shared;
        let ctl = Ctl::new(&sh.params, PARAMS, &sh.dirty_params, &sh.gesture_begin, &sh.gesture_end);
        egui::ScrollArea::vertical().show(ui, |ui| {
            // ---- Auto-Tune-style pitch wheel + keyboard ------------------------
            {
                use std::sync::atomic::Ordering::Relaxed;
                let hz = state.shared.detected_hz.load(Relaxed);
                let corr = state.shared.correction_st.load(Relaxed);
                let key = state.shared.params[P_KEY].load(Relaxed).round().clamp(0.0, 11.0) as u8;
                let sidx = (state.shared.params[P_SCALE].load(Relaxed).round() as usize)
                    .min(scale::NUM_SCALES - 1);
                let mask = scale::SCALES[sidx].1;

                let (wheel_rect, _) = ui
                    .allocate_exact_size(egui::vec2(ui.available_width(), 188.0), egui::Sense::hover());
                crate::wheel::draw_wheel(ui.painter(), wheel_rect, hz, corr);

                ui.add_space(4.0);
                let (kb_rect, _) = ui
                    .allocate_exact_size(egui::vec2(ui.available_width(), 64.0), egui::Sense::hover());
                crate::wheel::draw_keyboard(ui.painter(), kb_rect, hz, corr, key, mask);
            }

            ui.add_space(6.0);
            card(ui, "Target", |ui| {
                ctl.chips_row(ui, P_TARGET, &TARGET_NAMES);
                ctl.chips_row(ui, P_KEY, &scale::KEY_NAMES);
                ctl.chips_row(ui, P_SCALE, &scale_names);
            });
            superduper_synth_core::ui_kit::card_columns(ui, 300.0, |ui| {
                card(ui, "Tune", |ui| {
                    ctl.knobs_lead(ui, 1, &[P_RETUNE, P_AMOUNT, P_FORMANT]);
                    ctl.chips_row(ui, P_MODEL, &MODEL_NAMES);
                    ctl.chips_row(ui, P_ENGINE, &ENGINE_NAMES);
                });
            }, |ui| {
                card(ui, "Output", |ui| ctl.knobs(ui, &[P_MIX, P_OUTPUT]));
            });
            core_gui::help_block(
                ui,
                "tune_help",
                &[
                    (
                        "Target — where the pitch snaps to",
                        "Scale = snap to the nearest note in Key + Scale (classic autotune). \
                         MIDI = pull the voice to a note you play on a MIDI keyboard routed to \
                         this plugin (graph mode). Sidechain = follow the pitch of a reference \
                         audio input (route a synth/vocal into the 'Reference' input) — sing to \
                         a melody.",
                    ),
                    (
                        "Model — which detector hears you",
                        "YIN is the classic autocorrelation tracker: exact on a clean, close-mic'd \
                         take and nearly free (0.5% of a core). SwiftF0 is a small neural net that \
                         holds the right octave on noisy, breathy or distant material where YIN \
                         jumps a whole octave — it costs ~5% of a core and lags the voice by one \
                         frame. Switch to it when the pitch readout leaps around; stay on YIN \
                         otherwise. Compare them yourself: tools/pitch-bench.",
                    ),
                    (
                        "Engine — what actually moves the pitch",
                        "PSOLA cuts the voice into grains at the glottal pulses and re-spaces \
                         them; that is what keeps Formant independent, and it is transparent on \
                         a real voice. It needs those pulses, though: on a synth, a sustained \
                         kubyz or a very breathy take there is nothing to cut on, and it adds \
                         broadband noise instead (measured: a −66.9 dB noise floor becomes −2.6 \
                         dB). Phase is the vocoder — clean on that material, and it treats \
                         formants as part of the spectrum rather than a separate axis. Auto \
                         measures the take and picks, crossfading so you do not hear the swap. \
                         Leave it on Auto unless you want one specific character.",
                    ),
                    (
                        "Retune Speed = the effect",
                        "0 ms = instant hard tune, the T-Pain / robot snap. Raise it (80–200 ms) \
                         and the correction glides — natural, transparent pitch fixing that keeps \
                         vibrato and slides. Amount blends the correction in (100% = full snap, \
                         50% = halfway).",
                    ),
                    (
                        "Formant stays independent",
                        "Correction shifts pitch by moving PSOLA grain spacing, so the timbre \
                         rides along — no chipmunking. Formant then shifts the throat/body size \
                         separately for character (raise it for a bright doll, drop it for a \
                         darker voice) without changing the tuned note.",
                    ),
                    (
                        "Mono voice in",
                        "Tuned for a single voice / solo line — it tracks one pitch at a time. \
                         Clean, monophonic input tunes best. It reports its PSOLA latency to the \
                         host for delay compensation.",
                    ),
                ],
            );
        });
    });
}

fn apply_preset(state: &mut GuiState, index: usize) {
    if let Some(preset) = PRESETS.get(index) {
        crate::presets::apply(&state.shared, preset);
        state
            .shared
            .active_preset
            .store(index as u32, std::sync::atomic::Ordering::Relaxed);
    }
}
