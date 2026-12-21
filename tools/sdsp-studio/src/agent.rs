//! sdsp-bus's rmcp stdio pattern. The window owns the device and the session.
use crate::audio::Deck;
use rmcp::{
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    schemars, ErrorData, ServerHandler, ServiceExt,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::{atomic::Ordering::Relaxed, Arc};
use superduper_synth_core::{
    gui::scope_spectrum,
    mixmap::{is_return_name, MaskingTracker, TrackSpectrum},
};

pub fn snapshot(d: &Deck) -> Value {
    let b = d.bank();
    let t = &b.take;
    let seconds = d.pos.load(Relaxed) as f64 / t.session.mix.sr;
    let (bar, beat) = t.grid.position(seconds);
    let mut spectra = Vec::new();
    let tracks: Vec<_> = t
        .session
        .stems
        .iter()
        .zip(&b.strips)
        .map(|(s, c)| {
            let (rms_db, _, bands_db) = scope_spectrum(&c.scope, 4096);
            spectra.push(TrackSpectrum {
                name: s.name.clone(),
                bus: is_return_name(&s.name),
                rms_db,
                bands_db,
            });
            json!({
                "name":s.name, "plugins":s.chain, "solo":c.solo.load(Relaxed),
                "mute":c.mute.load(Relaxed), "trim_db":c.db.load(Relaxed),
                "peak_dbfs":20.*c.peak.load(Relaxed).max(1e-6).log10()
            })
        })
        .collect();
    let mut tracker = MaskingTracker::mean();
    tracker.update(&spectra);
    let masking: Vec<_> = tracker
        .top(5)
        .iter()
        .map(|c| json!({"a":c.a,"b":c.b,"band":c.band}))
        .collect();
    json!({
        "take":t.letter, "takes":d.banks.iter().map(|b|b.take.letter).collect::<Vec<_>>(),
        "playing":d.playing.load(Relaxed), "looping":d.looping.load(Relaxed),
        "matched":d.matched.load(Relaxed), "volume_db":d.volume.load(Relaxed),
        "seconds":seconds, "bar":bar, "beat":beat, "bpm":t.grid.bpm, "key":t.grid.key(),
        "render_lufs_i":b.integrated, "render_dbtp":b.tp,
        "live_lufs_m":d.momentary.load(Relaxed), "live_lufs_i":d.integrated.load(Relaxed),
        "live_dbtp":d.tp.load(Relaxed), "master_bypassed":b.master_bypassed(),
        "tracks":tracks, "masking":masking, "notes":t.notes
    })
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Control {
    /// One of A through F.
    take: Option<char>,
    /// Exact track name from studio_read. Required for mute, solo and trim_db.
    track: Option<String>,
    solo: Option<bool>,
    mute: Option<bool>,
    trim_db: Option<f32>,
    playing: Option<bool>,
    looping: Option<bool>,
    matched: Option<bool>,
    volume_db: Option<f32>,
    seek_seconds: Option<f64>,
}
impl Control {
    fn apply(self, d: &Deck) -> Result<(), String> {
        if [self.trim_db, self.volume_db]
            .into_iter()
            .flatten()
            .any(|v| !(-60.0..=12.).contains(&v))
        {
            return Err("gain outside -60..12 dB".into());
        }
        let index = match self.take {
            Some(ch) => d
                .banks
                .iter()
                .position(|b| b.take.letter == ch)
                .ok_or("unknown take")?,
            None => d.selected.load(Relaxed),
        };
        let b = &d.banks[index];
        let seek = self.seek_seconds.map(|s| b.frame(s)).transpose()?;
        let strip = if self.track.is_some()
            || self.solo.is_some()
            || self.mute.is_some()
            || self.trim_db.is_some()
        {
            let name = self.track.ok_or("missing track")?;
            let mut hits = b
                .take
                .session
                .stems
                .iter()
                .zip(&b.strips)
                .filter(|(s, _)| s.name == name);
            let (_, c) = hits.next().ok_or("unknown track")?;
            if hits.next().is_some() {
                return Err("ambiguous track name".into());
            }
            Some(c)
        } else {
            None
        };
        if let Some(c) = strip {
            if let Some(v) = self.solo {
                c.solo.store(v, Relaxed)
            }
            if let Some(v) = self.mute {
                c.mute.store(v, Relaxed)
            }
            if let Some(v) = self.trim_db {
                c.db.store(v, Relaxed)
            }
        }
        if self.take.is_some() {
            d.selected.store(index, Relaxed)
        }
        if let Some(v) = self.volume_db {
            d.volume.store(v, Relaxed)
        }
        if let Some(v) = self.matched {
            d.matched.store(v, Relaxed)
        }
        if let Some(v) = self.looping {
            d.looping.store(v, Relaxed)
        }
        if let Some(v) = seek {
            d.seek.store(v, Relaxed)
        }
        if let Some(v) = self.playing {
            d.playing.store(v, Relaxed)
        }
        Ok(())
    }
}

#[derive(Clone)]
struct Server {
    deck: Arc<Deck>,
    tool_router: ToolRouter<Self>,
}
#[rmcp::tool_router]
impl Server {
    #[rmcp::tool(
        description = "Live Studio transport, take, notes, levels and instantaneous masking in bus bands 0–31.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn studio_read(&self) -> String {
        snapshot(&self.deck).to_string()
    }
    #[rmcp::tool(
        description = "Audition a take or change playback. Gains are trims from -60 to +12 dB. Omitted fields are unchanged.",
        annotations(destructive_hint = false, open_world_hint = false)
    )]
    async fn studio_control(
        &self,
        Parameters(update): Parameters<Control>,
    ) -> Result<String, ErrorData> {
        update
            .apply(&self.deck)
            .map_err(|e| ErrorData::invalid_params(e, None))?;
        Ok("Accepted. Read after the next audio block for updated levels.".into())
    }
}
#[rmcp::tool_handler(router = self.tool_router)]
impl ServerHandler for Server {
    fn get_info(&self) -> rmcp::model::ServerInfo {
        rmcp::model::ServerInfo::new(
            rmcp::model::ServerCapabilities::builder()
                .enable_tools()
                .build(),
        )
        .with_server_info(rmcp::model::Implementation::new(
            "sdsp-studio",
            env!("CARGO_PKG_VERSION"),
        ))
    }
}
pub fn serve(deck: Arc<Deck>) -> std::io::Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    rt.block_on(async {
        let server = Server {
            deck,
            tool_router: Server::tool_router(),
        };
        let service = server
            .serve(rmcp::transport::stdio())
            .await
            .map_err(std::io::Error::other)?;
        service.waiting().await.map_err(std::io::Error::other)?;
        Ok(())
    })
}

