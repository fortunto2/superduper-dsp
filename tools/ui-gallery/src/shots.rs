//! Render README screenshots using the same plugin windows as film mode.
use crate::film::{window, WINDOWS};
use egui_kittest::Harness;
use image::{imageops, ImageEncoder};
use std::path::Path;
use std::sync::atomic::Ordering::Relaxed;

const RATE: f32 = 48_000.;
const BLOCK: usize = 800;
const FRAMES: usize = 124;
const SAMPLES: usize = FRAMES * BLOCK;
const SECONDS: f32 = SAMPLES as f32 / RATE;

// Leave true-peak headroom on the loudest kick.
fn effect_sample(t: f32) -> f32 {
    crate::demo_sample(t) * 0.68
}

/// `shots <out_dir> [plugin...] [--size WxH] [--light] [--set Param=value]...`: a size other than the
/// plugin's default, or the daylight theme (this process only, `ui.json` is not
/// touched), for checking a window at its MIN / MAX sizes. The file name then
/// carries them: `compressor-540x380-light.png`.
pub fn run(args: &[String]) -> Result<(), String> {
    let mut size = None;
    let mut light = false;
    let mut sets: Vec<(String, f32)> = Vec::new();
    let mut rest = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--light" => light = true,
            "--set" => {
                let v = it.next().ok_or("--set needs Param=value")?;
                let (k, x) = v.split_once('=').ok_or("--set needs Param=value")?;
                sets.push((k.to_string(), x.parse::<f32>().map_err(|e| e.to_string())?));
            }
            "--size" => {
                let v = it.next().ok_or("--size needs WxH")?;
                let (w, h) = v.split_once('x').ok_or("--size needs WxH")?;
                size = Some((w.parse::<u32>().map_err(|e| e.to_string())?, h.parse::<u32>().map_err(|e| e.to_string())?));
            }
            _ => rest.push(a.clone()),
        }
    }
    if light {
        superduper_synth_core::ui_kit::use_theme(superduper_synth_core::ui_kit::Theme::Light);
    }
    let (dir, names) = rest.split_first().ok_or("expected <out_dir> [plugin...]")?;
    let dir = Path::new(dir);
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let all: Vec<String> = if names.is_empty() { WINDOWS.iter().map(|(n, _)| n.to_string()).collect() } else { names.to_vec() };
    for name in all {
        render(dir, &name, size, light, &sets)?;
    }
    Ok(())
}

fn note(t: f32) -> f32 {
    let hz = [110., 164.81, 220., 277.18, 329.63, 220., 164.81, 110.][(t * 4.) as usize % 8];
    let age = t % 0.25;
    let phase = std::f32::consts::TAU * hz * age;
    let envelope = (age * 150.).min(1.) * (-age * 5.).exp();
    envelope
        * (1..=12)
            .map(|k| 0.45 * (phase * k as f32).sin() / k as f32)
            .sum::<f32>()
}

