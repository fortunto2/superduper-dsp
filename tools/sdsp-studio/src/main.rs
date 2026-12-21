mod agent;
mod audio;
mod session;
#[cfg(test)]
mod tests;
mod ui;
use audio::{Deck, Engine};
use eframe::egui;
use std::{path::Path, sync::atomic::Ordering::Relaxed, time::Duration};
use ui::{Studio, SIZE};

impl eframe::App for Studio {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.show(ctx);
        ctx.request_repaint_after(Duration::from_millis(33));
    }
}
fn open(path: &str) -> Result<Studio, String> {
    let p = Path::new(path);
    let name = p
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    Ok(Studio::new(Deck::new(session::load(p)?), name))
}
fn preview(app: &Studio, options: &[String], shot: bool) -> Result<(), String> {
    let d = &app.deck;
    let mut at = 0.;
    for pair in options.chunks(2) {
        let [arg, value] = pair else {
            return Err("missing option value".into());
        };
        match arg.as_str() {
            "--take" if value.len() == 1 => d.select(value.as_bytes()[0] as char)?,
            "--at" => {
                at = value
                    .parse::<f64>()
                    .ok()
                    .filter(|s| s.is_finite() && *s >= 0.)
                    .ok_or("--at expects finite nonnegative seconds")?
            }
            _ => return Err(format!("unknown option {arg}")),
        }
    }
    // Play into `at` from the selected take's own timeline: inspect from the start so
    // integrated LUFS covers the whole span, shot only the last 0.4 s so meters are live.
    let bank = d.bank();
    let end = bank.frame(at).map_err(|e| format!("--at: {e}"))?;
    let warm = if shot {
        (0.4 * bank.take.session.mix.sr) as usize
    } else {
        end
    };
    let start = end - warm.min(end);
    let mut engine = Engine::new(d.clone());
    let mut buf = [0.; 1024];
    d.seek.store(start, Relaxed);
    d.playing.store(true, Relaxed);
    let mut frames = end - start;
    while frames > 0 {
        let n = frames.min(buf.len() / 2);
        engine.fill(&mut buf[..n * 2]);
        frames -= n;
    }
    d.pos.store(end, Relaxed);
    if shot {
        d.playing.store(false, Relaxed);
    }
    Ok(())
}
fn main() -> Result<(), String> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [cmd, path, out, options @ ..] if cmd == "shot" => {
            let app = open(path)?;
            preview(&app, options, true)?;
            let mut h = egui_kittest::Harness::builder()
                .with_size(SIZE)
                .wgpu()
                .build_state(|ctx, app: &mut Studio| app.show(ctx), app);
            h.run_steps(12);
            h.render()?.save(out).map_err(|e| e.to_string())
        }
        [cmd, path, options @ ..] if cmd == "inspect" => {
            let app = open(path)?;
            preview(&app, options, false)?;
            println!("{}", agent::snapshot(&app.deck));
            Ok(())
        }
        [cmd, path] if cmd == "mcp" => {
            // The agent's door without a window or a sound card: the deck plays in real
            // time into nothing, so studio_read sees the levels and masking move.
            let app = open(path)?;
            let d = app.deck.clone();
            let sr = d.bank().take.session.mix.sr;
            std::thread::spawn(move || {
                let mut engine = Engine::new(d);
                let mut buf = [0.; 1024];
                let block = Duration::from_secs_f64(512. / sr);
                loop {
                    engine.fill(&mut buf);
                    std::thread::sleep(block);
                }
            });
            agent::serve(app.deck.clone()).map_err(|e| e.to_string())
        }
        [path] | [path, _] if args.len() == 1 || args[1] == "--mcp" => {
            let app = open(path)?;
            let _stream = app.deck.output()?;
            if args.len() == 2 {
                let d = app.deck.clone();
                std::thread::spawn(move || {
                    if let Err(e) = agent::serve(d) { eprintln!("Studio MCP: {e}"); }
                });
            }
            let options = eframe::NativeOptions {
                viewport: egui::ViewportBuilder::default()
                    .with_inner_size(SIZE)
                    .with_min_inner_size([1180., 680.]),
                ..Default::default()
            };
            eframe::run_native(
                "SuperDuper Studio",
                options,
                Box::new(move |_| Ok(Box::new(app))),
            )
            .map_err(|e| e.to_string())
        }
        _ => {
            Err("sdsp-studio <session> [--mcp] | mcp <session> | inspect <session> | shot <session> <out.png> [--at seconds] [--take B]".into())
        }
    }
}
