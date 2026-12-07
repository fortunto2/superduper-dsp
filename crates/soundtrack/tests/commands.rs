//! Commands with undo and a history file; MIDI out and in.
mod common;
use common::*;
use soundtrack::commands::{run_on_file, undo_file, Command};
use soundtrack::{doc, smf};

#[test]
fn undo_restores_the_file_byte_for_byte() {
    let d = tmp("undo");
    let f = d.join("arrangement.json");
    doc::write(&f, &song(&theme_dm())).unwrap();
    let before = std::fs::read(&f).unwrap();
    run_on_file(&f, Command::SetBpm { bar: 8, bpm: 96.0 }).unwrap();
    let mid = std::fs::read(&f).unwrap();
    run_on_file(
        &f,
        Command::RegenLayer {
            layer: "melody".into(),
            seed: Some(9),
        },
    )
    .unwrap();
    assert_ne!(mid, std::fs::read(&f).unwrap());
    let hist = std::fs::read_to_string(soundtrack::commands::history_path(&f)).unwrap();
    assert_eq!(hist.lines().count(), 2);
    undo_file(&f).unwrap();
    assert_eq!(mid, std::fs::read(&f).unwrap());
    undo_file(&f).unwrap();
    assert_eq!(before, std::fs::read(&f).unwrap());
    assert!(undo_file(&f).is_err(), "nothing left to undo");
}

#[test]
fn a_failed_command_changes_nothing() {
    let mut arr = song(&theme_dm());
    let before = arr.to_json();
    assert!(soundtrack::commands::apply(
        &mut arr,
        &Command::ResizeSection {
            id: "nope".into(),
            bars: 4
        }
    )
    .is_err());
    assert!(soundtrack::commands::apply(
        &mut arr,
        &Command::SetSig {
            bar: 2,
            sig: "7/0".into()
        }
    )
    .is_err());
    assert_eq!(before, arr.to_json());
}

#[test]
fn midi_export_reads_back_note_for_note() {
    let arr = song(&theme_dm());
    let notes = arr.realise();
    let (div, tracks) = smf::read(&smf::arrangement_midi(&arr, &notes)).unwrap();
    assert_eq!(div as u32, smf::PPQ);
    for layer in ["harmony", "bass", "melody", "drums"] {
        let want: Vec<(u64, u8)> = notes
            .iter()
            .filter(|n| n.layer == layer)
            .map(|n| ((n.beat * 480.0).round() as u64, n.pitch as u8))
            .collect();
        let tr = tracks
            .iter()
            .find(|t| t.name == layer)
            .unwrap_or_else(|| panic!("no {layer} track"));
        let mut got: Vec<(u64, u8)> = tr.notes.iter().map(|n| (n.0, n.2)).collect();
        let mut want = want;
        got.sort();
        want.sort();
        assert_eq!(got, want, "{layer}");
        assert_eq!(tr.channels.contains(&smf::DRUM_CH), layer == "drums");
    }
    assert!((tracks[0].tempi[0].1 - 120.0).abs() < 1e-3);
}

#[test]
fn midi_import_finds_a_two_bar_loop_eight_times() {
    let mut ev = vec![smf::name_event("bass")];
    let loop_notes = [
        (0.0, 1.0, 38),
        (1.5, 0.5, 41),
        (2.0, 2.0, 45),
        (4.0, 1.0, 43),
        (6.0, 2.0, 36),
    ];
    for r in 0..8 {
        for (b, d, p) in loop_notes {
            let a = ((r as f64 * 8.0 + b) * 480.0) as u64;
            ev.push((a, 2, vec![0x90, p, 100]));
            ev.push((a + (d * 480.0) as u64, 1, vec![0x80, p, 0]));
        }
    }
    let data = smf::file(vec![
        smf::track(vec![smf::tempo_event(0, 100.0)]),
        smf::track(ev),
    ]);
    let arr = smf::import(&data, &soundtrack::theory::Key::new("D", "minor"), "loop").unwrap();
    assert_eq!(
        arr.patterns.len(),
        1,
        "{:?}",
        arr.patterns.keys().collect::<Vec<_>>()
    );
    let p = arr.patterns.values().next().unwrap();
    assert_eq!(p.bars, 2);
    let clips = &arr.sections[0].lanes["bass"];
    let uses: u32 = clips.iter().map(|c| c.repeats).sum();
    assert_eq!(uses, 8);
    assert!((arr.bpm - 100.0).abs() < 1e-6);
    // and it plays back the same pitches
    let real = arr.realise();
    assert_eq!(real.len(), 40);
    assert_eq!(real[0].pitch, 38);
    assert_eq!(real[1].pitch, 41);
}
