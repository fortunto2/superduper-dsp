//! Enforce the "never inside `process()`" rules that CLAUDE.md writes down.
//!
//! Eight of the fifteen findings in the 2026-08-14 architecture review were
//! violations of rules this repo already documents: no heap allocation, no
//! mutex, no file I/O, no panicking. Documentation caught none of them — they
//! were introduced one plugin at a time and found months later by reading the
//! code. This test reads it instead, on every `cargo test`.
//!
//! It is a lexical scan, not a borrow-checker: it extracts each `fn process(`
//! body from every plugin crate and looks for the forbidden constructs. That
//! misses anything hidden behind a helper call, so it is a floor, not a
//! guarantee. It still would have caught the LinEQ FIR rebuild, the Looper's
//! per-block `vec!`, the NAM model clone and the Drum note logging.

use std::path::{Path, PathBuf};

/// (needle, why it is banned, allowed exceptions by crate name)
const BANNED: &[(&str, &str, &[&str])] = &[
    ("vec![", "heap allocation — pre-allocate in activate()", &[]),
    (".to_vec()", "heap allocation", &[]),
    // Added after the counting allocator in sdsp-test-kit found five instruments
    // collecting their channel list into a Vec every block — invisible to this
    // scan, because `.collect()` does not look like an allocation.
    (".collect()", "heap allocation — iterate instead of collecting", &[]),
    ("Vec::new()", "heap allocation", &[]),
    ("Box::new(", "heap allocation", &[]),
    ("format!(", "heap allocation", &[]),
    (".lock()", "blocking mutex — use try_lock or atomics", &[]),
    ("slog!(", "file I/O + mutex; see sdk/src/log.rs", &[]),
    ("println!(", "syscall", &[]),
    (".unwrap()", "panic in the audio callback", &[]),
    (".expect(", "panic in the audio callback", &[]),
    ("panic!(", "panic in the audio callback", &[]),
    ("assert_eq!(", "panic in the audio callback", &[]),
];

fn effects_dir() -> PathBuf {
    // sdk/tests/ → repo root
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("sdk has a parent")
        .join("effects")
}

/// Extract the body of every `fn process(` in `src`, by brace matching.
fn process_bodies(src: &str) -> Vec<(usize, String)> {
    bodies(src, "fn process(")
}

fn bodies(src: &str, signature: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let bytes = src.as_bytes();
    let mut from = 0;
    while let Some(rel) = src[from..].find(signature) {
        let start = from + rel;
        // Find the opening brace of the body (skip the signature).
        let Some(brace_rel) = src[start..].find('{') else { break };
        let brace = start + brace_rel;
        let mut depth = 0usize;
        let mut end = brace;
        for (i, &b) in bytes.iter().enumerate().skip(brace) {
            match b {
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        end = i;
                        break;
                    }
                }
                _ => {}
            }
        }
        let line = src[..start].matches('\n').count() + 1;
        out.push((line, src[brace..=end].to_string()));
        from = end.max(start + 1);
    }
    out
}

