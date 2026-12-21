//! GUI for SuperDuper Compressor, laid out like the mastering compressors
//! people know (FabFilter Pro-C, ZLCompressor): the picture first, then the
//! five knobs that make the sound, the expert controls folded underneath.
//!
//!   1. Header (preset bar, A/B, bypass).
//!   2. Display row: the **transfer curve** (input dB → output dB, threshold,
//!      knee, a live dot at the current input level; drag it sideways to move
//!      Threshold), IN / GR / OUT meters in dB, and 4 s of gain reduction on a
//!      dB scale.
//!   3. Compression: Threshold, Ratio, Attack, Release, Makeup; Curve, Mix, Ceiling.
//!   4. Advanced (folds to a one-line summary): Envelope, Detector, Bus key —
//!      the key's rows only once a key track is picked.

use std::sync::atomic::Ordering;

use baseview::{Size, WindowHandle, WindowOpenOptions, WindowScalePolicy};
use egui_baseview::{EguiWindow, GraphicsConfig};
use raw_window_handle::HasRawWindowHandle;
use superduper_synth_core::dsp_blocks::{compressor_gain_db_curve, CompressorCurve};
use superduper_synth_core::gui as core_gui;

use crate::presets::PRESETS;
use superduper_synth_core::ui_kit::{self, card, Ctl, KnobSize};
use crate::{
    PARAMS, P_ATTACK, P_AUTO_REL, P_CEILING, P_CURVE, P_HOLD, P_KNEE, P_LINK, P_LOOKAHEAD, P_MS_MODE,
    P_MAKEUP, P_MIX, P_OS, P_RANGE, P_RATIO, P_RELEASE, P_SC_HPF, P_THRESHOLD, SCOPE_LEN,
    P_DETECTOR, P_KEY, P_KEY_HI, P_KEY_LO, P_PEAK_CREST, P_RELEASE_PEAK, P_RELEASE_RMS,
    SharedParams,
};

pub const DEFAULT_WIDTH: u32 = 1000;
pub const DEFAULT_HEIGHT: u32 = 800; // fits a 13-14" MacBook screen; more scrolls
pub const MIN_WIDTH: u32 = 540;
pub const MIN_HEIGHT: u32 = 380;
pub const MAX_WIDTH: u32 = 1600;
pub const MAX_HEIGHT: u32 = 1200;

pub type ResizeBridge = core_gui::ResizeBridge;
pub fn new_resize_bridge() -> ResizeBridge {
    core_gui::new_resize_bridge(DEFAULT_WIDTH, DEFAULT_HEIGHT)
}

const HPF_NAMES: [&str; 4] = ["Off", "80", "150", "300"];
const OS_NAMES: [&str; 3] = ["Off", "2×", "4×"];
const CURVE_NAMES: [&str; 3] = ["Clean", "Pump", "Smooth"];
const DETECTOR_NAMES: [&str; 2] = ["Classic", "Dual"];

/// Level span of the transfer curve and the IN / OUT meters.
const DB_FLOOR: f32 = -60.0;
/// Gain-reduction full scale of the GR meter and history.
const GR_FULL_DB: f32 = 24.0;
/// Meter frames (32 samples each) the IN / OUT peak is taken over: ~16 ms.
const METER_FRAMES: usize = 24;
/// How fast the IN / OUT readouts fall back, dB per second (VU-ish).
const METER_FALL_DB_S: f32 = 30.0;

struct GuiState {
    shared: SharedParams,
    resize: ResizeBridge,
    applied_size: (u32, u32),
    selected_preset: Option<usize>,
    preset_names: Vec<&'static str>,
    bar: Option<superduper_synth_core::preset_bar::PresetBar>,
    /// Advanced section open. A viewing preference, not part of the patch,
    /// so it never round-trips through CLAP.
    show_adv: bool,
    gr_history: superduper_synth_core::displays::History,
    /// Snapshot of the audio side's meter ring (input / output / GR),
    /// allocated once so a frame does not touch the allocator.
    scope_in: Vec<f32>,
    scope_out: Vec<f32>,
    scope_gr: Vec<f32>,
    /// IN / OUT peak as the meters show it: rises at once, falls at METER_FALL_DB_S.
    in_db: f32,
    out_db: f32,
}