fn render(dir: &Path, name: &str, size: Option<(u32, u32)>, light: bool, sets: &[(String, f32)]) -> Result<(), String> {
    let w = window(name, true)?;
    for (k, v) in sets {
        let i = w.defs.iter().position(|d| std::str::from_utf8(d.name).unwrap_or("").trim_end_matches('\0') == k)
            .ok_or_else(|| format!("{name} has no parameter `{k}`"))?;
        (w.set)(i, *v);
    }
    let (width, height) = size.unwrap_or(w.size);
    let mut draw = w.draw;
    let mut style = Some(w.style);
    let block = if name == "compressor" {
        BLOCK / 2
    } else {
        BLOCK
    };
    let mut harness = Harness::builder()
        .with_size(egui::vec2(width as f32, height as f32))
        .with_pixels_per_point(2.0)
        .with_step_dt(block as f32 / RATE)
        .wgpu()
        .build_state(
            move |ctx, _: &mut ()| {
                if let Some(install) = style.take() {
                    install(ctx);
                }
                draw(ctx);
            },
            (),
        );
    let instrument = matches!(
        name,
        "ambient" | "drum" | "kubyz" | "pad" | "sampler" | "wave" | "wind"
    );
    for frame in 0..SAMPLES / block {
        for i in 0..block {
            let t = (frame * block + i) as f32 / RATE;
            let dry = if instrument {
                note(t)
            } else {
                effect_sample(t)
            };
            // Give the compressor's input/output history a compressed reference.
            let wet = if name == "compressor" {
                0.12 * (dry / 0.12).tanh()
            } else {
                dry
            };
            (w.push)(wet, dry, None);
        }
        harness.step();
    }
    let img = harness.render()?;
    let mut bytes = png(&img)?;
    if bytes.len() > 400_000 {
        bytes = png(&imageops::resize(
            &img,
            width,
            height,
            imageops::FilterType::Lanczos3,
        ))?;
    }
    let mut file = name.to_string();
    if let Some((w, h)) = size {
        file += &format!("-{w}x{h}");
    }
    if light {
        file += "-light";
    }
    for (k, v) in sets {
        file += &format!("-{}{v}", k.to_lowercase().replace(' ', ""));
    }
    println!("{file}: {} bytes", bytes.len());
    std::fs::write(dir.join(format!("{file}.png")), bytes).map_err(|e| e.to_string())
}

fn png(img: &image::RgbaImage) -> Result<Vec<u8>, String> {
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    let mut bytes = Vec::new();
    PngEncoder::new_with_quality(&mut bytes, CompressionType::Best, FilterType::Adaptive)
        .write_image(
            img,
            img.width(),
            img.height(),
            image::ExtendedColorType::Rgba8,
        )
        .map_err(|e| e.to_string())?;
    Ok(bytes)
}

// These displays read plugin-specific data in addition to the shared scope.
pub(super) fn sampler(s: &superduper_sampler::SharedParams) {
    use superduper_sampler::bank::{SampleData, PEAK_BUCKETS};
    let samples: Vec<_> = (0..PEAK_BUCKETS * 48)
        .map(|i| note(i as f32 / RATE))
        .collect();
    let peaks = samples
        .chunks_exact(48)
        .map(|chunk| {
            chunk
                .iter()
                .fold((0f32, 0f32), |(lo, hi), &x| (lo.min(x), hi.max(x)))
        })
        .collect();
    s.library
        .lock()
        .push(superduper_sampler::bank::PackedSample {
            pack: "Demo".into(),
            path: "Arpeggio.wav".into(),
        });
    s.current_index
        .store(0, std::sync::atomic::Ordering::Relaxed);
    *s.active_sample.lock() = SampleData {
        display_name: "Arpeggio".into(),
        source_path: Default::default(),
        sample_rate: 48000,
        channels: 1,
        samples,
        peaks,
        detected_pitch_hz: None,
    }
    .into();
}

pub(super) fn midi(s: &superduper_audio2midi::SharedParams) {
    use superduper_audio2midi::{Note, NoteSet, Record};
    let notes: Vec<_> = [45, 52, 57, 61, 64, 57, 52, 45]
        .into_iter()
        .enumerate()
        .map(|(i, midi)| {
            let start = i as f64 * 0.25;
            Note {
                start,
                end: start + 0.23,
                midi,
                vel: 0.8,
                velocity: 102,
                string: None,
                fret: None,
            }
        })
        .collect();
    let set = NoteSet::from_notes(&notes);
    s.publish(
        Some(
            Record {
                settings: Default::default(),
                take_start: 0.,
                duration: 2.,
                tempo: 120.,
                notes,
                midi_path: None,
                json_path: None,
            }
            .into(),
        ),
        set.into(),
    );
}

fn demo_audio() -> Vec<f32> {
    (0..SAMPLES)
        .map(|i| effect_sample(i as f32 / RATE))
        .collect()
}

