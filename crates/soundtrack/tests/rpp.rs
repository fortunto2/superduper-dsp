//! REAPER .rpp: export → import is lossless, edits come back as commands,
//! what we do not model survives byte for byte.
mod common;
use common::*;
use serde_json::Value;
use soundtrack::commands::Command;
use soundtrack::model::Arrangement;
use soundtrack::rpp;

fn small() -> Arrangement {
    let spec = soundtrack::form::parse_spec("intro:4,verse:4,chorus:4,verse:4,chorus:4").unwrap();
    let arc = soundtrack::arc::Arc::from_spec(&spec, 120.0);
    soundtrack::generate::build(
        &arc,
        &theme_dm(),
        &soundtrack::style::load("pop").unwrap(),
        120.0,
        seeds(),
    )
}

/// The model without REAPER's chunk templates (ids stay).
fn meaning(a: &Arrangement) -> Value {
    fn walk(v: &mut Value) {
        match v {
            Value::Object(m) => {
                if let Some(Value::Object(r)) = m.get_mut("reaper") {
                    r.remove("template");
                    r.remove("raw");
                    r.remove("gen");
                    r.remove("tracks");
                }
                if m.get("reaper")
                    .is_some_and(|r| r.as_object().is_some_and(|o| o.is_empty()))
                {
                    m.remove("reaper");
                }
                m.values_mut().for_each(walk);
            }
            Value::Array(a) => a.iter_mut().for_each(walk),
            _ => {}
        }
    }
    let mut v = serde_json::to_value(a).unwrap();
    walk(&mut v);
    v
}

/// Paths where two JSON values differ (for readable failures).
fn diff_paths(path: &str, a: &Value, b: &Value, out: &mut Vec<String>) {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for k in x.keys().chain(y.keys().filter(|k| !x.contains_key(*k))) {
                match (x.get(k), y.get(k)) {
                    (Some(p), Some(q)) => diff_paths(&format!("{path}.{k}"), p, q, out),
                    (p, q) => out.push(format!("{path}.{k}: {p:?} vs {q:?}")),
                }
            }
        }
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
            for (i, (p, q)) in x.iter().zip(y).enumerate() {
                diff_paths(&format!("{path}[{i}]"), p, q, out);
            }
        }
        _ if a != b => out.push(format!(
            "{path}: {} vs {}",
            a.to_string().chars().take(160).collect::<String>(),
            b.to_string().chars().take(160).collect::<String>()
        )),
        _ => {}
    }
}

fn same(a: &Arrangement, b: &Arrangement) {
    let mut d = vec![];
    diff_paths("", &meaning(a), &meaning(b), &mut d);
    assert!(d.is_empty(), "{}", d.join("\n"));
}

fn item_blocks(text: &str) -> Vec<(usize, usize)> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = vec![];
    for (i, l) in lines.iter().enumerate() {
        if l.trim() == "<ITEM" {
            let ind = l.len() - l.trim_start().len();
            let end = (i + 1..lines.len())
                .find(|&j| {
                    lines[j].trim() == ">" && lines[j].len() - lines[j].trim_start().len() == ind
                })
                .unwrap();
            out.push((i, end));
        }
    }
    out
}

#[test]
fn export_import_is_lossless_and_keeps_ids() {
    let mut arr = small();
    let text = rpp::export(&mut arr);
    let im = rpp::import(&text).unwrap();
    assert!(im.commands.is_empty(), "{:?}", im.commands);
    same(&arr, &im.arrangement);
    // every clip kept its REAPER item ids
    for (s, t) in arr.sections.iter().zip(&im.arrangement.sections) {
        for (layer, clips) in &s.lanes {
            for (a, b) in clips.iter().zip(&t.lanes[layer]) {
                assert_eq!(
                    a.reaper.as_ref().unwrap().guid,
                    b.reaper.as_ref().unwrap().guid
                );
            }
        }
    }
    let mut again = im.arrangement.clone();
    assert_eq!(text, rpp::export(&mut again), "re-export changed bytes");
}

#[test]
fn chords_reach_reaper_as_notes() {
    let mut arr = small();
    let text = rpp::export(&mut arr);
    let lines: Vec<&str> = text.lines().collect();
    let (a, b) = item_blocks(&text)
        .into_iter()
        .find(|(a, b)| {
            lines[*a..*b]
                .iter()
                .any(|l| l.contains("\"layer\":\"harmony\""))
        })
        .unwrap();
    let ons = lines[a..b]
        .iter()
        .filter(|l| {
            l.trim().starts_with("E ")
                && l.split_whitespace()
                    .nth(2)
                    .is_some_and(|s| s.starts_with('9'))
        })
        .count();
    assert_eq!(ons, 3 * 4, "4 chords × 3 notes");
}

