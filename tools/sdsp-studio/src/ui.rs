use crate::audio::{Bank, Deck};
use atomic_float::AtomicF32;
use eframe::egui::*;
use sdsp_chain::Audio;
use std::sync::{
    atomic::{AtomicBool, Ordering::Relaxed},
    Arc,
};
use superduper_synth_core::{
    gui::draw_spectrum_strip,
    ui_kit::{self as kit, Theme},
};

pub const SIZE: Vec2 = vec2(1440., 900.);
pub struct Studio {
    pub deck: Arc<Deck>,
    pub name: String,
    waves: Vec<Vec<Vec<f32>>>,
}
fn envelope(a: &Audio) -> Vec<f32> {
    let n = a.frames().div_ceil(1600);
    a.l.chunks(n)
        .zip(a.r.chunks(n))
        .map(|(l, r)| l.iter().chain(r).fold(0f32, |p, x| p.max(x.abs())))
        .collect()
}
fn waveform(p: &Painter, r: Rect, w: &[f32], color: Color32) {
    let peak = w.iter().copied().fold(0.001f32, f32::max);
    for (i, v) in w.iter().enumerate() {
        let x = r.left() + r.width() * i as f32 / w.len() as f32;
        let h = r.height() * 0.46 * v / peak;
        p.vline(
            x,
            r.center().y - h..=r.center().y + h,
            Stroke::new(1_f32, color),
        );
    }
}
fn switch(ui: &mut Ui, title: &str, value: &AtomicBool) {
    if kit::switch(ui, value.load(Relaxed), title).clicked() {
        value.fetch_xor(true, Relaxed);
    }
}
fn fader(ui: &mut Ui, v: &AtomicF32, vertical: bool) {
    let mut db = v.load(Relaxed);
    let slider = Slider::new(&mut db, -60.0..=12.)
        .step_by(0.1)
        .show_value(false);
    let response = ui.add(if vertical { slider.vertical() } else { slider });
    if response.double_clicked() {
        db = 0.;
    }
    if response.changed() || response.double_clicked() {
        v.store(db, Relaxed)
    }
    ui.monospace(format!("{db:+.1} dB"));
}
fn seek(ui: &mut Ui, r: Rect, d: &Deck, end: f64, id: &str) {
    let response = ui.interact(r, ui.id().with(id), Sense::click_and_drag());
    if response.clicked() || response.dragged() {
        if let Some(p) = response.interact_pointer_pos() {
            d.jump(((p.x - r.left()) / r.width()).clamp(0., 1.) as f64 * end);
        }
    }
}
impl Studio {
    pub fn new(deck: Arc<Deck>, name: String) -> Self {
        let waves = deck
            .banks
            .iter()
            .map(|b| {
                let s = &b.take.session;
                std::iter::once(envelope(&s.mix))
                    .chain(s.stems.iter().map(|st| envelope(&st.audio)))
                    .collect()
            })
            .collect();
        Self { deck, name, waves }
    }
    pub fn show(&self, ctx: &Context) {
        kit::apply_style(ctx, kit::Family::Instrument);
        CentralPanel::default().show(ctx, |ui| {
            ScrollArea::vertical().show(ui, |ui| self.draw(ui));
        });
    }

