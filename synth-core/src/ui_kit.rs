//! The SuperDuper plugin design system in egui: colour tokens (dark + light),
//! one accent per plugin family, and the controls every window is built from —
//! knob, switch, chips, slider row — bundled behind [`Ctl`] so a control is
//! `ctl.knob(ui, P_DECAY)` instead of a 230-character call.
//!
//! The design is `docs/design/plugin-ui-redesign.html` (v2, "green"): the old
//! phosphor-green palette stays the character, dressed as hardware — bevelled
//! panels, black LCD readouts in the VT323 pixel font, segmented meters.
//! Family colour is a tint for the title LED only. Token names match the
//! design's CSS custom properties. Everything here runs on the GUI thread: controls
//! write the param atomic + its dirty flag + the gesture flags, exactly as the
//! older `dirty_param_row_g` did, so the audio thread sees nothing new.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use atomic_float::AtomicF32;
use egui::{Color32, Stroke};
use superduper_dsp_sdk::clap_helpers::ParamDef;

use crate::gui::MidiLearnState;

// ---------------------------------------------------------------------------
// Theme
// ---------------------------------------------------------------------------

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum Theme {
    Dark,
    Light,
}

/// 0 = not loaded yet, 1 = dark, 2 = light. Global for the process: every
/// SuperDuper window in a host follows the same choice, and it persists in
/// `~/.superduper-dsp/ui.json`.
static THEME: AtomicU8 = AtomicU8::new(0);

fn ui_settings_path() -> std::path::PathBuf {
    crate::gui::superduper_home().join("ui.json")
}

pub fn theme() -> Theme {
    match THEME.load(Ordering::Relaxed) {
        1 => Theme::Dark,
        2 => Theme::Light,
        _ => {
            let t = std::fs::read_to_string(ui_settings_path())
                .ok()
                .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
                .and_then(|v| v.get("theme").and_then(|t| t.as_str()).map(|s| s == "light"))
                .map(|light| if light { Theme::Light } else { Theme::Dark })
                .unwrap_or(Theme::Dark);
            THEME.store(if t == Theme::Light { 2 } else { 1 }, Ordering::Relaxed);
            t
        }
    }
}

/// Switch theme for every window in this process and remember it.
pub fn set_theme(t: Theme) {
    THEME.store(if t == Theme::Light { 2 } else { 1 }, Ordering::Relaxed);
    let path = ui_settings_path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let name = if t == Theme::Light { "light" } else { "dark" };
    let _ = std::fs::write(path, format!("{{\"theme\":\"{name}\"}}\n"));
}

/// Colour tokens for one theme. Same names as the design's CSS variables.
#[derive(Copy, Clone, Debug)]
pub struct Tokens {
    pub bg: Color32,
    pub surface: Color32,
    pub raised: Color32,
    pub border: Color32,
    pub border_hi: Color32,
    pub text: Color32,
    pub text2: Color32,
    pub text3: Color32,
    pub track: Color32,
    /// Light edge of a bevel (top/left) and its shadow (bottom/right).
    pub bevel_hi: Color32,
    pub bevel_lo: Color32,
    /// LCD glass, a lit segment, an unlit segment / grid line.
    pub lcd: Color32,
    pub lcd_ink: Color32,
    pub lcd_dim: Color32,
    /// Knob arcs, active controls: the phosphor.
    pub accent: Color32,
    pub accent_ink: Color32,
    pub ok: Color32,
    pub warn: Color32,
    pub hot: Color32,
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

/// The old phosphor consts (`gui::BG`, `GREEN_BRIGHT`, …) are this palette's base.
pub const DARK: Tokens = Tokens {
    bg: rgb(0x0a0e0c),
    surface: rgb(0x141b17),
    raised: rgb(0x1c2520),
    border: rgb(0x26342b),
    border_hi: rgb(0x3a4d40),
    text: rgb(0x78dc8c),
    text2: rgb(0x5ab46e),
    text3: rgb(0x3c8250),
    track: rgb(0x22302a),
    bevel_hi: Color32::from_rgba_premultiplied(17, 26, 19, 26),
    bevel_lo: Color32::from_rgba_premultiplied(0, 0, 0, 140),
    lcd: rgb(0x030806),
    lcd_ink: rgb(0x7cfc9a),
    lcd_dim: rgb(0x12301c),
    accent: rgb(0x78dc8c),
    accent_ink: rgb(0x04100a),
    ok: rgb(0x5be37a),
    warn: rgb(0xe8d24a),
    hot: rgb(0xff5a4a),
};

/// "Daylight": grey hardware, the LCDs stay dark.
pub const LIGHT: Tokens = Tokens {
    bg: rgb(0xb9c2bc),
    surface: rgb(0xcfd6d1),
    raised: rgb(0xdde3df),
    border: rgb(0x98a39c),
    border_hi: rgb(0x7f8b84),
    text: rgb(0x0e3b1c),
    text2: rgb(0x1f5a31),
    text3: rgb(0x4c6b56),
    track: rgb(0xaab4ad),
    bevel_hi: Color32::from_rgba_premultiplied(191, 191, 191, 191),
    bevel_lo: Color32::from_rgba_premultiplied(18, 25, 20, 115),
    lcd: rgb(0x030806),
    lcd_ink: rgb(0x7cfc9a),
    lcd_dim: rgb(0x12301c),
    accent: rgb(0x1f9a45),
    accent_ink: rgb(0xffffff),
    ok: rgb(0x1f9a45),
    warn: rgb(0xb58a00),
    hot: rgb(0xc8281c),
};

pub fn tokens() -> Tokens {
    match theme() {
        Theme::Dark => DARK,
        Theme::Light => LIGHT,
    }
}

/// Plugin family: decides the accent. Everything else is neutral, and meters
/// always use ok / warn / hot so red means "too loud" in every window.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum Family {
    Instrument,
    Dynamics,
    Space,
    Tone,
    Voice,
}

