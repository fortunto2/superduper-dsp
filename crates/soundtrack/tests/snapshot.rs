//! `style-from-snapshot` on a small synthetic snapshot: an Ab pedal (a picking holds the tonic
//! triad) over a walking bass Ab G F Db, 120 bpm, a verse and a chorus of four bars each.

use serde_json::{json, Value as Json};
use soundtrack::snapshot::{
    parse_param_table, real_values, sdsp_key, style_from_snapshot, Output, Param, Ranges, SnapMap,
    Snapshot,
};
use std::collections::BTreeMap;

const BAR: f64 = 2.0; // 4 beats at 120 bpm

/// Chord items, one per bar: (name, chord-track notes, bass note).
const CHORDS: [(&str, [i32; 3], i32); 4] = [
    ("Ab", [56, 60, 63], 32),
    ("Eb/G", [55, 58, 63], 31),
    ("Fm", [53, 56, 60], 29),
    ("Db", [49, 53, 56], 37),
];

fn fx(name: &str, on: bool, params: &[(&str, f64)]) -> Json {
    let ps: serde_json::Map<String, Json> = params
        .iter()
        .map(|(k, v)| (k.to_string(), json!({ "norm": v, "text": "" })))
        .collect();
    json!({ "name": name, "on": on, "params": ps })
}

fn track(i: usize, name: &str, vol: f64, sends: Json, fxs: Vec<Json>) -> Json {
    json!({ "i": i, "name": name, "vol": vol, "sends": sends, "fx": fxs })
}

fn notes(rows: Vec<[f64; 4]>) -> Json {
    json!({ "name": "", "notes": rows, "starts": [] })
}

fn snapshot() -> Json {
    let tempo: Vec<Json> = (0..80)
        .map(|b| json!([b as f64 * 0.5, 120.0, -1, -1]))
        .collect();
    // bars 0..4 verse, 4..8 chorus; the chorus starts on the second chord of the cycle
    let mut items = vec![];
    let (mut chord_notes, mut bass, mut pick, mut pluck) = (vec![], vec![], vec![], vec![]);
    for bar in 0..8 {
        let t = bar as f64 * BAR;
        let (name, ns, b) = CHORDS[(bar + if bar >= 4 { 1 } else { 0 }) % 4];
        items.push(json!([t, BAR, 1, 0, name, ""]));
        chord_notes.extend(ns.iter().map(|n| [t, BAR, *n as f64, 90.0]));
        // bass: beat 0 and beat 1.5, except the last verse bar (beat 0 only)
        bass.push([t, 0.5, b as f64, 100.0]);
        if bar != 3 {
            bass.push([t + 0.75, 0.5, b as f64 + 0.0, 100.0]);
        }
        for p in [51.0, 56.0, 60.0] {
            pick.push([t + 0.25, 0.2, p, 100.0]); // the pedal: Eb3 Ab3 C4 every bar
        }
        if bar >= 4 {
            // a line over the chord: root, third, the bass (G under Ab/G), fifth
            for (beat, n) in [(0.0, 56.0), (0.5, 60.0), (1.0, 55.0), (1.5, 63.0)] {
                pluck.push([t + beat * 0.5, 0.2, n, 100.0]);
            }
        }
    }
    let mel: Vec<[f64; 4]> = (4..8)
        .flat_map(|bar| {
            let t = bar as f64 * BAR;
            // each bar: a note on the bar line and one on beat 2 → lengths [2.0, 2.0]
            [[t, 0.2, 72.0, 100.0], [t + 1.0, 0.2, 74.0, 100.0]]
        })
        .collect();
    json!({
        "project": "synthetic.rpp",
        "tempo": tempo,
        "regions": [[0.0, 8.0, "Verse 1 · synthetic"], [8.0, 16.0, "Chorus 1 · synthetic"]],
        "tracks": [
            track(0, "Pick", 0.5, json!([]), vec![fx("CLAPi: SuperDuper Wave [b1] (X)", true, &[("Preset", 0.5)])]),
            track(1, "Bass line", 1.0, json!([]), vec![
                fx("CLAPi: SuperDuper Kubyz [b2] (X)", true, &[("Preset", 0.5), ("Cutoff", 0.5)]),
                fx("CLAP: SuperDuper Compressor [b3] (X)", true, &[("Threshold", 0.5), ("Detector", 0.0)]),
                fx("AU: UADx LA-2A Tube Compressor (UA)", true, &[]),
                fx("VST: ReaGate (Cockos)", true, &[]),
                fx("CLAP: SuperDuper EQ [b4] (X)", false, &[("Mid Gain", 0.5)]),
            ]),
            track(2, "Chords", 1.0, json!([]), vec![]),
            track(3, "Kick", 0.5, json!([{ "dst": "Bass line" }]), vec![]),
            track(4, "Lead", 0.5, json!([]), vec![fx("CLAPi: SuperDuper Wave [b1] (X)", true, &[])]),
            track(5, "Riser", 0.25, json!([]), vec![
                fx("CLAP: SuperDuper Wind [b5] (X)", true, &[("Mix", 0.5), ("Preset", 0.0)]),
                fx("CLAP: SuperDuper Space [b6] (X)", true, &[("Distance", 0.5), ("Layout", 0.0)]),
            ]),
            track(6, "Pluck", 1.0, json!([]), vec![]),
        ],
        "master": [fx("CLAP: SuperDuper EQ [b4] (X)", true, &[("Mid Gain", 0.75)]), fx("CLAP: SuperDuper Limiter [b9] (X)", true, &[("Ceiling", 1.0)])],
        "notes": {
            "0": notes(pick), "1": notes(bass), "2": notes(chord_notes), "4": notes(mel),
            "6": notes(pluck),
            "3": { "name": "", "notes": [], "starts": (0..8).flat_map(|b| [b as f64 * BAR, b as f64 * BAR + 0.75]).collect::<Vec<_>>() },
        },
        "arrangement": [
            { "name": "Chords", "items": items },
            { "name": "Riser", "items": [], "env": [
                { "name": "Distance / SuperDuper Space [b6]", "pts": [[0.0, 0.1], [6.0, 0.9], [8.0, 0.0]] },
                { "name": "Mix / Other", "pts": [[0.0, 0.0], [1.0, 1.0]] },
            ] },
        ],
    })
}