#[cfg(test)]
#[tokio::test]
async fn agent_switches_and_reads_window_over_mcp() {
    use rmcp::model::CallToolRequestParams;
    let deck = Deck::new(crate::session::load(&crate::tests::demo()).unwrap());
    let server = Server {
        deck: deck.clone(),
        tool_router: Server::tool_router(),
    };
    let (a, b) = tokio::io::duplex(8192);
    let task = tokio::spawn(async move { server.serve(a).await.unwrap().waiting().await.unwrap() });
    let client = ().serve(b).await.unwrap();
    let args = json!({"take":"B","track":"Signal","solo":true,"matched":true});
    client
        .call_tool(
            CallToolRequestParams::new("studio_control")
                .with_arguments(args.as_object().unwrap().clone()),
        )
        .await
        .unwrap();
    assert_eq!(deck.bank().take.letter, 'B');
    let reply = client
        .call_tool(CallToolRequestParams::new("studio_read"))
        .await
        .unwrap();
    let state: Value = serde_json::from_str(&reply.content[0].raw.as_text().unwrap().text).unwrap();
    assert_eq!(state["tracks"][4]["solo"], true);
    assert_eq!(state["matched"], true);
    client.cancel().await.unwrap();
    task.await.unwrap();
}

#[test]
fn invalid_control_is_atomic() {
    let d = crate::tests::short_deck();
    for request in [
        json!({"take":"B","track":"missing","playing":true,"volume_db":-6}),
        json!({"take":"B","track":"missing","solo":true}),
        json!({"take":"B","track":"lead","mute":true,"seek_seconds":1.1}),
        json!({"take":"B","track":"lead","trim_db":13}),
    ] {
        let control: Control = serde_json::from_value(request).unwrap();
        assert!(control.apply(&d).is_err());
        assert_eq!(d.bank().take.letter, 'A');
        assert_eq!(d.volume.load(Relaxed), 0.);
        assert!(!d.playing.load(Relaxed));
        assert!(!d.banks[1].strips[0].mute.load(Relaxed));
        assert_eq!(d.seek.load(Relaxed), usize::MAX);
    }
}
