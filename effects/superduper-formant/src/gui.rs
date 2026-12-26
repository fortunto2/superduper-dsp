//! egui_baseview GUI for SuperDuper Formant.
//!
//! Top to bottom: the **vowel pad** (F2 across, F1 down, on a Hz grid, the
//! IPA vowels as reference dots and a live cursor where the formants are right
//! now: the singer's mouth in Follow, the trajectory in Motion); the **filter
//! response** those three resonances make (computed by the same coefficients
//! the audio path runs); the Mode card, which shows only what acts in the
//! current mode (Follow: the voice level, listening or holding, the tracked
//! vowel); and the formant and output knobs.

use baseview::{Size, WindowHandle, WindowOpenOptions, WindowScalePolicy};
use egui_baseview::{EguiWindow, GraphicsConfig};
use raw_window_handle::HasRawWindowHandle;
use std::sync::atomic::Ordering;
use superduper_synth_core::gui as core_gui;
use superduper_synth_core::ui_kit::{self, card, Ctl, KnobSize};
use superduper_synth_core::kubyz::trajectory::MouthShape;

use crate::dsp::{EX_F1, EX_F2, MODE_FOLLOW, MODE_MOTION};
use superduper_synth_core::formant::response_db;
use superduper_synth_core::formant_fx::bandwidth;
use crate::presets::PRESETS;
use crate::{
    write_param, P_DEPTH, P_DIV, P_DRIVE, P_F1, P_F2, P_F3, P_FOLLOW, P_GLIDE, P_MIX, P_MODE,
    P_OUTPUT, P_PATH, P_RATE, P_SHIFT, P_STEREO, P_SYNC, P_WIDTH, PARAMS, SharedParams,
};

pub const DEFAULT_WIDTH: u32 = 600;
pub const DEFAULT_HEIGHT: u32 = 800; // fits a 13-14" MacBook screen; more scrolls
pub const MIN_WIDTH: u32 = 420;
pub const MIN_HEIGHT: u32 = 520;
pub const MAX_WIDTH: u32 = 1400;
pub const MAX_HEIGHT: u32 = 1200;

pub type ResizeBridge = core_gui::ResizeBridge;
pub fn new_resize_bridge() -> ResizeBridge {
    core_gui::new_resize_bridge(DEFAULT_WIDTH, DEFAULT_HEIGHT)
}

const MODE_NAMES: [&str; 3] = ["Manual", "Follow", "Motion"];
const PATH_NAMES: [&str; 5] = ["Circle", "Sine", "Figure-8", "Triangle", "Line"];
const SYNC_NAMES: [&str; 2] = ["Free", "Sync"];

/// Pad axis spans — taken from the param table so the pad and the knobs can
/// never disagree.
fn f1_span() -> (f32, f32) {
    (PARAMS[P_F1].min as f32, PARAMS[P_F1].max as f32)
}
fn f2_span() -> (f32, f32) {
    (PARAMS[P_F2].min as f32, PARAMS[P_F2].max as f32)
}

/// Reference vowels for the pad. Peterson-Barney male averages + the Bashkir
/// kubyz measurement (the one that matters for this rig).
struct RefVowel {
    label: &'static str,
    f1: f32,
    f2: f32,
    f3: f32,
}

