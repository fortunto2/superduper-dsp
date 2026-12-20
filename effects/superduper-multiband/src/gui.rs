//! GUI for SuperDuper Multiband.
//!
//! Top to bottom: top bar (preset, bypass, mix strip) → spectrum with the
//! bands, their live gain reduction and draggable crossovers
//! (`gui_spectrum`) → band tabs with Solo / Bypass → the selected band's
//! dynamics → the bus key → global (band count, crossovers, mix, output).

use std::sync::atomic::Ordering;

use baseview::{Size, WindowHandle, WindowOpenOptions, WindowScalePolicy};
use egui_baseview::{EguiWindow, GraphicsConfig};
use raw_window_handle::HasRawWindowHandle;
use superduper_synth_core::gui as core_gui;
use superduper_synth_core::ui_kit::{card, Ctl};

use crate::dsp::{band_range, MAX_BANDS};
use crate::presets::PRESETS;
use crate::{
    bp, settings_from, SharedParams, F_ATTACK, F_BYPASS, F_KEY, F_KNEE, F_MAKEUP, F_RANGE, F_RATIO,
    F_RELEASE, F_SOLO, F_THRESHOLD, P_BANDS, P_MIX, P_OUTPUT, P_XOVER, PARAMS,
};

pub const DEFAULT_WIDTH: u32 = 780;
pub const DEFAULT_HEIGHT: u32 = 800; // fits a 13-14" MacBook screen; more scrolls
pub const MIN_WIDTH: u32 = 560;
pub const MIN_HEIGHT: u32 = 420;
pub const MAX_WIDTH: u32 = 1800;
pub const MAX_HEIGHT: u32 = 1400;

pub type ResizeBridge = core_gui::ResizeBridge;
pub fn new_resize_bridge() -> ResizeBridge { core_gui::new_resize_bridge(DEFAULT_WIDTH, DEFAULT_HEIGHT) }

/// One colour per band, shared by the spectrum overlay and the tabs.
pub const BAND_COLORS: [egui::Color32; MAX_BANDS] = [
    egui::Color32::from_rgb(240, 178, 92),  // amber
    egui::Color32::from_rgb(96, 200, 230),  // cyan
    egui::Color32::from_rgb(240, 96, 210),  // magenta
    egui::Color32::from_rgb(150, 230, 110), // lime
];

pub(crate) struct GuiState {
    pub shared: SharedParams,
    resize: ResizeBridge,
    applied_size: (u32, u32),
    selected_preset: Option<usize>,
    preset_names: Vec<&'static str>,
    bar: Option<superduper_synth_core::preset_bar::PresetBar>,
    pub selected_band: usize,
    /// Crossover being dragged on the spectrum, if any.
    pub drag: Option<usize>,
}

pub fn open_window<P: HasRawWindowHandle>(parent: &P, shared: SharedParams, resize: ResizeBridge) -> WindowHandle {
    let (w, h) = core_gui::read_bridge(&resize);
    let settings = WindowOpenOptions {
        title: "SuperDuper Multiband".to_string(),
        size: Size::new(w as f64, h as f64),
        scale: WindowScalePolicy::SystemScaleFactor,
        gl_config: Some(Default::default()),
    };
    let preset = (shared.active_preset.load(Ordering::Relaxed) as usize).min(PRESETS.len().saturating_sub(1));
    let state = GuiState {
        shared,
        resize,
        applied_size: (w, h),
        selected_preset: Some(preset),
        bar: None,
        preset_names: PRESETS.iter().map(|p| p.name).collect(),
        selected_band: 0,
        drag: None,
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

/// Store a param from the GUI the way the host must hear it: value, dirty,
/// and a begin/end gesture pulse.
pub(crate) fn set_param(sh: &crate::SharedParamsInner, i: usize, v: f32) {
    sh.params[i].store(v, Ordering::Relaxed);
    sh.dirty_params[i].store(true, Ordering::Relaxed);
}

fn pulse_gesture(sh: &crate::SharedParamsInner, i: usize) {
    sh.gesture_begin[i].store(true, Ordering::Relaxed);
    sh.gesture_end[i].store(true, Ordering::Relaxed);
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
            selected_band: 0,
            drag: None,
        })
    }
    pub fn size() -> (u32, u32) { (DEFAULT_WIDTH, DEFAULT_HEIGHT) }
    pub fn style(ctx: &egui::Context) { core_gui::install_default_style(ctx) }
    pub fn draw(&mut self, ctx: &egui::Context) { draw(ctx, &mut self.0) }
}

fn draw(ctx: &egui::Context, state: &mut GuiState) {
    egui::CentralPanel::default().show(ctx, |ui| {
        if let Some(i) = superduper_synth_core::preset_bar::header_compat(ui, Some(&state.shared.scope), "SuperDuper Multiband", env!("SDSP_BUILD_NUM"), &mut state.bar, &state.preset_names, &mut state.selected_preset, superduper_synth_core::preset_bar::PresetIo { params: &state.shared.params, defs: PARAMS, dirty: &state.shared.dirty_params, ab: &state.shared.ab_snapshot, bypass: &state.shared.bypass, ignore: &[] }) {
            if let Some(p) = PRESETS.get(i) {
                crate::presets::apply(&state.shared, p);
                state.shared.active_preset.store(i as u32, Ordering::Relaxed);
            }
        }

        egui::ScrollArea::vertical().show(ui, |ui| {
            crate::gui_spectrum::draw(ui, state);
            ui.add_space(4.0);
            band_tabs(ui, state);
            ui.add_space(2.0);

            let sh = &state.shared;
            let ctl = Ctl::new(&sh.params, PARAMS, &sh.dirty_params, &sh.gesture_begin, &sh.gesture_end);
            band_section(ui, &ctl, state.selected_band);
            card(ui, "Key (bus track — one per instance)", |ui| {
                superduper_synth_core::mix_view::key_picker(ui, &state.shared.scope);
                ui.label(
                    egui::RichText::new("Each band hears the key only in its own range. B<n> Key: 0 % = own signal, 100 % = the key alone.")
                        .color(core_gui::GREEN_DIM)
                        .small(),
                );
            });
            global_section(ui, sh, &ctl);
            help(ui);
        });
    });
}