impl Family {
    /// The family of a plugin, from its display name ("SuperDuper Reverb").
    /// Used by the shared header, so every plugin gets its accent without
    /// touching its own code.
    pub fn of(title: &str) -> Self {
        let t = title.to_ascii_lowercase();
        let has = |w: &[&str]| w.iter().any(|x| t.contains(x));
        if has(&["compressor", "limiter", "multiband", "soothe", "denoise", "saturator", "nam"]) {
            Family::Dynamics
        } else if has(&["reverb", "supermass", "delay", "chorus", "space", "granular", "stretch", "looper", "midside"]) {
            Family::Space
        } else if has(&["eq", "filter", "spectrum", "harmonic", "morph"]) {
            Family::Tone
        } else if has(&["vocal", "pitch", "tune", "vocoder", "formant", "double", "audio2midi"]) {
            Family::Voice
        } else {
            Family::Instrument
        }
    }

    /// Controls are phosphor green in every plugin; the family only tints
    /// the title LED (and may tint a plugin's own graph).
    pub fn accent(self) -> Color32 {
        tokens().accent
    }

    pub fn tint(self) -> Color32 {
        match self {
            Family::Instrument => rgb(0x78dc8c),
            Family::Dynamics => rgb(0xf5b14c),
            Family::Space => rgb(0xa594ff),
            Family::Tone => rgb(0x4cc9f0),
            Family::Voice => rgb(0xff7ab6),
        }
    }

    /// Text drawn on top of the accent.
    pub fn accent_ink(self) -> Color32 {
        tokens().accent_ink
    }
}

fn family_id() -> egui::Id {
    egui::Id::new("sdsp_family")
}

/// The family this window was styled for (set by [`apply_style`]).
pub fn family(ctx: &egui::Context) -> Family {
    ctx.data(|d| d.get_temp::<u8>(family_id()))
        .map(|f| match f {
            1 => Family::Dynamics,
            2 => Family::Space,
            3 => Family::Tone,
            4 => Family::Voice,
            _ => Family::Instrument,
        })
        .unwrap_or(Family::Instrument)
}

pub fn accent(ctx: &egui::Context) -> Color32 {
    family(ctx).accent()
}

/// Apply the theme + family to an egui context when either changed since the
/// last call. Cheap enough to run every frame (one map lookup).
pub fn apply_style(ctx: &egui::Context, fam: Family) {
    let fam_code: u8 = match fam {
        Family::Instrument => 0,
        Family::Dynamics => 1,
        Family::Space => 2,
        Family::Tone => 3,
        Family::Voice => 4,
    };
    let th = theme();
    let key = (fam_code as u16) << 8 | if th == Theme::Light { 2 } else { 1 };
    let applied_id = egui::Id::new("sdsp_style_applied");
    if ctx.data(|d| d.get_temp::<u16>(applied_id)) == Some(key) {
        return;
    }
    ctx.data_mut(|d| {
        d.insert_temp(applied_id, key);
        d.insert_temp(family_id(), fam_code);
    });
    style_ctx(ctx, fam);
}

/// The LCD pixel font (VT323, SIL OFL 1.1 — `assets/fonts/OFL.txt`).
/// `set_fonts` only lands at the next frame, so on a window's first frame
/// (and in any context the style was never applied to) this is plain
/// monospace: naming an unbound family panics inside epaint.
pub fn lcd_font(ctx: &egui::Context, size: f32) -> egui::FontId {
    let name = egui::FontFamily::Name(LCD_FAMILY.into());
    if ctx.fonts(|f| f.definitions().families.contains_key(&name)) {
        egui::FontId::new(size, name)
    } else {
        egui::FontId::monospace(size * 0.8)
    }
}

const LCD_FAMILY: &str = "sdsp-lcd";

fn install_fonts(ctx: &egui::Context) {
    let id = egui::Id::new("sdsp_fonts_installed");
    if ctx.data(|d| d.get_temp::<bool>(id)).unwrap_or(false) {
        return;
    }
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        "vt323".into(),
        std::sync::Arc::new(egui::FontData::from_static(include_bytes!("../assets/fonts/VT323-Regular.ttf"))),
    );
    let mut fam = vec!["vt323".to_string()];
    // Fall back to the monospace stack for glyphs VT323 lacks (−, ↶, ★).
    fam.extend(fonts.families.get(&egui::FontFamily::Monospace).cloned().unwrap_or_default());
    fonts.families.insert(egui::FontFamily::Name(LCD_FAMILY.into()), fam);
    ctx.set_fonts(fonts);
    ctx.data_mut(|d| d.insert_temp(id, true));
}