impl GuiState {
    fn new(shared: SharedParams, resize: ResizeBridge, size: (u32, u32)) -> Self {
        let preset = (shared.active_preset.load(Ordering::Relaxed) as usize).min(PRESETS.len().saturating_sub(1));
        Self {
            shared,
            resize,
            applied_size: size,
            selected_preset: Some(preset),
            bar: None,
            preset_names: PRESETS.iter().map(|p| p.name).collect(),
            show_adv: true,
            gr_history: superduper_synth_core::displays::History::new(240),
            scope_in: vec![DB_FLOOR; SCOPE_LEN],
            scope_out: vec![DB_FLOOR; SCOPE_LEN],
            scope_gr: vec![0.0; SCOPE_LEN],
            in_db: DB_FLOOR,
            out_db: DB_FLOOR,
        }
    }
}

pub fn open_window<P: HasRawWindowHandle>(
    parent: &P,
    shared: SharedParams,
    resize: ResizeBridge,
) -> WindowHandle {
    let (initial_w, initial_h) = core_gui::read_bridge(&resize);
    let settings = WindowOpenOptions {
        title: "SuperDuper Compressor".to_string(),
        size: Size::new(initial_w as f64, initial_h as f64),
        scale: WindowScalePolicy::SystemScaleFactor,
        gl_config: Some(Default::default()),
    };
    let state = GuiState::new(shared, resize, (initial_w, initial_h));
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
        Self(GuiState::new(shared, new_resize_bridge(), (DEFAULT_WIDTH, DEFAULT_HEIGHT)))
    }
    pub fn size() -> (u32, u32) { (DEFAULT_WIDTH, DEFAULT_HEIGHT) }
    pub fn style(ctx: &egui::Context) { core_gui::install_default_style(ctx) }
    pub fn draw(&mut self, ctx: &egui::Context) { draw(ctx, &mut self.0) }
}

/// Names in the unit a control acts in; hosts keep the CLAP names.
fn control_name(i: usize) -> Option<&'static str> {
    match i {
        P_KEY => Some("Duck depth"),
        P_KEY_LO => Some("Listen from"),
        P_KEY_HI => Some("Listen to"),
        P_AUTO_REL => Some("Auto release"),
        P_OS => Some("Oversample"),
        P_SC_HPF => Some("SC HPF Hz"),
        P_DETECTOR => Some("Detector"),
        _ => None,
    }
}

fn control_text(i: usize, v: f32) -> Option<String> {
    match i {
        P_RANGE if v <= 0.05 => Some("off".into()),
        P_RATIO => Some(format!("{v:.1}:1")),
        _ => None,
    }
}

fn ctl(sh: &crate::SharedParamsInner) -> Ctl<'_> {
    Ctl::new(&sh.params, PARAMS, &sh.dirty_params, &sh.gesture_begin, &sh.gesture_end)
        .with_names(control_name)
        .with_display(control_text)
}

fn draw(ctx: &egui::Context, state: &mut GuiState) {
    egui::CentralPanel::default().show(ctx, |ui| {
        if let Some(i) = superduper_synth_core::preset_bar::header_compat(ui, Some(&state.shared.scope), "SuperDuper Compressor", env!("SDSP_BUILD_NUM"), &mut state.bar, &state.preset_names, &mut state.selected_preset, superduper_synth_core::preset_bar::PresetIo { params: &state.shared.params, defs: PARAMS, dirty: &state.shared.dirty_params, ab: &state.shared.ab_snapshot, bypass: &state.shared.bypass, ignore: &[] }) {
            if let Some(preset) = PRESETS.get(i) {
                crate::presets::apply(&state.shared, preset);
                state.shared.active_preset.store(i as u32, Ordering::Relaxed);
            }
        }
        read_meters(ui, state);
        egui::ScrollArea::vertical().show(ui, |ui| {
            display_row(ui, state);
            ui.add_space(6.0);
            let sh = state.shared.clone();
            let ctl = ctl(&sh);
            card(ui, "Compression", |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for (k, &i) in [P_THRESHOLD, P_RATIO, P_ATTACK, P_RELEASE, P_MAKEUP].iter().enumerate() {
                        ctl.knob_sized(ui, i, if k < 2 { KnobSize::Large } else { KnobSize::Medium });
                    }
                    ui.add_space(18.0);
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new("Curve").color(ui_kit::tokens().text2));
                            ui.add_space(6.0);
                            ctl.chips(ui, P_CURVE, &CURVE_NAMES);
                        });
                        ui.horizontal(|ui| {
                            ctl.knob_sized(ui, P_MIX, KnobSize::Small);
                            ctl.knob_sized(ui, P_CEILING, KnobSize::Small);
                        });
                    });
                });
            });
            advanced(ui, state, &ctl);
            core_gui::help_block(ui, "comp_help", HELP);
        });
    });
}

