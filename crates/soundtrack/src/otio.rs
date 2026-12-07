//! Just enough OpenTimelineIO JSON: read a film's cuts and markers into a
//! [`Form`], write a Grid as markers and a slot plan as a timeline of empty
//! clips (MissingReference) that Studio fills with shots.

use serde_json::{json, Value};

use crate::form::{Form, FormSection, Mark};
use crate::grid::Grid;
use crate::plan::Plan;

fn rt(v: &Value) -> Option<f64> {
    let rate = v.get("rate")?.as_f64()?;
    Some(v.get("value")?.as_f64()? / rate)
}

fn range(v: &Value) -> Option<(f64, f64)> {
    Some((rt(v.get("start_time")?)?, rt(v.get("duration")?)?))
}

fn markers_of(v: &Value, offset: f64, out: &mut Vec<Mark>) {
    for m in v
        .get("markers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some((start, _)) = m.get("marked_range").and_then(range) {
            out.push(Mark {
                name: m
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("mark")
                    .into(),
                t: offset + start,
                extra: Default::default(),
            });
        }
    }
}

/// Cuts are clip boundaries on the first video track; markers (timeline,
/// track, clip) are marks; each clip is a section (`metadata.soundtrack.kind`,
/// default `view`).
pub fn form_from_otio(v: &Value) -> anyhow::Result<Form> {
    let tracks = v
        .get("tracks")
        .and_then(|t| t.get("children"))
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow::anyhow!("not an OTIO timeline: no tracks"))?;
    let track = tracks
        .iter()
        .find(|t| t.get("kind").and_then(Value::as_str) == Some("Video"))
        .or(tracks.first())
        .ok_or_else(|| anyhow::anyhow!("OTIO timeline has no track"))?;
    let mut t = 0.0;
    let mut sections = vec![];
    let mut cuts = vec![];
    let mut marks = vec![];
    markers_of(v, 0.0, &mut marks);
    markers_of(track, 0.0, &mut marks);
    for c in track
        .get("children")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let schema = c.get("OTIO_SCHEMA").and_then(Value::as_str).unwrap_or("");
        if schema.starts_with("Transition") {
            continue;
        }
        let Some((start, dur)) = c.get("source_range").and_then(range) else {
            continue;
        };
        if t > 0.0 {
            cuts.push(t);
        }
        markers_of(c, t - start, &mut marks);
        let meta = c.get("metadata").and_then(|m| m.get("soundtrack"));
        let kind = meta
            .and_then(|m| m.get("kind"))
            .and_then(Value::as_str)
            .unwrap_or(if schema.starts_with("Gap") {
                "talk"
            } else {
                "view"
            });
        let name = c.get("name").and_then(Value::as_str).unwrap_or("");
        sections.push(FormSection::new(t, t + dur, kind, name));
        t += dur;
    }
    if sections.is_empty() {
        anyhow::bail!("OTIO track has no clips");
    }
    marks.sort_by(|a, b| a.t.total_cmp(&b.t));
    Ok(Form {
        length: t,
        sections,
        cuts,
        marks,
        ..Default::default()
    })
}

fn rtime(t: f64, fps: f64) -> Value {
    json!({"OTIO_SCHEMA": "RationalTime.1", "rate": fps, "value": (t * fps * 1000.0).round() / 1000.0})
}

fn trange(t: f64, d: f64, fps: f64) -> Value {
    json!({"OTIO_SCHEMA": "TimeRange.1", "start_time": rtime(t, fps), "duration": rtime(d, fps)})
}

fn marker(name: &str, t: f64, color: &str, meta: Value, fps: f64) -> Value {
    json!({"OTIO_SCHEMA": "Marker.2", "name": name, "color": color, "marked_range": trange(t, 0.0, fps), "metadata": {"soundtrack": meta}, "comment": ""})
}

/// The grid as OTIO markers on an empty track (sections, phrases, hits, motif).
pub fn grid_to_otio(g: &Grid, fps: f64) -> Value {
    let mut ms = vec![];
    for s in &g.sections {
        ms.push(marker(
            &format!("♪ {}", s.role),
            s.t0,
            "GREEN",
            json!({"kind": "section", "id": s.id, "bar": s.bar, "energy": s.energy}),
            fps,
        ));
    }
    for p in &g.phrases {
        ms.push(marker(
            "phrase",
            p.t0,
            "CYAN",
            json!({"kind": "phrase", "section": p.section, "bar": p.bar}),
            fps,
        ));
    }
    for h in &g.hits {
        let tag = if h.kind == "film" { "▶" } else { "♪" };
        ms.push(marker(
            &format!("{tag} {}", h.name),
            h.t,
            "RED",
            json!({"kind": "hit", "bar": h.bar}),
            fps,
        ));
    }
    for o in &g.motif_onsets {
        ms.push(marker(
            "motif",
            o.t,
            "YELLOW",
            json!({"kind": "motif", "bar": o.bar}),
            fps,
        ));
    }
    json!({
        "OTIO_SCHEMA": "Timeline.1",
        "name": "soundtrack grid",
        "metadata": {"soundtrack": {"opensoundtrack": g.opensoundtrack, "summary": g.summary}},
        "global_start_time": null,
        "tracks": {"OTIO_SCHEMA": "Stack.1", "name": "tracks", "children": [{
            "OTIO_SCHEMA": "Track.1", "name": "music grid", "kind": "Audio", "markers": ms, "metadata": {},
            "children": [{"OTIO_SCHEMA": "Gap.1", "name": "", "source_range": trange(0.0, g.length_s, fps), "markers": [], "metadata": {}}]
        }], "markers": [], "metadata": {}}
    })
}

/// The slot plan as an OTIO timeline: one empty clip per slot, markers on hits.
pub fn plan_to_otio(p: &Plan, fps: f64) -> Value {
    let clips: Vec<Value> = p
        .slots
        .iter()
        .map(|s| {
            json!({
                "OTIO_SCHEMA": "Clip.2",
                "name": s.id,
                "source_range": trange(0.0, s.t1 - s.t0, fps),
                "media_references": {"DEFAULT_MEDIA": {"OTIO_SCHEMA": "MissingReference.1", "name": "", "metadata": {}}},
                "active_media_reference_key": "DEFAULT_MEDIA",
                "markers": [],
                "effects": [],
                "metadata": {"soundtrack": {"slot": s.id, "section": s.section, "role": s.role, "kind": s.kind, "bar": s.bar, "bars": s.bars, "hit": s.hit, "shot": s.shot}}
            })
        })
        .collect();
    let ms: Vec<Value> = p
        .marks
        .iter()
        .map(|m| {
            marker(
                &format!("{} {}", if m.kind == "film" { "▶" } else { "♪" }, m.name),
                m.t,
                "RED",
                json!({"kind": "hit", "bar": m.bar}),
                fps,
            )
        })
        .collect();
    json!({
        "OTIO_SCHEMA": "Timeline.1",
        "name": "soundtrack slot plan",
        "metadata": {"soundtrack": {"opensoundtrack": p.opensoundtrack, "summary": p.summary}},
        "global_start_time": null,
        "tracks": {"OTIO_SCHEMA": "Stack.1", "name": "tracks", "children": [{
            "OTIO_SCHEMA": "Track.1", "name": "slots", "kind": "Video", "markers": ms, "metadata": {}, "children": clips
        }], "markers": [], "metadata": {}}
    })
}