#[test]
fn unknown_chunks_survive_byte_identical() {
    let mut arr = small();
    let text = rpp::export(&mut arr);
    let fx = "    <FXCHAIN\n      WNDRECT 24 52 808 625\n      SHOW 0\n      <CLAP \"CLAP: SuperDuper Reverb\" co.superduperai.reverb \"\"\n        CFG 4 760 530 \"\"\n      >\n    >";
    let mut edited = String::new();
    let mut done_fx = false;
    for l in text.lines() {
        edited.push_str(l);
        edited.push('\n');
        if l.starts_with("<REAPER_PROJECT") {
            edited.push_str("  RENDER_FILE \"/tmp/mix.wav\"\n  RIPPLE 0\n");
        }
        if !done_fx && l.trim_start().starts_with("NAME \"verse-1-melody\"") {
            edited.push_str(fx);
            edited.push('\n');
            done_fx = true;
        }
        if l.trim() == "LOOP 1" {
            edited.push_str("      FADEIN 1 0.01 0 1 0 0 0\n      MUTE 0 0\n");
        }
    }
    assert!(done_fx);
    let edited =
        edited.trim_end_matches('\n').to_string() + if text.ends_with('\n') { "\n" } else { "" };
    let im = rpp::import(&edited).unwrap();
    assert!(im.commands.is_empty(), "{:?}", im.commands);
    let mut a = im.arrangement;
    assert_eq!(edited, rpp::export(&mut a));
}

#[test]
fn reaper_edits_come_back_as_commands() {
    let mut arr = small();
    let text = rpp::export(&mut arr);
    let mut lines: Vec<String> = text.lines().map(String::from).collect();
    let blocks = item_blocks(&text);
    let orig: Vec<String> = lines.clone();
    let find = |needle: &str| {
        blocks
            .iter()
            .copied()
            .find(|(a, b)| orig[*a..*b].iter().any(|l| l.contains(needle)))
            .unwrap()
    };
    // 1. move the verse-1 melody item one bar later (2 s at 120 bpm)
    let (a, b) = find("\"pattern\":\"verse-melody\",\"layer\":\"melody\",\"section\":\"verse-1\"");
    let pi = (a..b)
        .find(|&i| lines[i].trim_start().starts_with("POSITION"))
        .unwrap();
    let pos: f64 = lines[pi]
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    lines[pi] = lines[pi].replace(
        &format!("POSITION {}", pos as i64),
        &format!("POSITION {}", pos as i64 + 2),
    );
    // 2. change one note of the pooled chorus melody (in its first item)
    let (a, b) =
        find("\"pattern\":\"chorus-melody\",\"layer\":\"melody\",\"section\":\"chorus-1\"");
    let ei = (a..b)
        .find(|&i| lines[i].trim_start().starts_with("E 0 90"))
        .unwrap();
    let old = lines[ei].split_whitespace().nth(3).unwrap().to_string();
    let new = format!("{:02x}", u8::from_str_radix(&old, 16).unwrap() + 2);
    lines[ei] = lines[ei].replacen(&format!("90 {old}"), &format!("90 {new}"), 1);
    let off = (ei + 1..b)
        .find(|&i| lines[i].contains(&format!("80 {old} 00")))
        .unwrap();
    lines[off] = lines[off].replacen(&format!("80 {old}"), &format!("80 {new}"), 1);
    // 3. duplicate the chorus-2 bass item to bar 21 (40 s), a new item GUID
    let (a, b) = find("\"pattern\":\"chorus-bass\",\"layer\":\"bass\",\"section\":\"chorus-2\"");
    let mut copy: Vec<String> = lines[a..=b].to_vec();
    for l in copy.iter_mut() {
        if l.trim_start().starts_with("POSITION") {
            *l = l.replace("POSITION 32", "POSITION 40");
        }
        if l.trim_start().starts_with("GUID") {
            *l = l.replace(
                |c: char| c.is_ascii_hexdigit() && c.is_ascii_uppercase(),
                "A",
            );
        }
        if l.trim_start().starts_with("IGUID") {
            *l = l.replace(
                |c: char| c.is_ascii_hexdigit() && c.is_ascii_uppercase(),
                "B",
            );
        }
    }
    for (k, l) in copy.into_iter().enumerate() {
        lines.insert(b + 1 + k, l);
    }
    let edited = lines.join("\n") + "\n";
    let im = rpp::import(&edited).unwrap();
    let cmds = &im.commands;
    let said = rpp::describe(cmds, &im.arrangement).join("\n");
    assert!(cmds.iter().any(|c| matches!(c, Command::MoveClip { section, layer, at, .. } if section == "verse-1" && layer == "melody" && (*at - 4.0).abs() < 1e-6)), "{said}");
    assert!(
        cmds.iter()
            .any(|c| matches!(c, Command::SetPatternNotes { id, .. } if id == "chorus-melody")),
        "{said}"
    );
    assert!(cmds.iter().any(|c| matches!(c, Command::PlaceClip { section, layer, clip } if section == "chorus-2" && layer == "bass" && clip.pattern == "chorus-bass")), "{said}");
    // the note change reached both choruses: pooled
    let real = im.arrangement.realise();
    let starts: Vec<f64> = im
        .arrangement
        .sections
        .iter()
        .enumerate()
        .filter(|(_, s)| s.role == "chorus")
        .map(|(i, _)| im.arrangement.section_start_beats(i))
        .collect();
    let first: Vec<i32> = starts
        .iter()
        .map(|s| {
            real.iter()
                .find(|n| n.layer == "melody" && (n.beat - s).abs() < 1e-9)
                .unwrap()
                .pitch
        })
        .collect();
    assert_eq!(first[0], first[1]);
    // the commands replayed on the exported model give the imported one
    let mut replay = arr.clone();
    for c in cmds {
        soundtrack::commands::apply(&mut replay, c).unwrap();
    }
    let strip_notes = |v: Value| -> Value {
        let mut v = v;
        v.as_object_mut().unwrap().remove("summary");
        v
    };
    let shape = |a: &Arrangement| strip_notes(meaning(a));
    let mut r = shape(&replay);
    let mut i = shape(&im.arrangement);
    // ids REAPER gave the new item are the only thing a command cannot know
    for v in [&mut r, &mut i] {
        for s in v["sections"].as_array_mut().unwrap() {
            for clips in s["lanes"].as_object_mut().unwrap().values_mut() {
                for c in clips.as_array_mut().unwrap() {
                    c.as_object_mut().unwrap().remove("reaper");
                }
            }
        }
    }
    assert_eq!(r["sections"], i["sections"]);
    assert_eq!(
        r["patterns"]["chorus-melody"]["notes"],
        i["patterns"]["chorus-melody"]["notes"]
    );
}

