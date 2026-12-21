use super::{
    audio::{Deck, Engine},
    session::load,
};
use sdsp_test_kit::alloc;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::Ordering::Relaxed,
};
#[global_allocator]
static ALLOC: alloc::CountingAllocator = alloc::CountingAllocator;
pub(super) fn demo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/agent-daw")
        .canonicalize()
        .unwrap()
}

#[test]
fn restem_and_plain_toml() {
    let dir = std::env::temp_dir().join(format!("studio-{}", std::process::id()));
    fs::create_dir_all(dir.join("stems")).unwrap();
    fs::copy(demo().join("stems/Pulse.wav"), dir.join("stems/kick.wav")).unwrap();
    fs::write(
        dir.join("mix.toml"),
        "[[track]]\ninput='stems/kick.wav'\n[[master]]\nplugin='limiter'",
    )
    .unwrap();
    fs::write(
        dir.join("grid.json"),
        r#"{"bpm":120,"downbeats":[0,2,4,6],"sections":[{"id":"drop","t0":2}]}"#,
    )
    .unwrap();
    let t = load(&dir).unwrap().remove(0);
    assert_eq!(t.grid.position(2.5), (2, 2));
    assert_eq!(t.grid.sections[0].id, "drop");
    assert_eq!(t.session.master, ["limiter"]);
    let d = Deck::new(vec![t]);
    let mix = &d.bank().take.session.mix;
    let mut out = vec![0.; mix.frames() * 2];
    d.playing.store(true, Relaxed);
    let mut engine = Engine::new(d.clone());
    engine.fill(&mut out);
    null(&out, mix);
    d.bank().strips[0].mute.store(true, Relaxed);
    d.playing.store(true, Relaxed);
    engine.fill(&mut out);
    assert!(out.iter().all(|&v| v == 0.));
    fs::remove_dir_all(dir).unwrap();
    let plain = load(&demo().join("takeA/mix.toml")).unwrap();
    assert_eq!(plain.len(), 1);
    assert!(!plain[0].session.stems[2].notes.is_empty());
}

fn null(out: &[f32], reference: &sdsp_chain::Audio) {
    assert_eq!(out.len(), reference.frames() * 2);
    let (mut diff, mut energy) = (0., 0.);
    for (&x, &y) in out.iter().zip(
        reference
            .l
            .iter()
            .zip(&reference.r)
            .flat_map(|(l, r)| [l, r]),
    ) {
        diff += (x - y).powi(2);
        energy += y * y;
    }
    assert!(energy > 0. && diff / energy < 1e-6, "{}", diff / energy);
}
#[test]
fn mix_switch_and_realtime() {
    let d = Deck::new(load(&demo()).unwrap());
    let mut e = Engine::new(d.clone());
    let a = &d.bank().take.session.mix;
    let mut buf = vec![0.; 2 * a.frames()];
    d.playing.store(true, Relaxed);
    alloc::reset();
    alloc::enter_rt();
    for block in buf.chunks_mut(512) {
        e.fill(block)
    }
    alloc::exit_rt();
    alloc::assert_rt_clean("Studio", buf.len() / 512);
    null(&buf, a);
    let doubles = |v: &[f32]| v.iter().copied().map(f64::from).collect::<Vec<_>>();
    let (li, _) = sdsp_chain::check::lufs(&doubles(&a.l), &doubles(&a.r), a.sr);
    assert!(
        (li - d.integrated.load(Relaxed) as f64).abs() < 0.2,
        "{li} vs {}",
        d.integrated.load(Relaxed)
    );
    d.jump(1.);
    d.playing.store(true, Relaxed);
    e.fill(&mut buf[..510]);
    let p = d.pos.load(Relaxed);
    d.select('B').unwrap();
    alloc::enter_rt();
    e.fill(&mut buf[..510]);
    alloc::exit_rt();
    alloc::assert_rt_clean("switch", 1);
    assert_eq!(d.pos.load(Relaxed), p + 255);
    assert_eq!(buf[0], d.bank().take.session.mix.l[p]);
    d.matched.store(true, Relaxed);
    d.jump(0.);
    e.fill(&mut buf);
    assert!((d.integrated.load(Relaxed) - d.banks[0].integrated).abs() < 0.2);
    d.playing.store(true, Relaxed);
    d.looping.store(true, Relaxed);
    d.seek.store(a.frames() - 1, Relaxed);
    e.fill(&mut buf[..6]);
    assert_eq!(d.pos.load(Relaxed), 2);
    d.seek.store(a.frames() - 3, Relaxed);
    e.fill(&mut buf[..6]);
    assert_eq!(d.pos.load(Relaxed), 0);
}

