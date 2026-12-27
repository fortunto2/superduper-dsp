//! sdsp-bus — what every running SuperDuper plugin hears, right now.
//!
//!     sdsp-bus            one table
//!     sdsp-bus --watch    refresh twice a second
//!     sdsp-bus --json     machine-readable (agents)
//!     sdsp-bus serve      MCP server on 127.0.0.1:7892/mcp (`--port N`)
//!     sdsp-bus serve --stdio   MCP over stdio — the client starts it, no daemon
//!     sdsp-bus controls   known-answer checks of the meter on a temp bus: plant
//!                         clashes, see mix_masking/mix_phase find them and
//!                         nothing else; exit 1 on any miss. Run before trusting
//!                         a zero from the live bus.
//!     sdsp-bus setup      register `serve --stdio` as the `superduper-bus` MCP
//!                         server in Claude Code / Desktop, Cursor, Windsurf,
//!                         Codex and link the skills (`--uninstall`, `--dry-run`)
//!
//! Each row is one plugin instance: its track, level, peak, a 32-band
//! spectrum as a bar strip (20 Hz on the left, 20 kHz on the right) and the
//! key it detected, if it detects one.
use sdsp_bus::{controls, serve, setup};

use superduper_dsp_sdk::bus::{band_edges, Reader, BANDS};

use superduper_synth_core::melody::NOTE_NAMES as KEYS;

fn strip(bands: &[f32; BANDS]) -> String {
    const BARS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    bands.iter().map(|&db| {
        let t = ((db + 90.0) / 80.0).clamp(0.0, 0.999);
        if db < -89.0 { ' ' } else { BARS[(t * 8.0) as usize] }
    }).collect()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--version") {
        if args.len() != 2 {
            eprintln!("--version takes no other arguments");
            std::process::exit(1);
        }
        let v = option_env!("SDSP_RELEASE_VERSION").unwrap_or("local build");
        println!("{} {} b{} {}", env!("CARGO_PKG_NAME"), v, env!("SDSP_BUILD_NUM"), env!("SDSP_BUILD_DATE"));
        return;
    }
    if matches!(args.get(1).map(String::as_str), Some("-h" | "--help")) {
        println!("Usage: sdsp-bus --version | [--watch] [--json] | serve [--stdio | --port N] | controls | setup [--dry-run | --uninstall]");
        return;
    }
    if args.get(1).map(String::as_str) == Some("controls") {
        std::process::exit(controls::main());
    }
    if args.get(1).map(String::as_str) == Some("setup") {
        std::process::exit(setup::main(&args[2..]));
    }
    if args.get(1).map(String::as_str) == Some("serve") {
        let res = if args.iter().any(|a| a == "--stdio") {
            serve::run_stdio()
        } else {
            let port = args.iter().position(|a| a == "--port").and_then(|i| args.get(i + 1)).and_then(|p| p.parse().ok()).unwrap_or(7892);
            serve::run(port)
        };
        if let Err(e) = res { eprintln!("serve: {e}"); std::process::exit(1); }
        return;
    }
    let watch = args.iter().any(|a| a == "--watch");
    let json = args.iter().any(|a| a == "--json");
    let Some(r) = Reader::open() else {
        eprintln!("cannot open {}", superduper_dsp_sdk::bus::bus_path().display());
        std::process::exit(1);
    };
    loop {
        let mut all = r.read_all();
        all.sort_by(|a, b| (&a.track, &a.plugin).cmp(&(&b.track, &b.plugin)));
        if json {
            let rows: Vec<_> = all.iter().map(|s| serde_json::json!({
                "track": s.track, "plugin": s.plugin, "rms_db": s.rms_db, "peak_db": s.peak_db,
                "key": s.key.map(|k| KEYS[k as usize]), "key_confidence": s.key_confidence, "bus": s.is_bus(),
                "bands_db": s.bands_db.to_vec(), "band_edges_hz": band_edges().to_vec(),
                "age_ms": s.age_ms, "pid": s.pid,
            })).collect();
            println!("{}", serde_json::to_string_pretty(&rows).unwrap_or_default());
        } else {
            if watch { print!("\x1b[2J\x1b[H"); }
            println!("{:<22} {:<24} {:>7} {:>7}  {:<32}  key", "track", "plugin", "rms", "peak", "20 Hz ─ spectrum ─ 20 kHz");
            for s in &all {
                let key = s.key.map_or("–".to_string(), |k| format!("{} {:.0}%", KEYS[k as usize], s.key_confidence * 100.0));
                let plugin = s.plugin.trim_start_matches("SuperDuper ");
                println!("{:<22} {:<24} {:>7.1} {:>7.1}  {}  {key}", if s.track.is_empty() { "(no track name)" } else { &s.track }, plugin, s.rms_db, s.peak_db, strip(&s.bands_db));
            }
            if all.is_empty() { println!("(nothing on the bus — no SuperDuper plugin is running)"); }
        }
        if !watch { break; }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
}