fn style_ctx(ctx: &egui::Context, fam: Family) {
    use egui::{FontFamily::Monospace, FontId, TextStyle};
    install_fonts(ctx);
    let t = tokens();
    let acc = fam.accent();
    let mut style = (*ctx.style()).clone();
    style.text_styles = [
        (TextStyle::Heading, FontId::new(14.0, Monospace)),
        (TextStyle::Body, FontId::new(12.0, Monospace)),
        (TextStyle::Button, FontId::new(11.5, Monospace)),
        (TextStyle::Small, FontId::new(10.0, Monospace)),
        (TextStyle::Monospace, FontId::new(12.0, Monospace)),
    ]
    .into();
    style.spacing.item_spacing = egui::vec2(6.0, 6.0);
    style.spacing.slider_width = 180.0;
    style.spacing.button_padding = egui::vec2(8.0, 4.0);
    style.spacing.interact_size.y = 22.0;
    style.spacing.window_margin = egui::Margin::same(12);

    let dark = theme() == Theme::Dark;
    let mut v = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    v.override_text_color = None;
    v.window_fill = t.bg;
    v.panel_fill = t.bg;
    v.extreme_bg_color = t.lcd; // text fields
    v.faint_bg_color = t.surface;
    v.code_bg_color = t.raised;
    v.window_stroke = Stroke::new(1.0_f32, t.border_hi);
    v.window_corner_radius = egui::CornerRadius::same(4);
    v.menu_corner_radius = egui::CornerRadius::same(4);
    v.slider_trailing_fill = true;
    v.handle_shape = egui::style::HandleShape::Circle;
    v.hyperlink_color = acc;
    v.selection.bg_fill = acc.gamma_multiply(0.45);
    v.selection.stroke = Stroke::new(1.0_f32, acc);

    let r = egui::CornerRadius::same(3);
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = t.surface;
    w.noninteractive.weak_bg_fill = t.surface;
    w.noninteractive.bg_stroke = Stroke::new(1.0_f32, t.border);
    w.noninteractive.fg_stroke = Stroke::new(1.0_f32, t.text2);
    w.noninteractive.corner_radius = r;

    // egui paints both the rail and idle handle with inactive.bg_fill.
    // Keep the rail neutral so selection.bg_fill shows the value.
    w.inactive.bg_fill = t.raised;
    w.inactive.weak_bg_fill = t.raised;
    w.inactive.bg_stroke = Stroke::new(1.0_f32, t.border);
    w.inactive.fg_stroke = Stroke::new(2.0_f32, t.text);
    w.inactive.corner_radius = r;

    w.hovered.bg_fill = t.text;
    w.hovered.weak_bg_fill = t.raised;
    w.hovered.bg_stroke = Stroke::new(1.0_f32, t.border_hi);
    w.hovered.fg_stroke = Stroke::new(1.0_f32, t.text);
    w.hovered.corner_radius = r;
    w.hovered.expansion = 0.0;

    w.active.bg_fill = acc;
    w.active.weak_bg_fill = t.raised;
    w.active.bg_stroke = Stroke::new(1.0_f32, acc);
    w.active.fg_stroke = Stroke::new(1.0_f32, t.text);
    w.active.corner_radius = r;
    w.active.expansion = 0.0;

    w.open.bg_fill = t.raised;
    w.open.weak_bg_fill = t.raised;
    w.open.bg_stroke = Stroke::new(1.0_f32, t.border_hi);
    w.open.fg_stroke = Stroke::new(1.0_f32, t.text);
    w.open.corner_radius = r;

    style.visuals = v;
    ctx.set_style(style);
}

// ---------------------------------------------------------------------------
// Value formatting
// ---------------------------------------------------------------------------

/// Format a param value for a knob or slider label. Plugin-specific texts
/// (enum names, divisions) go through [`Ctl::display`].
pub fn format_value(def: &ParamDef, v: f32) -> String {
    let u = def.unit.trim();
    let a = v.abs();
    match u {
        "Hz" if a >= 1000.0 => format!("{:.2} kHz", v / 1000.0),
        "Hz" if a < 10.0 && v.fract() != 0.0 => format!("{v:.2} Hz"),
        "Hz" => format!("{v:.0} Hz"),
        "ms" if a >= 1000.0 => format!("{:.2} s", v / 1000.0),
        "ms" if a >= 100.0 => format!("{v:.0} ms"),
        "ms" => format!("{v:.1} ms"),
        "%" => format!("{v:.0}%"),
        "" if def.max - def.min > 1.5 && (def.max - def.min) <= 64.0 && def.min.fract() == 0.0 && def.max.fract() == 0.0 && v.fract() == 0.0 => format!("{v:.0}"),
        "" if def.max <= 1.0 && def.min >= 0.0 => format!("{:.0}%", v * 100.0),
        _ => {
            let n = if a >= 100.0 { 0 } else if a >= 10.0 { 1 } else { 2 };
            if u.is_empty() { format!("{v:.n$}") } else { format!("{v:.n$} {u}") }
        }
    }
}

pub fn param_name(def: &ParamDef) -> &str {
    std::str::from_utf8(def.name).unwrap_or("?").trim_end_matches('\0')
}

/// Hz params spanning more than two decades move on a log scale.
fn is_log(def: &ParamDef) -> bool {
    def.unit.trim() == "Hz" && def.min > 0.0 && def.max / def.min >= 20.0
}

fn to_norm(def: &ParamDef, v: f32) -> f32 {
    let (lo, hi) = (def.min as f32, def.max as f32);
    if hi <= lo {
        return 0.0;
    }
    if is_log(def) {
        ((v.max(lo) / lo).ln() / (hi / lo).ln()).clamp(0.0, 1.0)
    } else {
        ((v - lo) / (hi - lo)).clamp(0.0, 1.0)
    }
}