pub(super) fn soothe(s: &superduper_soothe::SharedParams) {
    use superduper_soothe::*;
    let get = |i: usize| s.params[i].load(Relaxed);
    let p = BlockParams {
        amount: get(P_AMOUNT),
        sens: get(P_SENS),
        mix: get(P_MIX),
        output_db: get(P_OUTPUT),
        ratio: 0.7,
        attack_ms: get(P_ATTACK),
        release_ms: get(P_RELEASE),
    };
    let mut engine = Engine::new(
        RATE,
        get(P_LO),
        get(P_HI),
        get(P_Q),
        p.amount,
        p.sens,
        p.mix,
        p.output_db,
    );
    for input in demo_audio().chunks_exact(BLOCK) {
        engine.process_block(
            input,
            input,
            &mut [0.; BLOCK],
            None,
            &p,
            &[0.; N_BANDS],
            None,
        );
    }
    for i in 0..N_BANDS {
        s.band_freq_hz[i].store(engine.band_centres()[i], Relaxed);
        s.band_cut_db[i].store(engine.cut_db()[i], Relaxed);
    }
}

pub(super) fn vocoder(s: &superduper_vocoder::SharedParams) {
    use superduper_vocoder::*;
    let load = |i: usize| s.params[i].load(Relaxed);
    let params = dsp::VocParams {
        attack_ms: load(P_ATTACK),
        release_ms: load(P_RELEASE),
        source: load(P_SOURCE).round() as u32,
        wave: load(P_WAVE).round() as u32,
        band_count: dsp::band_count_from_param(load(P_BANDS).round() as u32),
        pitch_source: load(P_PITCH_SOURCE).round() as u32,
        notes: [-1; dsp::MAX_VOICES],
        pitch_offset_semi: load(P_PITCH),
        detune_cents: load(P_DETUNE),
        formant_semi: load(P_FORMANT),
        unvoiced: load(P_UNVOICED),
        drive: load(P_DRIVE),
        mix: load(P_MIX),
        output_lin: 10f32.powf(load(P_OUTPUT) / 20.0),
        mode: load(P_MODE).round() as u32,
        detail: load(P_DETAIL).round() as u32,
        bypassed: false,
    };
    let mut engine = dsp::Vocoder::new(RATE);
    for input in demo_audio().chunks_exact(BLOCK) {
        engine.process_stereo(
            input,
            input,
            &mut [0.; BLOCK],
            &mut [0.; BLOCK],
            &[],
            &[],
            &params,
        );
    }
    s.viz.write_bars(engine.viz_bars(), params.band_count);
}

pub(super) fn morph(s: &superduper_morph::SharedParams) {
    use superduper_morph::{engine::*, *};
    use superduper_synth_core::timbre::FrameMode;
    let p = |i: usize| s.params[i].load(Relaxed);
    let settings = Settings {
        morph: p(P_MORPH),
        vowels: p(P_VOWELS),
        breath: p(P_BREATH),
        tilt_db_oct: p(P_TILT),
        mix: p(P_MIX),
        output_db: p(P_OUTPUT),
        source: Source::from_param(p(P_SOURCE)),
        harmonic: p(P_MODE) < 0.5,
    };
    let mut e = MorphEngine::new(RATE, targets::kubyz_model(p(P_TARGET) as usize));
    for i in 0..SAMPLES {
        let x = note(i as f32 / RATE);
        e.process(x, x, 0., 0., &settings);
    }
    let l = &s.live;
    l.f0.store(e.frame.f0, Relaxed);
    l.voiced.store(e.frame.voiced, Relaxed);
    l.mode.store(
        match e.mode {
            FrameMode::Pass => 0,
            FrameMode::Harmonic => 1,
            FrameMode::Envelope => 2,
        },
        Relaxed,
    );
    l.n.store(e.gains.show_n as u32, Relaxed);
    for k in 0..e.gains.show_n {
        l.voice[k].store(e.gains.show_voice[k], Relaxed);
        l.target[k].store(e.gains.show_target[k], Relaxed);
        l.out[k].store(e.gains.show_out[k], Relaxed);
    }
}

