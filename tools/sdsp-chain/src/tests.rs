//! Denoise in the headless chain: it renders, it cleans, and its 2048-sample
//! look-ahead is compensated so the output lines up with the input.

// Here and not in the crate's tests/ folder: an integration test makes cargo build the program too, with panic = abort
// beside the tests' unwind, and the two builds of a plugin (cdylib + rlib, no hash in the name) overwrite each other: E0460.
mod clash;
mod version;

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
            track: "",
            input: &input,
            sidechain: None,
            bpm: None,
        },
    )
    .unwrap();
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
            track: "",
            input: &input,
            sidechain: None,
            bpm: None,
        },
    )
    .unwrap();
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

fn tone(hz: f64, amp: f64, seconds: f64) -> Audio {
    let s: Vec<f32> = (0..(seconds * SR) as usize)
        .map(|i| (amp * (std::f64::consts::TAU * hz * i as f64 / SR).sin()) as f32).collect();
    Audio { l: s.clone(), r: s, sr: SR }
}

/// Level of `a` over `from..to` seconds, dB RMS.
fn level(a: &Audio, from: f64, to: f64) -> f64 {
    let s = &a.l[(from * SR) as usize..(to * SR) as usize];
    10.0 * (s.iter().map(|x| (*x as f64).powi(2)).sum::<f64>() / s.len() as f64).max(1e-20).log10()
}

/// One stage, written as TOML, over `input`.
fn through(stage: &str, input: &Audio, sidechain: Option<&Audio>) -> Result<Audio, String> {
    let st = resolve_stage(&toml::from_str(stage).unwrap())?;
    (st.spec.render)(&st.params, &st.auto, StageIo { track: "", input, sidechain, bpm: None })
}

#[test]
fn settings_reach_a_plugin_before_it_activates() {
    // LinEq designs its FIR in activate() and again only on a main-thread call.
    let input = tone(1000.0, 0.5, 1.0);
    let out = through("plugin='lineq'\nparams={Output=-12.0}", &input, None).unwrap();
    let moved = level(&out, 0.2, 0.8) - level(&input, 0.2, 0.8);
    assert!((moved + 12.0).abs() < 0.3, "Output -12 moved the tone {moved:.2} dB");
}

#[test]
fn latency_is_read_with_the_stage_s_own_settings() {
    let mut click = Audio::silence(24_000, SR);
    (click.l[10_000], click.r[10_000]) = (0.5, 0.5);
    for set in ["Lookahead=0.0", "Lookahead=15.0", "Ceiling=-1.0, OS=2.0", "Lookahead=15.0, Ceiling=-1.0, OS=2.0"] {
        let out = through(&format!("plugin='compressor'\nparams={{Threshold=0.0, {set}}}"), &click, None).unwrap();
        let at = (0..out.frames()).max_by(|&a, &b| out.l[a].abs().total_cmp(&out.l[b].abs())).unwrap();
        assert_eq!(at, 10_000, "{set}: the click moved");
    }
}

#[test]
fn what_cannot_stay_aligned_or_clean_is_an_error() {
    let input = tone(440.0, 0.3, 0.5);
    // The second and third come back to where they began.
    for curve in ["automate={Lookahead=[[0,0],[0.4,15]]}", "automate={Lookahead=[[0,0],[0.2,15],[0.4,0]]}",
                  "params={OS=2}\nautomate={Ceiling=[[0,0],[0.2,-1],[0.4,0]]}"] {
        let moving = through(&format!("plugin='compressor'\n{curve}"), &input, None);
        assert!(moving.err().unwrap_or_else(|| panic!("{curve}: latency moved, render passed")).contains("latency"));
    }
    let still = through("plugin='compressor'\nautomate={Threshold=[[0,0],[0.4,-30]]}", &input, None);
    assert!(still.is_ok(), "a curve that moves no latency was refused");
    let curve = through("plugin='lineq'\nautomate={Output=[[0,0],[0.4,-6]]}", &input, None);
    assert!(curve.err().expect("LinEq automated, render passed").contains("lineq"));
}