fn from_norm(def: &ParamDef, n: f32) -> f32 {
    let (lo, hi) = (def.min as f32, def.max as f32);
    let n = n.clamp(0.0, 1.0);
    if is_log(def) {
        lo * (hi / lo).powf(n)
    } else {
        lo + (hi - lo) * n
    }
}

// ---------------------------------------------------------------------------
// Ctl — the bundle every control needs
// ---------------------------------------------------------------------------

/// Everything a control touches, gathered once per frame:
/// `let ctl = Ctl::new(&s.params, PARAMS, &s.dirty_params, &s.gesture_begin, &s.gesture_end);`
#[derive(Copy, Clone)]
pub struct Ctl<'a> {
    pub params: &'a [AtomicF32],
    pub defs: &'static [ParamDef],
    pub dirty: &'a [AtomicBool],
    pub begin: &'a [AtomicBool],
    pub end: &'a [AtomicBool],
    pub learn: Option<&'a MidiLearnState>,
    /// Plugin-specific value text (enum names, divisions). `None` = generic.
    pub display: Option<fn(usize, f32) -> Option<String>>,
}

/// Knob diameter.
#[derive(Copy, Clone, PartialEq, Eq)]
pub enum KnobSize {
    Small,
    Medium,
    Large,
}

impl KnobSize {
    fn px(self) -> f32 {
        match self {
            KnobSize::Small => 36.0,
            KnobSize::Medium => 46.0,
            KnobSize::Large => 62.0,
        }
    }
}

impl<'a> Ctl<'a> {
    pub fn new(
        params: &'a [AtomicF32],
        defs: &'static [ParamDef],
        dirty: &'a [AtomicBool],
        begin: &'a [AtomicBool],
        end: &'a [AtomicBool],
    ) -> Self {
        Self { params, defs, dirty, begin, end, learn: None, display: None }
    }

    pub fn with_learn(mut self, learn: &'a MidiLearnState) -> Self {
        self.learn = Some(learn);
        self
    }

    pub fn with_display(mut self, f: fn(usize, f32) -> Option<String>) -> Self {
        self.display = Some(f);
        self
    }

    pub fn get(&self, i: usize) -> f32 {
        self.params.get(i).map(|a| a.load(Ordering::Relaxed)).unwrap_or(0.0)
    }

    /// Write a value the way a GUI edit must: store, dirty, and a begin+end
    /// gesture pulse (a discrete step closes a touch latch at once).
    pub fn set(&self, i: usize, v: f32) {
        if let Some(a) = self.params.get(i) {
            a.store(v, Ordering::Relaxed);
        }
        flag(self.dirty, i);
        flag(self.begin, i);
        flag(self.end, i);
    }

    fn text(&self, i: usize, v: f32) -> String {
        if let Some(f) = self.display {
            if let Some(s) = f(i, v) {
                return s;
            }
        }
        self.defs.get(i).map(|d| format_value(d, v)).unwrap_or_default()
    }

    fn label(&self, i: usize) -> String {
        let name = self.defs.get(i).map(param_name).unwrap_or("?");
        match self.learn {
            Some(l) if l.is_learning(i) => format!("{name} · learn"),
            Some(l) => match l.mappings.iter().position(|m| m.load(std::sync::atomic::Ordering::Relaxed) == i as i32) {
                Some(cc) => format!("{name} · CC{cc}"),
                None => name.to_string(),
            },
            None => name.to_string(),
        }
    }

    fn context_menu(&self, resp: &egui::Response, i: usize) {
        let Some(def) = self.defs.get(i) else { return };
        resp.context_menu(|ui| {
            if ui.button(format!("Reset to {}", self.text(i, def.default as f32))).clicked() {
                self.set(i, def.default as f32);
                ui.close();
            }
            if let Some(l) = self.learn {
                if ui.button("MIDI Learn (next CC)").clicked() {
                    l.arm(i);
                    ui.close();
                }
                if ui.button("Clear MIDI mapping").clicked() {
                    l.clear_for_param(i);
                    ui.close();
                }
            }
        });
    }