fn map(upper: &str) -> SnapMap {
    toml::from_str(&format!(
        r#"
name = "synthetic"
downbeat = {{ role = "verse", n = 1 }}
[layers]
bass = "Bass line"
arp = "Pick"
[stack]
bass = "Lead"
[tracks]
kick = "Kick"
chords = "Chords"
bass = "Bass line"
upper = "{upper}"
riser = "Riser"
pump = "Bass line"
[levels]
low = {{ role = "verse", n = 1 }}
mid = {{ role = "verse", n = 1 }}
high = {{ role = "chorus", n = 1 }}
[sections]
verse = {{ role = "verse", n = 1 }}
chorus = {{ role = "chorus", n = 1 }}
[textures]
verse = ["arp"]
[figure]
layer = "arp"
track = "Pluck"
section = {{ role = "chorus", n = 1 }}
[melody]
track = "Lead"
section = {{ role = "chorus", n = 1 }}
[theme]
section = {{ role = "verse", n = 1 }}
[master_override.eq]
"Low Gain" = 3.0
[static.cadences]
major = [["I/7", "I"]]
"#
    ))
    .unwrap()
}

fn ranges() -> Ranges {
    Ranges::from_fn(|key| {
        let rows: &[(&str, f64, f64)] = match key {
            "wave" | "wind" => &[("Preset", 0.0, 10.0), ("Mix", 0.0, 1.0)],
            "kubyz" => &[("Preset", 0.0, 10.0), ("Cutoff", 20.0, 20020.0)],
            "compressor" => &[
                ("Threshold", -60.0, 0.0),
                ("Detector", 0.0, 1.0),
                ("Ratio", 1.0, 20.0),
            ],
            "eq" => &[("Mid Gain", -12.0, 12.0), ("Low Gain", -12.0, 12.0)],
            "space" => &[("Distance", 0.0, 1.0), ("Layout", 0.0, 3.0)],
            "limiter" => &[("Ceiling", -12.0, 0.0)],
            _ => &[],
        };
        let mut t = format!(
            "{key} — {} params\n  id   name   min   max   default  unit\n",
            rows.len()
        );
        for (i, (n, lo, hi)) in rows.iter().enumerate() {
            t += &format!("  {i}    {n:<14} {lo:>9.3} {hi:>9.3} {lo:>9.3}  x\n");
        }
        Ok(t)
    })
}