const VOWELS: &[RefVowel] = &[
    RefVowel { label: "i", f1: 270.0, f2: 2290.0, f3: 3010.0 },
    RefVowel { label: "e", f1: 530.0, f2: 1840.0, f3: 2480.0 },
    RefVowel { label: "a", f1: 730.0, f2: 1090.0, f3: 2440.0 },
    RefVowel { label: "o", f1: 570.0, f2: 840.0, f3: 2410.0 },
    RefVowel { label: "u", f1: 300.0, f2: 870.0, f3: 2240.0 },
    RefVowel { label: "kubyz", f1: 705.0, f2: 1301.0, f3: 2165.0 },
];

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
        title: "SuperDuper Formant".to_string(),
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
        if let Some(i) = superduper_synth_core::preset_bar::header_compat(ui, Some(&state.shared.scope), "SuperDuper Formant", env!("SDSP_BUILD_NUM"), &mut state.bar, &state.preset_names, &mut state.selected_preset, superduper_synth_core::preset_bar::PresetIo { params: &state.shared.params, defs: PARAMS, dirty: &state.shared.dirty_params, ab: &state.shared.ab_snapshot, bypass: &state.shared.bypass, ignore: &[] }) {
            apply_preset(state, i);
        }
        let mode = state.shared.params[P_MODE].load(Ordering::Relaxed).round() as u32;
        let sh = state.shared.clone();
        let ctl = Ctl::new(&sh.params, PARAMS, &sh.dirty_params)
            .with_display(|i, v| match i {
                P_F1 | P_F2 | P_F3 => Some(formant_text(v)),
                P_DIV => Some(superduper_synth_core::dsp_blocks::sync_division_label(v.round() as u32).to_string()),
                _ => None,
            });
        egui::ScrollArea::vertical().show(ui, |ui| {
            let pad_h = (ui.available_width() * 0.36).clamp(140.0, 240.0);
            let (pad_rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), pad_h + PAD_AXIS_BOTTOM), egui::Sense::hover());
            draw_vowel_pad(ui, state, pad_rect, mode);
            ui.add_space(4.0);
            draw_response(ui, &sh);
            ui.add_space(6.0);

            card(ui, "Articulation", |ui| {
                ctl.chips_row(ui, P_MODE, &MODE_NAMES);
                ui.add_space(2.0);
                match mode {
                    MODE_FOLLOW => follow_panel(ui, &sh, &ctl),
                    MODE_MOTION => {
                        ctl.chips_row(ui, P_PATH, &PATH_NAMES);
                        ctl.chips_row(ui, P_SYNC, &SYNC_NAMES);
                        let synced = sh.params[P_SYNC].load(Ordering::Relaxed) >= 0.5;
                        if synced {
                            ctl.slider(ui, P_DIV);
                        }
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            if !synced {
                                ctl.knob_sized(ui, P_RATE, KnobSize::Small);
                            }
                            for i in [P_DEPTH, P_STEREO, P_GLIDE] {
                                ctl.knob_sized(ui, i, KnobSize::Small);
                            }
                        });
                    }
                    _ => {
                        ui.horizontal(|ui| {
                            ctl.knob_sized(ui, P_GLIDE, KnobSize::Small);
                            ui.add_space(8.0);
                            ui.label(egui::RichText::new("Drag the pad, automate F1 / F2, or play them from CC 1 / CC 74.").small().color(ui_kit::tokens().text3));
                        });
                    }
                }
            });

            card(ui, "Formants · Output", |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for i in [P_F1, P_F2, P_F3, P_WIDTH, P_SHIFT] {
                        ctl.knob_sized(ui, i, KnobSize::Small);
                    }
                    ui.add_space(10.0);
                    ui.separator();
                    ui.add_space(6.0);
                    for i in [P_DRIVE, P_MIX, P_OUTPUT] {
                        ctl.knob_sized(ui, i, KnobSize::Small);
                    }
                });
            });

            core_gui::help_block(
                ui,
                "formant_help",
&[
                    (
                        "What this does",
                        "Three band-pass resonances — F1, F2, F3 — are what a mouth actually is. \
                         A kubyz works the same way: the reed gives a fixed drone rich in \
                         overtones, and the mouth cavity picks out which overtone you hear. This \
                         plugin puts that mouth on ANY sound. Drag the pad and the input starts \
                         pronouncing vowels.",
                    ),
                    (
                        "Voice → instrument (the point)",
                        "Set Mode = Follow, route your voice into the 'Voice' input (port 1, via \
                         the FX pin connector) and put the kubyz / drone on the insert. The \
                         tracker reads the formants out of your singing and the drone speaks \
                         them. When you stop singing the tracker GATES and the last vowel stays \
                         frozen on the drone — so a sung phrase hands over to the instrument \
                         instead of cutting out. That is the 'started singing, ended as kubyz' \
                         move: one continuous formant line, the excitation swapped underneath.",
                    ),
                    (
                        "Not the vocoder",
                        "SuperDuper Vocoder copies the whole spectral envelope of the modulator \
                         and needs the voice sounding at every instant — intelligible, robotic. \
                         This models the mechanism instead: three resonances that glide. Use the \
                         vocoder for words, this for singing and for articulating an instrument \
                         when nobody is singing at all.",
                    ),
                    (
                        "Manual / Follow / Motion",
                        "Manual: the pad is the mouth — drag it, or automate F1/F2, or drive them \
                         from gestures (CC 1 → F1, CC 74 → F2, CC 71 → Width, CC 73 → Drive, \
                         CC 76 → Depth — the live2play defaults). Follow: track the sidechain \
                         voice, Follow blends between the pad and the tracked vowel. Motion: a \
                         trajectory walks the pad on its own — Sync locks it to the host grid for \
                         a rhythmic wah, and Stereo runs L/R in anti-phase for width.",
                    ),
                    (
                        "Width, Shift, Drive",
                        "Width scales all three bandwidths: below 1 = narrow, nasal, vowel-like \
                         (and more resonant ring); above 1 = broad and airy. Shift transposes the \
                         whole formant set — down = bigger head, up = smaller. Drive saturates \
                         BEFORE the resonators, which matters: a bare sine has nothing for the \
                         formants to pick out, so add Drive when the input is too pure to \
                         articulate. Glide is the articulation speed in every mode.",
                    ),
                    (
                        "Tuning note for kubyz",
                        "The kubyz reed is a fixed pitch and it is not in equal temperament — the \
                         drone lives near C#2 / A#2+29c / D2. Match the singing to the drone, not \
                         to 12-TET, or the formant articulation will sit on a beating fundamental.",
                    ),
                ],
            );
        });
    });
}

