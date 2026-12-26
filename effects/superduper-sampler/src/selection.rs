use super::*;

pub fn step_sample(shared: &SharedParamsInner, allowed: &[usize], delta: i32) -> Result<String, String> {
    let want = shared.params[P_SAMPLE].load(Ordering::Relaxed).round() as i32;
    let pos = allowed.iter().position(|&i| i as i32 == want).unwrap_or(0);
    if allowed.is_empty() { return Err("no samples".into()); }
    pick_sample(shared, allowed[(pos as i32 + delta).rem_euclid(allowed.len() as i32) as usize])
}

/// Queue a GUI pick for the existing loader. Never wait for disk or load_lock.
pub fn pick_sample(shared: &SharedParamsInner, idx: usize) -> Result<String, String> {
    let lib = shared.library.lock();
    let entry = lib.get(idx).ok_or_else(|| format!("sample index {idx} out of range"))?;
    *shared.failed.lock() = None;
    clear_request(shared);
    shared.params[P_SAMPLE].store(idx as f32, Ordering::Relaxed);
    shared.dirty_params[P_SAMPLE].store(true, Ordering::Release);
    Ok(entry.path.display().to_string())
}

/// GUI helper: rerun the folder scan using the user's edited folder
/// list and refresh the library. Returns the new entry count.
pub fn refresh_library(shared: &SharedParamsInner) -> usize {
    let folders = shared.sample_roots.lock().clone();
    let entries = scan_folders(&folders);
    let count = entries.len();
    let mut lib = shared.library.lock();
    let index = |path: &PathBuf| entries.iter().position(|e| &e.path == path);
    // Keep the playing file and any different pending request by path.
    let active = index(&shared.active_sample.lock().source_path);
    shared.current_index.store(active.map_or(-1, |i| i as i32), Ordering::Relaxed);
    let sample = &shared.params[P_SAMPLE];
    let old = sample.load(Ordering::Relaxed);
    let want = old.round() as i32;
    let mut missing = shared.missing.lock();
    let selected = missing.take().filter(|(i, _)| *i == want).map(|(_, path)| path)
        .or_else(|| lib.get((want as usize).min(lib.len().saturating_sub(1)))
            .filter(|_| want >= 0).map(|e| e.path.clone()));
    if let Some(next) = selected.as_ref().and_then(index) {
        if old.round() as usize != next &&
            sample.compare_exchange(old, next as f32, Ordering::AcqRel, Ordering::Relaxed).is_ok() {
            shared.dirty_params[P_SAMPLE].store(true, Ordering::Release);
        }
    } else {
        *missing = selected.map(|path| (want, path));
    }
    shared.notified.store(-1, Ordering::Relaxed);
    *lib = entries;
    count
}

// Check the same request both before decoding and before publishing it.
pub(super) fn blocked(s: &SharedParamsInner, want: i32) -> bool {
    let mut missing = s.missing.lock();
    if missing.as_ref().is_some_and(|(i, _)| *i == want) { return true; }
    *missing = None;
    false
}

// A state load explicitly chooses the slot, even when its number is unchanged.
pub(super) fn recalled(s: &SharedParamsInner) {
    // Serialize with the decoder's final slot check and publication.
    let _lib = s.library.lock();
    clear_request(s);
}

fn clear_request(s: &SharedParamsInner) {
    *s.missing.lock() = None;
    s.notified.store(-1, Ordering::Release);
}

pub(super) fn should_notify(s: &SharedParamsInner, want: i32) -> bool {
    let pending = want >= 0 && want != s.current_index.load(Ordering::Relaxed);
    let key = if pending { want } else { -1 };
    s.notified.load(Ordering::Acquire) != key && s.notified.swap(key, Ordering::AcqRel) != key && pending
}

#[test]
fn missing_slot_wakes_once_until_recalled() {
    let s = PluginShared::new();
    *s.missing.lock() = Some((1, "lost.wav".into()));
    assert!(should_notify(&s, 1));
    for _ in 0..100 { assert!(!should_notify(&s, 1)); }
    assert!(blocked(&s, 1));
    recalled(&s);
    assert!(should_notify(&s, 1));
    assert!(!blocked(&s, 1));
}

#[cfg(test)]
thread_local! {
    pub(super) static FIXTURE: std::cell::Cell<Option<SharedParams>> = const { std::cell::Cell::new(None) };
}

#[test]
fn finishing_decoder_still_sees_missing_slot() {
    let s = PluginShared::new();
    *s.missing.lock() = Some((1, "B.wav".into()));
    s.params[P_SAMPLE].store(1., Ordering::Relaxed);
    let decoder = s.library.lock();
    let want = s.params[P_SAMPLE].load(Ordering::Relaxed) as i32;
    let (tx, rx) = std::sync::mpsc::sync_channel(0);
    std::thread::scope(|scope| {
        let shared = &s;
        scope.spawn(move || {
            shared.params[P_SAMPLE].store(0., Ordering::Relaxed);
            tx.send(()).unwrap();
            recalled(shared);
        });
        rx.recv().unwrap();
        // Hold the marker while handing the library to recall. Observe the
        // actual lock order from outside. The deadline only bounds a broken test.
        let marker = s.missing.lock();
        let prevented = marker.as_ref().is_some_and(|(i, _)| *i == want);
        drop(decoder);
        let until = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while !s.library.is_locked() && std::time::Instant::now() < until {
            std::thread::yield_now();
        }
        let serialized = s.library.is_locked();
        drop(marker);
        assert!(prevented && serialized, "C would publish over A");
    });
    assert!(s.missing.lock().is_none());
}

#[test]
fn plugin_state_load_reopens_same_slot() {
    struct Target;
    impl sdsp_test_kit::PluginUnderTest for Target {
        type Plugin = SuperDuperSampler;
        const ID: &'static std::ffi::CStr = c"co.superduperai.sampler";
    }
    let s = PluginShared::new();
    *s.missing.lock() = Some((0, "lost.wav".into()));
    FIXTURE.set(Some(s.inner.clone()));
    // The host saves and loads the plugin's own state before activation.
    sdsp_test_kit::host::render_case::<Target>(48000., 1, &[0.], Some(&[0.]), None,
        &[], |_,_| {}, false, &[], &[(0, false)], 1);
    assert!(s.missing.lock().is_none(), "state load left the missing marker");
}