fn run(upper: &str) -> Output {
    let snap: Snapshot = serde_json::from_value(snapshot()).unwrap();
    style_from_snapshot(&snap, &map(upper), ranges()).unwrap()
}

fn grid(v: &toml::Value) -> Vec<Vec<String>> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|r| {
            r.as_array()
                .unwrap()
                .iter()
                .map(|x| x.as_str().unwrap().to_string())
                .collect()
        })
        .collect()
}

fn floats(v: &toml::Value) -> Vec<f64> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_float().unwrap())
        .collect()
}

#[test]
fn a_held_triad_over_a_walking_bass_reads_as_slash_degrees() {
    let o = run("Pick");
    let verse = grid(&o.style["progressions"]["major"]["verse"]);
    assert_eq!(verse, vec![["I", "I/7", "I/6", "I/4"]]);
    // the chorus starts on the second chord of the cycle: G F Db Ab under the same pedal
    let chorus = grid(&o.style["progressions"]["major"]["chorus"]);
    assert_eq!(chorus, vec![["I/7", "I/6", "I/4", "I"]]);
    assert_eq!(o.theme["key"], "Ab");
    assert_eq!(o.theme["mode"], "major");
    assert_eq!(o.theme["bpm"], 120);
    assert_eq!(o.theme["chords"], json!(["Ab", "Ab/G", "Ab/F", "Ab/Db"]));
    assert_eq!(
        o.style["cadences"]["major"][0][0].as_str(),
        Some("I/7"),
        "static merged"
    );
}

#[test]
fn without_a_pedal_each_chord_is_its_own_triad_over_its_bass() {
    // the upper voices are the chord track itself: the chords move, no pedal
    let o = run("Chords");
    let verse = grid(&o.style["progressions"]["major"]["verse"]);
    assert_eq!(verse, vec![["I", "V/7", "vi", "IV"]]);
    assert_eq!(o.theme["chords"], json!(["Ab", "Eb/G", "Fm", "Db"]));
}

#[test]
fn the_most_common_bar_rhythm_wins_and_a_odd_bar_does_not() {
    let o = run("Pick");
    // bass onsets: beat 0 and 1.5 in 3 of the 4 verse bars, beat 0 only in the last
    assert_eq!(floats(&o.style["bass"]["low"]), vec![0.0, 1.5]);
    // kick starts 0 and 0.75 s: beats 0 and 1.5; grid of eighths
    assert_eq!(floats(&o.style["drums"]["high"]["kick"]), vec![0.0, 1.5]);
    // melody: a note on the bar line and one on beat 2
    assert_eq!(o.style["melody"]["rhythms"].as_array().unwrap().len(), 1);
    assert_eq!(floats(&o.style["melody"]["rhythms"][0]), vec![2.0, 2.0]);
}

#[test]
fn a_figure_is_one_bar_of_tones_with_the_bass_as_tone_three() {
    let o = run("Pick");
    let fig: Vec<Vec<f64>> = o.style["figures"]["arp"]
        .as_array()
        .unwrap()
        .iter()
        .map(floats)
        .collect();
    // chord Ab/G: root Ab3, third C4, the bass G3 (tone 3, at or below the root), fifth Eb4
    assert_eq!(
        fig,
        vec![
            vec![0.0, 0.0, 0.0],
            vec![0.5, 1.0, 0.0],
            vec![1.0, 3.0, 0.0],
            vec![1.5, 2.0, 0.0]
        ]
    );
}