    /// Rotary knob: drag up/down (shift = fine), wheel, double-click = default,
    /// right-click = reset / MIDI learn.
    pub fn knob_sized(&self, ui: &mut egui::Ui, i: usize, size: KnobSize) -> egui::Response {
        let Some(def) = self.defs.get(i) else { return ui.label("?") };
        let d = size.px();
        let w = (d + 26.0).max(64.0);
        let t = tokens();
        let acc = accent(ui.ctx());
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, d + 34.0), egui::Sense::click_and_drag());
        let mut v = self.get(i);
        let mut n = to_norm(def, v);
        let mut changed = false;
        if resp.drag_started() {
            flag(self.begin, i);
        }
        if resp.dragged() {
            let fine = ui.input(|inp| inp.modifiers.shift);
            let dy = resp.drag_delta().y;
            if dy != 0.0 {
                n = (n - dy * if fine { 0.0012 } else { 0.006 }).clamp(0.0, 1.0);
                changed = true;
            }
        }
        if resp.hovered() {
            let scroll = ui.input(|inp| inp.smooth_scroll_delta.y);
            if scroll != 0.0 {
                n = (n + scroll * 0.002).clamp(0.0, 1.0);
                changed = true;
                flag(self.begin, i);
                flag(self.end, i);
            }
        }
        if resp.double_clicked() {
            v = def.default as f32;
            n = to_norm(def, v);
            self.set(i, v);
        } else if changed {
            v = from_norm(def, n);
            if let Some(a) = self.params.get(i) {
                a.store(v, Ordering::Relaxed);
            }
            flag(self.dirty, i);
        }
        if resp.drag_stopped() {
            flag(self.end, i);
        }

        let painter = ui.painter_at(rect.expand(2.0));
        let c = egui::pos2(rect.center().x, rect.top() + d / 2.0 + 1.0);
        let r = d / 2.0 - 3.0;
        let a0 = -135f32.to_radians();
        let a1 = 135f32.to_radians();
        let at = |a: f32, rr: f32| egui::pos2(c.x + rr * a.sin(), c.y - rr * a.cos());
        let arc = |from: f32, to: f32| -> Vec<egui::Pos2> {
            let steps = ((to - from).abs() / 0.08).ceil().max(2.0) as usize;
            (0..=steps).map(|k| at(from + (to - from) * k as f32 / steps as f32, r)).collect()
        };
        let stroke_w: f32 = if size == KnobSize::Large { 4.0 } else { 3.5 };
        painter.add(egui::Shape::line(arc(a0, a1), Stroke::new(stroke_w, t.track)));
        // Bipolar params (min < 0 < max) fill from the centre.
        let zero = if def.min < 0.0 && def.max > 0.0 { to_norm(def, 0.0) } else { 0.0 };
        let (f0, f1) = if n >= zero { (zero, n) } else { (n, zero) };
        if f1 - f0 > 0.003 {
            painter.add(egui::Shape::line(
                arc(a0 + (a1 - a0) * f0, a0 + (a1 - a0) * f1),
                Stroke::new(stroke_w, acc),
            ));
        }
        let body_r = r - 6.0;
        // Hardware cap: body, a light rim on top, a shadow rim below.
        painter.circle_filled(c, body_r, t.raised);
        painter.add(egui::Shape::line(
            (0..=12).map(|k| { let a = -2.2 + 2.6 * k as f32 / 12.0; egui::pos2(c.x + body_r * a.sin(), c.y - body_r * a.cos()) }).collect(),
            Stroke::new(1.2_f32, t.bevel_hi),
        ));
        painter.add(egui::Shape::line(
            (0..=12).map(|k| { let a = 0.9 + 2.6 * k as f32 / 12.0; egui::pos2(c.x + body_r * a.sin(), c.y - body_r * a.cos()) }).collect(),
            Stroke::new(1.2_f32, t.bevel_lo),
        ));
        if resp.hovered() {
            painter.circle_stroke(c, body_r + 0.5, Stroke::new(1.0_f32, acc.gamma_multiply(0.6)));
        }
        let a = a0 + (a1 - a0) * n;
        painter.line_segment([at(a, body_r * 0.3), at(a, body_r * 0.92)], Stroke::new(2.0_f32, t.text));

        let learning = self.learn.is_some_and(|l| l.is_learning(i));
        let label_col = if learning { acc } else { t.text2 };
        painter.text(
            egui::pos2(rect.center().x, rect.top() + d + 2.0),
            egui::Align2::CENTER_TOP,
            self.label(i).to_uppercase(),
            egui::FontId::monospace(9.5),
            label_col,
        );
        let active = resp.hovered() || resp.dragged();
        lcd_readout(&painter, egui::pos2(rect.center().x, rect.top() + d + 24.0), &self.text(i, v), 15.0, active);
        self.context_menu(&resp, i);
        resp.on_hover_text("drag · shift = fine · double-click = default · right-click = menu")
    }

    pub fn knob(&self, ui: &mut egui::Ui, i: usize) -> egui::Response {
        self.knob_sized(ui, i, KnobSize::Medium)
    }

    pub fn knob_l(&self, ui: &mut egui::Ui, i: usize) -> egui::Response {
        self.knob_sized(ui, i, KnobSize::Large)
    }

    /// A wrapping row of medium knobs.
    pub fn knobs(&self, ui: &mut egui::Ui, idx: &[usize]) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for &i in idx {
                self.knob(ui, i);
            }
        });
    }

    /// Like [`Self::knobs`], the first `large` of them drawn large.
    pub fn knobs_lead(&self, ui: &mut egui::Ui, large: usize, idx: &[usize]) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for (k, &i) in idx.iter().enumerate() {
                if k < large { self.knob_l(ui, i) } else { self.knob(ui, i) };
            }
        });
    }

    /// On/off switch for a 0/1 param.
    pub fn toggle(&self, ui: &mut egui::Ui, i: usize) -> egui::Response {
        let name = self.defs.get(i).map(param_name).unwrap_or("?").to_string();
        let on = self.get(i) >= 0.5;
        let resp = switch(ui, on, &name);
        if resp.clicked() {
            self.set(i, if on { 0.0 } else { 1.0 });
        }
        self.context_menu(&resp, i);
        resp
    }

    /// Segmented chips for an enum param (value = option index).
    pub fn chips(&self, ui: &mut egui::Ui, i: usize, options: &[&str]) -> Option<usize> {
        let cur = self.get(i).round().max(0.0) as usize;
        let picked = chips(ui, cur, options);
        if let Some(k) = picked {
            self.set(i, k as f32);
        }
        picked
    }

    /// Label + chips, wrapping long lists (e.g. keys and scales) at the card edge.
    pub fn chips_row(&self, ui: &mut egui::Ui, i: usize, options: &[&str]) -> Option<usize> {
        let name = self.defs.get(i).map(param_name).unwrap_or("?").to_string();
        ui.horizontal_wrapped(|ui| {
            row_label(ui, &name);
            self.chips(ui, i, options)
        })
        .inner
    }

    /// Label · slider · value — for ranges, routing and anything that
    /// isn't "the sound" (key depth, sidechain HPF, MIDI channel).
    pub fn slider(&self, ui: &mut egui::Ui, i: usize) -> egui::Response {
        let Some(def) = self.defs.get(i) else { return ui.label("?") };
        let label = self.label(i);
        let t = tokens();
        ui.horizontal(|ui| {
            row_label(ui, &label);
            let mut n = to_norm(def, self.get(i));
            let w = (ui.available_width() - 76.0).clamp(40.0, 260.0);
            ui.spacing_mut().slider_width = w;
            let r = ui.add(egui::Slider::new(&mut n, 0.0..=1.0).show_value(false));
            if r.drag_started() {
                flag(self.begin, i);
            }
            if r.changed() {
                if let Some(a) = self.params.get(i) {
                    a.store(from_norm(def, n), Ordering::Relaxed);
                }
                flag(self.dirty, i);
                if !r.dragged() {
                    flag(self.begin, i);
                    flag(self.end, i);
                }
            }
            if r.drag_stopped() {
                flag(self.end, i);
            }
            if r.double_clicked() {
                self.set(i, def.default as f32);
            }
            let (vr, _) = ui.allocate_exact_size(egui::vec2(64.0, 18.0), egui::Sense::hover());
            lcd_readout(ui.painter(), vr.center(), &self.text(i, self.get(i)), 15.0, r.hovered() || r.dragged());
            let _ = t;
            self.context_menu(&r, i);
            r
        })
        .inner
    }
}

