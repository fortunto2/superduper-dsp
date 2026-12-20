//! egui_baseview GUI for SuperDuper Reverb.
//!
//! Per-plugin specifics only: window title, sizes, section layout, preset
//! list. Shared style/layout primitives (font sizes, section header, param
//! row, preset combo) come from `superduper_synth_core::gui` so every new
//! effect picks up the same look automatically.

use baseview::{Size, WindowHandle, WindowOpenOptions, WindowScalePolicy};
use egui_baseview::{EguiWindow, GraphicsConfig};
use raw_window_handle::HasRawWindowHandle;
use superduper_synth_core::gui as core_gui;

use crate::presets::PRESETS;
use crate::{P_DAMP, P_DECAY, P_DUCK_AMOUNT, P_DUCK_ATTACK, P_DUCK_RELEASE, P_FREEZE, P_KEY_DUCK, P_KEY_RANGE, P_MIX,
            P_MOD, P_PD_DIV, P_PD_SYNC, P_PREDELAY, P_SIZE, P_WIDTH, PARAMS, SharedParams};

// Compact-by-default. Fits REAPER's FX window without forcing the user to
// drag-resize. Mono 12 px + tight spacing makes this enough for 10 params.
pub const DEFAULT_WIDTH: u32 = 560;
pub const DEFAULT_HEIGHT: u32 = 720;
pub const MIN_WIDTH: u32 = 360;
pub const MIN_HEIGHT: u32 = 380;
pub const MAX_WIDTH: u32 = 1400;
pub const MAX_HEIGHT: u32 = 1200;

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
    waterfall: superduper_synth_core::displays::Waterfall,
}

pub fn open_window<P: HasRawWindowHandle>(
    parent: &P,
    shared: SharedParams,
    resize: ResizeBridge,
) -> WindowHandle {
    let (initial_w, initial_h) = core_gui::read_bridge(&resize);
    let settings = WindowOpenOptions {
        title: "SuperDuper Reverb".to_string(),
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
        waterfall: superduper_synth_core::displays::Waterfall::new(20),
        preset_names: PRESETS.iter().map(|p| p.name).collect(),
    };

    EguiWindow::open_parented(
        parent,
        settings,
        GraphicsConfig::default(),
        state,
        |ctx: &egui::Context, _queue, _state: &mut GuiState| {
            core_gui::install_default_style(ctx)
        },
        |ctx: &egui::Context, queue, state: &mut GuiState| {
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
            waterfall: superduper_synth_core::displays::Waterfall::new(20),
            preset_names: PRESETS.iter().map(|p| p.name).collect(),
        })
    }
    pub fn size() -> (u32, u32) { (DEFAULT_WIDTH, DEFAULT_HEIGHT) }
    pub fn style(ctx: &egui::Context) { core_gui::install_default_style(ctx) }
    pub fn draw(&mut self, ctx: &egui::Context) { draw(ctx, &mut self.0) }
}

fn draw(ctx: &egui::Context, state: &mut GuiState) {
    egui::CentralPanel::default().show(ctx, |ui| {
        if let Some(i) = superduper_synth_core::preset_bar::header_compat(ui, Some(&state.shared.scope), "SuperDuper Reverb", env!("SDSP_BUILD_NUM"), &mut state.bar, &state.preset_names, &mut state.selected_preset, superduper_synth_core::preset_bar::PresetIo { params: &state.shared.params, defs: PARAMS, dirty: &state.shared.dirty_params, ab: &state.shared.ab_snapshot, bypass: &state.shared.bypass, ignore: &[] }) {
            apply_preset(state, i);
        }


        // Decay waterfall: the output spectrum every 60 ms, stacked back
        // to front — you see the tail fall, and where it rings.
        state.waterfall.feed(ui, &state.shared.scope, 48_000.0, 0.06);
        state.waterfall.draw(ui, 104.0, superduper_synth_core::ui_kit::Family::Space.tint(), "DECAY WATERFALL");
        ui.add_space(4.0);
        let sh = &state.shared;
        let ctl = superduper_synth_core::ui_kit::Ctl::new(&sh.params, PARAMS, &sh.dirty_params, &sh.gesture_begin, &sh.gesture_end)
            .with_display(|i, v| match i {
                P_PD_DIV => Some(superduper_synth_core::dsp_blocks::sync_division_label(v.round() as u32).to_string()),
                _ => None,
            });
        use superduper_synth_core::ui_kit::card;
        egui::ScrollArea::vertical().show(ui, |ui| {
            card(ui, "Space", |ui| {
                ctl.knobs_lead(ui, 2, &[P_DECAY, P_MIX, P_SIZE, P_DAMP, P_MOD]);
                ui.horizontal_wrapped(|ui| {
                    ctl.toggle(ui, P_FREEZE);
                    ui.add_space(12.0);
                    ctl.toggle(ui, P_PD_SYNC);
                });
                if ctl.get(P_PD_SYNC) >= 0.5 { ctl.slider(ui, P_PD_DIV); } else { ctl.slider(ui, P_PREDELAY); }
            });
            ui.columns(2, |c| {
                card(&mut c[0], "Output", |ui| ctl.knobs(ui, &[P_WIDTH]));
                card(&mut c[1], "Duck (sidechain)", |ui| ctl.knobs(ui, &[P_DUCK_AMOUNT, P_DUCK_ATTACK, P_DUCK_RELEASE]));
            });
            // Bus key: duck the tail while another track (the lead vocal)
            // plays. Slow — the key arrives 50–100 ms late.
            card(ui, "Key · duck the tail under another track", |ui| {
                superduper_synth_core::mix_view::key_picker(ui, &sh.scope);
                ctl.slider(ui, P_KEY_DUCK);
                ctl.slider(ui, P_KEY_RANGE);
            });
        });
    });
}

fn apply_preset(state: &mut GuiState, index: usize) {
    if let Some(preset) = PRESETS.get(index) {
        crate::presets::apply(&state.shared, preset);
        state.shared.active_preset.store(index as u32, std::sync::atomic::Ordering::Relaxed);
    }
}

