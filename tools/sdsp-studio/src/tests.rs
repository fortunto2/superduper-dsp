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
