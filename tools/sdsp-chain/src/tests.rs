//! Denoise in the headless chain: it renders, it cleans, and its 2048-sample
//! look-ahead is compensated so the output lines up with the input.

use super::*;

const SR: f64 = 48_000.0;

fn noisy_bursts(seconds: f64) -> (Audio, Vec<bool>) {
    let n = (seconds * SR) as usize;
    let mut seed = 0x1234_5678u32;
    let (mut l, mut on) = (Vec::with_capacity(n), Vec::with_capacity(n));
    for i in 0..n {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        let noise = (seed as f32 / u32::MAX as f32 * 2.0 - 1.0) * 0.03;
        // 1 s of noise alone (room tone to learn from), then 250 ms of a
        // voiced tone and 250 ms of noise, alternating.
        let voiced = i >= 48_000 && ((i - 48_000) / 12_000) % 2 == 0;
        let tone = if voiced {
            0.3 * (i as f32 * 220.0 * std::f32::consts::TAU / SR as f32).sin()
        } else {
            0.0
        };
        l.push(tone + noise);
        on.push(voiced);
    }
    (
        Audio {
            r: l.clone(),
            l,
            sr: SR,
        },
        on,
    )
}

fn spec(key: &str) -> &'static PluginSpec {
    registry()
        .iter()
        .find(|p| p.key == key)
        .unwrap_or_else(|| panic!("no `{key}` in the chain"))
}

#[test]
fn denoise_is_in_the_chain_and_lowers_the_noise_between_bursts() {
    let (input, voiced) = noisy_bursts(3.0);
    // Learn offline is automation: on over the room tone, off before speech.
    let learn = vec![(6, vec![(0.0, 1.0), (0.9, 1.0), (0.95, 0.0)])];
    let out = (spec("denoise").render)(
        &vec![(0, 0.0), (1, 20.0)],
        &learn,
        StageIo {
            input: &input,
            sidechain: None,
        },
    );
    assert_eq!(out.frames(), input.frames());
    // Score after the room tone: the passage the profile was learned for.
    let gap_energy = |a: &Audio| -> f64 {
        (48_000..a.frames())
            .filter(|&i| !voiced[i])
            .map(|i| (a.l[i] as f64).powi(2))
            .sum()
    };
    let drop_db = 10.0 * (gap_energy(&out) / gap_energy(&input)).log10();
    assert!(
        drop_db < -10.0,
        "noise between bursts only moved {drop_db:.1} dB"
    );
}

#[test]
fn a_dry_denoise_comes_out_sample_aligned_with_its_input() {
    let (input, _) = noisy_bursts(1.0);
    // Mix 0: the plugin outputs its latency-matched dry path, so a compensated
    // chain must hand back the input itself, not the input 2048 samples late.
    let out = (spec("denoise").render)(
        &vec![(8, 0.0)],
        &Vec::new(),
        StageIo {
            input: &input,
            sidechain: None,
        },
    );
    let worst = input
        .l
        .iter()
        .zip(&out.l)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);
    assert!(
        worst < 1e-5,
        "dry output differs from the input by up to {worst}"
    );
}

