use super::*;

/// A model swap must never drop the outgoing model on the audio thread: it lands in
/// `retired_net`, and while that slot is full the swap waits.
#[test]
fn model_swap_parks_the_old_model_instead_of_dropping_it() {
    let shared = PluginShared::new();
    let mut net = make_default_net();
    let mut held = None;
    let before = net.param_count();
    shared.queue_model(make_default_net(), "a".into(), None, DEFAULT_MODEL_RATE);
    swap_pending_model(&shared, &mut net, &mut held);
    assert!(held.is_none());
    assert!(shared.pending_net.lock().is_none(), "the new model was taken");
    assert_eq!(shared.retired_net.lock().as_ref().map(|m| m.param_count()), Some(before));

    // Second model while the first retiree is still parked: the outgoing model waits
    // in `held` (not dropped), and a third model is not taken until it has moved on.
    *shared.pending_net.lock() = Some(make_default_net());
    swap_pending_model(&shared, &mut net, &mut held);
    assert!(held.is_some(), "retired slot full: the old model must wait in held");
    *shared.pending_net.lock() = Some(make_default_net());
    swap_pending_model(&shared, &mut net, &mut held);
    assert!(shared.pending_net.lock().is_some(), "no new swap while a model is held");
    // The GUI's next queue_model frees the parked retiree off the audio thread.
    let next = shared.pending_net.lock().take().unwrap();
    shared.queue_model(next, "b".into(), None, DEFAULT_MODEL_RATE);
    swap_pending_model(&shared, &mut net, &mut held);
    assert!(shared.retired_net.lock().is_some() && held.is_some());
    assert!(shared.pending_net.lock().is_none());
}

fn run(net: &mut NamModel, st: &mut (DcBlocker, DcBlocker, superduper_synth_core::dsp_blocks::Tilt, superduper_synth_core::dsp_blocks::Tilt), input: &[f32], mix: f32) -> Vec<f32> {
    let mut out = vec![0.0; input.len()];
    let (mut a, mut b, mut c, mut d, mut e) =
        (SmoothedParam::new(0.0), SmoothedParam::new(3.0), SmoothedParam::new(0.0), SmoothedParam::new(mix), SmoothedParam::new(0.0));
    process_stereo_mono_net(net, &mut st.0, &mut st.1, &mut st.2, &mut st.3, &mut a, &mut b, &mut c, &mut d, &mut e,
        input, &mut out, None, 48_000.0, 0.0, 3.0, 0.0, mix, 0.0);
    out
}

/// One NaN or Inf sample must not poison the plugin: later blocks stay finite and
/// still carry the signal.
#[test]
fn a_nan_input_sample_does_not_latch() {
    let mut net = make_default_net();
    let mut st = Default::default();
    let mut x: Vec<f32> = (0..512).map(|i| (i as f32 * 0.06).sin() * 0.3).collect();
    x[10] = f32::NAN;
    x[20] = f32::INFINITY;
    for mix in [1.0, 0.0] {
        let y = run(&mut net, &mut st, &x, mix);
        assert!(y.iter().all(|v| v.is_finite()), "non-finite output at mix {mix}");
        let clean: Vec<f32> = (0..512).map(|i| (i as f32 * 0.06).sin() * 0.3).collect();
        let y2 = run(&mut net, &mut st, &clean, mix);
        assert!(y2.iter().all(|v| v.is_finite()));
        assert!(y2.iter().map(|v| v.abs()).fold(0.0, f32::max) > 0.01, "signal gone after the NaN");
    }
}

fn linear_nam(dir: &std::path::Path) -> std::path::PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    let p = dir.join("tiny.nam");
    std::fs::write(&p, r#"{"version":"0.5.0","architecture":"Linear","config":{"receptive_field":2,"bias":false},"weights":[0.5,0.25]}"#).unwrap();
    p
}