/// Pull the audio side's meter ring and gain reduction into the GUI state.
fn read_meters(ui: &egui::Ui, state: &mut GuiState) {
    let sh = &state.shared;
    sh.meter.snapshot_in_order(&mut state.scope_in, &mut state.scope_out, &mut state.scope_gr);
    let recent = |v: &[f32]| v[v.len().saturating_sub(METER_FRAMES)..].iter().fold(DB_FLOOR, |a, &b| if b.is_finite() { a.max(b) } else { a });
    let fall = METER_FALL_DB_S * ui.input(|i| i.stable_dt).clamp(0.0, 0.1);
    state.in_db = recent(&state.scope_in).max(state.in_db - fall).max(DB_FLOOR);
    state.out_db = recent(&state.scope_out).max(state.out_db - fall).max(DB_FLOOR);
    let gr = sh.gain_reduction_db.load(Ordering::Relaxed).clamp(-GR_FULL_DB, 0.0);
    state.gr_history.push(-gr / GR_FULL_DB);
}

/// Transfer curve · IN / GR / OUT meters · gain-reduction history.
fn display_row(ui: &mut egui::Ui, state: &mut GuiState) {
    let side = (ui.available_width() * 0.3).clamp(150.0, 260.0);
    let gr = state.shared.gain_reduction_db.load(Ordering::Relaxed).clamp(-GR_FULL_DB, 0.0);
    ui.with_layout(egui::Layout::left_to_right(egui::Align::Min), |ui| {
        transfer_curve(ui, state, side);
        ui.add_space(8.0);
        let bar_h = side - ui_kit::METER_LABEL_H - 24.0;
        ui_kit::meter_db(ui, "IN", state.in_db, DB_FLOOR, bar_h, false);
        ui_kit::meter_db(ui, "GR", gr, -GR_FULL_DB, bar_h, true);
        ui_kit::meter_db(ui, "OUT", state.out_db, DB_FLOOR, bar_h, false);
        ui_kit::meter_scale(ui, DB_FLOOR, bar_h, &[0.0, -6.0, -12.0, -24.0, -48.0]);
        ui.add_space(6.0);
        ui.vertical(|ui| {
            state.gr_history.draw_db(ui, side - 24.0, GR_FULL_DB, "GAIN REDUCTION · 4 s", &format!("{gr:.1} dB"));
        });
    });
}

