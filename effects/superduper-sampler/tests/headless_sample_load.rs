//! Headless sample selection — the fix that lets host automation / MCP /
//! producer-pal pick a sample by moving the `Sample` param, with NO GUI.
//!
//! Before this, `active_sample` was only ever swapped by the GUI dropdown
//! (`pick_sample`), so a freshly-instantiated Sampler driven purely over the
//! wire stayed empty (silent) and setting the `Sample` param did nothing.
//! `maybe_load_pending_sample` (called from `on_main_thread` + the main-thread
//! param flush) closes that gap. This test drives the exact off-GUI path.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

use superduper_sampler::{bank::PackedSample, maybe_load_pending_sample, pick_sample, refresh_library, PluginShared, P_SAMPLE};

/// Write a minimal 16-bit PCM mono WAV (a short sine) the sampler can decode.
fn write_tone_wav(path: &Path, hz: f32, secs: f32, sr: u32) {
    let n = (secs * sr as f32) as usize;
    let mut pcm = Vec::with_capacity(n * 2);
    for i in 0..n {
        let t = i as f32 / sr as f32;
        let s = (2.0 * std::f32::consts::PI * hz * t).sin() * 0.5;
        pcm.extend_from_slice(&((s * i16::MAX as f32) as i16).to_le_bytes());
    }
    let data_len = pcm.len() as u32;
    let byte_rate = sr * 2; // channels(1) * bits(16)/8
    let mut f = std::fs::File::create(path).unwrap();
    f.write_all(b"RIFF").unwrap();
    f.write_all(&(36 + data_len).to_le_bytes()).unwrap();
    f.write_all(b"WAVE").unwrap();
    f.write_all(b"fmt ").unwrap();
    f.write_all(&16u32.to_le_bytes()).unwrap(); // fmt chunk size
    f.write_all(&1u16.to_le_bytes()).unwrap(); // PCM
    f.write_all(&1u16.to_le_bytes()).unwrap(); // mono
    f.write_all(&sr.to_le_bytes()).unwrap();
    f.write_all(&byte_rate.to_le_bytes()).unwrap();
    f.write_all(&2u16.to_le_bytes()).unwrap(); // block align
    f.write_all(&16u16.to_le_bytes()).unwrap(); // bits
    f.write_all(b"data").unwrap();
    f.write_all(&data_len.to_le_bytes()).unwrap();
    f.write_all(&pcm).unwrap();
}

fn unique_tmp() -> PathBuf {
    std::env::temp_dir().join(format!("sdsp_sampler_headless_{}", std::process::id()))
}

