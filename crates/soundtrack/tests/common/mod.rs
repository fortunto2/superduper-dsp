#![allow(dead_code)]
use soundtrack::arc::Arc;
use soundtrack::generate::{self, Theme};
use soundtrack::model::{Arrangement, MotifNote, Seeds};
use soundtrack::style;
use soundtrack::theory::Key;

pub fn theme_dm() -> Theme {
    Theme {
        name: "dm".into(),
        key: Some(Key::new("D", "minor")),
        bpm: Some(120.0),
        chords: vec!["Dm".into(), "Bb".into(), "F".into(), "C".into()],
        motif: vec![
            MotifNote { deg: 5, beats: 1.0 },
            MotifNote { deg: 4, beats: 0.5 },
            MotifNote { deg: 3, beats: 0.5 },
            MotifNote { deg: 1, beats: 2.0 },
        ],
        ..Default::default()
    }
}

pub fn theme_g() -> Theme {
    Theme {
        name: "g".into(),
        key: Some(Key::new("G", "major")),
        bpm: Some(96.0),
        chords: vec![],
        motif: vec![],
        ..Default::default()
    }
}

pub fn seeds() -> Seeds {
    Seeds {
        harmony: 1,
        bass: 2,
        melody: 3,
        drums: 4,
    }
}

pub fn realise(template: &str, secs: f64, theme: &Theme) -> Arrangement {
    let arc = Arc::load(template).unwrap();
    let (arc, bpm) = arc.fit_length(secs).unwrap();
    generate::build(&arc, theme, &style::load("pop").unwrap(), bpm, seeds())
}

pub fn song(theme: &Theme) -> Arrangement {
    let spec =
        soundtrack::form::parse_spec("intro:4,verse:8,chorus:8,verse:8,chorus:8,outro:4").unwrap();
    let arc = Arc::from_spec(&spec, 120.0);
    generate::build(&arc, theme, &style::load("pop").unwrap(), 120.0, seeds())
}

pub fn tmp(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("soundtrack-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}