#[test]
fn unpooled_out_of_scale_and_trimmed_items_import_losslessly() {
    let mut arr = small();
    let text = rpp::export(&mut arr);
    let mut lines: Vec<String> = text.lines().map(String::from).collect();
    let blocks = item_blocks(&text);
    let (a, b) = blocks
        .iter()
        .copied()
        .find(|(a, b)| {
            lines[*a..*b].iter().any(|l| {
                l.contains(
                    "\"pattern\":\"verse-melody\",\"layer\":\"melody\",\"section\":\"verse-2\"",
                )
            })
        })
        .unwrap();
    for i in a..b {
        let t = lines[i].trim_start().to_string();
        if t.starts_with("POOLEDEVTS") {
            lines[i] = lines[i].replace(
                t.split_whitespace().nth(1).unwrap(),
                "{11111111-2222-3333-4444-555555555555}",
            );
        }
        if t.starts_with("LENGTH") {
            lines[i] = lines[i].replace("LENGTH 8", "LENGTH 7");
        }
    }
    // an out-of-scale note: the first note moved a semitone off D minor
    let ei = (a..b)
        .find(|&i| lines[i].trim_start().starts_with("E 0 90"))
        .unwrap();
    let p = lines[ei].split_whitespace().nth(3).unwrap().to_string();
    let pv = u8::from_str_radix(&p, 16).unwrap();
    let d_minor = [2, 4, 5, 7, 9, 10, 0];
    let qv = [pv + 1, pv - 1]
        .into_iter()
        .find(|v| !d_minor.contains(&(v % 12)))
        .unwrap();
    let q = format!("{qv:02x}");
    lines[ei] = lines[ei].replacen(&format!("90 {p}"), &format!("90 {q}"), 1);
    let off = (ei + 1..b)
        .find(|&i| lines[i].contains(&format!("80 {p} 00")))
        .unwrap();
    lines[off] = lines[off].replacen(&format!("80 {p}"), &format!("80 {q}"), 1);
    let edited = lines.join("\n") + "\n";
    let im = rpp::import(&edited).unwrap();
    let all = im.notes.join("\n");
    assert!(all.contains("unpooled"), "{all}");
    assert!(all.contains("outside the scale"), "{all}");
    assert!(all.contains("cut mid-bar"), "{all}");
    let p2 = &im.arrangement.patterns["verse-melody.2"];
    assert!(
        matches!(&p2.origin, soundtrack::model::Origin::RppEdit { from } if from == "verse-melody")
    );
    assert!(p2.notes.iter().any(|n| n.acc != 0));
    let c = &im.arrangement.section("verse-2").unwrap().lanes["melody"][0];
    assert_eq!(c.pattern, "verse-melody.2");
    assert_eq!(c.length, Some(14.0));
    // re-exports to the same bytes
    let mut again = im.arrangement.clone();
    assert_eq!(edited, rpp::export(&mut again));
    // and the original verse-1 still uses the pooled pattern, untouched
    assert_eq!(
        im.arrangement.patterns["verse-melody"].notes,
        arr.patterns["verse-melody"].notes
    );
}