fn band_tabs(ui: &mut egui::Ui, state: &mut GuiState) {
    let sh = &state.shared;
    let s = settings_from(&sh.params);
    if state.selected_band >= s.bands { state.selected_band = s.bands - 1; }
    ui.horizontal_wrapped(|ui| {
        for b in 0..s.bands {
            let gr = sh.meters.gr_db[b].load(Ordering::Relaxed);
            let (lo, hi) = band_range(s.bands, &s.xover_hz, b);
            let text = egui::RichText::new(format!("B{} {}–{}  {:+.1} dB", b + 1, hz(lo), hz(hi), gr))
                .color(BAND_COLORS[b])
                .monospace();
            if ui.selectable_label(state.selected_band == b, text).clicked() { state.selected_band = b; }
        }
    });
    let b = state.selected_band;
    ui.horizontal(|ui| {
        for (field, label) in [(F_SOLO, "solo"), (F_BYPASS, "bypass")] {
            let i = bp(b, field);
            let on = sh.params[i].load(Ordering::Relaxed) >= 0.5;
            let txt = format!("[{}] B{} {label}", if on { "X" } else { " " }, b + 1);
            if ui.selectable_label(on, egui::RichText::new(txt).color(core_gui::GREEN).monospace()).clicked() {
                set_param(sh, i, if on { 0.0 } else { 1.0 });
                pulse_gesture(sh, i);
            }
        }
    });
}

fn band_section(ui: &mut egui::Ui, ctl: &Ctl<'_>, b: usize) {
    card(ui, &format!("Band {}", b + 1), |ui| {
        let fields = [F_THRESHOLD, F_RATIO, F_KNEE, F_ATTACK, F_RELEASE, F_RANGE, F_MAKEUP];
        ctl.knobs_lead(ui, 2, &fields.map(|f| bp(b, f)));
        ctl.slider(ui, bp(b, F_KEY));
    });
}

fn global_section(ui: &mut egui::Ui, sh: &crate::SharedParamsInner, ctl: &Ctl<'_>) {
    card(ui, "Global", |ui| {
        ui.horizontal(|ui| {
            ui.add_sized([120.0, 18.0], egui::Label::new(egui::RichText::new("Bands").color(core_gui::GREEN).monospace()));
            let cur = sh.params[P_BANDS].load(Ordering::Relaxed).round() as usize;
            for n in 2..=MAX_BANDS {
                let txt = format!("{}{n}", if cur == n { "●" } else { "○" });
                if ui.selectable_label(cur == n, egui::RichText::new(txt).color(core_gui::GREEN).monospace()).clicked() {
                    set_param(sh, P_BANDS, n as f32);
                    pulse_gesture(sh, P_BANDS);
                }
            }
        });
        let bands = sh.params[P_BANDS].load(Ordering::Relaxed).round() as usize;
        // Ctl uses the logarithmic scale for these 20 Hz–20 kHz controls.
        let crossovers = bands.saturating_sub(1).min(P_XOVER.len());
        ui.horizontal_wrapped(|ui| {
            for &i in P_XOVER[..crossovers].iter().chain(&[P_MIX, P_OUTPUT]) {
                ctl.knob(ui, i);
            }
        });
    });
}

pub(crate) fn hz(f: f32) -> String {
    if f >= 1000.0 { format!("{:.1}k", f / 1000.0) } else { format!("{f:.0}") }
}

fn help(ui: &mut egui::Ui) {
    core_gui::help_block(
        ui,
        "mb_help",
        &[
            (
                "Dynamic phase",
                "The audio never passes through the crossovers. Band gains are applied as \
                 shelves at the crossover points, and a shelf with nothing to do is skipped — \
                 so with no band compressing the output is the input, bit for bit. A band \
                 that compresses adds an analog-style phase shift, only while it works.",
            ),
            (
                "Bands",
                "Detection uses Linkwitz-Riley 24 dB/oct crossovers, so each band reacts to \
                 what is really in it. Drag the vertical lines on the spectrum to move the \
                 crossovers; click a band to edit it. Solo listens to a band through the \
                 crossover.",
            ),
            (
                "Bus key",
                "Pick another track on the SuperDuper bus. Its level inside each band's \
                 range is what that band's Key amount listens to: the 250 Hz–4 kHz band \
                 ducks under the vocal's body while the lows keep compressing the bass. \
                 Key levels are band RMS on the bus scale, −50 dB is 'loud'.",
            ),
            (
                "Ratio below 1:1",
                "Upward expansion: the band gets louder above threshold, capped by Range \
                 (or +12 dB when Range is 0).",
            ),
        ],
    );
}