/// Room under the pad for the F2 ticks and caption, and left of it for F1's.
const PAD_AXIS_BOTTOM: f32 = 30.0;
const PAD_AXIS_LEFT: f32 = 44.0;
const F1_TICKS: [f32; 5] = [300.0, 400.0, 600.0, 800.0, 1000.0];
const F2_TICKS: [f32; 6] = [800.0, 1000.0, 1500.0, 2000.0, 2500.0, 3000.0];

fn hz_label(f: f32) -> String {
    if f >= 1000.0 {
        let k = f / 1000.0;
        if k.fract() == 0.0 { format!("{k:.0}k") } else { format!("{k:.1}k") }
    } else {
        format!("{f:.0}")
    }
}

/// One way to write a formant frequency, used by the knobs, the pad readout,
/// the response labels and the Follow readout (Rustam, 2026-12-21: one fact,
/// one number, one format).
fn formant_text(hz: f32) -> String {
    if hz >= 1000.0 { format!("{:.2} kHz", hz / 1000.0) } else { format!("{hz:.0} Hz") }
}

/// The formants the filter is set to right now: in Manual these are the knobs
/// (times Shift, as the engine applies it), so the pad and the response agree
/// with the knobs exactly even before audio runs and after the glide settles;
/// in Follow and Motion they are what the engine publishes.
fn shown_formants(sh: &crate::SharedParamsInner) -> [f32; 3] {
    let mode = sh.params[P_MODE].load(Ordering::Relaxed).round() as u32;
    if mode == MODE_FOLLOW || mode == MODE_MOTION {
        return std::array::from_fn(|k| sh.live_f[k].load(Ordering::Relaxed));
    }
    let shift = (sh.params[P_SHIFT].load(Ordering::Relaxed) / 12.0).exp2();
    std::array::from_fn(|k| sh.params[P_F1 + k].load(Ordering::Relaxed) * shift)
}

fn formant_line(f: [f32; 3]) -> String {
    format!("{} · {} / {} / {}", nearest_vowel(f[0], f[1]), formant_text(f[0]), formant_text(f[1]), formant_text(f[2]))
}

/// The reference vowel nearest a formant pair (for the readout).
fn nearest_vowel(f1: f32, f2: f32) -> &'static str {
    VOWELS
        .iter()
        .min_by(|a, b| {
            let d = |v: &RefVowel| ((f1 - v.f1) / 1000.0).powi(2) + ((f2 - v.f2) / 2400.0).powi(2);
            d(a).total_cmp(&d(b))
        })
        .map(|v| v.label)
        .unwrap_or("?")
}

/// Follow mode: is the tracker hearing the voice, and which vowel it holds.
fn follow_panel(ui: &mut egui::Ui, sh: &crate::SharedParamsInner, ctl: &Ctl<'_>) {
    let t = ui_kit::tokens();
    let db = sh.track_level_db.load(Ordering::Relaxed);
    let live = sh.track_active.load(Ordering::Relaxed);
    ui.horizontal(|ui| {
        ui_kit::row_label(ui, "Voice in");
        let w = (ui.available_width() - 70.0).clamp(60.0, 260.0);
        ui_kit::meter_h(ui, ((db + 72.0) / 72.0).clamp(0.0, 1.0), w);
        ui.label(egui::RichText::new(format!("{db:.0} dB")).monospace().color(t.text2));
    });
    ui.horizontal(|ui| {
        ui_kit::row_label(ui, "");
        let (r, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
        let c = if live { t.ok } else { t.text3 };
        ui.painter().circle_filled(r.center(), 4.5, c);
        let (word, why) = if live {
            ("LISTENING", "the pad follows the voice")
        } else {
            ("HOLDING", "no voice: the last vowel stays")
        };
        ui.label(egui::RichText::new(word).monospace().strong().color(if live { t.text } else { t.text2 }));
        ui.label(egui::RichText::new(why).small().color(t.text3));
    });
    let f = shown_formants(sh);
    ui.horizontal(|ui| {
        ui_kit::row_label(ui, "Tracked");
        ui.label(
            egui::RichText::new(formant_line(f))
                .font(ui_kit::lcd_font(ui.ctx(), 17.0))
                .color(t.lcd_ink),
        );
    });
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        ctl.knob_sized(ui, P_FOLLOW, KnobSize::Small);
        ctl.knob_sized(ui, P_GLIDE, KnobSize::Small);
    });
}

