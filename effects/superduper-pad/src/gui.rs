use baseview::{Size, WindowHandle, WindowOpenOptions, WindowScalePolicy};
use egui_baseview::{EguiWindow, GraphicsConfig};
use raw_window_handle::HasRawWindowHandle;
use std::sync::atomic::Ordering;
use superduper_synth_core::gui as core_gui;

use crate::presets::PRESETS;
use crate::{
    PARAMS, P_ATTACK, P_CUTOFF, P_DECAY, P_DRIVE, P_ENV_DELAY, P_ENV_HOLD, P_MODULATION, P_OUTPUT, P_POLYPHONY, P_RELEASE, P_RESONANCE,
    P_SUSTAIN, P_WIDTH, SharedParams,
};

pub const DEFAULT_WIDTH: u32 = 580;
pub const DEFAULT_HEIGHT: u32 = 780;
pub const MIN_WIDTH: u32 = 420;
pub const MIN_HEIGHT: u32 = 460;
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
}

pub fn open_window<P: HasRawWindowHandle>(
    parent: &P,
    shared: SharedParams,
    resize: ResizeBridge,
) -> WindowHandle {
    let (initial_w, initial_h) = core_gui::read_bridge(&resize);
    let settings = WindowOpenOptions {
        title: "SuperDuper Pad".to_string(),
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
        if let Some(i) = superduper_synth_core::preset_bar::header_compat(ui, Some(&state.shared.scope), "SuperDuper Pad", env!("SDSP_BUILD_NUM"), &mut state.bar, &state.preset_names, &mut state.selected_preset, superduper_synth_core::preset_bar::PresetIo { params: &state.shared.params, defs: PARAMS, dirty: &state.shared.dirty_params, ab: &state.shared.ab_snapshot, bypass: &state.shared.bypass, ignore: &[] }) {
            // Route through the shared recall so GUI + host stay consistent
            // (writes values, marks dirty, reflects the P_PRESET selector,
            // records active_preset). Safe to allocate — GUI is main thread.
            crate::apply_preset(&state.shared, i);
        }

        // Every frame, not only the frame a preset was picked.
        // Phosphor scope of the output + the analyzer: what the pad is doing.
        let (scope_rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 64.0), egui::Sense::hover());
        core_gui::draw_scope(ui, &state.shared.scope, scope_rect, 1024);
        ui.add_space(4.0);
        let (sdsp_scope_rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 48.0), egui::Sense::hover());
        core_gui::draw_spectrum_strip(ui, &state.shared.scope, sdsp_scope_rect, 48_000.0);

        let active = state.shared.active_voices.load(Ordering::Relaxed);
        let sh = &state.shared;
        let ctl = superduper_synth_core::ui_kit::Ctl::new(&sh.params, PARAMS, &sh.dirty_params, &sh.gesture_begin, &sh.gesture_end)
            .with_learn(&sh.midi_learn);
        use superduper_synth_core::ui_kit::card;
        ui.add_space(4.0);
        egui::ScrollArea::vertical().show(ui, |ui| {
            card(ui, "Filter", |ui| ctl.knobs_lead(ui, 2, &[P_CUTOFF, P_RESONANCE, P_DRIVE]));
            card(ui, "Envelope (DAHDSR)", |ui| {
                draw_envelope(ui, &ctl);
                ctl.knobs(ui, &[P_ENV_DELAY, P_ATTACK, P_ENV_HOLD, P_DECAY, P_SUSTAIN, P_RELEASE]);
            });
            ui.columns(2, |c| {
                card(&mut c[0], "Motion", |ui| ctl.knobs(ui, &[P_MODULATION, P_WIDTH]));
                card(&mut c[1], "Voice", |ui| {
                    ctl.knobs(ui, &[P_POLYPHONY, P_OUTPUT]);
                    ui.label(egui::RichText::new(format!("voices {active} / {}", crate::VOICE_COUNT)).small());
                });
            });
        });
    });
}

/// The DAHDSR shape from the live params, on LCD glass. Times share one
/// axis (sustain drawn as a fixed plateau) so the shape reads at a glance.
fn draw_envelope(ui: &mut egui::Ui, ctl: &superduper_synth_core::ui_kit::Ctl<'_>) {
    let r = superduper_synth_core::ui_kit::lcd_frame(ui, 60.0).shrink(4.0);
    let t = |i: usize| ctl.get(i).max(0.0);
    let (d, a, h, dc, rl) = (t(P_ENV_DELAY), t(P_ATTACK), t(P_ENV_HOLD), t(P_DECAY), t(P_RELEASE));
    let sus = ctl.get(P_SUSTAIN).clamp(0.0, 1.0);
    let plateau = (d + a + h + dc + rl).max(1e-3) * 0.25;
    let total = d + a + h + dc + plateau + rl;
    let x = |v: f32| r.left() + v / total * r.width();
    let y = |lv: f32| r.bottom() - lv * r.height();
    let mut acc = 0.0;
    let mut pts = vec![egui::pos2(x(0.0), y(0.0))];
    acc += d; pts.push(egui::pos2(x(acc), y(0.0)));
    acc += a; pts.push(egui::pos2(x(acc), y(1.0)));
    acc += h; pts.push(egui::pos2(x(acc), y(1.0)));
    acc += dc; pts.push(egui::pos2(x(acc), y(sus)));
    acc += plateau; pts.push(egui::pos2(x(acc), y(sus)));
    acc += rl; pts.push(egui::pos2(x(acc), y(0.0)));
    let p = ui.painter_at(r.expand(2.0));
    let ink = superduper_synth_core::ui_kit::tokens().lcd_ink;
    superduper_synth_core::displays::fill_under(&p, &pts, r.bottom(), ink.gamma_multiply(0.12));
    superduper_synth_core::displays::glow_line(&p, pts, ink, 1.6);
}
