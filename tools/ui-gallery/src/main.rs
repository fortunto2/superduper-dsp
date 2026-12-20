//! Render the shared plugin UI to PNG, without a DAW:
//!
//!     cd tools/ui-gallery && cargo run --release -- [out_dir]
//!
//! Writes `gallery-dark.png` and `gallery-light.png`: header + preset bar,
//! Winamp analyzer, phosphor scope, decay waterfall, GR history, knobs,
//! switches, chips, sliders, segmented meters — every piece of
//! `synth_core::{ui_kit, preset_bar, displays}` on a fake parameter table,
//! fed a synthetic signal for 90 frames so peaks, trails and history fill.
//!
//!     cargo run --release -- film <plugin> <recipe.toml> <rendered.wav> <out_dir> [fps] [dry.wav] [--key key.wav]
//!
//! renders a plugin's own window at work, frame by frame (`film.rs`).
//!
//!     cargo run --release -- shots <out_dir> [plugin...]
//!
//! writes a dark README screenshot for each requested slug (default: all).

mod film;
mod shots;

use std::sync::atomic::AtomicBool;

use atomic_float::AtomicF32;
use egui_kittest::Harness;
use superduper_dsp_sdk::clap_helpers::ParamDef;
use superduper_synth_core::displays::{History, Waterfall};
use superduper_synth_core::gui::{AbSnapshot, LiveScope};
use superduper_synth_core::preset_bar::{preset_header, PresetBar, PresetIo};
use superduper_synth_core::ui_kit::{self, Ctl, Theme};

static PARAMS: &[ParamDef] = &[
    ParamDef { id: 0, name: b"Size", min: 0.0, max: 1.5, default: 0.6, unit: "" },
    ParamDef { id: 1, name: b"Decay", min: 0.2, max: 12.0, default: 3.2, unit: "s" },
    ParamDef { id: 2, name: b"Damp", min: 0.0, max: 1.0, default: 0.3, unit: "" },
    ParamDef { id: 3, name: b"Pre-delay", min: 0.0, max: 250.0, default: 25.0, unit: "ms" },
    ParamDef { id: 4, name: b"Low Cut", min: 20.0, max: 2000.0, default: 120.0, unit: "Hz" },
    ParamDef { id: 5, name: b"Tone", min: -12.0, max: 12.0, default: -2.5, unit: "dB" },
    ParamDef { id: 6, name: b"Width", min: 0.0, max: 1.0, default: 1.0, unit: "" },
    ParamDef { id: 7, name: b"Mix", min: 0.0, max: 1.0, default: 0.22, unit: "" },
    ParamDef { id: 8, name: b"Freeze", min: 0.0, max: 1.0, default: 0.0, unit: "" },
    ParamDef { id: 9, name: b"Mode", min: 0.0, max: 2.0, default: 0.0, unit: "" },
    ParamDef { id: 10, name: b"Key Range", min: -24.0, max: 0.0, default: -9.0, unit: "dB" },
];

struct State {
    params: Vec<AtomicF32>,
    dirty: Vec<AtomicBool>,
    begin: Vec<AtomicBool>,
    end: Vec<AtomicBool>,
    ab: AbSnapshot,
    bypass: AtomicBool,
    scope: LiveScope,
    bar: PresetBar,
    gr: History,
    wf: Waterfall,
    phase: f32,
    frame: u32,
}

fn feed(st: &mut State) {
    // Kick on the beat + a chord + hats, 1/60 s of it per frame.
    let sr = 48_000.0_f32;
    for _ in 0..800 {
        st.phase += 1.0 / sr;
        let t = st.phase;
        st.scope.push(demo_sample(t));
    }
}

fn demo_sample(t: f32) -> f32 {
    let beat = (t * 2.0).fract();
    let kick = (-beat * 9.0).exp() * (std::f32::consts::TAU * (55.0 + 90.0 * (-beat * 30.0).exp()) * t).sin();
    let chord: f32 = [220.0_f32, 277.2, 329.6].iter().map(|f| (std::f32::consts::TAU * f * t).sin()).sum::<f32>() * 0.12;
    let hat = ((t * 9137.0).sin() * 43758.5).fract() * 2.0 - 1.0;
    let hat = hat * (-((t * 4.0).fract()) * 20.0).exp() * 0.15;
    0.6 * kick + chord + hat
}