#[test]
fn mute_solo_gain_against_chain() {
    let d = Deck::new(load(&demo().join("takeA/mix.toml")).unwrap());
    let channels = &d.bank().strips;
    channels[0].solo.store(true, Relaxed);
    channels[0].mute.store(true, Relaxed);
    channels[1].solo.store(true, Relaxed);
    channels[1].db.store(-6., Relaxed);
    let file = std::env::temp_dir().join(format!("studio-ref-{}.toml", std::process::id()));
    fs::write(
        &file,
        format!(
            "[[track]]\ninput='{}'\ngain_db=-10",
            demo().join("stems/Glass.wav").display()
        ),
    )
    .unwrap();
    let reference = sdsp_chain::session(&file).unwrap().mix;
    fs::remove_file(file).unwrap();
    let mut out = vec![0.; reference.frames() * 2];
    d.playing.store(true, Relaxed);
    Engine::new(d).fill(&mut out);
    null(&out, &reference);
}

pub(super) fn short_deck() -> std::sync::Arc<Deck> {
    Deck::new(
        [('A', 96000), ('B', 48000)]
            .into_iter()
            .map(|(letter, n)| {
                let audio = sdsp_chain::Audio {
                    sr: 48000.,
                    l: vec![0.25; n],
                    r: vec![-0.25; n],
                };
                super::session::Take {
                    letter,
                    notes: String::new(),
                    grid: Default::default(),
                    session: sdsp_chain::Session {
                        stems: vec![sdsp_chain::Stem {
                            name: "lead".into(),
                            audio,
                            muted: false,
                            notes: vec![],
                            chain: vec![],
                        }],
                        master: vec!["limiter".into()],
                        mix: sdsp_chain::Audio {
                            sr: 48000.,
                            l: vec![0.125; n],
                            r: vec![-0.125; n],
                        },
                    },
                }
            })
            .collect(),
    )
}

#[test]
fn shot_lands_on_at_with_live_meters() {
    let app = super::Studio::new(short_deck(), String::new());
    let shot = |s: &str| {
        super::preview(
            &app,
            &["--at".into(), s.into(), "--take".into(), "B".into()],
            true,
        )
    };
    for s in ["-1", "NaN", "inf", "1.01"] {
        assert!(shot(s).unwrap_err().contains("--at"));
    }
    shot("0.75").unwrap();
    assert_eq!(app.deck.pos.load(Relaxed), 36000);
    assert!(!app.deck.playing.load(Relaxed));
    assert!(app.deck.bank().strips[0].peak.load(Relaxed) > 0.);
    shot("1").unwrap();
    assert_eq!(app.deck.pos.load(Relaxed), 48000);
}

#[test]
fn shorter_take_stops_even_when_looping() {
    let d = short_deck();
    let mut engine = Engine::new(d.clone());
    d.jump(1.5);
    d.playing.store(true, Relaxed);
    d.looping.store(true, Relaxed);
    let mut out = [1.; 8];
    engine.fill(&mut out);
    d.select('B').unwrap();
    engine.fill(&mut out);
    assert_eq!(out, [0.; 8]);
    assert_eq!(d.pos.load(Relaxed), 48000);
    assert!(!d.playing.load(Relaxed));
}

#[test]
fn snapshot_mirrors_engine_master_bypass() {
    let d = short_deck();
    let mut engine = Engine::new(d.clone());
    let strip = &d.bank().strips[0];
    d.playing.store(true, Relaxed);
    // (mute, trim, solo, expected sample, master bypassed): the written balance plays the
    // mastered render (0.125); any edit plays the stems without the master (stem = 0.25).
    for (mute, db, solo, expected, bypassed) in [
        (false, 0., false, 0.125, false),
        (true, 0., false, 0., true),
        (false, 6., false, 0.25 * 10f32.powf(0.3), true),
        (false, 0., true, 0.25, true),
        (false, 0., false, 0.125, false),
    ] {
        strip.mute.store(mute, Relaxed);
        strip.db.store(db, Relaxed);
        strip.solo.store(solo, Relaxed);
        let mut out = [0.; 2];
        engine.fill(&mut out);
        assert_eq!(super::agent::snapshot(&d)["master_bypassed"], bypassed);
        assert!((out[0] - expected).abs() < 1e-6);
    }
}

#[test]
fn session_ranges_and_muted_stem() {
    let file = std::env::temp_dir().join(format!("studio-ranges-{}.toml", std::process::id()));
    let render = |fields: &str| {
        fs::write(
            &file,
            format!(
                "[[track]]\ninput='{}'\n{fields}",
                demo().join("stems/Pulse.wav").display()
            ),
        )
        .unwrap();
        sdsp_chain::session(&file)
    };
    for (input, field) in [
        ("pan=nan", "pan"),
        ("pan=-1.1", "pan"),
        ("gain_db=inf", "gain_db"),
        ("gain_db=13", "gain_db"),
        ("gain_automate=[[nan,0]]", "time"),
        ("gain_automate=[[0,-61]]", "value"),
        ("gain_automate=[[0,nan]]", "value"),
        (
            "[[track.stage]]\nplugin='limiter'\nautomate={Ceiling=[[-1,0]]}",
            "time",
        ),
        (
            "[[master]]\nplugin='limiter'\nautomate={Ceiling=[[0,inf]]}",
            "value",
        ),
    ] {
        let err = render(input).err().unwrap();
        assert!(
            matches!(&err,sdsp_chain::SessionError::Range{field:f,..} if f.contains(field)),
            "{input}: {err}"
        );
    }
    // A hold point past the end of the mix is legal.
    assert!(render("gain_automate=[[0,0],[99,-6]]").is_ok());
    let session = render("mute=true").unwrap();
    assert!(session.stems[0].muted);
    assert!(session.stems[0].audio.l.iter().any(|&s| s != 0.));
    assert!(session.mix.l.iter().all(|&s| s == 0.));
    fs::remove_file(file).unwrap();
}