pub(super) fn double(s: &superduper_double::SharedParams) {
    use superduper_double::*;
    let p = params_from(&s.params, false, 1.);
    let mut engine = Doubler::new(RATE, BLOCK);
    engine.prime(&p);
    for frame in 0..FRAMES {
        let x: [f32; BLOCK] = std::array::from_fn(|i| note((frame * BLOCK + i) as f32 / RATE));
        engine.process(&x, &x, &mut [0.; BLOCK], &mut [0.; BLOCK], &p);
    }
    s.detected_hz.store(engine.tracked_hz(), Relaxed);
    for i in 0..MAX_VOICES {
        if let Some((delay, cents)) = engine.voice_readout(i) {
            s.voice_delay_ms[i].store(delay, Relaxed);
            s.voice_cents[i].store(cents, Relaxed);
        }
    }
}

fn levels(
    short: &atomic_float::AtomicF32,
    integrated: &atomic_float::AtomicF32,
    peak: &atomic_float::AtomicF32,
) -> f32 {
    use superduper_synth_core::loudness::{LoudnessMeter, TruePeakDetector};
    let mut meter = LoudnessMeter::new(RATE);
    let mut detector = TruePeakDetector::new();
    for x in demo_audio().into_iter().cycle().take(4 * 48000) {
        meter.process_stereo(x, x);
        detector.process_stereo(x, x);
    }
    short.store(meter.short_term_lufs(), Relaxed);
    integrated.store(meter.integrated_lufs(), Relaxed);
    peak.store(detector.dbtp(), Relaxed);
    meter.momentary_lufs()
}

pub(super) fn spectrum(s: &superduper_spectrum::SharedParams) {
    use superduper_spectrum::*;
    let momentary = levels(&s.lufs_short_term, &s.lufs_integrated, &s.true_peak_dbtp);
    s.lufs_momentary.store(momentary, Relaxed);
    s.params[P_MODE].store(2., Relaxed);
    s.params[P_WINDOW].store(2., Relaxed);
}

pub(super) fn limiter(s: &superduper_limiter::SharedParams) {
    levels(&s.lufs_short_term, &s.lufs_integrated, &s.true_peak_dbtp);
}

// Host readouts for the demo at the final frame.

pub(super) fn stretch(s: &superduper_stretch::SharedParams) {
    use superduper_stretch::*;
    apply_preset_idx(s, 5);
    let phase = SECONDS / superduper_synth_core::paulstretch::BUFFER_SECONDS;
    s.write_phase.store(phase, Relaxed);
    s.read_phase
        .store(phase / s.params[P_STRETCH].load(Relaxed), Relaxed);
}

pub(super) fn granular(s: &superduper_granular::SharedParams) {
    use superduper_granular::*;
    apply_preset_idx(s, 2);
    let overlap = s.params[P_DENSITY].load(Relaxed) * s.params[P_SIZE].load(Relaxed) / 1000.;
    s.live_grains.store(overlap.round() as u32, Relaxed);
    s.write_phase.store(
        SECONDS / superduper_synth_core::granular::BUFFER_SECONDS,
        Relaxed,
    );
}

pub(super) fn looper(s: &superduper_looper::SharedParams) {
    s.track_state[0].store(
        superduper_looper::track::TrackState::Playing as u32,
        Relaxed,
    );
    s.layer_count[0].store(1, Relaxed);
    s.track_progress[0].store(SECONDS * s.host_bpm.load(Relaxed) / 60. / 8., Relaxed);
}

pub(super) fn harmonic(s: &superduper_harmonic::SharedParams) {
    s.detected_f0.store(220., Relaxed);
}

pub(super) fn tune(s: &superduper_tune::SharedParams) {
    s.detected_hz.store(220., Relaxed);
}