fn flag(flags: &[AtomicBool], i: usize) {
    if let Some(f) = flags.get(i) {
        f.store(true, Ordering::Relaxed);
    }
}

/// Fixed-width secondary label so rows line up within a section.
pub fn row_label(ui: &mut egui::Ui, text: &str) {
    ui.add_sized(
        [104.0, 18.0],
        egui::Label::new(egui::RichText::new(text).color(tokens().text2)).truncate(),
    );
}

/// Power symbol (bypass button face): an open ring and a bar.
pub fn paint_power(painter: &egui::Painter, c: egui::Pos2, r: f32, color: Color32) {
    let pts: Vec<egui::Pos2> = (0..=20)
        .map(|k| {
            let a = 0.7 + (std::f32::consts::TAU - 1.4) * k as f32 / 20.0;
            egui::pos2(c.x + r * a.sin(), c.y - r * a.cos())
        })
        .collect();
    painter.add(egui::Shape::line(pts, Stroke::new(1.6_f32, color)));
    painter.line_segment([egui::pos2(c.x, c.y - r - 1.0), egui::pos2(c.x, c.y - 1.0)], Stroke::new(1.6_f32, color));
}

/// Small down-pointing triangle (dropdown chevron).
pub fn paint_chevron(painter: &egui::Painter, c: egui::Pos2, size: f32, color: Color32) {
    let h = size * 0.5;
    painter.add(egui::Shape::convex_polygon(
        vec![egui::pos2(c.x - size / 2.0, c.y - h / 2.0), egui::pos2(c.x + size / 2.0, c.y - h / 2.0), egui::pos2(c.x, c.y + h / 2.0)],
        color,
        Stroke::NONE,
    ));
}

/// Theme glyph: a half-lit disc.
pub fn paint_theme(painter: &egui::Painter, c: egui::Pos2, r: f32, color: Color32) {
    painter.circle_stroke(c, r, Stroke::new(1.3_f32, color));
    let pts: Vec<egui::Pos2> = (0..=16)
        .map(|k| {
            let a = std::f32::consts::PI * k as f32 / 16.0;
            egui::pos2(c.x + r * a.sin(), c.y - r * a.cos())
        })
        .collect();
    painter.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
}

/// Pill switch with a label to its right. Returns the clickable response.
pub fn switch(ui: &mut egui::Ui, on: bool, label: &str) -> egui::Response {
    let t = tokens();
    let acc = accent(ui.ctx());
    let galley = ui.painter().layout_no_wrap(label.to_string(), egui::FontId::proportional(12.0), t.text2);
    let size = egui::vec2(30.0 + 8.0 + galley.size().x, 20.0);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    let pill = egui::Rect::from_min_size(egui::pos2(rect.left(), rect.center().y - 8.5), egui::vec2(30.0, 17.0));
    let p = ui.painter();
    p.rect_filled(pill, 8.5, if on { acc } else { t.track });
    let knob_x = if on { pill.right() - 8.5 } else { pill.left() + 8.5 };
    let ink = if on { family(ui.ctx()).accent_ink() } else { t.text3 };
    p.circle_filled(egui::pos2(knob_x, pill.center().y), 6.5, ink);
    p.galley(egui::pos2(pill.right() + 8.0, rect.center().y - galley.size().y / 2.0), galley, t.text2);
    resp
}