#[test]
fn a_foreign_project_with_two_pools_used_three_times_each() {
    let ev = |p: u8| {
        format!("        E 0 90 {p:02x} 60\n        E 960 80 {p:02x} 00\n        E 2880 b0 7b 00")
    };
    let item = |pos: f64, pool: &str, p: u8, g: usize| {
        format!(
            "    <ITEM\n      POSITION {pos}\n      LENGTH 2\n      LOOP 1\n      IGUID {{0000000{g}-0000-0000-0000-000000000000}}\n      GUID {{1000000{g}-0000-0000-0000-000000000000}}\n      <SOURCE MIDIPOOL\n        HASDATA 1 960 QN\n        POOLEDEVTS {pool}\n{}\n      >\n    >\n",
            ev(p)
        )
    };
    let pa = "{AAAAAAAA-0000-0000-0000-000000000000}";
    let pb = "{BBBBBBBB-0000-0000-0000-000000000000}";
    let mut t = String::from("<REAPER_PROJECT 0.1 \"7.27/macOS-arm64\" 1733500000\n  TEMPO 120 4 4\n  <TRACK {C0000000-0000-0000-0000-000000000000}\n    NAME \"Keys\"\n");
    for k in 0..3 {
        t += &item(k as f64 * 2.0, pa, 62, k);
    }
    t += "  >\n  <TRACK {D0000000-0000-0000-0000-000000000000}\n    NAME \"bass\"\n";
    for k in 0..3 {
        t += &item(k as f64 * 2.0, pb, 38, k + 3);
    }
    t += "  >\n>\n";
    let im = rpp::import(&t).unwrap();
    let a = &im.arrangement;
    assert_eq!(
        a.patterns.len(),
        2,
        "{:?}",
        a.patterns.keys().collect::<Vec<_>>()
    );
    let clips: usize = a
        .sections
        .iter()
        .flat_map(|s| s.lanes.values())
        .map(|l| l.len())
        .sum();
    assert_eq!(clips, 6);
}

#[test]
fn a_linear_ramp_and_a_seven_eight_bar_round_trip_through_reaper_exactly() {
    let mut arr = small();
    soundtrack::commands::apply(
        &mut arr,
        &Command::RampTempo {
            from_bar: 4,
            to_bar: 8,
            bpm: 140.0,
        },
    )
    .unwrap();
    // a one-bar 7/8 tag after the last chorus (a 7/8 bar inside a 4/4 clip is refused)
    let tag: soundtrack::model::Section = serde_json::from_value(
        serde_json::json!({"id": "tag", "role": "outro", "bars": 1, "energy": 0.3}),
    )
    .unwrap();
    soundtrack::commands::apply(
        &mut arr,
        &Command::AddSection {
            section: tag,
            index: None,
        },
    )
    .unwrap();
    soundtrack::commands::apply(
        &mut arr,
        &Command::SetSig {
            bar: 20,
            sig: "7/8".into(),
        },
    )
    .unwrap();
    let text = rpp::export(&mut arr);
    assert!(
        text.contains(&format!(" {}", (8u32 << 16) | 7)),
        "no 7/8 code in the tempo envelope"
    );
    let im = rpp::import(&text).unwrap();
    let (a, b) = (&arr.tempo, &im.arrangement.tempo);
    for i in 0..200 {
        let q = i as f64 * 0.37;
        assert!(
            (a.beats_to_secs(q) - b.beats_to_secs(q)).abs() < 1e-9,
            "beat {q}"
        );
    }
    assert_eq!(a.sigs(), b.sigs());
    let mut again = im.arrangement.clone();
    assert_eq!(text, rpp::export(&mut again));
}

#[test]
fn an_item_keeps_its_beat_position_when_the_tempo_changes() {
    let mut arr = small();
    let before = rpp::export(&mut arr);
    soundtrack::commands::apply(&mut arr, &Command::SetBpm { bar: 0, bpm: 90.0 }).unwrap();
    let after = rpp::export(&mut arr);
    assert_ne!(before, after, "seconds must move");
    let im = rpp::import(&after).unwrap();
    for (s, t) in arr.sections.iter().zip(&im.arrangement.sections) {
        for (layer, clips) in &s.lanes {
            for (a, b) in clips.iter().zip(&t.lanes[layer]) {
                assert!(
                    (a.at - b.at).abs() < 1e-6 && a.repeats == b.repeats,
                    "{}/{layer}",
                    s.id
                );
            }
        }
    }
    assert!(
        im.commands
            .iter()
            .all(|c| !matches!(c, Command::MoveClip { .. })),
        "{:?}",
        im.commands
    );
}