    fn draw(&self, ui: &mut Ui) {
        let t = kit::tokens();
        let d = &self.deck;
        let index = d.selected.load(Relaxed);
        let bank = &d.banks[index];
        let take = &bank.take;
        let s = &take.session;
        let grid = &take.grid;
        let waves = &self.waves[index];
        let end = s.mix.frames() as f64 / s.mix.sr;
        let seconds = (d.pos.load(Relaxed) as f64 / s.mix.sr).min(end);
        let (bar, beat) = grid.position(seconds);
        let progress = (seconds / end) as f32;
        if ui.input(|i| i.key_pressed(Key::Space)) && !ui.ctx().wants_keyboard_input() {
            d.playing.fetch_xor(true, Relaxed);
        }
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("SUPERDUPER")
                    .strong()
                    .size(19.)
                    .color(t.accent),
            );
            ui.label(RichText::new("STUDIO").strong().size(19.));
            ui.separator();
            ui.heading(&self.name);
            ui.separator();
            ui.monospace(format!(
                "{} BPM    {}    {} BARS     RENDER  {:.1} LUFS-I    {:.1} dBTP",
                grid.bpm,
                grid.key(),
                grid.downbeats.len(),
                bank.integrated,
                bank.tp
            ));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let dark = kit::theme() == Theme::Dark;
                if ui.button(if dark { "Daylight" } else { "Dark" }).clicked() {
                    kit::set_theme(if dark { Theme::Light } else { Theme::Dark })
                }
            });
        });
        if d.failed.load(Relaxed) {
            ui.colored_label(t.hot, "Audio device stream interrupted");
        }
        ui.add_space(6.);
        Frame::new()
            .fill(t.surface)
            .inner_margin(10)
            .corner_radius(4)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let playing = d.playing.load(Relaxed);
                    let transport = Button::new(if playing { "▶ PLAYING" } else { "⏸ PAUSED" })
                        .selected(playing)
                        .min_size(vec2(96., 30.));
                    if ui
                        .add(transport)
                        .on_hover_text(if playing {
                            "Pause (Space)"
                        } else {
                            "Play (Space)"
                        })
                        .clicked()
                    {
                        d.playing.fetch_xor(true, Relaxed);
                    }
                    switch(ui, "LOOP", &d.looping);
                    if ui.button("|<").clicked() {
                        d.jump(0.)
                    }
                    let (r, _) = ui.allocate_exact_size(vec2(156., 46.), Sense::hover());
                    ui.painter().rect_filled(r, 3, t.lcd);
                    kit::lcd_text(
                        ui.painter(),
                        r.center(),
                        Align2::CENTER_CENTER,
                        &format!("{bar:03}.{beat}  {seconds:05.2}s"),
                        22.,
                    );
                    let (r, _) = ui.allocate_exact_size(
                        vec2((ui.available_width() - 265.).max(120.), 46.),
                        Sense::hover(),
                    );
                    ui.painter().rect_filled(r, 3, t.lcd);
                    waveform(ui.painter(), r, &waves[0], t.lcd_ink);
                    ui.painter().vline(
                        r.left() + progress * r.width(),
                        r.y_range(),
                        Stroke::new(2_f32, t.warn),
                    );
                    seek(ui, r, d, end, "overview");
                    ui.label("OUT");
                    fader(ui, &d.volume, false);
                });
            });
        ui.add_space(8.);
        ui.horizontal_top(|ui| {
            let width = ui.available_width();
            ui.allocate_ui_with_layout(
                vec2(width * 0.71, 740.),
                Layout::top_down(Align::Min),
                |ui| {
                    arrangement(ui, d, bank, waves, seconds, end);
                    mixer(ui, bank);
                },
            );
            ui.vertical(|ui| {
                sidebar(ui, d, bank, seconds);
            });
        });
    }
}