/// Segmented control. Returns the clicked index.
pub fn chips(ui: &mut egui::Ui, current: usize, options: &[&str]) -> Option<usize> {
    let t = tokens();
    let acc = family(ui.ctx()).accent();
    let mut picked = None;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.spacing_mut().button_padding = egui::vec2(9.0, 3.0);
        for (k, label) in options.iter().enumerate() {
            let on = k == current;
            let text = egui::RichText::new(*label).color(if on { t.lcd_ink } else { t.text3 });
            let btn = egui::Button::new(if on { text.strong() } else { text })
                .fill(if on { t.lcd } else { t.raised })
                .stroke(Stroke::new(1.0_f32, if on { acc.gamma_multiply(0.5) } else { t.border }))
                .corner_radius(match (k == 0, k + 1 == options.len()) {
                    (true, true) => egui::CornerRadius::same(6),
                    (true, false) => egui::CornerRadius { nw: 6, sw: 6, ne: 0, se: 0 },
                    (false, true) => egui::CornerRadius { nw: 0, sw: 0, ne: 6, se: 6 },
                    _ => egui::CornerRadius::ZERO,
                });
            if ui.add(btn).clicked() && !on {
                picked = Some(k);
            }
        }
    });
    picked
}

/// Draw a bevel on `rect`: light edge top/left, shadow bottom/right.
/// `sunken` swaps them (LCD glass, pressed buttons).
pub fn bevel(painter: &egui::Painter, rect: egui::Rect, sunken: bool) {
    let t = tokens();
    let (hi, lo) = if sunken { (t.bevel_lo, t.bevel_hi) } else { (t.bevel_hi, t.bevel_lo) };
    let r = rect.shrink(0.5);
    painter.line_segment([r.left_bottom(), r.left_top()], Stroke::new(1.0_f32, hi));
    painter.line_segment([r.left_top(), r.right_top()], Stroke::new(1.0_f32, hi));
    painter.line_segment([r.right_top(), r.right_bottom()], Stroke::new(1.0_f32, lo));
    painter.line_segment([r.right_bottom(), r.left_bottom()], Stroke::new(1.0_f32, lo));
}

/// Stack related card groups when either column would be too narrow.
pub fn card_columns(
    ui: &mut egui::Ui,
    min_width: f32,
    left: impl FnOnce(&mut egui::Ui),
    right: impl FnOnce(&mut egui::Ui),
) {
    if ui.available_width() >= 2.0 * min_width + ui.spacing().item_spacing.x {
        ui.columns(2, |cols| {
            left(&mut cols[0]);
            right(&mut cols[1]);
        });
    } else {
        left(ui);
        right(ui);
    }
}

/// Section card: a bevelled panel, mono caps title + engraved rule.
pub fn card<R>(ui: &mut egui::Ui, title: &str, body: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let t = tokens();
    let resp = egui::Frame::new()
        .fill(t.surface)
        .stroke(Stroke::new(1.0_f32, t.border))
        .corner_radius(3)
        .inner_margin(egui::Margin { left: 10, right: 10, top: 7, bottom: 9 })
        .outer_margin(egui::Margin { left: 0, right: 0, top: 0, bottom: 6 })
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            if !title.is_empty() {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(title.to_uppercase()).monospace().size(10.5).strong().color(t.text2));
                    let r = ui.available_rect_before_wrap();
                    let y = r.center().y;
                    ui.painter().line_segment([egui::pos2(r.left() + 4.0, y), egui::pos2(r.right(), y)], Stroke::new(1.0_f32, t.bevel_lo));
                    ui.painter().line_segment([egui::pos2(r.left() + 4.0, y + 1.0), egui::pos2(r.right(), y + 1.0)], Stroke::new(1.0_f32, t.bevel_hi));
                });
                ui.add_space(2.0);
            }
            body(ui)
        });
    bevel(ui.painter(), resp.response.rect.shrink(1.0), false);
    resp.inner
}

/// An LCD readout centred on `center`: black glass, glowing VT323 text.
pub fn lcd_readout(painter: &egui::Painter, center: egui::Pos2, text: &str, size: f32, bright: bool) {
    let t = tokens();
    let ink = if bright { Color32::from_rgb(0xc8, 0xff, 0xd4) } else { t.lcd_ink };
    let g = painter.layout_no_wrap(text.to_string(), lcd_font(painter.ctx(), size), ink);
    let w = (g.size().x + 10.0).max(52.0);
    let rect = egui::Rect::from_center_size(center, egui::vec2(w, size + 1.0));
    painter.rect_filled(rect, 2, t.lcd);
    bevel(painter, rect, true);
    // Glow: the same text, wider and faint, under the crisp one.
    let pos = egui::pos2(center.x - g.size().x / 2.0, center.y - g.size().y / 2.0);
    painter.text(pos + egui::vec2(0.0, 0.5), egui::Align2::LEFT_TOP, text, lcd_font(painter.ctx(), size), ink.gamma_multiply(0.25));
    painter.galley(pos, g, ink);
}

/// LCD text without the glass (on an LCD frame already).
pub fn lcd_text(painter: &egui::Painter, pos: egui::Pos2, align: egui::Align2, text: &str, size: f32) {
    painter.text(pos, align, text, lcd_font(painter.ctx(), size), tokens().lcd_ink);
}

