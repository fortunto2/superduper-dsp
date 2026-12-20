//! GUI for SuperDuper EQ.

use baseview::{Size, WindowHandle, WindowOpenOptions, WindowScalePolicy};
use egui_baseview::{EguiWindow, GraphicsConfig};
use raw_window_handle::HasRawWindowHandle;
use superduper_synth_core::gui as core_gui;

use crate::presets::PRESETS;
use crate::{P_DYN_GAIN, P_DYN_RANGE, P_DYN_SOURCE, P_HIGH_FREQ, P_HIGH_GAIN, P_HP, P_LOW_FREQ,
            P_LOW_GAIN, P_LP, P_MID_FREQ, P_MID_GAIN, P_MID_Q, P_OUTPUT, PARAMS, SharedParams};
use std::sync::atomic::Ordering;
use superduper_synth_core::dsp_blocks::Biquad;

pub const DEFAULT_WIDTH: u32 = 820;
pub const DEFAULT_HEIGHT: u32 = 730;
pub const MIN_WIDTH: u32 = 400;
pub const MIN_HEIGHT: u32 = 380;
pub const MAX_WIDTH: u32 = 1400;
pub const MAX_HEIGHT: u32 = 1100;

pub type ResizeBridge = core_gui::ResizeBridge;
pub fn new_resize_bridge() -> ResizeBridge {
    core_gui::new_resize_bridge(DEFAULT_WIDTH, DEFAULT_HEIGHT)
}

struct GuiState {
    shared: SharedParams,
    resize: ResizeBridge,
    applied_size: (u32, u32),
    bar: superduper_synth_core::preset_bar::PresetBar,
}

pub fn open_window<P: HasRawWindowHandle>(
    parent: &P, shared: SharedParams, resize: ResizeBridge,
) -> WindowHandle {
    let (initial_w, initial_h) = core_gui::read_bridge(&resize);
    let settings = WindowOpenOptions {
        title: "SuperDuper EQ".to_string(),
        size: Size::new(initial_w as f64, initial_h as f64),
        scale: WindowScalePolicy::SystemScaleFactor,
        gl_config: Some(Default::default()),
    };
    let initial_preset_idx = (shared.active_preset.load(std::sync::atomic::Ordering::Relaxed) as usize)
        .min(PRESETS.len().saturating_sub(1));
    let state = GuiState {
        shared, resize,
        applied_size: (initial_w, initial_h),
        bar: superduper_synth_core::preset_bar::PresetBar::new(
            "eq", PRESETS.iter().map(|p| p.name).collect(), Some(initial_preset_idx)),
    };
    EguiWindow::open_parented(
        parent, settings, GraphicsConfig::default(), state,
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
            bar: superduper_synth_core::preset_bar::PresetBar::new(
                "eq",
                PRESETS.iter().map(|p| p.name).collect(),
                Some(preset),
            ),
        })
    }
    pub fn size() -> (u32, u32) { (DEFAULT_WIDTH, DEFAULT_HEIGHT) }
    pub fn style(ctx: &egui::Context) { core_gui::install_default_style(ctx) }
    pub fn draw(&mut self, ctx: &egui::Context) { draw(ctx, &mut self.0) }
}

fn draw(ctx: &egui::Context, state: &mut GuiState) {
    use superduper_synth_core::preset_bar::{preset_header, PresetIo};
    use superduper_synth_core::ui_kit::{self, Ctl};
    egui::CentralPanel::default().show(ctx, |ui| {
        let sh = &state.shared;
        let io = PresetIo { params: &sh.params, defs: PARAMS, dirty: &sh.dirty_params, ab: &sh.ab_snapshot, bypass: &sh.bypass, ignore: &[] };
        if let Some(i) = preset_header(ui, Some(&sh.scope), "SuperDuper EQ", env!("SDSP_BUILD_NUM"), &mut state.bar, io) {
            if let Some(preset) = PRESETS.get(i) {
                crate::presets::apply(sh, preset);
                sh.active_preset.store(i as u32, Ordering::Relaxed);
            }
        }
        // The curve over the live analyzer — the EQ's main display.
        let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), ui.available_height().clamp(180.0, 250.0) - 100.0), egui::Sense::hover());
        core_gui::draw_spectrum_strip(ui, &sh.scope, rect, 48_000.0);
        draw_eq_curve_overlay(ui, sh, rect.shrink(3.0), 48_000.0);
        ui.add_space(6.0);

        let ctl = Ctl::new(&sh.params, PARAMS, &sh.dirty_params, &sh.gesture_begin, &sh.gesture_end);
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.columns(3, |c| {
                ui_kit::card(&mut c[0], "Low shelf", |ui| ctl.knobs(ui, &[P_LOW_FREQ, P_LOW_GAIN]));
                ui_kit::card(&mut c[1], "Mid peak", |ui| ctl.knobs(ui, &[P_MID_FREQ, P_MID_GAIN, P_MID_Q]));
                ui_kit::card(&mut c[2], "High shelf", |ui| ctl.knobs(ui, &[P_HIGH_FREQ, P_HIGH_GAIN]));
            });
            ui_kit::card(ui, "Filters · output", |ui| ctl.knobs(ui, &[P_HP, P_LP, P_OUTPUT]));
            ui_kit::card(ui, "Dynamic mid (key)", |ui| {
                ctl.chips_row(ui, P_DYN_SOURCE, &["Key", "Self"]);
                if ctl.get(P_DYN_SOURCE) < 0.5 {
                    superduper_synth_core::mix_view::key_picker(ui, &sh.scope);
                }
                ctl.slider(ui, P_DYN_GAIN);
                ctl.slider(ui, P_DYN_RANGE);
                let now = sh.dyn_now.load(Ordering::Relaxed);
                ui.label(egui::RichText::new(format!("Mid now {now:+.1} dB")).small().color(DYN_COLOR));
            });
        });
    });
}