#[test]
fn headless_param_change_loads_the_sample() {
    // Isolated sample root with one decodable WAV.
    let root = unique_tmp();
    let pack = root.join("testpack");
    std::fs::create_dir_all(&pack).unwrap();
    write_tone_wav(&pack.join("tone.wav"), 220.0, 0.1, 44_100);

    let shared = PluginShared::new();
    // Point the sampler at our temp root only, then scan.
    *shared.inner.sample_roots.lock() = vec![root.clone()];
    let count = refresh_library(&shared.inner);
    assert_eq!(count, 1, "library should have found exactly our one WAV");

    // Nothing loaded yet — the fresh-instance silent state.
    assert_eq!(shared.inner.current_index.load(Ordering::Relaxed), -1);
    assert!(shared.inner.active_sample.lock().samples.is_empty());

    // Simulate the host / MCP moving the Sample param to index 0.
    shared.inner.params[P_SAMPLE].store(0.0, Ordering::Relaxed);
    // The off-GUI decode path (what on_main_thread / flush now call).
    maybe_load_pending_sample(&shared.inner);

    assert_eq!(
        shared.inner.current_index.load(Ordering::Relaxed),
        0,
        "Sample param should have driven a load of index 0"
    );
    assert!(
        !shared.inner.active_sample.lock().samples.is_empty(),
        "active_sample must now hold decoded audio, not the empty default"
    );

    // Out-of-range automation value clamps to the last sample, not silence.
    shared.inner.params[P_SAMPLE].store(999.0, Ordering::Relaxed);
    maybe_load_pending_sample(&shared.inner);
    assert_eq!(
        shared.inner.current_index.load(Ordering::Relaxed),
        0,
        "out-of-range index should clamp to the only sample (0)"
    );

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn unreadable_wav_is_read_again_only_when_the_slot_or_the_file_changes() {
    let root = unique_tmp().with_extension("unreadable");
    let pack = root.join("testpack");
    std::fs::create_dir_all(&pack).unwrap();
    let (bad, good) = (pack.join("a_bad.wav"), pack.join("b_good.wav"));
    write_tone_wav(&good, 220.0, 0.1, 44_100);
    let tone = std::fs::read(&good).unwrap();
    // A file of the same length, so only its time can tell it changed. The
    // tone goes in behind the loader's back: a second read would load it.
    let t0 = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    let write_at = |bytes: &[u8], secs: u64| {
        std::fs::write(&bad, bytes).unwrap();
        let f = std::fs::File::options().write(true).open(&bad).unwrap();
        f.set_modified(t0 + std::time::Duration::from_secs(secs)).unwrap();
    };
    let junk = vec![0u8; tone.len()];
    write_at(&junk, 0);

    let shared = PluginShared::new();
    *shared.inner.sample_roots.lock() = vec![root.clone()];
    assert_eq!(refresh_library(&shared.inner), 2);
    let step = |slot: f32| {
        shared.inner.params[P_SAMPLE].store(slot, Ordering::Relaxed);
        maybe_load_pending_sample(&shared.inner);
        shared.inner.current_index.load(Ordering::Relaxed)
    };

    assert_eq!(step(0.0), -1, "junk does not load");
    write_at(&tone, 0);
    assert_eq!(step(0.0), -1, "the unreadable file was read again on the next tick");
    write_at(&tone, 5);
    assert_eq!(step(0.0), 0, "a changed file is tried again");

    // The slot moving away and back is a new try too.
    write_at(&junk, 10);
    assert_eq!(step(1.0), 1);
    assert_eq!(step(0.0), 1, "junk does not load");
    write_at(&tone, 10);
    assert_eq!(step(0.0), 1);
    assert_eq!(step(1.0), 1);
    assert_eq!(step(0.0), 0, "a slot picked again is tried again");

    // So is one left for another sample that loaded in between.
    write_at(&junk, 15);
    assert_eq!(step(1.0), 1);
    assert_eq!(step(0.0), 1, "junk does not load");
    write_at(&tone, 15);
    pick_sample(&shared.inner, 1).unwrap();
    assert_eq!(step(0.0), 0, "the old failure outlived a load that worked");
    let _ = std::fs::remove_dir_all(&root);
}

/// The loader thread is still decoding the previous slot when activate() loads
/// the current one: it must not swap its late sample in afterwards. A named
/// pipe is the slow file, it decodes when the test feeds it.
#[cfg(unix)]
#[test]
fn a_late_load_does_not_replace_the_current_sample() {
    let root = unique_tmp().with_extension("late");
    std::fs::create_dir_all(&root).unwrap();
    let (slow, good) = (root.join("a_slow.wav"), root.join("b_good.wav"));
    write_tone_wav(&good, 220.0, 0.1, 44_100);
    assert!(std::process::Command::new("mkfifo").arg(&slow).status().unwrap().success());

    let shared = PluginShared::new().shared_handle();
    *shared.library.lock() = [&slow, &good].map(|p| PackedSample { pack: "p".into(), path: p.clone() }).to_vec();
    shared.params[P_SAMPLE].store(0.0, Ordering::Relaxed);
    let s = shared.clone();
    let loader = std::thread::spawn(move || maybe_load_pending_sample(&s));
    // Opening the write end returns once the loader has the pipe open.
    let mut feed = std::fs::File::options().write(true).open(&slow).unwrap();

    shared.params[P_SAMPLE].store(1.0, Ordering::Relaxed);
    let s = shared.clone();
    let activate = std::thread::spawn(move || maybe_load_pending_sample(&s));
    std::thread::sleep(std::time::Duration::from_millis(300));
    feed.write_all(&std::fs::read(&good).unwrap()).unwrap();
    drop(feed);
    loader.join().unwrap();
    activate.join().unwrap();

    assert_eq!(shared.active_sample.lock().source_path, good, "the late load of the old slot won");
    assert_eq!(shared.current_index.load(Ordering::Relaxed), 1);
    let _ = std::fs::remove_dir_all(&root);
}
