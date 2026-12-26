//! Compare aligned exports directly, without rendering, normalizing or writing files.
use crate::opt_dsp::{self as dsp, HOP, N_FFT};
use serde::Serialize;
use superduper_synth_core::wav::parse_wav_bytes;

pub const USAGE: &str =
    "Usage: sdsp-chain clash target.wav suspect.wav [...] [--span START:END] [--json]
Rank overlap at the exported levels. Use the same rate, start and length (extra tail below -80 dBFS OK).
Broadcast WAV starts must match. Missing starts count as zero. Keep leading rests.
Scores cover the selected seconds or whole song. Band and percentage describe the worst window (up to six seconds) or the selected span.";

struct Track<'a> {
    path: &'a str,
    rate: u32,
    start: Option<u64>,
    mono: Vec<f64>,
    active_end: usize,
}

// Broadcast Wave bext.TimeReference counts samples since midnight. Walk RIFF
// chunks including odd-byte padding. A first note does not date a recording.
fn origin(bytes: &[u8]) -> Result<Option<u64>, String> {
    let mut i = 12;
    while i + 8 <= bytes.len() {
        let n = u32::from_le_bytes(bytes[i + 4..i + 8].try_into().unwrap()) as usize;
        if &bytes[i..i + 4] == b"bext" {
            let stamp = bytes
                .get(i + 8..i + 8 + n)
                .and_then(|b| b.get(338..346))
                .ok_or("short Broadcast WAV start field")?;
            return Ok(Some(u64::from_le_bytes(stamp.try_into().unwrap())));
        }
        i += 8 + n + (n & 1);
    }
    Ok(None)
}

fn read(path: &str) -> Result<Track<'_>, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let wav = parse_wav_bytes(&bytes).map_err(|e| format!("{e:?}"))?;
    if wav.sample_rate == 0 || wav.frame_count() == 0 {
        return Err("empty WAV or zero sample rate".into());
    }
    let mut active_end = 0;
    let mut mono = Vec::with_capacity(wav.frame_count());
    for i in 0..wav.frame_count() {
        let (l, r) = wav.read_stereo_at(i);
        if !l.is_finite() || !r.is_finite() {
            return Err(format!("non-finite sample at frame {i}"));
        }
        if l.abs().max(r.abs()) >= 0.0001 {
            active_end = i + 1;
        }
        mono.push((l as f64 + r as f64) * 0.5);
    }
    Ok(Track {
        path,
        rate: wav.sample_rate,
        start: origin(&bytes)?,
        mono,
        active_end,
    })
}

fn section(files: &[Track], span: Option<&str>) -> Result<(usize, usize), String> {
    let first = &files[0];
    let shortest = files.iter().min_by_key(|f| f.mono.len()).unwrap();
    let n = shortest.mono.len();
    for f in &files[1..] {
        if f.rate != first.rate {
            return Err(format!(
                "{} is {} Hz, {} is {} Hz",
                f.path, f.rate, first.path, first.rate
            ));
        }
        if f.start.unwrap_or(0) != first.start.unwrap_or(0) {
            return Err(format!(
                "{} and {} have different Broadcast WAV timestamps, export both from the same start to the same end",
                f.path, first.path
            ));
        }
    }
    let mut range = (0, n);
    if let Some(s) = span {
        let invalid = || format!("--span needs finite seconds START:END, got {s:?}");
        let (a, b) = s.split_once(':').ok_or_else(invalid)?;
        let sr = first.rate as f64;
        let seconds = n as f64 / sr;
        let a = a.parse::<f64>().map_err(|_| invalid())?;
        let b = b.parse::<f64>().map_err(|_| invalid())?;
        if !a.is_finite() || !b.is_finite() || a < 0. || a >= b {
            return Err(invalid());
        }
        range = (
            crate::check::sample_at(a, sr),
            crate::check::sample_at(b, sr),
        );
        if range.1 > n {
            let why = if a >= seconds {
                "nothing to compare"
            } else {
                "incomplete comparison"
            };
            return Err(format!(
                "{} ends at {seconds:.3} s, {why} in {s}",
                shortest.path
            ));
        }
        if range.0 >= range.1 {
            return Err(invalid());
        }
    }
    for f in files {
        if f.active_end > n {
            return Err(format!(
                "different lengths: {} has audio after {} ends, export both from the same start to the same end",
                f.path, shortest.path
            ));
        }
    }
    Ok(range)
}