#[test]
fn voices_carry_real_units_the_preset_index_the_pump_and_a_note_of_what_was_skipped() {
    let o = run("Pick");
    let bass = &o.style["palette"]["bass"]["any"];
    assert_eq!(bass["instrument"].as_str(), Some("kubyz"));
    assert_eq!(bass["preset"].as_integer(), Some(5), "norm 0.5 of 0..10");
    assert_eq!(
        bass["params"]["Cutoff"].as_float(),
        Some(10020.0),
        "20 + 0.5 * 20000"
    );
    assert_eq!(bass["pump"].as_bool(), Some(true), "the kick sends to it");
    // the kick-keyed compressor became `pump`; the LA-2A stand-in stays as a stage
    let fx = bass["fx"].as_array().unwrap();
    assert_eq!(fx.len(), 1);
    assert_eq!(fx[0]["plugin"].as_str(), Some("compressor"));
    assert_eq!(fx[0]["params"]["Detector"].as_float(), Some(1.0));
    // a disabled EQ is not read; the stacked track is `also`, without pump
    assert_eq!(bass["also"][0]["instrument"].as_str(), Some("wave"));
    assert!(bass["also"][0].get("pump").is_none());
    assert_eq!(o.style["mix"]["pump"]["Threshold"].as_float(), Some(-30.0));
    // Key 0: the kick arrives on the side-chain port; 1 is the plugin bus, silent offline.
    assert_eq!(o.style["mix"]["pump"]["Key"].as_float(), Some(0.0));
    assert_eq!(
        o.skipped,
        vec![
            "Bass line: LA-2A → compressor RMS",
            "Bass line: VST: ReaGate (Cockos)"
        ]
    );
}

#[test]
fn the_riser_follows_its_space_envelope_and_the_master_is_overridden() {
    let o = run("Pick");
    let riser = &o.style["mix"]["riser"];
    assert_eq!(riser["instrument"].as_str(), Some("wind"));
    assert!(riser["params"].get("Preset").is_none());
    let space = &riser["fx"][0];
    assert_eq!(space["plugin"].as_str(), Some("space"));
    assert!(
        space["params"].get("Layout").is_none(),
        "the chain's own layout"
    );
    assert_eq!(floats(&space["follow"]["Distance"]), vec![0.1, 0.9]);
    assert_eq!(
        space["params"]["Distance"].as_float(),
        Some(0.1),
        "the envelope's start"
    );
    let master = o.style["mix"]["master"].as_array().unwrap();
    assert_eq!(master[0]["params"]["Mid Gain"].as_float(), Some(6.0));
    assert_eq!(master[0]["params"]["Low Gain"].as_float(), Some(3.0));
    assert_eq!(master[1]["params"]["Ceiling"].as_float(), Some(0.0));
}

#[test]
fn the_result_is_a_style_the_crate_can_load() {
    let o = run("Pick");
    let text = toml::to_string(&o.style).unwrap();
    let style: soundtrack::style::Style = toml::from_str(&text).unwrap();
    assert_eq!(style.name, "synthetic");
    assert_eq!(style.bass_rhythm(0.9), &[0.0, 1.5]);
    assert!(style.voice("bass", 0.5).unwrap().pump);
}

#[test]
fn normalised_values_become_real_units_through_the_chains_table() {
    let t = parse_param_table(
        "compressor — 3 params\n  id   name   min  max  default  unit\n  0    Threshold       -60.000      0.000    -18.000  dB\n  1    SC HPF            0.000      3.000      1.000\n  2    Mid Q          0.100     10.000      1.000\n",
    );
    assert_eq!(t["threshold"], (-60.0, 0.0));
    assert_eq!(t["sc hpf"], (0.0, 3.0));
    let p: BTreeMap<String, Param> = serde_json::from_value(json!({
        "Threshold": { "norm": 0.75 }, "SC HPF": { "norm": 1.0 }, "Unknown": { "norm": 0.5 }
    }))
    .unwrap();
    let v = real_values(&t, &p);
    assert_eq!(v["Threshold"], -15.0);
    assert_eq!(v["SC HPF"], 3.0);
    assert!(
        !v.contains_key("Unknown"),
        "a param the chain does not have is dropped"
    );
    assert_eq!(
        sdsp_key("CLAP: SuperDuper Mid/Side [b82548] (SuperDuperAI)"),
        Some("midside")
    );
    assert_eq!(sdsp_key("AU: SuperDuperVocal (SuperDuperAI)"), None);
    assert_eq!(sdsp_key("VST3: UADx 1176 FET Compressor (UA)"), None);
}
