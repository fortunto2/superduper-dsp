//! `soundtrack-restem`: a song's REAPER stems re-arranged on bars to a target
//! length, mixed and mastered through sdsp-chain. See `restem.rs`.

#[path = "../restem.rs"]
mod restem;

use std::path::PathBuf;

use anyhow::{anyhow, bail, Result};

const HELP: &str = "soundtrack-restem <project.rpp> (--edits \"…\" | --length S | both) --out DIR
    [--duck track:key[:dB[:release ms]]]… [--add part.wav[:dB]]… [--mute tracks] [--headroom dB] [--limit-in dB] [--ceiling dB]
    [--drive X] [--sat-mix X] [--xfade-ms 4] [--fps 24] [--dry]

  The stems are the ones REAPER rendered beside the project (RENDER_PATTERN-NNN.wav).
  --edits   pieces of the song on bars (from 0): \"drop=2-20; repeat=8-20 mute 1 18; rest=20-end\"
            tracks by number or name; «end» is the song's end
  --length  target seconds: checks the edit list (half a bar), or builds one by
            repeating / cutting whole phrases at the song's middle
  --duck    a track ducks under another: \"7:12:5:110\" (sub under kick, 5 dB, 110 ms)
  --mute    tracks silent through the whole cut: \"1,18\" makes the instrumental
  --add     a part already in the cut's time, mixed at the headroom plus dB before the master
  Writes DIR/stems/*.wav, DIR/mix.toml, DIR/mix.wav, DIR/grid.json, DIR/grid.otio.";

fn main() {
    if let Err(e) = real_main() {
        eprintln!("soundtrack-restem: {e:#}");
        std::process::exit(1);
    }
}

fn real_main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args.iter().any(|a| a == "-h" || a == "--help") {
        println!("{HELP}");
        return Ok(());
    }
    let mut project = None;
    let mut o = restem::Opts {
        project: PathBuf::new(),
        edits: None,
        length: None,
        out: PathBuf::new(),
        mix: restem::Mix::default(),
        xfade_ms: 4.0,
        fps: 24.0,
        dry: false,
        chain: None,
        mute: vec![],
    };
    let mut out = None;
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        let mut val = || it.next().ok_or_else(|| anyhow!("{a} needs a value"));
        let num = |v: String| {
            v.parse::<f64>()
                .map_err(|_| anyhow!("{a}: «{v}» is not a number"))
        };
        match a.as_str() {
            "--edits" => o.edits = Some(val()?),
            "--length" => o.length = Some(num(val()?)?),
            "--out" => out = Some(PathBuf::from(val()?)),
            "--duck" => o.mix.ducks.push(restem::parse_duck(&val()?)?),
            "--mute" => o.mute.extend(
                val()?
                    .split([',', ' '])
                    .filter(|x| !x.is_empty())
                    .map(String::from),
            ),
            "--add" => o.mix.adds.push(restem::parse_add(&val()?)?),
            "--headroom" => o.mix.headroom_db = num(val()?)?,
            "--limit-in" => o.mix.limit_in_db = num(val()?)?,
            "--ceiling" => o.mix.ceiling_db = num(val()?)?,
            "--drive" => o.mix.saturate_drive = num(val()?)?,
            "--sat-mix" => o.mix.saturate_mix = num(val()?)?,
            "--xfade-ms" => o.xfade_ms = num(val()?)?,
            "--fps" => o.fps = num(val()?)?,
            "--chain" => o.chain = Some(PathBuf::from(val()?)),
            "--dry" => o.dry = true,
            x if x.starts_with("--") => bail!("unknown option {x}\n\n{HELP}"),
            x if project.is_none() => project = Some(PathBuf::from(x)),
            x => bail!("one project only («{x}»)"),
        }
    }
    o.project = project.ok_or_else(|| anyhow!("no project\n\n{HELP}"))?;
    o.out = out.ok_or_else(|| anyhow!("--out DIR is required"))?;
    let r = restem::run(&o)?;
    for s in &r.grid.sections {
        println!(
            "  {:>7.2}-{:>7.2} s  bars {:>3}+{:<3} {}",
            s.t0, s.t1, s.bar, s.bars, s.id
        );
    }
    println!(
        "length {:.3} s ({} bars at {} bpm)",
        r.length_s, r.grid.length_bars, r.grid.bpm
    );
    println!("recipe {}", r.toml.display());
    if let Some(m) = &r.mix {
        let lufs = r
            .lufs
            .map(|l| format!("{l:.1} LUFS-I"))
            .unwrap_or_else(|| "LUFS not read".into());
        println!("mix    {}  {lufs}", m.display());
    }
    Ok(())
}