/// Input dB → output dB through the static curve (Threshold, Ratio, Knee,
/// Curve, Range, Makeup), with the 1:1 line, the knee zone, the threshold and
/// a dot at the current input level. Dragging sideways moves Threshold.
fn transfer_curve(ui: &mut egui::Ui, state: &GuiState, side: f32) {
    let sh = &state.shared;
    let t = ui_kit::tokens();
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(side, side), egui::Sense::drag());
    let p = ui.painter_at(rect);
    ui_kit::paint_glass(&p, rect);
    let r = rect.shrink(2.0);
    let x_of = |db: f32| r.left() + r.width() * ((db - DB_FLOOR) / -DB_FLOOR).clamp(0.0, 1.0);
    let y_of = |db: f32| r.bottom() - r.height() * ((db - DB_FLOOR) / -DB_FLOOR).clamp(0.0, 1.0);
    let load = |i: usize| sh.params[i].load(Ordering::Relaxed);
    let (th, ratio, knee, makeup, range) = (load(P_THRESHOLD), load(P_RATIO), load(P_KNEE), load(P_MAKEUP), load(P_RANGE).max(0.0));
    let kind = CompressorCurve::from_index(load(P_CURVE).round() as u32);
    let out_of = |x: f32| x + superduper_synth_core::dsp_blocks::apply_range(compressor_gain_db_curve(x, th, ratio, knee, kind), range) + makeup;

    // Drag sideways = Threshold, one gesture per drag (lesson 21g).
    if resp.drag_started() {
        sh.gesture_begin[P_THRESHOLD].store(true, Ordering::Relaxed);
    }
    if resp.dragged() {
        let dx = resp.drag_delta().x;
        if dx != 0.0 {
            let def = &PARAMS[P_THRESHOLD];
            let v = (th + dx * -DB_FLOOR / r.width()).clamp(def.min as f32, def.max as f32);
            sh.params[P_THRESHOLD].store(v, Ordering::Relaxed);
            sh.dirty_params[P_THRESHOLD].store(true, Ordering::Relaxed);
        }
    }
    if resp.drag_stopped() {
        sh.gesture_end[P_THRESHOLD].store(true, Ordering::Relaxed);
    }

    let grid = egui::Stroke::new(1.0_f32, t.lcd_dim);
    for db in [-12.0, -24.0, -36.0, -48.0] {
        let (x, y) = (x_of(db), y_of(db));
        p.line_segment([egui::pos2(x, r.top()), egui::pos2(x, r.bottom())], grid);
        p.line_segment([egui::pos2(r.left(), y), egui::pos2(r.right(), y)], grid);
        p.text(egui::pos2(x + 2.0, r.bottom() - 2.0), egui::Align2::LEFT_BOTTOM, format!("{db:.0}"), egui::FontId::monospace(8.5), t.lcd_mid);
        p.text(egui::pos2(r.left() + 2.0, y - 1.0), egui::Align2::LEFT_BOTTOM, format!("{db:.0}"), egui::FontId::monospace(8.5), t.lcd_mid);
    }
    // 1:1 reference and the knee zone.
    let dash = egui::Stroke::new(1.0_f32, t.lcd_mid.gamma_multiply(0.6));
    p.extend(egui::Shape::dashed_line(&[egui::pos2(r.left(), r.bottom()), egui::pos2(r.right(), r.top())], dash, 3.0, 3.0));
    if knee > 0.05 {
        let k = egui::Rect::from_x_y_ranges(x_of(th - knee / 2.0)..=x_of(th + knee / 2.0), r.y_range());
        p.rect_filled(k, 0, t.warn.gamma_multiply(0.07));
    }
    let xt = x_of(th);
    p.extend(egui::Shape::dashed_line(&[egui::pos2(xt, r.top()), egui::pos2(xt, r.bottom())], egui::Stroke::new(1.0_f32, t.warn.gamma_multiply(0.6)), 4.0, 3.0));
    p.text(egui::pos2(xt + 3.0, r.top() + 2.0), egui::Align2::LEFT_TOP, format!("THR {th:.0}"), egui::FontId::monospace(9.0), t.warn);

    let pts: Vec<egui::Pos2> = (0..=96).map(|k| {
        let x = DB_FLOOR - DB_FLOOR * k as f32 / 96.0;
        egui::pos2(x_of(x), y_of(out_of(x)))
    }).collect();
    superduper_synth_core::displays::glow_line(&p, pts, t.lcd_ink, 2.0);

    if state.in_db > DB_FLOOR + 0.5 {
        let dot = egui::pos2(x_of(state.in_db), y_of(out_of(state.in_db)));
        p.circle_filled(dot, 9.0, t.lcd_ink.gamma_multiply(0.18));
        p.circle_filled(dot, 4.5, egui::Color32::from_rgb(0xc8, 0xff, 0xd4));
    }
    ui_kit::lcd_text(&p, r.left_top() + egui::vec2(4.0, 1.0), egui::Align2::LEFT_TOP, "OUT", 14.0);
    ui_kit::lcd_text(&p, r.right_bottom() - egui::vec2(4.0, 12.0), egui::Align2::RIGHT_BOTTOM, "IN", 14.0);
    resp.on_hover_text("input level → output level · drag sideways to move Threshold");
}