#[test]
fn a_broken_sample_stops_the_render_where_it_appears() {
    fn breaks(_: &ParamSet, _: &AutoSet, io: StageIo) -> Result<Audio, String> {
        let mut a = io.input.clone();
        a.r[24_000] = f32::INFINITY;
        Ok(a)
    }
    let broken: &'static PluginSpec = Box::leak(Box::new(PluginSpec { key: "broken", render: breaks, ..*spec("eq") }));
    let chain = |input: Audio, stages: &[ResolvedStage]| {
        render::run_chain("", "", input, stages, None, &mut render::SidechainCache::new(), None, false)
    };
    let stage = |spec| ResolvedStage { spec, params: vec![], auto: vec![], sidechain: None };
    assert!(chain(tone(440.0, 0.3, 1.0), &[stage(spec("eq"))]).is_ok());
    let e = chain(tone(440.0, 0.3, 1.0), &[stage(spec("eq")), stage(broken)]).err().expect("infinity passed");
    assert!(e.contains("stage 2 (broken)") && e.contains("0.500 s"), "{e}");

    // From a file: as a part, and as a key. Exit 0 and a broken out.wav before.
    let dir = scratch("broken-sample");
    let mut bad = tone(440.0, 0.3, 1.0);
    bad.l[12_000] = f32::NAN;
    let good = tone(300.0, 0.3, 1.0);
    for (name, a) in [("bad.wav", &bad), ("good.wav", &good)] {
        write_stereo_f32_wav(&dir.join(name), &a.l, &a.r, SR as u32).unwrap();
    }
    for (toml, names) in [
        ("[[track]]\nname='lead'\ninput='bad.wav'", "track 'lead'"),
        ("[[track]]\nname='lead'\ninput='good.wav'\nsidechain='bad.wav'\n[[track.stage]]\nplugin='compressor'", "sidechain"),
    ] {
        let out = run_status(&dir, toml, &[]);
        let said = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(!out.status.success() && said.contains(names) && said.contains("0.250 s"), "{toml}: {said}");
        assert!(!dir.join("out.wav").exists(), "{toml}: a file was written");
    }
}

/// A scratch folder for one test, emptied first.
fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sdsp-chain-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// The built sdsp-chain, for tests that need a process of its own; missing, it fails the test instead of skipping it.
/// Cargo keeps test executables in `deps/`, deeper (newer versions), or away from the finished binaries (`build-dir`),
/// so it is looked for upwards from this one and then in the target folder. Cargo does not rebuild it for a test run:
/// one older than the sources would answer for code that is gone, so it is refused.
pub(crate) fn chain_bin() -> PathBuf {
    let (exe, name) = (std::env::current_exe().unwrap(), format!("sdsp-chain{}", std::env::consts::EXE_SUFFIX));
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target"), PathBuf::from);
    let finished = target.join(if cfg!(debug_assertions) { "debug" } else { "release" });
    let bin = exe.ancestors().skip(1).chain([finished.as_path()]).map(|dir| dir.join(&name)).find(|bin| bin.is_file());
    let build = "build the binary first, in the same profile: cargo build -p sdsp-chain";
    let bin = bin.expect(build);
    static CHECKED: std::sync::Once = std::sync::Once::new();
    CHECKED.call_once(|| {
        // Cargo's own list of the sources it was built from; another worktree's program names other files.
        // `NULL` is no source: sdk-build names that missing file so that cargo always runs build.rs again.
        let list = std::fs::read_to_string(bin.with_extension("d")).expect(build).replace("\\ ", "\0");
        let sources: Vec<PathBuf> = list.split_once(": ").unwrap().1.split_whitespace()
            .filter(|s| !s.ends_with("/NULL")).map(|s| s.replace('\0', " ").into()).collect();
        let main = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/main.rs");
        assert!(sources.contains(&main), "{} was built from another folder; {build}", bin.display());
        let changed = |file: &Path| file.metadata().and_then(|m| m.modified()).unwrap();
        let newer = sources.iter().find(|file| changed(file) > changed(&bin));
        assert!(newer.is_none(), "{newer:?} changed after {}; {build}", bin.display());
    });
    bin
}

/// The binary on `toml`, for what a test process cannot share: the environment.
fn run_binary(dir: &Path, toml: &str, env: &[(&str, &Path)]) -> Audio {
    let out = run_status(dir, toml, env);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    Audio::load(&dir.join("out.wav")).unwrap()
}

fn run_status(dir: &Path, toml: &str, env: &[(&str, &Path)]) -> std::process::Output {
    let bin = chain_bin();
    std::fs::write(dir.join("chain.toml"), toml).unwrap();
    std::process::Command::new(bin).current_dir(dir)
        // Another test may hold Kubyz's switch in this process while the child starts.
        .env_remove("SUPERDUPER_KUBYZ_FACTORY").envs(env.iter().copied())
        .args(["chain.toml", "unused.wav", "out.wav"]).output().unwrap()
}

/// Two packs to point the piano at: 0 holds a 200 Hz tone; 1, the one a new Piano prefers, a 1000 Hz one.
fn two_packs(name: &str) -> PathBuf {
    let dir = scratch(name);
    for (name, hz) in [("A", 200.0), ("SalamanderGrandPiano", 1000.0)] {
        std::fs::create_dir_all(dir.join(name)).unwrap();
        let a = tone(hz, 0.5, 1.0);
        write_stereo_f32_wav(&dir.join(name).join("s.wav"), &a.l, &a.r, SR as u32).unwrap();
        std::fs::write(dir.join(name).join(format!("{name}.sfz")), "<region> sample=s.wav lokey=0 hikey=127 pitch_keycenter=60\n").unwrap();
    }
    dir
}