/// The piano plays its SFZ pack headlessly: activate() loads it before the first
/// block. Skipped (with a line on stderr) where no pack is installed, as in CI.
#[test]
fn the_piano_plays_a4_at_440_and_velocity_is_dynamics() {
    if piano_packs().is_empty() {
        eprintln!("skipped: no SFZ pack under ~/Music/SFZ");
        return;
    }
    let sr = 48_000.0;
    let n = |on: f64, off: f64, vel: f64| NoteEv { on: (on * sr) as usize, off: (off * sr) as usize, key: 69, vel };
    let a = inst_piano(&vec![], &vec![], &InstrumentMotion::default(), &[n(0.0, 1.0, 100.0 / 127.0), n(1.5, 2.5, 20.0 / 127.0)], (3.5 * sr) as usize, sr).unwrap();
    // the strongest bin of the loud note
    let seg = &a.l[(0.1 * sr) as usize..(0.9 * sr) as usize];
    let best = (400..480)
        .map(|f| {
            let w = 2.0 * std::f64::consts::PI * f as f64 / sr;
            let (re, im) = seg.iter().enumerate().fold((0.0, 0.0), |(re, im), (i, x)| {
                (re + *x as f64 * (w * i as f64).cos(), im + *x as f64 * (w * i as f64).sin())
            });
            (f, re * re + im * im)
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap()
        .0;
    assert!((439..=441).contains(&best), "A4 played at {best} Hz");
    let rms = |s: &[f32]| (s.iter().map(|x| (*x as f64).powi(2)).sum::<f64>() / s.len() as f64).sqrt();
    let loud = rms(&a.l[(0.05 * sr) as usize..(0.5 * sr) as usize]);
    let soft = rms(&a.l[(1.55 * sr) as usize..(2.0 * sr) as usize]);
    assert!(20.0 * (loud / soft).log10() > 6.0, "velocity 100 vs 20: {:.1} dB", 20.0 * (loud / soft).log10());
}

/// Space in the stereo chain: Stereo layout by default (7.1 would drop the
/// centre, ~3 dB), and Distance pushes the source away (quieter).
#[test]
fn space_is_stereo_by_default_and_distance_moves_the_source_away() {
    let tone = |seconds: f64| {
        let n = (seconds * SR) as usize;
        let s: Vec<f32> = (0..n).map(|i| (0.3 * (2.0 * std::f64::consts::PI * 330.0 * i as f64 / SR).sin()) as f32).collect();
        Audio { l: s.clone(), r: s, sr: SR }
    };
    let run = |extra: &str| {
        let cfg: StageCfg = toml::from_str(&format!("plugin = \"space\"\nparams = {{ {extra} }}")).unwrap();
        let st = resolve_stage(&cfg).unwrap();
        let a = tone(1.0);
        let out = (st.spec.render)(&st.params, &st.auto, StageIo { input: &a, sidechain: None });
        let rms = |x: &[f32]| (x.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / x.len() as f64).sqrt();
        20.0 * ((rms(&out.l) + rms(&out.r)) / (rms(&a.l) + rms(&a.r))).log10()
    };
    let near = run("Distance = 0.0");
    let far = run("Distance = 0.9");
    assert!(near > -2.0, "stereo default keeps the level: {near:.1} dB");
    assert!(near - far > 6.0, "distance 0.9 is {:.1} dB quieter", near - far);
}

fn wave_motion(curves: &str) -> InstrumentMotion {
    let spec = instruments().into_iter().find(|s| s.key == "wave").unwrap();
    let cfg: TrackCfg = toml::from_str(&format!("instrument='wave'\npreset=1\n{curves}")).unwrap();
    InstrumentMotion::resolve(&spec, cfg.preset, &mut vec![], &cfg.automate).unwrap()
}

// Fraction of energy above 2 kHz at 48 kHz.
fn bright(samples: &[f32]) -> f32 {
    let fft = realfft::RealFftPlanner::new().plan_fft_forward(samples.len());
    let mut bins = fft.make_output_vec();
    fft.process(&mut samples.to_vec(), &mut bins).unwrap();
    let energy = |start| bins[start..].iter().map(|b| b.norm_sqr()).sum::<f32>();
    energy(samples.len() / 24) / energy(0)
}

#[test]
fn wave_cutoff_brightens_second_half() {
    let a = wave_render(&wave_motion("automate={Cutoff=[[0,200],[2,8000]]}"));
    let (lo, hi) = (bright(&a.l[..48000]), bright(&a.l[48000..]));
    assert!(hi > lo * 1.5, "{lo} -> {hi}");
}

#[test]
fn wave_preset_changes_only_after_step() {
    let a = wave_render(&wave_motion("automate={Preset=[[0,1],[0.999,1],[1,9]]}"));
    let fixed = wave_render(&wave_motion(""));
    assert!(a.l[..48000] == fixed.l[..48000]);
    assert!(a.r[..48000] == fixed.r[..48000]);
    let (saw, reese) = (bright(&fixed.l[48000..]), bright(&a.l[48000..]));
    assert!((saw - reese).abs() > saw * 0.2, "{saw} -> {reese}");
}

fn wave_render(motion: &InstrumentMotion) -> Audio {
    let note = NoteEv { on: 0, off: 96_000, key: 45, vel: 0.8 };
    inst_wave(&vec![], &vec![], motion, &[note], 96_000, SR).unwrap()
}

#[test]
fn wave_without_automation_matches_direct_factory_recall() {
    let a = wave_render(&wave_motion(""));
    let direct = wave_render(&InstrumentMotion {
        preset: vec![(0., 1.)],
        last_index: 1,
        ..Default::default()
    });
    for (x, y) in a.l.iter().chain(&a.r).zip(direct.l.iter().chain(&direct.r)) {
        assert_eq!(x.to_bits(), y.to_bits());
    }
}

#[test]
fn lineq_uses_output_at_activation() {
    let tone: Vec<f32> = (0..24_000)
        .map(|i| 0.2 * (std::f32::consts::TAU * 440.0 * i as f32 / SR as f32).sin())
        .collect();
    let input = Audio { l: tone.clone(), r: tone, sr: SR };
    let io = StageIo { input: &input, sidechain: None };
    let id = resolve_param(spec("lineq"), "Output").expect("Output");
    let rendered = stage_lineq(&vec![(id, -6.0)], &vec![], io);
    let power = |s: &[f32]| s[4096..20_000].iter().map(|x| x * x).sum::<f32>();
    let db = 10.0 * (power(&rendered.l) / power(&input.l)).log10();
    assert!((db + 6.0).abs() < 0.2, "{db} dB");
}