fn arrangement(ui: &mut Ui, d: &Deck, bank: &Bank, waves: &[Vec<f32>], seconds: f64, end: f64) {
    let t = kit::tokens();
    let grid = &bank.take.grid;
    let s = &bank.take.session;
    kit::card(ui, "Arrangement", |ui| {
        let h = (305. / s.stems.len() as f32).clamp(30., 65.);
        let lane = 154.;
        ScrollArea::vertical()
            .id_salt("lanes")
            .max_height(349.)
            .show(ui, |ui| {
                let (r, _) = ui.allocate_exact_size(
                    vec2(ui.available_width(), 44. + s.stems.len() as f32 * h),
                    Sense::hover(),
                );
                let p = ui.painter_at(r);
                p.rect_filled(r, 3, t.lcd);
                let start = r.left() + lane;
                let x = |time: f64| start + (r.right() - start) * (time / end) as f32;
                for (i, &time) in grid.downbeats.iter().enumerate() {
                    p.vline(
                        x(time),
                        r.top() + 23.0..=r.bottom(),
                        Stroke::new(1_f32, t.lcd_dim),
                    );
                    if i % grid.downbeats.len().div_ceil(20) == 0 {
                        kit::lcd_text(
                            &p,
                            pos2(x(time) + 4., r.top() + 32.),
                            Align2::LEFT_CENTER,
                            &format!("{:02}", i + 1),
                            15.,
                        )
                    }
                }
                let mut label_end = start;
                for section in &grid.sections {
                    let a = x(section.t0);
                    p.vline(
                        a,
                        r.y_range(),
                        Stroke::new(1_f32, t.lcd_ink.gamma_multiply(0.65)),
                    );
                    label_end = p
                        .text(
                            pos2(a.max(label_end) + 5., r.top() + 11.),
                            Align2::LEFT_CENTER,
                            section.id.to_uppercase(),
                            FontId::monospace(12.),
                            t.lcd_ink,
                        )
                        .right();
                }
                for (i, stem) in s.stems.iter().enumerate() {
                    let top = r.top() + 44. + h * i as f32;
                    let row = Rect::from_min_max(pos2(r.left(), top), pos2(r.right(), top + h));
                    p.hline(r.x_range(), top, Stroke::new(1_f32, t.lcd_dim));
                    let label = Rect::from_min_max(row.min, pos2(start - 4., row.bottom()));
                    p.rect_filled(label, 0, t.raised);
                    p.with_clip_rect(label).text(
                        label.left_center() + vec2(8., 0.),
                        Align2::LEFT_CENTER,
                        format!("{:02}  {}", i + 1, stem.name),
                        FontId::monospace(13.),
                        t.text,
                    );
                    let inner = Rect::from_min_max(pos2(start, top + 4.), row.max - vec2(0., 4.));
                    let color = if bank.strips[i].mute.load(Relaxed) {
                        t.lcd_dim
                    } else {
                        t.lcd_ink
                    };
                    if stem.notes.is_empty() {
                        waveform(&p, inner, &waves[i + 1], color)
                    } else {
                        let (low, high) = stem
                            .notes
                            .iter()
                            .fold((127, 0), |(a, b), n| (a.min(n.2), b.max(n.2)));
                        for &(on, dur, key, _) in &stem.notes {
                            let f = (key - low + 1) as f32 / (high - low + 2) as f32;
                            let y = inner.bottom() - f * inner.height();
                            p.rect_filled(
                                Rect::from_min_max(
                                    pos2(x(on), y - 3.),
                                    pos2((x(on + dur) - 1.).max(x(on) + 2.), y + 3.),
                                ),
                                1,
                                color,
                            );
                        }
                    }
                }
                p.vline(x(seconds), r.y_range(), Stroke::new(2_f32, t.warn));
                seek(
                    ui,
                    Rect::from_min_max(pos2(start, r.top()), r.max),
                    d,
                    end,
                    "timeline",
                );
            });
    });
}

