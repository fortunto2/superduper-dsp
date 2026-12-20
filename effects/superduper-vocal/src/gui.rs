use baseview::{Size, WindowHandle, WindowOpenOptions, WindowScalePolicy};
use egui_baseview::{EguiWindow, GraphicsConfig};
use raw_window_handle::HasRawWindowHandle;
use std::sync::atomic::Ordering;
use superduper_synth_core::gui as core_gui;
use superduper_synth_core::ui_kit::{card, Ctl};

use crate::presets::PRESETS;
use crate::{
    PARAMS, P_CLK_AMT, P_CLK_FLOOR, P_CLK_SENS, P_ESS_AMT, P_ESS_FREQ, P_ESS_LISTEN, P_ESS_RANGE,
    P_ESS_THR, P_ESS_TRACK, P_EXT_KEY, P_HUM_FREQ, P_HUM_ON, P_HUM_STR, P_LO_AMT, P_LO_FREQ,
    P_LO_THR, P_MIX, P_OUTPUT, P_PLOS_AMT, P_PLOS_FREQ, P_PLOS_ON, P_PLOS_THR, P_RIDER, P_RIDER_MAX,
    P_RIDER_TARGET, P_SUB_MODE,
    SharedParams,
};

pub const DEFAULT_WIDTH: u32 = 840;
pub const DEFAULT_HEIGHT: u32 = 800; // fits a 13-14" MacBook screen; more scrolls
pub const MIN_WIDTH: u32 = 420;
pub const MIN_HEIGHT: u32 = 400;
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
        title: "SuperDuper Vocal".to_string(),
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
        if let Some(i) = superduper_synth_core::preset_bar::header_compat(ui, Some(&state.shared.scope), "SuperDuper Vocal", env!("SDSP_BUILD_NUM"), &mut state.bar, &state.preset_names, &mut state.selected_preset, superduper_synth_core::preset_bar::PresetIo { params: &state.shared.params, defs: PARAMS, dirty: &state.shared.dirty_params, ab: &state.shared.ab_snapshot, bypass: &state.shared.bypass, ignore: &[] }) {
            if let Some(preset) = PRESETS.get(i) {
                crate::presets::apply(&state.shared, preset);
                state.shared.active_preset.store(i as u32, std::sync::atomic::Ordering::Relaxed);
            }
        }

        let (sdsp_scope_rect, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), 80.0),
            egui::Sense::hover(),
        );
        core_gui::draw_spectrum_strip(ui, &state.shared.scope, sdsp_scope_rect, 48_000.0);

        // Read all band-frequency params once.
        let ess_gr_now = state.shared.ess_gr_db.load(Ordering::Relaxed);
        let tracked = state.shared.tracked_freq_hz.load(Ordering::Relaxed);
        let ess_range = state.shared.params[P_ESS_RANGE].load(Ordering::Relaxed);
        let lo_freq = state.shared.params[P_LO_FREQ].load(Ordering::Relaxed);
        let lo_amt = state.shared.params[P_LO_AMT].load(Ordering::Relaxed);
        let plos_on = state.shared.params[P_PLOS_ON].load(Ordering::Relaxed) >= 0.5;
        let plos_freq = state.shared.params[P_PLOS_FREQ].load(Ordering::Relaxed);
        let hum_on = state.shared.params[P_HUM_ON].load(Ordering::Relaxed) >= 0.5;
        let hum_freq = state.shared.params[P_HUM_FREQ].load(Ordering::Relaxed);

        // Colours — same hue family as the rest of the UI but distinct.
        let col_ess   = egui::Color32::from_rgb( 80, 230, 120);  // green   — sibilance cut
        let col_lo    = egui::Color32::from_rgb(120, 200, 230);  // cyan    — body cut
        let col_plos  = egui::Color32::from_rgb(230, 100,  90);  // red     — plosive HPF
        let col_hum   = egui::Color32::from_rgb(200, 130, 230);  // violet  — hum + harmonics

        // 1) Ess Range — translucent band ± range around the tracked freq.
        //    `Ess Range` is 0..1; map to ± 1.5 octaves max so the user
        //    can see exactly which slice of the spectrum the peak-EQ
        //    cuts when sibilance crosses the threshold.
        let span_oct = 1.5 * ess_range.max(0.05);
        let f_lo = (tracked / 2f32.powf(span_oct)).max(20.0);
        let f_hi = (tracked * 2f32.powf(span_oct)).min(20_000.0);
        let band_fill = egui::Color32::from_rgba_unmultiplied(
            col_ess.r(), col_ess.g(), col_ess.b(), 24,
        );
        core_gui::draw_spectrum_band_overlay(ui, sdsp_scope_rect, f_lo, f_hi, band_fill);

        // 2) Plosive HPF — cuts everything below `plos_freq`. Tint that zone.
        if plos_on {
            let plos_fill = egui::Color32::from_rgba_unmultiplied(
                col_plos.r(), col_plos.g(), col_plos.b(), 22,
            );
            core_gui::draw_spectrum_band_overlay(ui, sdsp_scope_rect, 20.0, plos_freq, plos_fill);
            core_gui::draw_spectrum_marker_colored(ui, sdsp_scope_rect, "Plos", plos_freq, 0.0, col_plos, false);
        }

        // 3) Hum fundamental + 5 harmonics.
        if hum_on {
            for h in 1..=6u32 {
                let f = hum_freq * h as f32;
                if f > 20_000.0 { break; }
                let label = if h == 1 { "Hum" } else { "" };
                core_gui::draw_spectrum_marker_colored(ui, sdsp_scope_rect, label, f, 0.0, col_hum, false);
            }
        }

        // 4) Lo band — peaking EQ centre. Show only when actually engaged.
        if lo_amt > 0.05 {
            core_gui::draw_spectrum_marker_colored(ui, sdsp_scope_rect, "Lo", lo_freq, -lo_amt, col_lo, true);
        }

        // 5) Ess tracker — always on top, with live GR readout.
        core_gui::draw_spectrum_marker_colored(ui, sdsp_scope_rect, "Ess", tracked, ess_gr_now, col_ess, true);

        let sh = &state.shared;
        let ctl = Ctl::new(&sh.params, PARAMS, &sh.dirty_params, &sh.gesture_begin, &sh.gesture_end);
        // Stage meters: two GR bars side by side.
        let ess_gr = state.shared.ess_gr_db.load(Ordering::Relaxed);
        let click_gr = state.shared.click_gr_db.load(Ordering::Relaxed);
        ui.horizontal_wrapped(|ui| {
            ui.label(
                egui::RichText::new(format!("ess GR {ess_gr:>5.1} dB"))
                    .color(core_gui::GREEN_BRIGHT)
                    .monospace(),
            );
            ui.add_space(16.0);
            ui.label(
                egui::RichText::new(format!("clk GR {click_gr:>5.1} dB"))
                    .color(core_gui::GREEN_BRIGHT)
                    .monospace(),
            );
            ui.add_space(20.0);
            // Listen as a top-level LED toggle — most-used during tuning.
            ctl.toggle(ui, P_ESS_LISTEN);
            ui.add_space(12.0);
            ctl.toggle(ui, P_SUB_MODE);
        });
        let sub_mode = state.shared.params[P_SUB_MODE].load(Ordering::Relaxed) >= 0.5;
        if sub_mode {
            ui.label(
                egui::RichText::new(
                    "SUB MODE: only the de-esser core runs. Plosive / Hum / De-Click / Lo are bypassed — \
                     use as the 2nd band when chained under a full Vocal instance.",
                )
                .color(core_gui::GREEN_DIM)
                .monospace()
                .small(),
            );
        }
        ui.add_space(4.0);

        egui::ScrollArea::vertical().show(ui, |ui| {
            superduper_synth_core::ui_kit::card_columns(ui, 375.0, |ui| {
                card(ui, "De-Esser", |ui| {
                    ctl.knobs_lead(ui, 1, &[P_ESS_THR, P_ESS_FREQ, P_ESS_AMT, P_ESS_RANGE]);
                    ctl.toggle(ui, P_ESS_TRACK);
                    let track_on = state.shared.params[P_ESS_TRACK].load(std::sync::atomic::Ordering::Relaxed) >= 0.5;
                    let listen_on = state.shared.params[P_ESS_LISTEN].load(std::sync::atomic::Ordering::Relaxed) >= 0.5;
                    let hint = match (track_on, listen_on) {
                        (true, true)   => "TRACK: cut follows the loudest sibilance band. LISTEN: monitoring removed signal.",
                        (true, false)  => "TRACK: HPF cutoff steers between 4.5-9 kHz based on energy ratio.",
                        (false, true)  => "LISTEN: output = sibilance × gain reduction only. Tune Thr & Amt by ear.",
                        (false, false) => "",
                    };
                    if !hint.is_empty() {
                        ui.label(egui::RichText::new(hint).color(core_gui::GREEN_DIM).monospace().small());
                    }
                });
                card(ui, "Low Band (plosives)", |ui| ctl.knobs(ui, &[P_LO_THR, P_LO_FREQ, P_LO_AMT]));
                card(ui, "Sidechain", |ui| {
                    ctl.toggle(ui, P_EXT_KEY);
                });
                card(ui, "Plosive Killer (sub <250 Hz)", |ui| {
                    ctl.toggle(ui, P_PLOS_ON);
                    ctl.knobs(ui, &[P_PLOS_THR, P_PLOS_AMT, P_PLOS_FREQ]);
                });
            }, |ui| {
                card(ui, "Hum Remover (50/60 Hz + 5 harmonics)", |ui| {
                    ctl.toggle(ui, P_HUM_ON);
                    ctl.knobs(ui, &[P_HUM_FREQ, P_HUM_STR]);
                });
                card(ui, "De-Clicker", |ui| ctl.knobs(ui, &[P_CLK_SENS, P_CLK_AMT, P_CLK_FLOOR]));
                card(ui, "Output", |ui| ctl.knobs(ui, &[P_OUTPUT, P_MIX]));
                rider_section(ui, state, &ctl);
            });
            core_gui::help_block(
                ui,
                "vocal_help",
                &[
                    (
                        "Workflow",
                        "1. Engage `Listen` to monitor only the sibilance the de-esser \
                         cuts. 2. Set Ess Freq to the centre of the harshness (4-9 kHz). \
                         3. Lower Ess Thr until the GR meter ducks 4-8 dB on loud `s`. \
                         4. Turn Listen off — the cut is in place. Ess Range narrows the \
                         peaking-EQ Q (1.0 = wide, 0.3 = surgical).",
                    ),
                    (
                        "Ess Track",
                        "Frequency-tracking mode (Sibalance-style). Sets Ess Freq to \
                         follow the loudest sub-band between 4.5 kHz (\"s\") and 9 kHz \
                         (\"sh\") in real time. Use for material where sibilance moves \
                         around. The green pointer on the spectrum shows where the cut \
                         is right now.",
                    ),
                    (
                        "Sub Mode",
                        "When ON, only the de-esser core runs — Plosive Killer, Hum \
                         Remover, De-Click and Lo body cut are bypassed. Use as the 2nd \
                         instance in a 2-band chain (Sib 1 / Sib 2 presets) so the shared \
                         cleanup stages don't run twice.",
                    ),
                    (
                        "Spectrum markers",
                        "Green = de-esser cut (tracked freq + Range band). Cyan = Lo \
                         body cut. Red = Plosive HPF zone. Violet = Hum fundamental + 5 \
                         harmonics. Markers only appear when the corresponding stage is \
                         engaged.",
                    ),
                    (
                        "Ext Key",
                        "When ON, the de-esser detector listens to the sidechain input \
                         (port 2). Route a comp-side trigger track via REAPER's pin \
                         connector. Off = self-keyed off the dry signal.",
                    ),
                ],
            );
        });
    });
}

/// The rider section: key picker, Rider / Target / Max, live ride gain.
fn rider_section(ui: &mut egui::Ui, state: &GuiState, ctl: &Ctl<'_>) {
    // Rider: hold the vocal Target dB over the key (the backing). The
    // picker lists ordinary tracks; the master is keyed through the
    // bus mailbox: plugin_set(track, "Vocal", "key", {track: "Master"}).
    card(ui, "Rider (hold the vocal over the key)", |ui| {
        superduper_synth_core::mix_view::key_picker(ui, &state.shared.scope);
        ctl.knobs(ui, &[P_RIDER, P_RIDER_TARGET, P_RIDER_MAX]);
        let g = state.shared.rider_gain_db.load(std::sync::atomic::Ordering::Relaxed);
        ui.label(egui::RichText::new(format!("ride {g:+.1} dB · key = instrumental bus, or Master (agent: key doc)")).color(core_gui::GREEN_DIM).monospace().small());
    });
}