/// Vertical segmented LED meter, `level` 0..1: ok / warn / hot zones on LCD
/// glass, never the accent, so red means "too loud" everywhere.
pub fn meter_v(ui: &mut egui::Ui, level: f32, height: f32) -> egui::Response {
    let t = tokens();
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(10.0, height), egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 2, t.lcd);
    bevel(p, rect, true);
    let lv = level.clamp(0.0, 1.0);
    let seg = 4.0;
    let n = ((rect.height() - 2.0) / seg).floor() as usize;
    for k in 0..n {
        let f = (k as f32 + 0.5) / n as f32;
        let c = if f < 0.6 { t.ok } else if f < 0.85 { t.warn } else { t.hot };
        let y1 = rect.bottom() - 1.0 - k as f32 * seg;
        let r = egui::Rect::from_x_y_ranges(rect.left() + 2.0..=rect.right() - 2.0, y1 - seg + 1.0..=y1);
        p.rect_filled(r, 0, if f <= lv { c } else { c.gamma_multiply(0.12) });
    }
    resp
}

/// Gain-reduction meter: segments light from the top down.
pub fn meter_gr(ui: &mut egui::Ui, amount: f32, height: f32) -> egui::Response {
    let t = tokens();
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(10.0, height), egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 2, t.lcd);
    bevel(p, rect, true);
    let a = amount.clamp(0.0, 1.0);
    let seg = 4.0;
    let n = ((rect.height() - 2.0) / seg).floor() as usize;
    for k in 0..n {
        let f = (k as f32 + 0.5) / n as f32;
        let y0 = rect.top() + 1.0 + k as f32 * seg;
        let r = egui::Rect::from_x_y_ranges(rect.left() + 2.0..=rect.right() - 2.0, y0..=y0 + seg - 1.0);
        p.rect_filled(r, 0, if f <= a { t.lcd_ink } else { t.lcd_dim });
    }
    resp
}

/// LCD glass for a curve, spectrum or scope, with a faint grid. Returns the
/// inner rect to draw into.
pub fn lcd_frame(ui: &mut egui::Ui, height: f32) -> egui::Rect {
    let t = tokens();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), height), egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 3, t.lcd);
    let inner = rect.shrink(2.0);
    for k in 1..4 {
        let y = inner.top() + inner.height() * k as f32 / 4.0;
        p.line_segment([egui::pos2(inner.left(), y), egui::pos2(inner.right(), y)], Stroke::new(1.0_f32, t.lcd_dim));
    }
    for k in 1..8 {
        let x = inner.left() + inner.width() * k as f32 / 8.0;
        p.line_segment([egui::pos2(x, inner.top()), egui::pos2(x, inner.bottom())], Stroke::new(1.0_f32, t.lcd_dim.gamma_multiply(0.6)));
    }
    bevel(p, rect, true);
    inner
}

/// Old name of [`lcd_frame`].
pub fn viz_frame(ui: &mut egui::Ui, height: f32) -> egui::Rect {
    lcd_frame(ui, height)
}

// ---------------------------------------------------------------------------
// Legacy colour names — the old phosphor consts, now theme-aware.
// ---------------------------------------------------------------------------

/// Theme-aware versions of the `GREEN*` / `*_BG` consts. The consts are the
/// dark palette (the base); these follow the daylight theme too.
pub mod legacy {
    use super::*;
    pub fn bg() -> Color32 { tokens().bg }
    pub fn panel_bg() -> Color32 { tokens().surface }
    pub fn track_bg() -> Color32 { tokens().track }
    pub fn green_bright() -> Color32 { tokens().text }
    pub fn green() -> Color32 { tokens().text2 }
    pub fn green_dim() -> Color32 { tokens().text3 }
    pub fn green_faint() -> Color32 { tokens().border_hi }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HZ: ParamDef = ParamDef { id: 0, name: b"Cutoff", min: 20.0, max: 20000.0, default: 1000.0, unit: "Hz" };
    const DB: ParamDef = ParamDef { id: 1, name: b"Gain", min: -12.0, max: 12.0, default: 0.0, unit: "dB" };

    #[test]
    fn log_hz_round_trips_and_centres_on_the_geometric_mean() {
        for v in [20.0, 100.0, 1000.0, 15000.0, 20000.0] {
            let back = from_norm(&HZ, to_norm(&HZ, v));
            assert!((back - v).abs() / v < 1e-4, "{v} -> {back}");
        }
        let mid = from_norm(&HZ, 0.5);
        assert!((mid - 632.45).abs() < 0.5, "{mid}");
        assert!((to_norm(&DB, 0.0) - 0.5).abs() < 1e-6, "linear dB");
    }

    #[test]
    fn values_read_like_a_mixer() {
        assert_eq!(format_value(&HZ, 1250.0), "1.25 kHz");
        assert_eq!(format_value(&HZ, 90.0), "90 Hz");
        assert_eq!(format_value(&DB, -4.56), "-4.56 dB");
        let ms = ParamDef { id: 2, name: b"Release", min: 1.0, max: 2000.0, default: 100.0, unit: "ms" };
        assert_eq!(format_value(&ms, 1500.0), "1.50 s");
        let unit01 = ParamDef { id: 3, name: b"Mix", min: 0.0, max: 1.0, default: 1.0, unit: "" };
        assert_eq!(format_value(&unit01, 0.22), "22%");
    }

    #[test]
    fn families_from_titles() {
        assert_eq!(Family::of("SuperDuper Reverb"), Family::Space);
        assert_eq!(Family::of("SuperDuper Compressor"), Family::Dynamics);
        assert_eq!(Family::of("SuperDuper EQ"), Family::Tone);
        assert_eq!(Family::of("SuperDuper LinEQ"), Family::Tone);
        assert_eq!(Family::of("SuperDuper Pad"), Family::Instrument);
        assert_eq!(Family::of("SuperDuper Tune"), Family::Voice);
    }
}