fn mixer(ui: &mut Ui, bank: &Bank) {
    let t = kit::tokens();
    let s = &bank.take.session;
    kit::card(ui, "Mixer   /   trim", |ui| {
        let w = (ui.available_width() / s.stems.len() as f32 - 10.).clamp(132., 206.);
        ScrollArea::horizontal().id_salt("mixer").show(ui, |ui| {
            ui.horizontal_top(|ui| {
                for (i, (stem, c)) in s.stems.iter().zip(&bank.strips).enumerate() {
                    ui.allocate_ui_with_layout(
                        vec2(w, 0.),
                        Layout::top_down(Align::Center),
                        |ui| {
                            ui.add(
                                Label::new(
                                    RichText::new(format!("{:02}  {}", i + 1, stem.name)).strong(),
                                )
                                .truncate(),
                            )
                            .on_hover_text(&stem.name);
                            let db = 20. * c.peak.load(Relaxed).max(0.000001).log10();
                            ui.colored_label(
                                if db > 0. { t.hot } else { t.text2 },
                                format!("{db:.1} dBFS"),
                            );
                            ui.horizontal(|ui| {
                                ui.add_space((w - 110.).max(0.) * 0.5);
                                kit::meter_v(ui, (db + 60.) / 66., 146.);
                                fader(ui, &c.db, true);
                            });
                            ui.horizontal(|ui| {
                                ui.add_space((w - 84.).max(0.) * 0.5);
                                switch(ui, "M", &c.mute);
                                switch(ui, "S", &c.solo);
                            });
                            let chain = if stem.chain.is_empty() {
                                "WAV".into()
                            } else {
                                stem.chain.join("  /  ")
                            };
                            ui.add(
                                Label::new(RichText::new(&chain).monospace().color(t.text2))
                                    .truncate(),
                            )
                            .on_hover_text(chain);
                        },
                    );
                }
            });
        });
    });
}

fn sidebar(ui: &mut Ui, d: &Deck, bank: &Bank, seconds: f64) {
    let take = &bank.take;
    let s = &take.session;
    ui.set_width(ui.available_width());
    kit::card(ui, "Takes", |ui| {
        ui.horizontal(|ui| {
            for ch in 'A'..='F' {
                let enabled = d.banks.iter().any(|b| b.take.letter == ch);
                if ui
                    .add_enabled(
                        enabled,
                        Button::new(ch.to_string())
                            .selected(ch == take.letter)
                            .min_size(vec2(38., 31.)),
                    )
                    .on_disabled_hover_text(format!(
                        "Take {ch} is unavailable. Open a session folder containing take{ch}/mix.toml or take{ch}.toml."
                    ))
                    .clicked()
                {
                    let _ = d.select(ch);
                }
            }
        });
        switch(ui, "LUFS MATCH", &d.matched);
    });
    kit::card(ui, "Live output   /   spectrum", |ui| {
        let r = kit::lcd_frame(ui, 170.);
        draw_spectrum_strip(ui, &d.scope, r, s.mix.sr as f32);
        let r = kit::lcd_frame(ui, 64.);
        for (i, (label, v)) in [
            ("LUFS-M", &d.momentary),
            ("LUFS-I", &d.integrated),
            ("dBTP", &d.tp),
        ]
        .into_iter()
        .enumerate()
        {
            let x = r.left() + (i as f32 + 0.5) * r.width() / 3.;
            kit::lcd_text(
                ui.painter(),
                pos2(x, r.top() + 14.),
                Align2::CENTER_CENTER,
                label,
                16.,
            );
            kit::lcd_text(
                ui.painter(),
                pos2(x, r.top() + 41.),
                Align2::CENTER_CENTER,
                &format!("{:.1}", v.load(Relaxed)),
                28.,
            );
        }
        ui.monospace(if s.master.is_empty() {
            "Stereo sum".into()
        } else if !bank.master_bypassed() {
            s.master.join("  /  ")
        } else {
            "Pre-master audition".into()
        });
    });
    kit::card(ui, "MIDI monitor", |ui| {
        for stem in s.stems.iter().filter(|s| !s.notes.is_empty()) {
            let keys = stem
                .notes
                .iter()
                .filter(|n| n.0 <= seconds && seconds < n.0 + n.1)
                .map(|n| n.2.to_string())
                .collect::<Vec<_>>();
            ui.monospace(format!("{:<16} {}", stem.name, keys.join("  ")));
        }
        if s.stems.iter().all(|s| s.notes.is_empty()) {
            ui.weak("Audio stems only");
        }
    });
    kit::card(ui, "Agent log", |ui| {
        ScrollArea::vertical()
            .id_salt("notes")
            .max_height(120.)
            .show(ui, |ui| {
                ui.label(if take.notes.is_empty() {
                    "No notes supplied"
                } else {
                    &take.notes
                });
            });
    });
}