fn draw(ui: &mut egui::Ui, st: &mut State) {
    feed(st);
    st.frame += 1;
    egui::Frame::new().fill(ui_kit::tokens().bg).inner_margin(10).show(ui, |ui| {
        let io = PresetIo { params: &st.params, defs: PARAMS, dirty: &st.dirty, ab: &st.ab, bypass: &st.bypass, ignore: &[] };
        let _ = preset_header(ui, Some(&st.scope), "SuperDuper Reverb", "01492", &mut st.bar, io);
        let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 70.0), egui::Sense::hover());
        superduper_synth_core::gui::draw_spectrum_strip(ui, &st.scope, r, 48_000.0);
        ui.add_space(6.0);
        st.wf.feed(ui, &st.scope, 48_000.0, 0.05);
        st.wf.draw(ui, 110.0, superduper_synth_core::ui_kit::Family::Space.tint(), "DECAY WATERFALL");
        ui.add_space(6.0);
        let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 70.0), egui::Sense::hover());
        superduper_synth_core::gui::draw_scope(ui, &st.scope, r, 512);
        ui.add_space(6.0);

        let ctl = Ctl::new(&st.params, PARAMS, &st.dirty, &st.begin, &st.end).with_display(|i, v| {
            (i == 9).then(|| ["Plate", "Hall", "Room"].get(v.round() as usize).unwrap_or(&"?").to_string())
        });
        ui_kit::card(ui, "Space", |ui| {
            ctl.knobs_lead(ui, 2, &[1, 7, 0, 2, 3]);
            ui.horizontal(|ui| {
                ctl.toggle(ui, 8);
                ui.add_space(12.0);
                ctl.chips(ui, 9, &["Plate", "Hall", "Room"]);
            });
        });
        ui.columns(2, |c| {
            ui_kit::card(&mut c[0], "Tone", |ui| ctl.knobs(ui, &[4, 5, 6]));
            ui_kit::card(&mut c[1], "Key duck", |ui| {
                ctl.slider(ui, 10);
                ui.horizontal(|ui| {
                    let t = st.phase;
                    let beat = (t * 2.0).fract();
                    ui_kit::meter_v(ui, 0.55 + 0.35 * (-beat * 4.0).exp(), 64.0);
                    ui_kit::meter_gr(ui, 0.1 + 0.4 * (-beat * 4.0).exp(), 64.0);
                    ui_kit::meter_v(ui, 0.5 + 0.2 * (-beat * 4.0).exp(), 64.0);
                });
            });
        });
        let beat = (st.phase * 2.0).fract();
        let gr = 0.15 + 0.55 * (-beat * 4.0).exp();
        st.gr.push(gr);
        st.gr.draw(ui, 64.0, true, "GAIN REDUCTION", &format!("-{:.1} DB", gr * 12.0));
    });
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(mode @ ("film" | "shots")) = args.first().map(String::as_str) {
        std::env::set_var("HOME", std::env::temp_dir().join("sdsp-ui-gallery"));
        ui_kit::set_theme(Theme::Dark);
        let run = if mode == "shots" { shots::run } else { film::run };
        if let Err(e) = run(&args[1..]) {
            eprintln!("ui-gallery {mode}: {e}");
            std::process::exit(1);
        }
        return;
    }
    let out = std::path::PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| ".".into()));
    std::fs::create_dir_all(&out).expect("out dir");
    // The theme switch persists to ~/.superduper-dsp/ui.json: keep the real one untouched.
    std::env::set_var("HOME", std::env::temp_dir().join("sdsp-ui-gallery"));
    for (theme, name) in [(Theme::Dark, "dark"), (Theme::Light, "light")] {
        ui_kit::set_theme(theme);
        let n = PARAMS.len();
        let state = State {
            params: PARAMS.iter().map(|p| AtomicF32::new(p.default as f32)).collect(),
            dirty: (0..n).map(|_| AtomicBool::new(false)).collect(),
            begin: (0..n).map(|_| AtomicBool::new(false)).collect(),
            end: (0..n).map(|_| AtomicBool::new(false)).collect(),
            ab: AbSnapshot::new(n),
            bypass: AtomicBool::new(false),
            scope: LiveScope::new(8192),
            bar: PresetBar::new("ui-gallery", vec!["Default", "Vocal Plate", "Drum Room", "Ambient Hall"], Some(1)),
            gr: History::new(180),
            wf: Waterfall::new(22),
            phase: 0.0,
            frame: 0,
        };
        let mut h = Harness::builder()
            .with_size(egui::vec2(580.0, 1010.0))
            .with_pixels_per_point(2.0)
            .wgpu()
            .build_ui_state(draw, state);
        // Move a knob so the preset reads "modified".
        h.run_steps(60);
        h.state().params[7].store(0.4, std::sync::atomic::Ordering::Relaxed);
        h.run_steps(30);
        let img = h.render().expect("render");
        let path = out.join(format!("gallery-{name}.png"));
        img.save(&path).expect("save png");
        println!("{}", path.display());
    }
    ui_kit::set_theme(Theme::Dark);
}