#[test]
fn grid_rejects_invalid_times() {
    use super::session::{Grid, Section};
    let mut grid: Grid = serde_json::from_str("{}").unwrap();
    grid.beat0 = f64::NAN;
    assert!(grid.prepare(8.).unwrap_err().to_string().contains("beat0"));
    grid.beat0 = 0.;
    for times in [vec![f64::INFINITY], vec![1., 1.], vec![1., 0.]] {
        grid.downbeats = times;
        assert!(grid
            .prepare(8.)
            .unwrap_err()
            .to_string()
            .contains("downbeats"));
    }
    grid.downbeats.clear();
    for t0 in [-1., 9., f64::NAN] {
        grid.sections = vec![Section {
            id: String::new(),
            t0,
        }];
        assert!(grid.prepare(8.).unwrap_err().to_string().contains("t0"));
    }
}

#[test]
fn grid_uses_actual_intervals_and_meter() {
    let mut grid: super::session::Grid =
        serde_json::from_str(r#"{"downbeats":[0,6,9],"beats_per_bar":3}"#).unwrap();
    grid.prepare(12.).unwrap();
    assert_eq!(grid.position(1.5), (1, 1));
    assert_eq!(grid.position(4.), (1, 3));
    assert_eq!(grid.position(7.), (2, 2));
    assert_eq!(grid.position(11.), (3, 3));
    grid.downbeats.clear();
    grid.prepare(12.).unwrap();
    assert_eq!(grid.position(1.5), (2, 1));
}

#[test]
fn device_selects_rate_format_and_channels() {
    use cpal::{SampleFormat::*, SampleRate, SupportedBufferSize, SupportedStreamConfigRange};
    let range = |n, lo, hi, fmt| {
        SupportedStreamConfigRange::new(
            n,
            SampleRate(lo),
            SampleRate(hi),
            SupportedBufferSize::Unknown,
            fmt,
        )
    };
    let select = super::audio::select_config;
    for format in [F32, I16, U16] {
        let ranges = [
            range(1, 48000, 48000, F32),
            range(2, 44100, 44100, F32),
            range(2, 48000, 48000, I32),
            range(6, 44100, 96000, format),
        ];
        let config = select(&ranges, 48000).unwrap();
        assert_eq!(config.channels(), 6);
        assert_eq!(config.sample_format(), format);
        assert_eq!(config.sample_rate().0, 48000);
        let error = select(&ranges, 192000).unwrap_err();
        assert!(error.contains("192000") && error.contains("44100") && error.contains("96000"));
    }
    let d = short_deck();
    d.playing.store(true, Relaxed);
    let mut out = [0u16; 4];
    let mut engine = Engine::new(d.clone());
    engine.write(&mut out, 4);
    assert_eq!(out, [36864, 28672, 32768, 32768]);
    d.bank().strips[0].solo.store(true, Relaxed);
    d.bank().strips[0].db.store(12., Relaxed);
    d.volume.store(12., Relaxed);
    let mut signed = [0i16; 3];
    engine.write(&mut signed, 3);
    assert_eq!(signed, [i16::MAX, i16::MIN, 0]);
}

#[test]
fn studio_fills_canvas_and_shows_transport_state() {
    use super::{egui, Studio, SIZE};
    let app = Studio::new(short_deck(), "Session".into());
    let mut h = egui_kittest::Harness::builder()
        .with_size(SIZE)
        .build_state(|ctx, app: &mut Studio| app.show(ctx), app);
    h.run_steps(3);
    let canvas = egui::Rect::from_min_size(egui::Pos2::ZERO, SIZE);
    assert!(h.output().shapes.iter().any(|s| matches!(&s.shape,
        egui::Shape::Rect(r) if r.rect.contains_rect(canvas) && s.clip_rect.contains_rect(canvas)
            && r.fill == superduper_synth_core::ui_kit::tokens().bg)));
    for (playing, label) in [(false, "PAUSED"), (true, "PLAYING")] {
        assert_eq!(h.state().deck.playing.load(Relaxed), playing);
        assert!(h.output().shapes.iter().any(|s| matches!(&s.shape,
            egui::Shape::Text(t) if t.galley.text().ends_with(label))));
        h.key_press(egui::Key::Space);
        h.run_steps(2);
    }
}
