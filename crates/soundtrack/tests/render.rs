//! Audio integration tests. Build sdsp-chain in release mode or set SDSP_CHAIN,
//! then run `cargo test -p opensoundtrack --test render -- --include-ignored`.
mod common;

use anyhow::Context;
use soundtrack::{arc::Arc, generate, render, style};
use std::path::Path;

fn chorus(st: &style::Style) -> soundtrack::model::Arrangement {
    // One section exercises the instruments without a riser or impact that
    // could mask a silent arrangement.
    let arc = Arc::from_spec(&[("chorus".into(), 1)], 120.0);
    generate::build(&arc, &common::theme_dm(), st, 120.0, common::seeds())
}

fn check_audio(wav: &Path) -> anyhow::Result<()> {
    let mut reader = hound::WavReader::open(wav)?;
    let mut sum = 0.0;
    let mut count = 0;
    for sample in reader.samples::<f32>() {
        sum += f64::from(sample?).powi(2);
        count += 1;
    }
    let rms = (sum / f64::from(count)).sqrt();
    eprintln!("{}: RMS {rms:.5}", wav.display());
    anyhow::ensure!(
        rms.is_finite() && rms > 0.001,
        "expected RMS above -60 dBFS, got {rms}"
    );
    Ok(())
}

#[test]
#[ignore = "requires sdsp-chain"]
fn every_stock_style_renders_audio() -> anyhow::Result<()> {
    let bin = render::chain_bin();
    let dir = common::tmp("styles");
    for (id, _) in style::STOCK {
        let st = style::load(id)?;
        let result = render::render(&chorus(&st), &st, &dir.join(id), &bin).context(id)?;
        check_audio(&result.wav).context(id)?;
    }
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
#[ignore = "requires sdsp-chain"]
fn missing_sample_pack_keeps_the_kick_and_mix_playable() -> anyhow::Result<()> {
    let mut st = style::load("pop")?;
    st.palette
        .get_mut("drums")
        .unwrap()
        .get_mut("any")
        .unwrap()
        .kit = Some("soundtrack-test-missing-kit".into());
    let dir = common::tmp("missing-kit");
    let result = render::render(&chorus(&st), &st, &dir, &render::chain_bin())?;
    check_audio(&dir.join("kick.wav"))?;
    check_audio(&result.wav)?;
    for name in ["kick.toml", "song.toml"] {
        assert!(!std::fs::read_to_string(dir.join(name))?.contains("Kit Pack"));
    }
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn an_unvoiced_arrangement_fails_before_running_the_chain() {
    let mut st = style::load("pop").unwrap();
    st.palette.clear();
    let dir = common::tmp("unvoiced");
    let err = render::render(
        &common::song(&common::theme_dm()),
        &st,
        &dir,
        Path::new("missing"),
    )
    .err()
    .expect("no voices");
    assert!(err.to_string().contains("no palette voices"), "{err}");
    std::fs::remove_dir_all(dir).unwrap();
}