/// Expert controls, folded to a one-line summary.
fn advanced(ui: &mut egui::Ui, state: &mut GuiState, ctl: &Ctl<'_>) {
    let sh = state.shared.clone();
    let t = ui_kit::tokens();
    let key_track = sh.scope.key_track.lock().clone();
    ui.horizontal(|ui| {
        let arrow = if state.show_adv { "▾" } else { "▸" };
        let head = egui::RichText::new(format!("{arrow} ADVANCED")).monospace().strong().color(t.text2);
        if ui.add(egui::Button::new(head).frame(false)).clicked() {
            state.show_adv = !state.show_adv;
        }
        if !state.show_adv {
            let summary = format!(
                "Knee {:.0} dB · {} · SC HPF {} · {} · Lookahead {:.1} ms · {} · key: {}",
                ctl.get(P_KNEE),
                if ctl.get(P_AUTO_REL) >= 0.5 { "auto release" } else { "manual release" },
                HPF_NAMES.get(ctl.get(P_SC_HPF).round() as usize).unwrap_or(&"?"),
                if ctl.get(P_MS_MODE) >= 0.5 { "M/S" } else if ctl.get(P_LINK) >= 0.5 { "linked" } else { "unlinked" },
                ctl.get(P_LOOKAHEAD),
                DETECTOR_NAMES.get(ctl.get(P_DETECTOR).round() as usize).unwrap_or(&"?"),
                if key_track.is_empty() { "none" } else { key_track.as_str() },
            );
            ui.label(egui::RichText::new(summary).small().color(t.text3));
        }
    });
    if !state.show_adv {
        return;
    }
    let envelope = |ui: &mut egui::Ui| card(ui, "Envelope", |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for i in [P_KNEE, P_HOLD, P_RANGE] {
                ctl.knob_sized(ui, i, KnobSize::Small);
            }
        });
        ctl.toggle(ui, P_AUTO_REL);
    });
    let detector = |ui: &mut egui::Ui| card(ui, "Detector", |ui| {
        ctl.chips_row(ui, P_SC_HPF, &HPF_NAMES);
        ctl.chips_row(ui, P_DETECTOR, &DETECTOR_NAMES);
        if ctl.get(P_DETECTOR) >= 0.5 {
            for i in [P_PEAK_CREST, P_RELEASE_PEAK, P_RELEASE_RMS] {
                ctl.slider(ui, i);
            }
            let (rms, pk) = (sh.gr_rms_db.load(Ordering::Relaxed), sh.gr_peak_db.load(Ordering::Relaxed));
            ui.label(egui::RichText::new(format!("GR  rms {rms:>5.1} dB · peak {pk:>5.1} dB")).monospace().color(t.text2));
        }
        ui.horizontal(|ui| {
            ui_kit::row_label(ui, "Stereo");
            ctl.toggle(ui, P_LINK);
            ui.add_space(10.0);
            ctl.toggle(ui, P_MS_MODE);
        });
        ctl.slider(ui, P_LOOKAHEAD);
        ctl.chips_row(ui, P_OS, &OS_NAMES);
    });
    let bus_key = |ui: &mut egui::Ui| card(ui, "Bus key · slow duck", |ui| {
        superduper_synth_core::mix_view::key_picker(ui, &sh.scope);
        if key_track.is_empty() {
            ui.label(egui::RichText::new(
                "Pick another track on the SuperDuper bus to duck this one under it (music under a voice). \
                 It lags 50-100 ms: for kick pumping route the real sidechain input.",
            ).small().color(t.text3));
        } else {
            for i in [P_KEY, P_KEY_LO, P_KEY_HI] {
                ctl.slider(ui, i);
            }
            let lvl = sh.key_level_db.load(Ordering::Relaxed);
            ui.horizontal(|ui| {
                ui_kit::row_label(ui, "Key level");
                ui_kit::meter_h(ui, ((lvl + 60.0) / 60.0).clamp(0.0, 1.0), (ui.available_width() - 76.0).clamp(40.0, 260.0));
                ui.label(egui::RichText::new(format!("{lvl:.0} dB")).monospace().color(t.text2));
            });
        }
    });
    let w = ui.available_width();
    if w >= 900.0 {
        ui.columns(3, |c| {
            envelope(&mut c[0]);
            detector(&mut c[1]);
            bus_key(&mut c[2]);
        });
    } else {
        ui_kit::card_columns(ui, 270.0, |ui| {
            envelope(ui);
            bus_key(ui);
        }, |ui| {
            detector(ui);
        });
    }
}

const HELP: &[(&str, &str)] = &[
    (
        "The picture",
        "Left: what the compressor does to a level — input across, output up. Below the \
         threshold the line follows the dashed 1:1; above it the slope is 1/Ratio; the \
         shaded band is the knee. The dot is your signal right now. Drag the picture \
         sideways to move Threshold. Right: IN, GR and OUT in dB, then 4 s of gain reduction.",
    ),
    (
        "Curves",
        "Clean — Giannoulis-Massberg-Reiss soft knee, transparent, SSL-style. Pump — FET \
         1176 attack character, adds punch. Smooth — optical LA-2A-style slow compression \
         for sustained material (vocals, bass).",
    ),
    (
        "Detector",
        "SC HPF filters only what the detector hears, so kick and sub don't pump the mix. \
         Dual splits detection into an RMS stage (program level, Release RMS) and a peak \
         stage Peak Crest higher (Release Peak); the deeper one leads. M/S compresses the \
         centre and leaves reverb tails in the sides alone. Lookahead (reported to the host \
         for delay compensation) lets it react before a transient.",
    ),
    (
        "Bus key",
        "Pick another track on the SuperDuper bus and this one ducks under it: Duck depth \
         blends the detector from this input to that track, measured between Listen from \
         and Listen to. The bus lags 50-100 ms — slow ducking (music under a voice), never \
         kick pumping; for that route the real sidechain input.",
    ),
];