/// The pitch of the 100 ms after `from` seconds, by its zero crossings.
fn pitch(a: &Audio, from: f64) -> f64 {
    let start = (from * SR) as usize;
    a.l[start..start + 4800].windows(2).filter(|w| (w[0] < 0.0) != (w[1] < 0.0)).count() as f64 * 5.0
}

#[test]
fn the_piano_plays_the_asked_pack_from_the_first_frame() {
    let dir = two_packs("packs");
    // Without Instrument it is the plugin's own choice, Salamander; with it, that pack, 0 included.
    for (params, hz) in [("params={Instrument=0}", 200.0), ("params={Instrument=1}", 1000.0), ("", 1000.0),
                         ("params={Instrument=1}\nautomate={Instrument=[[0,0]]}", 200.0)] {
        let out = run_binary(&dir, &format!("[[track]]\ninstrument='piano'\nnotes=[[0.0, 0.5, 60, 100]]\n{params}\n"),
            &[("SUPERDUPER_PIANO_ROOT", &dir)]);
        assert!((pitch(&out, 0.0) - hz).abs() < 50.0, "{params:?} played {} Hz", pitch(&out, 0.0));
    }
}

#[test]
fn an_automated_piano_pack_changes_at_its_block() {
    let dir = two_packs("pack-curve");
    let out = run_binary(&dir, "[[track]]\ninstrument='piano'\nnotes=[[0.0, 0.9, 60, 100], [0.6, 0.3, 62, 100]]\n\
        automate={Instrument=[[0,0],[0.5,0],[0.5,1]]}\n", &[("SUPERDUPER_PIANO_ROOT", &dir)]);
    assert!((pitch(&out, 0.0) - 200.0).abs() < 50.0, "opens at {} Hz", pitch(&out, 0.0));
    // A new pack cuts the held note: the first block that starts after 0.5 s is silent, the one before is not.
    let block = (0.5 * SR) as usize / BLOCK as usize * BLOCK as usize + BLOCK as usize;
    let last = (0..(0.59 * SR) as usize).rfind(|&i| out.l[i].abs() > 1e-4).unwrap();
    assert!((block - 16..block).contains(&last), "the old pack sounds until {last}, the curve moves at {block}");
    // Key 62 is two semitones above the recorded 1000 Hz.
    assert!((pitch(&out, 0.65) - 1122.0).abs() < 50.0, "then {} Hz", pitch(&out, 0.65));
}

#[test]
fn a_piano_pack_that_is_not_there_is_an_error() {
    let dir = two_packs("no-pack");
    // The ramp to 7 passes 2 first; the step goes straight to 7.
    // As f32, which is what the plugin keeps, 1.49999999 is 1.5: pack 2.
    for (asked, missing) in [("params={Instrument=2}", "2"), ("params={Instrument=1.49999999}", "2"), ("automate={Instrument=[[0,0],[0.1,7]]}", "2"),
                             ("automate={Instrument=[[0,0],[0.1,0],[0.1,7]]}", "7")] {
        let failed = run_status(&dir, &format!("[[track]]\ninstrument='piano'\nnotes=[[0.0, 0.2, 60]]\n{asked}\n"),
            &[("SUPERDUPER_PIANO_ROOT", &dir)]);
        let said = String::from_utf8_lossy(&failed.stderr).into_owned();
        assert!(!failed.status.success() && said.contains(&format!("Instrument = {missing}")), "{asked}: {said}");
    }
}

#[test]
fn a_piano_pack_counts_from_the_block_that_plays_it() {
    let dir = two_packs("pack-edges");
    let play = |automate: &str| run_binary(&dir, &format!(
        "[[track]]\ninstrument='piano'\nnotes=[[0.0, 0.5, 60, 100]]\n{automate}\n"), &[("SUPERDUPER_PIANO_ROOT", &dir)]);
    let block = BLOCK as usize;
    let first = play("params={Instrument=0}");
    // The curve moves inside the first block: that block is still pack 0, the next one is not.
    let early = play("automate={Instrument=[[0,0],[0.003,0],[0.003,1]]}");
    assert_eq!(early.l[..block], first.l[..block]);
    assert_ne!(early.l[block..4 * block], first.l[block..4 * block]);
    // As f32, which is what the plugin keeps, this is 0.5: pack 1.
    assert_eq!(play("automate={Instrument=[[0,0.49999999]]}").l, play("params={Instrument=1}").l);
    // A pack named after the end of the render is never played, so it need not exist.
    assert_eq!(play("automate={Instrument=[[0,0],[10,0],[10,7]]}").l, first.l);
}