/// What the three resonances do to the input right now: the summed band-pass
/// response at the live formants and Width, from `formant::response_db`.
fn draw_response(ui: &mut egui::Ui, sh: &crate::SharedParamsInner) {
    const LO_HZ: f32 = 80.0;
    const HI_HZ: f32 = 8000.0;
    const TOP_DB: f32 = 14.0;
    const BOTTOM_DB: f32 = -42.0;
    const SR: f32 = 48_000.0;
    let t = ui_kit::tokens();
    let width = sh.params[P_WIDTH].load(Ordering::Relaxed);
    let f = shown_formants(sh).map(|x| x.max(20.0));
    let bw: [f32; 3] = std::array::from_fn(|k| bandwidth(k, f[k], width));
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("FILTER RESPONSE · THREE RESONANCES").monospace().size(9.5).color(t.text2));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(egui::RichText::new(format!("width {width:.2}")).small().color(t.text3));
        });
    });
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 86.0), egui::Sense::hover());
    let p = ui.painter_at(rect);
    ui_kit::paint_glass(&p, rect);
    let r = rect.shrink(2.0);
    let (llo, lhi) = (LO_HZ.ln(), HI_HZ.ln());
    let x_of = |hz: f32| r.left() + r.width() * ((hz.max(1.0).ln() - llo) / (lhi - llo)).clamp(0.0, 1.0);
    let y_of = |db: f32| r.top() + r.height() * ((TOP_DB - db) / (TOP_DB - BOTTOM_DB)).clamp(0.0, 1.0);
    for hz in [100.0, 200.0, 500.0, 1000.0, 2000.0, 5000.0] {
        let x = x_of(hz);
        p.line_segment([egui::pos2(x, r.top()), egui::pos2(x, r.bottom())], egui::Stroke::new(1.0_f32, t.lcd_dim));
        p.text(egui::pos2(x + 2.0, r.bottom() - 1.0), egui::Align2::LEFT_BOTTOM, hz_label(hz), egui::FontId::monospace(8.5), t.lcd_mid);
    }
    let y0 = y_of(0.0);
    p.extend(egui::Shape::dashed_line(&[egui::pos2(r.left(), y0), egui::pos2(r.right(), y0)], egui::Stroke::new(1.0_f32, t.lcd_mid.gamma_multiply(0.6)), 3.0, 3.0));
    p.text(egui::pos2(r.left() + 3.0, y0 - 1.0), egui::Align2::LEFT_BOTTOM, "0 dB", egui::FontId::monospace(8.5), t.lcd_mid);
    let mut label_end = f32::MIN;
    for k in 0..3 {
        let span = egui::Rect::from_x_y_ranges(x_of(f[k] - bw[k] / 2.0)..=x_of(f[k] + bw[k] / 2.0), r.y_range());
        p.rect_filled(span, 0, t.lcd_ink.gamma_multiply(0.06));
        let x = x_of(f[k]);
        p.extend(egui::Shape::dashed_line(&[egui::pos2(x, r.top()), egui::pos2(x, r.bottom())], egui::Stroke::new(1.0_f32, t.warn.gamma_multiply(0.5)), 3.0, 3.0));
        // Close formants (an open /a/) would print over each other: drop a
        // label one line down when it would start inside the previous one.
        let y = if x + 3.0 < label_end { r.top() + 14.0 } else { r.top() + 2.0 };
        let rr = p.text(egui::pos2(x + 3.0, y), egui::Align2::LEFT_TOP, format!("F{} {}", k + 1, formant_text(f[k])), egui::FontId::monospace(9.0), t.warn);
        label_end = if y > r.top() + 2.0 { label_end } else { rr.right() + 4.0 };
    }
    let pts: Vec<egui::Pos2> = (0..=160)
        .map(|i| {
            let hz = (llo + (lhi - llo) * i as f32 / 160.0).exp();
            egui::pos2(x_of(hz), y_of(response_db(SR, f, bw, [1.0; 3], hz)))
        })
        .collect();
    superduper_synth_core::displays::fill_under(&p, &pts, r.bottom(), t.lcd_ink.gamma_multiply(0.1));
    superduper_synth_core::displays::glow_line(&p, pts, t.lcd_ink, 1.8);
}