// Every frame contributes one count per hit band. For equal-duration
// windows maximizing that integer total maximizes opt's summed share.
fn worst_start(hits: &[u32], width: usize) -> usize {
    let mut sum: u64 = hits[..width].iter().map(|x| x.count_ones() as u64).sum();
    let (mut best, mut start) = (sum, 0);
    for i in width..hits.len() {
        sum -= hits[i - width].count_ones() as u64;
        sum += hits[i].count_ones() as u64;
        if sum > best {
            (best, start) = (sum, i + 1 - width);
        }
    }
    start
}

#[derive(Serialize)]
struct Row<'a> {
    name: &'a str,
    band_hz: Option<(i64, i64)>,
    share: f64,
    score: f64,
    worst_score: f64,
    worst: Option<(f64, f64)>,
}

fn compare<'a>(files: &[Track<'a>], span: Option<&str>) -> Result<Vec<Row<'a>>, String> {
    let (lo, hi) = section(files, span)?;
    let sr = files[0].rate as f64;
    let bands = |f: &Track| dsp::bus_bands(&f.mono[lo..hi], sr, N_FFT, HOP);
    let target = bands(&files[0]);
    let window = if span.is_some() {
        hi - lo
    } else {
        (hi - lo).min(6 * files[0].rate as usize)
    };
    let width = 1 + window.saturating_sub(N_FFT) / HOP;
    let mut rows = Vec::new();
    for file in &files[1..] {
        let hits = dsp::overlap(&target, &bands(file));
        let pos = worst_start(&hits, width);
        // Keep the winning FFT grid. Only trim unused samples after its final frame.
        let start = lo + HOP * pos;
        let end = (start + window).min(hi);
        let cue = dsp::band_shares(&hits[pos..pos + width]);
        let m = dsp::mask_row(files[0].path, file.path, &cue);
        let score = if width == hits.len() {
            m.total
        } else {
            dsp::band_shares(&hits).iter().sum()
        };
        let any = score > 0.;
        rows.push(Row {
            name: file.path,
            band_hz: any.then_some(m.hz),
            share: m.worst_share,
            score,
            worst_score: m.total,
            worst: any.then_some((start as f64 / sr, end as f64 / sr)),
        });
    }
    rows.sort_by(|a, b| b.score.total_cmp(&a.score));
    Ok(rows)
}

pub fn run(args: &[String]) -> Result<(), String> {
    let (mut span, mut json) = (None, false);
    let mut paths = vec![];
    let mut it = args.iter().map(String::as_str);
    while let Some(arg) = it.next() {
        match arg {
            "--json" if !json => json = true,
            "--span" if span.is_none() => span = Some(it.next().ok_or(USAGE)?),
            s if s.starts_with('-') => return Err(format!("unexpected argument {s:?}\n{USAGE}")),
            path => paths.push(path),
        }
    }
    if paths.len() < 2 {
        return Err(USAGE.into());
    }
    let files = paths
        .iter()
        .map(|p| read(p).map_err(|e| format!("{p}: {e}")))
        .collect::<Result<Vec<_>, _>>()?;
    let rows = compare(&files, span)?;
    if json {
        println!(
            "{}",
            serde_json::json!({"target": paths[0], "start_sample": files[0].start,
            "span": span, "suspects": rows})
        );
    } else {
        for r in rows {
            let name = r.name;
            if let (Some((lo, hi)), Some((a, b))) = (r.band_hz, r.worst) {
                if span.is_none() {
                    print!("{name}  song score {:.4}  worst ", r.score);
                } else {
                    print!("{name}  span ");
                }
                println!(
                    "{a:.6}:{b:.6} s  {lo}-{hi} Hz  {:.2}%  window score {:.4}",
                    r.share * 100.,
                    r.worst_score
                );
            } else {
                println!("{name}  no overlap  0%  score 0");
            }
        }
    }
    Ok(())
}