/// The plugin shows a broken pack in its window and plays silence; a render has no window.
#[test]
fn a_piano_pack_that_cannot_play_is_an_error() {
    let dir = scratch("broken-pack");
    let run = |toml: &str| {
        let out = run_status(&dir, &format!("[[track]]\ninstrument='piano'\nnotes=[[0.0, 0.2, 60]]\n{toml}\n"), &[("SUPERDUPER_PIANO_ROOT", &dir)]);
        (out.status.success(), String::from_utf8_lossy(&out.stderr).into_owned())
    };
    let (passed, said) = run("");
    assert!(!passed && said.contains("no SFZ pack"), "{said}");
    std::fs::create_dir_all(dir.join("Broken")).unwrap();
    for (sfz, why) in [("<region> sample=gone.wav key=60\n", "gone.wav"), ("// nothing\n", "no playable regions")] {
        std::fs::write(dir.join("Broken").join("Broken.sfz"), sfz).unwrap();
        for toml in ["", "params={Instrument=0}"] {
            let (passed, said) = run(toml);
            assert!(!passed && said.contains(why), "{toml:?}: {said}");
        }
    }
}

/// The piano plays its SFZ pack headlessly: activate() loads it before the first
/// block. Skipped (with a line on stderr) where no pack is installed, as in CI.
#[test]
fn the_piano_plays_a4_at_440_and_velocity_is_dynamics() {
    if piano::packs().is_empty() {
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
        let out = (st.spec.render)(&st.params, &st.auto, StageIo { track: "", input: &a, sidechain: None, bpm: None }).unwrap();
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

/// The recall is an edit of every control; the curve that comes with the next block is newer.
#[test]
fn a_curve_goes_on_after_a_preset_step() {
    let quiet = wave_render(&wave_motion("automate={Preset=[[0,1],[0.999,1],[1,9]], Output=[[0,-30],[2,-30]]}"));
    let rms = |x: &[f32]| (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt();
    let (before, after) = (rms(&quiet.l[24_000..48_000]), rms(&quiet.l[48_000..60_000]));
    assert!(before > 0. && after < 4. * before, "{before} -> {after}: Output at -30 dB went with the preset");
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

/// A stage whose settings are its preset's values written out by hand.
#[test]
fn a_stage_preset_is_the_values_it_names() {
    let input = tone(150.0, 0.4, 0.5);
    let render = |stage: &str| through(stage, &input, None).unwrap();
    for (plugin, n) in [("formant", 3), ("chorus", 2)] {
        let spec = spec(plugin);
        let values: Vec<String> = spec.params.iter().zip((spec.preset_values)(n).unwrap())
            .filter(|(d, _)| param_name(d) != "Preset")
            .map(|(d, v)| format!("{:?} = {:?}", param_name(d), v as f64)).collect();
        let named = render(&format!("plugin='{plugin}'\npreset={n}"));
        let written = render(&format!("plugin='{plugin}'\nparams={{ {} }}", values.join(", ")));
        assert!(named.l == written.l, "{plugin} preset {n} differs from its own values");
        assert!(named.l != render(&format!("plugin='{plugin}'")).l, "{plugin} preset {n} changed nothing");
    }
    // The stage's own params win over the preset.
    let dry = render("plugin='formant'\npreset=3\nparams={Mix=0.0, Output=0.0}");
    assert!((level(&dry, 0.1, 0.4) - level(&input, 0.1, 0.4)).abs() < 0.1);
}

/// A key nobody reads is an error that names it, not a render that ignores it.
#[test]
fn a_config_that_would_be_half_read_is_refused() {
    for (toml, named) in [
        ("gain = 1.0", "gain"),
        ("[[track]]\ninput='a.wav'\ngain=-3.0", "gain"),
        ("[[stage]]\nplugin='eq'\nparam={HP=90.0}", "param"),
        ("[[master]]\nplugin='eq'\n[master.param]\nHP=90.0", "param"),
        ("[[stage]]\nplugin='eq'\n[[track]]\ninput='a.wav'", "[[stage]]"),
        ("[[track]]\ninput='a.wav'\npreset=1", "preset"),
        ("[[track]]\ninput='a.wav'\nparams={Mix=1.0}", "params"),
        ("[[track]]\ninput='a.wav'\nautomate={Mix=[[0,1]]}", "automate"),
        ("[[track]]\ninput='a.wav'\nnotes=[[0,1,60]]", "notes"),
        ("[[track]]\ninput='a.wav'\nduration_s=4", "duration_s"),
    ] {
        let refused = toml::from_str::<Config>(toml).map_err(|e| e.message().to_string())
            .and_then(|cfg| render::check_shape(&cfg)).expect_err(toml);
        assert!(refused.contains(&format!("`{named}`")) || refused.contains(named), "{toml:?}: {refused}");
    }
    for (stage, named) in [
        ("plugin='formant'\nparams={Preset=3}", "preset = <index>"),
        ("plugin='granular'\nautomate={Preset=[[0,1]]}", "preset = <index>"),
        ("plugin='eq'\nautomate={HP=[[0,90]],hp=[[0,200]]}", "already has a curve"),
        ("plugin='eq'\npreset=999", "eq.preset"),
        ("plugin='eq'\npreset=0.5", "eq.preset"),
    ] {
        let refused = resolve_stage(&toml::from_str(stage).unwrap()).err().expect(stage);
        assert!(refused.contains(named), "{stage:?}: {refused}");
    }
}

/// Every chain config this repository ships or teaches: (where, TOML). A block
/// that starts at a stage is taught as part of a track, so it gets one.
fn shipped_configs() -> Vec<(String, String)> {
    fn walk(dir: &Path, found: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let p = entry.unwrap().path();
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            // sdsp-mash has its own format; `*-source.md` is a tool's Python.
            if p.is_dir() && name != "sdsp-mash" { walk(&p, found) }
            else if !name.ends_with("-source.md") && (name.ends_with(".md") || name.ends_with(".toml")) { found.push(p) }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = vec![root.join("README.md"), root.join("MASTERING.md")];
    for dir in ["agent-skills", "docs", "examples", "tools/sdsp-chain"] {
        walk(&root.join(dir), &mut files);
    }
    let heads = ["[[track]]", "[[stage]]", "[[master]]", "[[track.stage]]", "track = [{"];
    let mut configs = Vec::new();
    for file in files {
        // A Windows checkout may have CRLF.
        let text = std::fs::read_to_string(&file).unwrap().replace("\r\n", "\n");
        let blocks: Vec<&str> = if file.extension().unwrap() == "toml" { vec![&text] }
            else { text.split("```toml\n").skip(1).filter_map(|b| b.split("```").next()).collect() };
        for block in blocks.into_iter().filter(|b| b.lines().any(|l| heads.iter().any(|h| l.trim_start().starts_with(h)))) {
            let part = !block.contains("[[track]]") && block.contains("[[track.stage]]");
            let head = if part { "[[track]]\ninput = 'a.wav'\n" } else { "" };
            configs.push((file.display().to_string(), format!("{head}{block}")));
        }
    }
    configs
}

#[test]
fn every_shipped_config_is_one_this_binary_reads() {
    let configs = shipped_configs();
    assert!(configs.len() >= 15, "only {} configs found: the scan is broken", configs.len());
    for (place, toml) in configs {
        let cfg: Config = toml::from_str(&toml).unwrap_or_else(|e| panic!("{place}: {e}\n{toml}"));
        render::check_shape(&cfg).unwrap_or_else(|e| panic!("{place}: {e}"));
        for stage in cfg.track.iter().flat_map(|t| &t.stage).chain(&cfg.stage).chain(&cfg.master) {
            resolve_stage(stage).unwrap_or_else(|e| panic!("{place}: {e}"));
        }
        for t in &cfg.track {
            if let Some(key) = &t.instrument {
                render::instrument_job(t, &place, key).unwrap_or_else(|e| panic!("{place}: {e}"));
            }
        }
    }
}

/// The shape SuperDuper Studio writes for every film: a `[studio]` table and a named master stage.
#[test]
fn a_studio_recipe_is_one_this_binary_reads() {
    let cfg: Config = toml::from_str(
        "out = 'mix.wav'\nsample_rate = 48000\ntail_s = 0.0\n[studio]\nlufs = -16.0\ntemplate = 'voice-over-music'\n\
         [[track]]\ninput = 'lanes/music.wav'\nname = 'music'\n[[track.stage]]\nplugin = 'compressor'\nsidechain = ''\n\
         [[master]]\nname = 'loudness trim'\nplugin = 'eq'\nparams = { Output = 6.54 }\n").unwrap();
    render::check_shape(&cfg).unwrap();
    for near in ["[studoi]\nlufs = 1.0", "[[master]]\nplugin = 'eq'\nnmae = 'x'"] {
        assert!(toml::from_str::<Config>(near).unwrap_err().to_string().contains("unknown field"), "{near}");
    }
}

/// A muted 100 Hz key at `key_db` dBFS peak ducking a 1 kHz tone: how far the tone drops.
fn duck_depth(dir: &Path, key_db: f64, duck: &str) -> f64 {
    let write = |name: &str, a: &Audio| write_stereo_f32_wav(&dir.join(name), &a.l, &a.r, SR as u32).unwrap();
    let part = tone(1000.0, 0.25, 2.0);
    write("part.wav", &part);
    write("key.wav", &tone(100.0, 10f64.powf(key_db / 20.0), 2.0));
    let d = dir.display();
    let cfg: Config = toml::from_str(&format!(
        "[[track]]\nname='key'\ninput='{d}/key.wav'\nmute=true\n\
         [[track]]\nname='part'\ninput='{d}/part.wav'\nduck_from='key'\n{duck}\n")).unwrap();
    let mix = render(&cfg, None, None).unwrap();
    level(&part, 0.5, 1.5) - level(&mix, 0.5, 1.5)
}

#[test]
fn duck_db_is_the_depth_whatever_the_key_level() {
    let dir = scratch("duck");
    for (key_db, depth) in [(-20.0, 5.0), (-6.0, 5.0), (0.0, 5.0), (-6.0, 12.0), (-20.0, 24.0)] {
        let drop = duck_depth(&dir, key_db, &format!("duck_db={depth:?}"));
        assert!((drop - depth).abs() < 0.5, "key at {key_db} dBFS, duck_db {depth}: dropped {drop:.1} dB");
    }
}

#[test]
fn a_key_that_has_not_sounded_yet_moves_nothing() {
    let input = tone(1000.0, 0.5, 3.0);
    let stage = "plugin='compressor'\nparams={Threshold=-40.0, Ratio=10.0, Lookahead=0.0}";
    let mut late = tone(100.0, 0.5, 3.0);
    late.l[..2 * SR as usize].fill(0.0);
    late.r[..2 * SR as usize].fill(0.0);
    let out = through(stage, &input, Some(&late)).unwrap();
    assert!((level(&out, 0.0, 2.0) - level(&input, 0.0, 2.0)).abs() < 0.01, "compressed before its key sounded");
    assert!(level(&input, 2.5, 3.0) - level(&out, 2.5, 3.0) > 10.0, "the key does nothing at all");
    let silent = Audio::silence(input.frames(), SR);
    let out = through(stage, &input, Some(&silent)).unwrap();
    let worst = input.l.iter().zip(&out.l).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    assert!(worst < 1e-5, "a silent key changed the sound by {worst}");
}

#[test]
fn a_synced_delay_follows_the_songs_bpm() {
    let dir = scratch("bpm");
    let mut click = Audio::silence(3 * SR as usize, SR);
    (click.l[48_000], click.r[48_000]) = (0.9, 0.9);
    write_stereo_f32_wav(&dir.join("click.wav"), &click.l, &click.r, SR as u32).unwrap();
    // Time Div 4 is a quarter note.
    let echo_ms = |top: &str| {
        let cfg: Config = toml::from_str(&format!("{top}\n[[stage]]\nplugin='delay'\n\
            params={{'Time Sync'=1, 'Time Div'=4, Width=0, Feedback=0, Mix=1}}")).unwrap();
        let out = render(&cfg, Some(dir.join("click.wav")), None).unwrap();
        let at = (0..out.frames()).max_by(|&a, &b| out.l[a].abs().total_cmp(&out.l[b].abs())).unwrap();
        (at as f64 - 48_000.0) / SR * 1000.0
    };
    assert!((echo_ms("bpm=90") - 667.0).abs() < 2.0, "at 90 BPM the echo came after {:.0} ms", echo_ms("bpm=90"));
    assert!((echo_ms("") - 500.0).abs() < 2.0, "without bpm it is still 120");
}

#[test]
fn a_synced_parameter_without_bpm_is_noticed() {
    let synced = |stage: &str| {
        let st = resolve_stage(&toml::from_str(stage).unwrap()).unwrap();
        tempo_synced(st.spec.key, st.spec.params, &st.params, |id| st.points(id))
    };
    assert_eq!(synced("plugin='delay'\nparams={'Time Sync'=1}"), Some("Time Sync"));
    assert_eq!(synced("plugin='granular'\nautomate={Sync=[[0,0],[1,1]]}"), Some("Sync"));
    assert_eq!(synced("plugin='delay'"), None);
    for (key, name) in TEMPO_SYNC {
        assert!(tables_for(key).unwrap().0.iter().any(|d| param_name(d) == *name), "{key} has no {name}");
    }
}

#[test]
fn a_value_out_of_range_is_held_to_the_range() {
    let input = tone(1000.0, 0.9, 0.5);
    let peak = |a: &Audio| a.l.iter().chain(&a.r).fold(0.0f32, |m, x| m.max(x.abs()));
    for stage in ["plugin='limiter'\nparams={Input=12.0, Ceiling=3.0}",
                  "plugin='limiter'\nparams={Input=12.0}\nautomate={Ceiling=[[0,3],[0.4,3]]}"] {
        let out = through(stage, &input, None).unwrap();
        assert!(peak(&out) <= 1.0, "{stage}: peak {}", peak(&out));
    }
    // A ramp past the limit meets it where it crosses it, not at its end.
    let points = [(0.0, 0.0), (10.0, 2.0)];
    assert_eq!(clamped(superduper_delay::PARAMS, 5, interp_at(&points, 7.5)), 1.0);
    assert_eq!(clamped(superduper_delay::PARAMS, 5, interp_at(&points, 2.5)), 0.5);
    for bad in ["plugin='eq'\nparams={HP=nan}", "plugin='eq'\nparams={HP=inf}",
                "plugin='eq'\nautomate={HP=[[0,nan]]}", "plugin='eq'\nautomate={HP=[[nan,90]]}"] {
        assert!(resolve_stage(&toml::from_str(bad).unwrap()).is_err(), "{bad} was accepted");
    }
}

#[test]
fn gain_points_play_in_time_order_however_they_are_written() {
    let dir = scratch("gain");
    let input = tone(440.0, 0.5, 2.0);
    write_stereo_f32_wav(&dir.join("in.wav"), &input.l, &input.r, SR as u32).unwrap();
    let mix = |points: &str| {
        let cfg: Config = toml::from_str(&format!(
            "[[track]]\ninput='{}/in.wav'\ngain_db=-3.0\ngain_automate={points}\n", dir.display())).unwrap();
        render(&cfg, None, None).unwrap()
    };
    let ordered = mix("[[0.0, -40.0], [1.0, -20.0], [2.0, 0.0]]");
    assert!(ordered.l == mix("[[2.0, 0.0], [0.0, -40.0], [1.0, -20.0]]").l, "the order of the points changed the sound");
    // The curve is an absolute level: gain_db is not added to it.
    let drop = level(&input, 1.95, 2.0) - level(&ordered, 1.95, 2.0);
    assert!(drop < 1.0, "the end of the curve sits {drop:.1} dB down");
}

#[test]
fn a_kubyz_preset_does_not_depend_on_the_last_edit() {
    let track = "[[track]]\ninstrument='kubyz'\nnotes=[[0.0, 0.8, 45, 100]]\n";
    let play = |name: &str, last_edit: bool, preset: &str| {
        let dir = scratch(name);
        if last_edit {
            // Tongue ST = 7, everything else as shipped.
            let params: Vec<f64> = superduper_kubyz::PARAMS.iter()
                .map(|d| if param_name(d) == "Tongue ST" { 7.0 } else { d.default }).collect();
            let last = serde_json::json!({"version": 1, "name": "last", "params": params, "extra": {
                "harmonics": vec![1.0; 16], "formant_bw": [100.0, 120.0, 150.0], "formant_gain": [1.0, 1.0, 1.0]}});
            std::fs::create_dir_all(dir.join(".superduper-dsp/kubyz")).unwrap();
            std::fs::write(dir.join(".superduper-dsp/kubyz/last.json"), last.to_string()).unwrap();
        }
        run_binary(&dir, &format!("{track}{preset}"), &[("HOME", &dir)]).l
    };
    assert!(play("kubyz-a", false, "preset=1\n") == play("kubyz-b", true, "preset=1\n"), "last.json leaked into preset 1");
    // The planted file is one the plugin reads: without a preset it does change the sound.
    assert!(play("kubyz-c", false, "") != play("kubyz-d", true, ""), "the planted last.json is not read");
}

#[test]
fn a_morph_without_a_target_is_an_error() {
    let morph = |stage: &str, sidechain: Option<&str>| {
        let st = resolve_stage(&toml::from_str(&format!("plugin='morph'\n{stage}")).unwrap()).unwrap();
        let mut keys = render::SidechainCache::new();
        keys.publish("target", &tone(110.0, 0.4, 0.3));
        render::run_chain("", "", tone(220.0, 0.4, 0.3), &[st], sidechain, &mut keys, None, false)
    };
    assert!(morph("params={Source=0}", None).err().expect("no sidechain, render passed").contains("sidechain"));
    assert!(morph("automate={Source=[[0,2],[0.1,0]]}", None).is_err());
    for captured in ["params={Source=1}", "automate={Source=[[0,2],[0.2,0]]}", "automate={Source=[[0,0],[0.2,2]]}"] {
        let refused = morph(captured, Some("track:target")).err();
        assert!(refused.unwrap_or_else(|| panic!("{captured}: nothing captured, render passed")).contains("captured"));
    }
    // A step passes no value between its ends, and a point after the end is never played.
    assert!(morph("automate={Source=[[0,2],[0.1,2],[0.1,0]]}", Some("track:target")).is_ok());
    assert!(morph("automate={Source=[[0,2],[5,2],[6,0]]}", None).is_ok());
    assert!(morph("params={Source=0}", Some("track:target")).is_ok());
    assert!(morph("", None).is_ok(), "the model needs no key");
}

#[test]
fn a_verify_usage_error_is_not_a_verdict() {
    let bin = chain_bin();
    let code = |args: &[&str]| std::process::Command::new(&bin).args(args).output().unwrap().status.code();
    assert_eq!(code(&["verify", "only-one.toml"]), Some(3));
    assert_eq!(code(&["verify", "a.toml", "b.toml", "--question", "taste"]), Some(3));
    assert_eq!(code(&["--params", "nosuch"]), Some(1));
    assert!(verify::USAGE.contains("no verdict 3"), "the help leaves an exit code out");
}

#[test]
fn an_instrument_preset_is_recalled_by_name_too() {
    let play = |set: &str| {
        let cfg: Config = toml::from_str(&format!("[[track]]\ninstrument='pad'\nnotes=[[0.0, 0.5, 57]]\n{set}")).unwrap();
        render(&cfg, None, None).map(|a| a.l)
    };
    let name = superduper_pad::presets::PRESETS[3].name;
    let named = play(&format!("params={{Preset='{name}'}}")).unwrap();
    assert!(named == play("preset=3").unwrap(), "'{name}' is not preset 3");
    assert!(named != play("preset=0").unwrap(), "preset 3 sounds like preset 0: the test proves nothing");
    assert!(play("params={Preset='No Such Patch'}").unwrap_err().contains("No Such Patch"));
}

#[test]
fn notes_that_meet_on_one_key_all_sound() {
    let at = |s: f64| (s * SR).round() as usize;
    let evs = |notes: &[(f64, f64)]| -> Vec<(usize, usize)> {
        let notes: Vec<_> = notes.iter().map(|&(s, d)| (s, d, 45u16, 0.8)).collect();
        render::note_events(&notes, at(20.0), SR).iter().map(|n| (n.on, n.off)).collect()
    };
    // 0.3 s notes at 100 BPM: start + duration lands a hair past the next start.
    for i in 1..40 {
        let (a, b) = (i as f64 * 0.3, (i + 1) as f64 * 0.3);
        assert_eq!(evs(&[(a, 0.3), (b, 0.3)])[0].1, evs(&[(b, 0.3)])[0].0, "note {i} does not end where the next starts");
    }
    // Overlapping: one end, the latest.
    assert_eq!(evs(&[(0.0, 3.0), (1.0, 0.5)]), [(0, usize::MAX), (at(1.0), at(3.0))]);
    // And in the sound: the second note is there, after the first one's end time.
    let play = |notes: &[(f64, f64)]| {
        let notes: Vec<_> = notes.iter().map(|&(s, d)| (s, d, 45u16, 0.8)).collect();
        let motion = InstrumentMotion { preset: vec![(0.0, 1.0)], last_index: 1, ..Default::default() };
        let frames = at(3.0);
        inst_pad(&vec![(5, 0.01), (8, 0.05)], &vec![], &motion, &render::note_events(&notes, frames, SR), frames, SR).unwrap()
    };
    let held = level(&play(&[(0.0, 2.8)]), 1.8, 2.6);
    let overlapped = level(&play(&[(0.0, 1.2), (1.0, 1.8)]), 1.8, 2.6);
    assert!((held - overlapped).abs() < 6.0, "held {held:.1} dB, after an overlap {overlapped:.1} dB");
}

#[test]
fn the_registry_knows_every_sidechain_input() {
    for spec in registry().iter().filter(|s| s.key != "saturator") {
        let mut plugin = (spec.open)();
        let mut handle = plugin.plugin_handle();
        let ports = handle.get_extension::<clack_extensions::audio_ports::PluginAudioPorts>().unwrap();
        assert_eq!(spec.sidechain, ports.count(&mut handle, true) > 1, "{}", spec.key);
    }
}

#[test]
fn track_name_reaches_the_plugin_bus() {
    // Each process owns its bus. Do not change the bus of concurrent tests.
    if std::env::var_os("SDSP_TRACK_TEST_CHILD").is_none() {
        let dir = std::env::temp_dir().join(format!("sdsp-track-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("track_name_reaches_the_plugin_bus")
            .env("SDSP_TRACK_TEST_CHILD", "1").env("SUPERDUPER_BUS", dir.join("test.bus"))
            .env("HOME", &dir).env("USERPROFILE", &dir).status().unwrap();
        let _ = std::fs::remove_dir_all(dir);
        assert!(status.success());
        return;
    }
    let reader = superduper_dsp_sdk::bus::Reader::open().unwrap();
    let entry = PluginEntry::load_from_clack::<SinglePluginEntry<superduper_eq::SuperDuperEq>>(
        c"/sdsp-chain/eq").unwrap();
    let (_plugin, _) = instantiate(&entry, c"co.superduperai.eq", "Bass DI").unwrap();
    for _ in 0..100 {
        if reader.read_all().iter().any(|s| s.track == "Bass DI" && !s.is_bus()) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let tracks: Vec<_> = reader.read_all().into_iter().map(|s| s.track).collect();
    panic!("expected Bass DI, published {tracks:?}");
}