/// The dynamic band's ghost curve colour: warm, so it reads against the green.
const DYN_COLOR: egui::Color32 = egui::Color32::from_rgb(240, 170, 80);

/// The EQ chain's biquads from the live param values, with `mid_offset` dB
/// added to the Mid bell (0 = the static curve).
fn chain_from_params(shared: &SharedParams, sr: f32, mid_offset: f32) -> Vec<Biquad> {
    let p = |i: usize| shared.params[i].load(Ordering::Relaxed);
    let mut biquads: Vec<Biquad> = Vec::with_capacity(5);
    let hp_freq = p(P_HP);
    if hp_freq > 1.0 {
        let mut b = Biquad::default();
        b.set_hpf(sr, hp_freq.clamp(20.0, sr * 0.49), 0.707);
        biquads.push(b);
    }
    let mut low = Biquad::default();
    low.set_low_shelf(sr, p(P_LOW_FREQ), 1.0, p(P_LOW_GAIN));
    biquads.push(low);
    let mut mid = Biquad::default();
    mid.set_peaking(sr, p(P_MID_FREQ), p(P_MID_Q), p(P_MID_GAIN) + mid_offset);
    biquads.push(mid);
    let mut high = Biquad::default();
    high.set_high_shelf(sr, p(P_HIGH_FREQ), 1.0, p(P_HIGH_GAIN));
    biquads.push(high);
    let lp_freq = p(P_LP);
    if lp_freq > 100.0 && lp_freq < sr * 0.49 {
        let mut b = Biquad::default();
        b.set_lpf(sr, lp_freq, 0.707);
        biquads.push(b);
    }
    biquads
}

/// Draw one response curve: log 20 Hz – 20 kHz across, ±18 dB down the strip.
fn draw_curve(painter: &egui::Painter, rect: egui::Rect, sr: f32, biquads: &[Biquad], out_db: f32, stroke: egui::Stroke) {
    painter.add(egui::Shape::line(curve_points(rect, sr, biquads, out_db), stroke));
}

fn curve_points(rect: egui::Rect, sr: f32, biquads: &[Biquad], out_db: f32) -> Vec<egui::Pos2> {
    let centre_y = rect.center().y;
    let y_scale = rect.height() * 0.45 / 18.0;
    let log_lo = 20.0_f32.log10();
    let log_hi = 20_000.0_f32.log10();
    let cols = (rect.width() as usize).clamp(8, 800);
    let points: Vec<egui::Pos2> = (0..cols)
        .map(|i| {
            let frac = i as f32 / (cols - 1) as f32;
            let f = 10f32.powf(log_lo + (log_hi - log_lo) * frac);
            let db = out_db + biquads.iter().map(|b| b.magnitude_db_at(f, sr)).sum::<f32>();
            egui::pos2(rect.left() + frac * rect.width(), centre_y - db.clamp(-18.0, 18.0) * y_scale)
        })
        .collect();
    points
}

/// Compute the combined EQ frequency response in dB and draw it as a
/// bright polyline on top of the existing spectrum strip. Visualises
/// the curve the user is shaping — Pro-Q / FabFilter feel. While the
/// dynamic band is on, a second, warm curve shows where the Mid bell
/// actually is right now.
fn draw_eq_curve_overlay(
    ui: &mut egui::Ui,
    shared: &SharedParams,
    rect: egui::Rect,
    sr: f32,
) {
    let painter = ui.painter_at(rect);
    let out_db = shared.params[P_OUTPUT].load(Ordering::Relaxed);
    let centre_y = rect.center().y;

    // 0 dB reference line.
    painter.line_segment(
        [egui::pos2(rect.left(), centre_y), egui::pos2(rect.right(), centre_y)],
        egui::Stroke::new(0.5_f32, superduper_synth_core::ui_kit::tokens().lcd_dim),
    );
    let dyn_on = shared.params[P_DYN_GAIN].load(Ordering::Relaxed) < 0.0;
    let now = shared.dyn_now.load(Ordering::Relaxed);
    if dyn_on || now != 0.0 {
        let ghost = chain_from_params(shared, sr, now);
        draw_curve(&painter, rect, sr, &ghost, out_db, egui::Stroke::new(1.5, DYN_COLOR));
    }
    let stat = chain_from_params(shared, sr, 0.0);
    let pts = curve_points(rect, sr, &stat, out_db);
    superduper_synth_core::displays::glow_line(&painter, pts, superduper_synth_core::ui_kit::tokens().lcd_ink, 2.0);
}
