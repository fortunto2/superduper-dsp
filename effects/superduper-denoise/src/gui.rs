//! SuperDuper Denoise — mode, the knobs of the active mode, learn toggle.

use baseview::{Size, WindowHandle, WindowOpenOptions, WindowScalePolicy};
use egui_baseview::{EguiWindow, GraphicsConfig};
use raw_window_handle::HasRawWindowHandle;
use std::sync::atomic::Ordering;
use superduper_synth_core::gui as core_gui;
use superduper_synth_core::ui_kit::{card, Ctl};

use crate::presets::PRESETS;
use crate::{SharedParams, MODE_NAMES, PARAMS, P_AMOUNT, P_LEARN, P_MIX, P_MODE, P_OUTPUT, P_REDUCTION, P_RT60, P_SMOOTHING, P_THRESHOLD};

pub const DEFAULT_WIDTH: u32 = 520;
pub const DEFAULT_HEIGHT: u32 = 620;
pub const MIN_WIDTH: u32 = 360;
pub const MIN_HEIGHT: u32 = 260;
pub const MAX_WIDTH: u32 = 1000;
pub const MAX_HEIGHT: u32 = 700;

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
        title: "SuperDuper Denoise".to_string(),
        size: Size::new(initial_w as f64, initial_h as f64),
        scale: WindowScalePolicy::SystemScaleFactor,
        gl_config: Some(Default::default()),
    };
    let initial_preset_idx = (shared.active_preset.load(Ordering::Relaxed) as usize)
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

/// The window's contents without a window, for a film of the plugin at work
/// (`tools/ui-gallery film`): the same `draw` the editor runs, on a context the caller owns.
pub struct Headless(GuiState);

impl Headless {
    pub fn new(shared: SharedParams) -> Self {
        let (w, h) = (DEFAULT_WIDTH, DEFAULT_HEIGHT);
        let preset = shared.active_preset.load(std::sync::atomic::Ordering::Relaxed) as usize;
        Self(GuiState {
            shared,
            resize: new_resize_bridge(),
            applied_size: (w, h),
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
    egui::CentralPanel::default().show(ctx, |ui| {
        if let Some(i) = superduper_synth_core::preset_bar::header_compat(ui, Some(&state.shared.scope), "SuperDuper Denoise", env!("SDSP_BUILD_NUM"), &mut state.bar, &state.preset_names, &mut state.selected_preset, superduper_synth_core::preset_bar::PresetIo { params: &state.shared.params, defs: PARAMS, dirty: &state.shared.dirty_params, ab: &state.shared.ab_snapshot, bypass: &state.shared.bypass, ignore: &[] }) {
            if let Some(preset) = PRESETS.get(i) {
                crate::presets::apply(&state.shared, preset);
                state.shared.active_preset.store(i as u32, Ordering::Relaxed);
            }
        }

        let (scope_rect, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 50.0), egui::Sense::hover());
        core_gui::draw_spectrum_strip(ui, &state.shared.scope, scope_rect, 48_000.0);

        let sh = &state.shared;
        let ctl = Ctl::new(&sh.params, PARAMS, &sh.dirty_params, &sh.gesture_begin, &sh.gesture_end);
        egui::ScrollArea::vertical().show(ui, |ui| {
            card(ui, "Mode", |ui| {
                ctl.chips_row(ui, P_MODE, &MODE_NAMES);
            });
            let mode = state.shared.params[P_MODE].load(Ordering::Relaxed).round() as i32;
            let hint = |ui: &mut egui::Ui, t: &str| {
                ui.label(egui::RichText::new(t).color(core_gui::GREEN_DIM).monospace().small());
            };
            match mode {
                0 => card(ui, "Spectral", |ui| {
                    ctl.knobs_lead(ui, 1, &[P_REDUCTION, P_THRESHOLD, P_SMOOTHING]);
                    ctl.chips_row(ui, P_LEARN, &["Off", "Learning"]);
                    hint(ui, if state.shared.has_profile.load(Ordering::Relaxed) {
                        "Learned profile in use (keeps steady tones)"
                    } else {
                        "Adaptive floor. Learn on a noise-only passage to keep held notes"
                    });
                }),
                1 => card(ui, "Dereverb", |ui| {
                    ctl.knobs_lead(ui, 1, &[P_AMOUNT, P_RT60]);
                    hint(ui, "For a voice in a room; long sustained sounds get cut too");
                }),
                _ => card(ui, "Neural", |ui| {
                    hint(ui, if state.shared.neural_ready.load(Ordering::Relaxed) {
                        "RNNoise: keeps the voice, removes everything else. Mix sets the strength"
                    } else {
                        "RNNoise runs at 48 kHz only: set the project to 48 kHz. Passing through now"
                    });
                }),
            }
            card(ui, "Output", |ui| ctl.knobs(ui, &[P_MIX, P_OUTPUT]));
        });
    });
}