/// The vowel pad: F2 across, F1 down (inverted so closed vowels sit at the top,
/// matching how phoneticians draw the chart), on a Hz grid. Click/drag writes
/// F1/F2 and snaps F3 from the inverse-distance-weighted reference vowels.
fn draw_vowel_pad(ui: &mut egui::Ui, state: &GuiState, outer: egui::Rect, mode: u32) {
    let shared = &state.shared;
    let t = ui_kit::tokens();
    let rect = egui::Rect::from_min_max(
        egui::pos2(outer.left() + PAD_AXIS_LEFT, outer.top()),
        egui::pos2(outer.right(), outer.bottom() - PAD_AXIS_BOTTOM),
    );
    let painter = ui.painter_at(outer);
    ui_kit::paint_glass(&painter, rect);

    let (f1_min, f1_max) = f1_span();
    let (f2_min, f2_max) = f2_span();
    let to_screen = |f1: f32, f2: f32| -> egui::Pos2 {
        let xf = ((f2 - f2_min) / (f2_max - f2_min)).clamp(0.0, 1.0);
        let yf = ((f1 - f1_min) / (f1_max - f1_min)).clamp(0.0, 1.0);
        egui::pos2(rect.left() + xf * rect.width(), rect.top() + yf * rect.height())
    };
    let from_screen = |p: egui::Pos2| -> (f32, f32) {
        let xf = ((p.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
        let yf = ((p.y - rect.top()) / rect.height()).clamp(0.0, 1.0);
        (f1_min + yf * (f1_max - f1_min), f2_min + xf * (f2_max - f2_min))
    };

    // Hz grid with its ticks outside the glass, and what each axis means.
    let grid = egui::Stroke::new(1.0_f32, t.lcd_dim);
    let tick_font = egui::FontId::monospace(9.0);
    for f2 in F2_TICKS {
        let x = to_screen(f1_min, f2).x;
        painter.line_segment([egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())], grid);
        let align = if x > rect.right() - 12.0 { egui::Align2::RIGHT_TOP } else { egui::Align2::CENTER_TOP };
        painter.text(egui::pos2(x, rect.bottom() + 2.0), align, hz_label(f2), tick_font.clone(), t.text3);
    }
    for f1 in F1_TICKS {
        let y = to_screen(f1, f2_min).y;
        painter.line_segment([egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)], grid);
        painter.text(egui::pos2(rect.left() - 3.0, y), egui::Align2::RIGHT_CENTER, hz_label(f1), tick_font.clone(), t.text3);
    }
    painter.text(
        egui::pos2(rect.center().x, outer.bottom()),
        egui::Align2::CENTER_BOTTOM,
        "F2 Hz  ·  ← back (u, o)      front (i, e) →",
        egui::FontId::monospace(10.0),
        t.text2,
    );
    // Rotated text reads bottom to top: "open" lands at the bottom, "closed" at the top.
    let f1_caption = painter.layout_no_wrap("open · F1 Hz · closed".to_string(), egui::FontId::monospace(9.0), t.text2);
    let cap_pos = egui::pos2(outer.left(), rect.center().y + f1_caption.size().x / 2.0);
    painter.add(egui::epaint::TextShape::new(cap_pos, f1_caption, t.text2).with_angle(-std::f32::consts::FRAC_PI_2));

    // Reference vowel dots.
    for v in VOWELS {
        let p = to_screen(v.f1, v.f2);
        painter.circle_filled(p, 3.5, t.lcd_mid);
        // A vowel near the top edge gets its label below the dot, not cut off above it.
        let (dy, align) = if p.y - rect.top() < 16.0 { (3.0, egui::Align2::LEFT_TOP) } else { (-3.0, egui::Align2::LEFT_BOTTOM) };
        painter.text(egui::pos2(p.x + 7.0, p.y + dy), align, v.label, egui::FontId::monospace(11.0), t.lcd_mid);
    }
    // Drag → F1/F2 (+ weighted F3). Only meaningful as a *target* in Follow
    // mode, but still worth allowing: it's the blend anchor.
    let id = ui.id().with("formant_vowel_pad");
    let response = ui.interact(rect, id, egui::Sense::click_and_drag());
    // Gestures are separate from values (lesson 21g): without Begin/End a host in
    // touch or latch mode sees a pad sweep as disconnected automation points and
    // never closes the latch — on this plugin's most-dragged control.
    // Begin before the values, End after them; a click is a whole gesture.
    if response.drag_started() {
        for idx in [P_F1, P_F2, P_F3] {
            shared.dirty_params.begin(idx);
        }
    }
    if let Some(p) = response.interact_pointer_pos() {
        if response.dragged() || response.clicked() {
            let (f1, f2) = from_screen(p);
            let move_band = |idx, value| {
                if response.clicked() { write_param(shared, idx, value); }
                else { shared.dirty_params.drag_to(&shared.params, idx, value); }
            };
            move_band(P_F1, f1);
            move_band(P_F2, f2);
            let mut acc = 0.0f32;
            let mut w_sum = 0.0f32;
            for v in VOWELS {
                let d = ((f1 - v.f1).powi(2) + (f2 - v.f2).powi(2)).sqrt().max(1.0);
                let w = 1.0 / (d * d);
                acc += w * v.f3;
                w_sum += w;
            }
            move_band(P_F3, acc / w_sum.max(1e-6));
        }
    }
    if response.drag_stopped() {
        for idx in [P_F1, P_F2, P_F3] {
            shared.dirty_params.end(idx);
        }
    }

    // The pad target (what the params say).
    let tgt_f1 = shared.params[P_F1].load(Ordering::Relaxed);
    let tgt_f2 = shared.params[P_F2].load(Ordering::Relaxed);
    let tgt = to_screen(tgt_f1, tgt_f2);
    painter.circle_stroke(tgt, 7.0, egui::Stroke::new(1.0_f32, t.lcd_mid));

    // Motion trajectory preview — same excursion constants the DSP uses.
    if mode == MODE_MOTION {
        let depth = shared.params[P_DEPTH].load(Ordering::Relaxed).clamp(0.0, 1.0);
        if depth > 0.001 {
            let shape =
                MouthShape::from_index(shared.params[P_PATH].load(Ordering::Relaxed) as u32);
            let mut prev: Option<egui::Pos2> = None;
            for i in 0..=64 {
                let u = i as f32 / 64.0;
                let (x, y) = shape.point(u);
                let p = to_screen(tgt_f1 + y * EX_F1 * depth, tgt_f2 + x * EX_F2 * depth);
                if let Some(pp) = prev {
                    painter.line_segment([pp, p], egui::Stroke::new(1.0_f32, t.border_hi));
                }
                prev = Some(p);
            }
        }
    }

    // Live cursor — where the formants ACTUALLY are this instant (tracked voice
    // in Follow, trajectory position in Motion, the target in Manual).
    let shown = shown_formants(shared);
    let (live_f1, live_f2) = (shown[0], shown[1]);
    let live = to_screen(live_f1, live_f2);
    let frozen = mode == MODE_FOLLOW && !shared.track_active.load(Ordering::Relaxed);
    let cursor_col = if frozen { t.lcd_mid } else { t.lcd_ink };
    painter.circle_filled(live, 6.0, cursor_col);
    painter.circle_stroke(live, 9.0, egui::Stroke::new(1.0_f32, t.lcd_mid));

    // Live readout: the nearest vowel and the three formants in use.
    let readout = formant_line(shown);
    let held = if frozen { "  (held)" } else { "" };
    ui_kit::lcd_text(&painter, egui::pos2(rect.right() - 6.0, rect.bottom() - 2.0), egui::Align2::RIGHT_BOTTOM, &format!("{readout}{held}"), 16.0);
}

fn apply_preset(state: &mut GuiState, index: usize) {
    // Must go through apply_preset_idx, not presets::apply: a preset's value
    // vector includes the Preset param's own slot, which `from_overrides` fills
    // with the table default (0). Writing that and then only updating
    // `active_preset` makes the next process() block read P_PRESET = 0 against
    // active = index, ask the main thread to "recall preset 0", and silently
    // revert everything the user just picked. apply_preset_idx writes the index
    // into P_PRESET as well, so recall detection stays quiet.
    crate::apply_preset_idx(&state.shared, index);
}