/// The chosen model round-trips through the project state, and `activate` reuses it
/// instead of rebuilding the default.
#[test]
fn chosen_model_survives_state_and_reactivate() {
    let dir = std::env::temp_dir().join(format!("sdsp-nam-state-{}", std::process::id()));
    let path = linear_nam(&dir);
    let a = PluginShared::new();
    let (net, name, rate) = try_load_nam(&path).unwrap();
    a.queue_model(net, name, Some(path.clone()), rate);
    let json = a.save_state_json();

    let b = PluginShared::new();
    b.load_state_json(&json).unwrap();
    assert_eq!(b.current_model_path.lock().as_deref(), Some(path.as_path()));
    assert_eq!(*b.current_model_name.lock(), "tiny");
    assert_eq!(b.startup_model().param_count(), 2, "activate must take the saved model");
    // re-activate (sample-rate change): nothing pending, the file is reloaded
    assert_eq!(b.startup_model().param_count(), 2);
    assert_eq!(*b.current_model_name.lock(), "tiny");

    // A project saved before the field existed still loads.
    let old = r#"{"version":1,"params":[0.0,3.0,0.0,1.0,0.0],"bypass":false,"active_preset":0}"#;
    let c = PluginShared::new();
    c.load_state_json(old).unwrap();
    assert!(c.current_model_path.lock().is_none());

    // The file is gone on this machine: built-in sound, but the name says so and
    // the path is kept for the next save.
    std::fs::remove_file(&path).unwrap();
    let d = PluginShared::new();
    d.load_state_json(&json).unwrap();
    assert!(d.current_model_name.lock().contains("not found"));
    assert!(d.save_state_json().contains("tiny.nam"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn refused_restore_replaces_the_running_amp() {
    let dir = std::env::temp_dir().join(format!("sdsp-nam-refused-{}", std::process::id()));
    let path = linear_nam(&dir);
    let s = PluginShared::new();
    let (mut net, name, rate) = try_load_nam(&path).unwrap();
    s.queue_model(make_default_net(), name, Some(path.clone()), rate);
    let json = s.save_state_json();
    drop(s.pending_net.lock().take());
    std::fs::write(&path, r#"{"architecture":"Unknown","config":{},"weights":[]}"#).unwrap();
    s.load_state_json(&json).unwrap();
    swap_pending_model(&s, &mut net, &mut None);
    assert_eq!(net.param_count(), make_default_net().param_count());
    assert!(s.current_model_name.lock().contains("not supported"));
    assert!(s.save_state_json().contains("tiny.nam"));
    assert_eq!(s.startup_model().param_count(), make_default_net().param_count());
    assert!(s.current_model_name.lock().contains("not supported"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn refused_file_is_distinct_from_a_missing_file() {
    let dir = std::env::temp_dir().join(format!("sdsp-nam-label-{}", std::process::id()));
    let path = linear_nam(&dir);
    let s = PluginShared::new();
    *s.current_model_path.lock() = Some(path.clone());
    let json = s.save_state_json();
    std::fs::write(&path, "{}").unwrap();
    let t = PluginShared::new();
    t.load_state_json(&json).unwrap();
    assert!(t.current_model_name.lock().contains("not supported"));
    assert_eq!(t.startup_model().param_count(), make_default_net().param_count());
    std::fs::remove_file(&path).unwrap();
    t.load_state_json(&json).unwrap();
    assert!(t.current_model_name.lock().contains("not found"));
    let _ = std::fs::remove_dir_all(dir);
}

/// A project saved with the built-in preamp chosen.
fn builtin_state() -> String {
    let s = PluginShared::new();
    s.queue_model(make_default_net(), BUILTIN_NAME.into(), None, DEFAULT_MODEL_RATE);
    s.save_state_json()
}

#[test]
fn legacy_state_uses_the_library_but_explicit_builtin_does_not() {
    // Use a private home without changing the environment of other tests.
    if std::env::var_os("SDSP_TEST_LEGACY_CHILD").is_none() {
        let dir = std::env::temp_dir().join(format!("sdsp-legacy-{}", std::process::id()));
        let root = dir.join(".superduper-dsp/nam");
        std::fs::create_dir_all(&root).unwrap();
        let run = || std::process::Command::new(std::env::current_exe().unwrap())
            .arg("legacy_state_uses_the_library_but_explicit_builtin_does_not")
            .env("SDSP_TEST_LEGACY_CHILD", "1").env_remove("SUPERDUPER_NAM_FACTORY")
            .env("HOME", &dir).env("USERPROFILE", &dir).status().unwrap().success();
        let absent = run();
        std::fs::rename(linear_nam(&root), root.join("wavenet_a1_standard.nam")).unwrap();
        let present = run();
        let _ = std::fs::remove_dir_all(dir);
        assert!(absent && present);
        return;
    }
    let builtin = builtin_state();
    let mut old: serde_json::Value = serde_json::from_str(&builtin).unwrap();
    old.as_object_mut().unwrap().remove("model_path").unwrap();
    // Saved again before activation, the open choice stays open.
    let unopened = PluginShared::new();
    unopened.load_state_json(&old.to_string()).unwrap();
    let resaved = unopened.save_state_json();
    assert!(!resaved.contains("model_path"), "{resaved}");
    let s = PluginShared::new();
    s.load_state_json(&resaved).unwrap();
    let present = superduper_synth_core::home_dir()
        .join(".superduper-dsp/nam/wavenet_a1_standard.nam").exists();
    let tube = make_default_net().param_count();
    let mut live = s.startup_model();
    assert_eq!(live.param_count(), if present { 2 } else { tube });
    // Reload a legacy session over the opposite running choice.
    let running = PluginShared::new();
    running.load_state_json(&builtin).unwrap();
    let mut now = running.startup_model();
    if !present {
        let tmp = superduper_synth_core::home_dir().join("named");
        let file = linear_nam(&tmp);
        let (net, name, rate) = try_load_nam(&file).unwrap();
        running.queue_model(net, name, Some(file), rate);
        swap_pending_model(&running, &mut now, &mut None);
    }
    running.load_state_json(&resaved).unwrap();
    swap_pending_model(&running, &mut now, &mut None);
    assert_eq!(now.param_count(), live.param_count(), "live preamp did not follow the library");
    if !present {
        assert!(!running.save_state_json().contains("model_path"), "legacy choice became explicit null");
    }
    // The same over a built-in preamp that was queued and never played.
    let queued = PluginShared::new();
    queued.queue_model(make_default_net(), BUILTIN_NAME.into(), None, DEFAULT_MODEL_RATE);
    queued.load_state_json(&resaved).unwrap();
    assert_eq!(queued.startup_model().param_count(), live.param_count());
    assert!(s.save_state_json().contains("model_path"), "activation settles the choice");
    s.load_state_json(&builtin).unwrap();
    swap_pending_model(&s, &mut live, &mut None);
    assert_eq!(live.param_count(), tube);
    assert_eq!(s.startup_model().param_count(), tube);
}

#[test]
fn nonfinite_settled_output_is_not_supported() {
    let path = std::env::temp_dir().join(format!("sdsp-overflow-{}.nam", std::process::id()));
    // Finite weights, but the head overflows on the settled hidden state.
    let mut weights = vec![1.0f32; 16];
    weights[14] = f32::MAX;
    weights[15] = f32::MAX;
    let file = serde_json::json!({"architecture":"LSTM","version":"0.5.0",
        "config":{"input_size":1,"hidden_size":1,"num_layers":1},"weights":weights});
    std::fs::write(&path, file.to_string()).unwrap();
    let s = PluginShared::new();
    let mut state: serde_json::Value = serde_json::from_str(&s.save_state_json()).unwrap();
    state["model_path"] = serde_json::json!(path);
    s.load_state_json(&state.to_string()).unwrap();
    let _ = std::fs::remove_file(path);
    assert!(s.current_model_name.lock().contains("not supported"));
    assert_eq!(s.startup_model().param_count(), make_default_net().param_count());
}

#[test]
fn pathless_restore_replaces_live_and_pending_capture() {
    let dir = std::env::temp_dir().join(format!("sdsp-pathless-{}",std::process::id()));
    let p = linear_nam(&dir);
    let s = PluginShared::new();
    let (mut live,name,rate) = try_load_nam(&p).unwrap();
    s.queue_model(try_load_nam(&p).unwrap().0,name,Some(p),rate);
    let builtin = builtin_state();
    let json: serde_json::Value = serde_json::from_str(&builtin).unwrap();
    assert_eq!(json.get("model_path"), Some(&serde_json::Value::Null));
    s.load_state_json(&builtin).unwrap();
    swap_pending_model(&s, &mut live, &mut None);
    assert!(s.current_model_path.lock().is_none());
    assert_eq!(*s.current_model_name.lock(),BUILTIN_NAME);
    assert_eq!(live.param_count(),make_default_net().param_count());
    assert!(s.pending_net.lock().is_none());
    assert_eq!(s.startup_model().param_count(),live.param_count());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn unchanged_running_file_keeps_history_but_a_rewrite_reloads() {
    let dir = std::env::temp_dir().join(format!("sdsp-unchanged-{}",std::process::id()));
    let p = linear_nam(&dir);
    let s = PluginShared::new();
    let (net,name,rate) = try_load_nam(&p).unwrap();
    s.queue_model(net,name,Some(p.clone()),rate);
    let json = s.save_state_json();
    let mut live = s.startup_model();
    live.process(1.);
    s.load_state_json(&json).unwrap();
    assert!(s.pending_net.lock().is_none(),"same file requeued");
    assert!(live.process(0.).abs() > 0.1);
    let text = std::fs::read_to_string(&p).unwrap();
    std::fs::write(&p,format!("{text} ")).unwrap();
    s.load_state_json(&json).unwrap();
    assert!(s.pending_net.lock().is_some());
    let _ = std::fs::remove_dir_all(dir);
}

/// Report a mismatch with the host.
#[test]
fn model_rate_mismatch_is_reported() {
    let dir = std::env::temp_dir().join(format!("sdsp-nam-rate-{}", std::process::id()));
    let path = linear_nam(&dir);
    let mut file: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    file["sample_rate"] = 44100.into();
    file["metadata"] = serde_json::json!({"sample_rate": 96000});
    std::fs::write(&path, file.to_string()).unwrap();
    let rate = try_load_nam(&path).unwrap().2;
    let _ = std::fs::remove_dir_all(dir);
    assert_eq!(rate, 44100.);
    assert!(rate_mismatch(48_000.0, 48_000.0).is_none());
    let w = rate_mismatch(48_000.0, 44_100.0).unwrap();
    assert!(w.contains("48.0") && w.contains("44.1") && w.contains("-8%"), "{w}");
    assert!(rate_mismatch(48_000.0, 96_000.0).unwrap().contains("+100%"));
}
