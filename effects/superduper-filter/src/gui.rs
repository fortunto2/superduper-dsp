//! SuperDuper Filter GUI — multi-mode + drive + LFO + env follow.

use baseview::{Size, WindowHandle, WindowOpenOptions, WindowScalePolicy};
use egui_baseview::{EguiWindow, GraphicsConfig};
use raw_window_handle::HasRawWindowHandle;
use superduper_synth_core::dsp_blocks::sync_division_label;
use superduper_synth_core::gui as core_gui;
use superduper_synth_core::ui_kit::{card, Ctl};

use crate::presets::PRESETS;
use crate::{
    cutoff_units_to_hz, PARAMS, P_CUTOFF, P_DRIVE, P_DRV_TYPE, P_ENV_ATK, P_ENV_DPT, P_ENV_REL,
    P_KEY_MOD, P_KEY_RANGE, P_LFO_DIV, P_LFO_DPT, P_LFO_RATE, P_LFO_SHP, P_LFO_SYNC, P_MIX, P_OUTPUT,
    P_RESO, P_TYPE,
    SharedParams,
};

pub const DEFAULT_WIDTH: u32 = 800;
pub const DEFAULT_HEIGHT: u32 = 750;
pub const MIN_WIDTH: u32 = 460;
pub const MIN_HEIGHT: u32 = 480;
pub const MAX_WIDTH: u32 = 1400;
pub const MAX_HEIGHT: u32 = 1200;

pub type ResizeBridge = core_gui::ResizeBridge;
pub fn new_resize_bridge() -> ResizeBridge {
    core_gui::new_resize_bridge(DEFAULT_WIDTH, DEFAULT_HEIGHT)
}

const TYPE_NAMES: [&str; 4] = ["LP", "HP", "BP", "Notch"];
const DRV_NAMES: [&str; 4] = ["Off", "Tanh", "Tape", "Tube"];
const SHAPE_NAMES: [&str; 4] = ["Sine", "Tri", "Saw", "Square"];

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
        title: "SuperDuper Filter".to_string(),
        size: Size::new(initial_w as f64, initial_h as f64),
        scale: WindowScalePolicy::SystemScaleFactor,
        gl_config: Some(Default::default()),
    };
    let initial_preset_idx = (shared.active_preset.load(std::sync::atomic::Ordering::Relaxed) as usize)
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
    egui::CentralPanel::default().show(ctx, |ui| {
        if let Some(i) = superduper_synth_core::preset_bar::header_compat(ui, Some(&state.shared.scope), "SuperDuper Filter", env!("SDSP_BUILD_NUM"), &mut state.bar, &state.preset_names, &mut state.selected_preset, superduper_synth_core::preset_bar::PresetIo { params: &state.shared.params, defs: PARAMS, dirty: &state.shared.dirty_params, ab: &state.shared.ab_snapshot, bypass: &state.shared.bypass, ignore: &[] }) {
            if let Some(preset) = PRESETS.get(i) {
                crate::presets::apply(&state.shared, preset);
            state.shared.active_preset.store(i as u32, std::sync::atomic::Ordering::Relaxed);
            }
        }

        let (scope_rect, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), 50.0),
            egui::Sense::hover(),
        );
        core_gui::draw_spectrum_strip(ui, &state.shared.scope, scope_rect, state.shared.scope.sample_rate.load(std::sync::atomic::Ordering::Relaxed));

        let sh = &state.shared;
        let ctl = Ctl::new(&sh.params, PARAMS, &sh.dirty_params, &sh.gesture_begin, &sh.gesture_end)
            .with_display(|i, v| match i {
                P_CUTOFF => {
                    let hz = cutoff_units_to_hz(v);
                    Some(if hz < 1000.0 { format!("{hz:.0} Hz") } else { format!("{:.2} kHz", hz / 1000.0) })
                }
                P_LFO_DIV => Some(sync_division_label(v.round() as u32).to_string()),
                _ => None,
            });
        egui::ScrollArea::vertical().show(ui, |ui| {
            superduper_synth_core::ui_kit::card_columns(ui, 360.0, |ui| {
                card(ui, "Filter", |ui| {
                    ctl.chips_row(ui, P_TYPE, &TYPE_NAMES);
                    ctl.knobs_lead(ui, 1, &[P_CUTOFF, P_RESO]);
                });

                card(ui, "Drive", |ui| {
                    ctl.chips_row(ui, P_DRV_TYPE, &DRV_NAMES);
                    ctl.knob_l(ui, P_DRIVE);
                });

                card(ui, "LFO", |ui| {
                    ctl.chips_row(ui, P_LFO_SHP, &SHAPE_NAMES);
                    ctl.toggle(ui, P_LFO_SYNC);
                    if ctl.get(P_LFO_SYNC) >= 0.5 {
                        ctl.slider(ui, P_LFO_DIV);
                        ctl.knob(ui, P_LFO_DPT);
                    } else {
                        ctl.knobs(ui, &[P_LFO_RATE, P_LFO_DPT]);
                    }
                });
            }, |ui| {
                card(ui, "Env Follow", |ui| ctl.knobs(ui, &[P_ENV_DPT, P_ENV_ATK, P_ENV_REL]));

                key_section(ui, state, &ctl);

                card(ui, "Output", |ui| ctl.knobs(ui, &[P_OUTPUT, P_MIX]));
            });
            core_gui::help_block(
                ui,
                "filter_help",
                &[
                    (
                        "Daft Punk-style sweep",
                        "Master-bus filter built for resonant build-ups. Pick `LP` for \
                         classic high-cut sweep, crank `Resonance` close to 1 for the \
                         characteristic shriek, modulate `Cutoff` with LFO or by hand. \
                         Drive adds dirt that lives well on a master.",
                    ),
                    (
                        "Drive modes",
                        "Tanh — soft symmetric saturation (clean overdrive). Tape — \
                         asymmetric, adds 2nd-harmonic warmth. Tube — odd harmonics, \
                         honk. Drive amount + Resonance interact: high drive softens the \
                         resonant peak.",
                    ),
                    (
                        "LFO sync",
                        "Engage `Sync` to lock LFO Rate to host BPM via a tempo division \
                         (1/1 down to 1/16t, with dotted + triplet variants). \
                         Off = free-running rate in Hz. Shape: Sine / Tri / Square / Saw \
                         / Random S+H.",
                    ),
                    (
                        "Env Follow",
                        "Sidechain-style envelope from the input signal modulates Cutoff. \
                         Positive Env Dpt opens on transients (\"wah\" on drum hits). \
                         Atk / Rel shape the follower curve.",
                    ),
                ],
            );
        });
    });
}

/// The bus-key section: picker + Key Mod / Key Range.
fn key_section(ui: &mut egui::Ui, state: &GuiState, ctl: &Ctl<'_>) {
    // Bus key: move the cutoff while another track plays (a pad's
    // low-pass closes under the vocal). Slow — the key is 50–100 ms late.
    card(ui, "Key (move the cutoff with another track)", |ui| {
        superduper_synth_core::mix_view::key_picker(ui, &state.shared.scope);
        ctl.slider(ui, P_KEY_MOD);
        ctl.slider(ui, P_KEY_RANGE);
    });
}