/// Strip `//` comments so a rule quoted in prose doesn't trip the scan.
fn strip_comments(body: &str) -> String {
    body.lines()
        .map(|l| match l.find("//") {
            Some(i) => &l[..i],
            None => l,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The queue is for host output only. Detect incoming automation from
/// value snapshots, even if no edit is pending (the old LinEQ bug).
#[test]
fn edits_leave_through_one_door_and_restore_cancels_them() {
    let helper = include_str!("../src/lib.rs");
    assert!(strip_comments(helper).contains("dirty_params.restore("));
    let mut offenders = Vec::new();
    let mut scanned = 0;
    for entry in std::fs::read_dir(effects_dir()).expect("effects/ exists") {
        let dir = entry.expect("readable entry").path();
        let lib = dir.join("src/lib.rs");
        if !lib.is_file() {
            continue;
        }
        let crate_name = dir.file_name().unwrap().to_string_lossy().to_string();
        let src = std::fs::read_to_string(&lib).expect("readable lib.rs");
        let code = strip_comments(&src);
        if src.contains("dirty_params") && !code.contains("simple_state_impl!") && !code.contains("dirty_params.restore(") {
            offenders.push(format!("{crate_name} does not cancel pending edits on state load"));
        }
        if src.contains("dirty_params") && (code.matches("dirty_params.close()").count() != 2 || !code.contains("dirty_params.flush_main(")
            || !code.contains("dirty_params.flush_audio(")
            || !code.contains("dirty_params.restart()")) {
            offenders.push(format!("{crate_name} lacks edit teardown, flush or restart"));
        }
        if crate_name == "superduper-drum" && !bodies(&code, "dirty_params.restore(")
            .iter().any(|(_, store)| store.contains("pads::mark_kit_applied(")) {
            offenders.push(format!("{crate_name} must mark the kit before releasing the restore gate"));
        }
        for (_, ports) in bodies(&code, "impl PluginNotePortsImpl") {
            let count = bodies(&ports, "fn count(")[0].1.split_whitespace().collect::<String>();
            if count == "{ifis_input{1}else{0}}" { continue; }
            let test = std::fs::read_to_string(dir.join("tests/quality.rs")).unwrap();
            if !strip_comments(&test).contains("check_note_priority!(")
                || !process_bodies(&code).iter().any(|(_, body)| body.contains("emit_after_notes(")
                    && !body.contains("begin_events(") && !body.contains("emit_param_edits(")) {
                offenders.push(format!("{crate_name} must send notes first and run the four-slot test"));
            }
        }
        // An instrument has its own order of taking and sending, and a store hidden in a helper is not
        // seen here: the test through its real process() is what proves it.
        if src.contains("dirty_params") && !code.contains("begin_events(") && !code.contains("stereo_block(") {
            let test = std::fs::read_to_string(dir.join("tests/quality.rs")).unwrap();
            if !strip_comments(&test).contains("check_hand_wins!(") {
                offenders.push(format!("{crate_name} must run check_hand_wins!"));
            }
        }
        let calls = ["emit_param_edits(", "emit_after_notes(", "begin_events(", "stereo_block("];
        let bodies = process_bodies(&src);
        if src.contains("dirty_params") && !bodies.iter().any(|(_, b)| calls.iter().any(|c| strip_comments(b).contains(c))) {
            offenders.push(format!("{crate_name}/src/lib.rs keeps dirty_params and process() never sends them"));
        }
        for (line, body) in bodies {
            let code = strip_comments(&body);
            // One door to the host: `emit_param_edits`, which the effects reach
            // through `begin_events`. A hand-written loop gets the order of
            // Begin, Value and End wrong (eight instruments did, 2026-12-25).
            for own in ["ParamValueEvent::new(", "ParamGestureBeginEvent::new(", "ParamGestureEndEvent::new("] {
                if code.contains(own) {
                    offenders.push(format!("{crate_name}/src/lib.rs:{line} sends its own {own}..): use emit_param_edits"));
                }
            }
            // And one door in: a plain store takes the lane's old value over an edit the host has
            // not heard yet. After it, since sending an edit lets the host's values in again.
            for own in ["apply_param_events(", ".value() as f32, "] {
                if code.contains(own) {
                    offenders.push(format!("{crate_name}/src/lib.rs:{line} stores host values with {own}..): use apply_host_values"));
                }
            }
            // For the whole block at once, or for each event at its sample.
            let taken = code.rfind("apply_host_values(").or_else(|| code.rfind("events.input.batch()"));
            let sent = ["emit_param_edits(", "emit_after_notes("].iter().filter_map(|t| code.find(t)).min();
            if taken.zip(sent).is_some_and(|(t, s)| s < t) {
                offenders.push(format!("{crate_name}/src/lib.rs:{line} sends edits before it takes the host's values"));
            }
            if calls.iter().any(|c| code.contains(c)) { scanned += 1; }
            if code.contains("dirty_params.") {
                offenders.push(format!("{crate_name}/src/lib.rs:{line} accesses the edit queue directly in process"));
            }
        }
    }
    assert!(scanned > 20, "expected every plugin to emit its edits, only saw {scanned}");
    assert!(
        offenders.is_empty(),
        "host edit queue violations:\n  {}",
        offenders.join("\n  ")
    );
}

#[test]
fn process_bodies_obey_the_rt_rules() {
    let mut violations = Vec::new();
    let mut scanned = 0;

    for entry in std::fs::read_dir(effects_dir()).expect("effects/ exists") {
        let dir = entry.expect("readable entry").path();
        let lib = dir.join("src/lib.rs");
        if !lib.is_file() {
            continue;
        }
        let crate_name = dir.file_name().unwrap().to_string_lossy().to_string();
        let src = std::fs::read_to_string(&lib).expect("readable lib.rs");
        for (line, body) in process_bodies(&src) {
            scanned += 1;
            let code = strip_comments(&body);
            for (needle, why, exempt) in BANNED {
                if exempt.contains(&crate_name.as_str()) {
                    continue;
                }
                if code.contains(needle) {
                    violations.push(format!(
                        "{crate_name}/src/lib.rs:{line} process() contains `{needle}` — {why}"
                    ));
                }
            }
        }
    }

    assert!(scanned > 20, "expected to scan every plugin, only saw {scanned}");
    assert!(
        violations.is_empty(),
        "RT-safety rules violated inside process():\n  {}\n\n\
         These are the rules in superduper-dsp/CLAUDE.md (\"DSP code style rules — \
         never violate inside process()\"). Move the work to activate() or to the \
         main thread via request_callback(), or hand it over with try_lock.",
        violations.join("\n  ")
    );
}

/// Reset can silence both paths for longer than the fade (Denoise, LinEQ).
/// Supplement the kit's output comparison without instrumenting shipped DSP.
#[test]
fn runner_fades_are_reset() {
    // Require the reset as the first statement, even on latency paths
    // where the first block of silence could hide a conditional skip.
    let first = |body: &str, call: &str| body[1..].trim_start().starts_with(call);
    let mut checked = 0;
    for entry in std::fs::read_dir(effects_dir()).unwrap() {
        let dir = entry.unwrap().path().join("src");
        let Ok(src) = std::fs::read_to_string(dir.join("lib.rs")) else { continue };
        let code = strip_comments(&src);
        let runners = ["scope.fade(", "stereo_block(", "run_ports(", "run_main_port(", "run_main_fading("];
        if !runners.iter().any(|call| code.contains(call)) { continue; }
        let reset = bodies(&code, "fn reset(").into_iter().any(|(_, body)| {
            if first(&body, "self.shared.scope.reset_fade();") { return true; }
            let helper = std::fs::read_to_string(dir.join("reset.rs")).unwrap_or_default();
            first(&body, "self.clear_signal();") && bodies(&strip_comments(&helper), "fn clear_signal(")
                .iter().any(|(_, b)| first(b, "self.shared.scope.reset_fade();"))
        });
        assert!(reset, "{}: host reset must settle the shared fade", dir.display());
        checked += 1;
    }
    assert!(checked >= 28, "only {checked} runner fades found");
}
