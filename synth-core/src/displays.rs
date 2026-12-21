//! Live displays on LCD glass — the "графики поинтереснее" half of the
//! redesign (`docs/design/plugin-ui-redesign.html`, section 5).
//!
//! All of it is GUI-thread painting from data plugins already publish (the
//! `LiveScope` ring, meter atomics): no textures, no shaders, nothing new on
//! the audio thread. Per-window state (peak caps, trails, history rings)
//! lives in egui's temp memory keyed by the scope's address, or in a struct
//! the plugin keeps in its `GuiState`.
//!
//! - [`analyzer`] — 32 log bands as segmented LED bars with peak caps that
//!   hang 0.6 s and then fall (Winamp). `gui::draw_spectrum_strip` draws it,
//!   so every plugin's strip became one.
//! - [`scope_trail`] — oscilloscope with a phosphor trail: the last traces
//!   drawn oldest → newest at rising alpha, plus a glow pass under the newest.
//! - [`History`] — a scrolling line + fill (gain reduction over 4 s).
//! - [`Waterfall`] — spectra stacked back to front, pseudo-3D (reverb decay).
//! - [`glow_line`] — the phosphor stroke every curve uses.

use egui::{Color32, Pos2, Rect, Stroke};

use crate::gui::LiveScope;
use crate::ui_kit::{self, tokens};

pub const BANDS: usize = 32;
const HOLD_S: f32 = 0.6;
const BAR_FALL_PER_S: f32 = 1.6; // fraction of full scale per second
const PEAK_FALL_PER_S: f32 = 0.45;

/// A polyline with a phosphor glow: a wide faint pass under a crisp one.
pub fn glow_line(painter: &egui::Painter, pts: Vec<Pos2>, color: Color32, width: f32) {
    if pts.len() < 2 {
        return;
    }
    painter.add(egui::Shape::line(pts.clone(), Stroke::new(width * 4.0, color.gamma_multiply(0.08))));
    painter.add(egui::Shape::line(pts.clone(), Stroke::new(width * 2.2, color.gamma_multiply(0.18))));
    painter.add(egui::Shape::line(pts, Stroke::new(width, color)));
}

/// Fill between a polyline and a horizontal baseline. A mesh, because the
/// area under a spectrum is not convex and `PathShape` fills only convex.
pub fn fill_under(painter: &egui::Painter, pts: &[Pos2], base: f32, color: Color32) {
    if pts.len() < 2 {
        return;
    }
    let mut mesh = egui::Mesh::default();
    for p in pts {
        mesh.colored_vertex(*p, color);
        mesh.colored_vertex(egui::pos2(p.x, base), color);
    }
    for k in 0..pts.len() as u32 - 1 {
        let i = 2 * k;
        mesh.add_triangle(i, i + 1, i + 2);
        mesh.add_triangle(i + 1, i + 3, i + 2);
    }
    painter.add(egui::Shape::mesh(mesh));
}

/// 32 log-spaced band levels (0..1 over -72..0 dB) from the scope's last 1024
/// samples. `None` when the input is silent (saves the FFT).
pub fn band_levels(scope: &LiveScope, sr: f32) -> Option<[f32; BANDS]> {
    const N: usize = 1024;
    let mut buf = vec![0.0_f32; N];
    scope.snapshot(&mut buf);
    let rms = (buf.iter().map(|x| x * x).sum::<f32>() / N as f32).sqrt();
    if rms < 1e-5 {
        return None;
    }
    let mag = crate::analysis::magnitude_spectrum_db(&buf);
    let (f_lo, f_hi) = (25.0_f32, 20_000.0_f32.min(sr * 0.5));
    let mut out = [0.0; BANDS];
    for (b, o) in out.iter_mut().enumerate() {
        let lo = f_lo * (f_hi / f_lo).powf(b as f32 / BANDS as f32);
        let hi = f_lo * (f_hi / f_lo).powf((b + 1) as f32 / BANDS as f32);
        let k0 = ((lo * N as f32 / sr).floor() as usize).max(1);
        let k1 = ((hi * N as f32 / sr).ceil() as usize).clamp(k0 + 1, mag.len());
        let db = mag[k0.min(mag.len() - 1)..k1].iter().copied().fold(-140.0_f32, f32::max);
        // Tilt +3 dB/oct so a mix reads flat, the way analyzers show it.
        let tilt = 3.0 * ((lo * hi).sqrt() / 1000.0).log2();
        *o = ((db + tilt + 72.0) / 72.0).clamp(0.0, 1.0);
    }
    Some(out)
}

#[derive(Clone, Default)]
struct BarsState {
    bars: [f32; BANDS],
    peaks: [f32; BANDS],
    hold: [f32; BANDS],
}

/// Winamp-style analyzer into `rect` (draws its own LCD glass).
pub fn analyzer(ui: &mut egui::Ui, scope: &LiveScope, rect: Rect, sr: f32) {
    let t = tokens();
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 3, t.lcd);
    let id = egui::Id::new(("sdsp_analyzer", scope as *const LiveScope as usize, rect.width() as i32));
    let dt = ui.input(|i| i.stable_dt).clamp(0.0, 0.1);
    let levels = band_levels(scope, sr).unwrap_or([0.0; BANDS]);
    let mut st: BarsState = ui.ctx().data(|d| d.get_temp(id)).unwrap_or_default();
    for b in 0..BANDS {
        st.bars[b] = levels[b].max(st.bars[b] - BAR_FALL_PER_S * dt);
        if st.bars[b] >= st.peaks[b] {
            st.peaks[b] = st.bars[b];
            st.hold[b] = HOLD_S;
        } else {
            st.hold[b] -= dt;
            if st.hold[b] < 0.0 {
                st.peaks[b] = (st.peaks[b] - PEAK_FALL_PER_S * dt).max(0.0);
            }
        }
    }
    let inner = rect.shrink(3.0);
    let bw = inner.width() / BANDS as f32;
    let seg = 3.0;
    let rows = (inner.height() / seg).floor().max(1.0) as usize;
    for b in 0..BANDS {
        let x0 = inner.left() + b as f32 * bw + 0.5;
        let x1 = x0 + (bw - 1.5).max(1.0);
        let lit = (st.bars[b] * rows as f32).round() as usize;
        for k in 0..rows {
            let f = (k as f32 + 0.5) / rows as f32;
            let c = if f < 0.7 { t.lcd_ink } else if f < 0.88 { t.warn } else { t.hot };
            let y1 = inner.bottom() - k as f32 * seg;
            let r = Rect::from_x_y_ranges(x0..=x1, (y1 - seg + 1.0)..=y1);
            painter.rect_filled(r, 0, if k < lit { c } else { t.lcd_dim.gamma_multiply(0.35) });
        }
        if st.peaks[b] > 0.02 {
            let y = inner.bottom() - st.peaks[b] * inner.height();
            painter.rect_filled(Rect::from_x_y_ranges(x0..=x1, (y - 1.5)..=y), 0, Color32::from_rgb(0xd8, 0xff, 0xe0));
        }
    }
    ui_kit::bevel(&painter, rect, true);
    ui.ctx().data_mut(|d| d.insert_temp(id, st));
}

#[derive(Clone, Default)]
struct TrailState {
    traces: Vec<Vec<f32>>,
}

/// Oscilloscope with a phosphor trail (draws its own LCD glass).
pub fn scope_trail(ui: &mut egui::Ui, scope: &LiveScope, rect: Rect, samples: usize) {
    const KEEP: usize = 4;
    let t = tokens();
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 3, t.lcd);
    let cy = rect.center().y;
    painter.line_segment([egui::pos2(rect.left(), cy), egui::pos2(rect.right(), cy)], Stroke::new(1.0_f32, t.lcd_dim));
    let id = egui::Id::new(("sdsp_trail", scope as *const LiveScope as usize));
    let mut st: TrailState = ui.ctx().data(|d| d.get_temp(id)).unwrap_or_default();
    let mut buf = vec![0.0_f32; samples.max(2)];
    scope.snapshot(&mut buf);
    // Trigger on a rising zero crossing so a steady tone stands still.
    let start = buf.windows(2).take(buf.len() / 2).position(|w| w[0] <= 0.0 && w[1] > 0.0).unwrap_or(0);
    let shown: Vec<f32> = buf[start..].iter().copied().take(buf.len() / 2).collect();
    st.traces.push(shown);
    if st.traces.len() > KEEP {
        st.traces.remove(0);
    }
    let half = rect.height() * 0.44;
    let n = st.traces.len();
    for (k, tr) in st.traces.iter().enumerate() {
        let step = rect.width() / (tr.len().saturating_sub(1).max(1) as f32);
        let pts: Vec<Pos2> = tr
            .iter()
            .enumerate()
            .map(|(i, v)| egui::pos2(rect.left() + i as f32 * step, cy - v.clamp(-1.2, 1.2) * half))
            .collect();
        if k + 1 == n {
            glow_line(&painter, pts, t.lcd_ink, 1.4);
        } else {
            let a = 0.12 + 0.25 * (k + 1) as f32 / n as f32;
            painter.add(egui::Shape::line(pts, Stroke::new(1.2_f32, t.lcd_ink.gamma_multiply(a))));
        }
    }
    ui_kit::bevel(&painter, rect, true);
    ui.ctx().data_mut(|d| d.insert_temp(id, st));
}

/// A scrolling history (e.g. gain reduction): push one value per frame,
/// draw newest at the right. Values 0..1, drawn hanging from the top when
/// `from_top` (GR), rising from the bottom otherwise.
pub struct History {
    ring: std::collections::VecDeque<f32>,
    cap: usize,
}

impl History {
    pub fn new(cap: usize) -> Self {
        Self { ring: std::collections::VecDeque::with_capacity(cap), cap: cap.max(2) }
    }

    pub fn push(&mut self, v: f32) {
        if self.ring.len() == self.cap {
            self.ring.pop_front();
        }
        self.ring.push_back(v.clamp(0.0, 1.0));
    }

    pub fn draw(&self, ui: &mut egui::Ui, height: f32, from_top: bool, label: &str, readout: &str) {
        let inner = ui_kit::lcd_frame(ui, height);
        let t = tokens();
        let painter = ui.painter_at(inner);
        let n = self.ring.len();
        if n >= 2 {
            let dx = inner.width() / (self.cap - 1) as f32;
            let y = |v: f32| if from_top { inner.top() + v * inner.height() * 0.9 } else { inner.bottom() - v * inner.height() * 0.9 };
            let pts: Vec<Pos2> = self
                .ring
                .iter()
                .enumerate()
                .map(|(i, &v)| egui::pos2(inner.right() - (n - 1 - i) as f32 * dx, y(v)))
                .collect();
            let base = if from_top { inner.top() } else { inner.bottom() };
            fill_under(&painter, &pts, base, t.lcd_ink.gamma_multiply(0.12));
            glow_line(&painter, pts, t.lcd_ink, 1.4);
        }
        ui_kit::lcd_text(&painter, inner.left_top() + egui::vec2(6.0, 2.0), egui::Align2::LEFT_TOP, label, 15.0);
        ui_kit::lcd_text(&painter, inner.right_bottom() - egui::vec2(6.0, 2.0), egui::Align2::RIGHT_BOTTOM, readout, 18.0);
    }
}

impl History {
    /// Gain-reduction style: values are fractions of `full_db` hanging from the
    /// top, a dB line every 6 dB with its label, and the label and readout on a
    /// row above the glass so neither sits on the trace.
    pub fn draw_db(&self, ui: &mut egui::Ui, height: f32, full_db: f32, label: &str, readout: &str) {
        let t = tokens();
        ui.horizontal(|ui| {
            // Readout first (right), the label only where it still fits beside it.
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(egui::RichText::new(readout).font(ui_kit::lcd_font(ui.ctx(), 18.0)).color(t.text));
                if ui.available_width() > 8.0 * label.chars().count() as f32 {
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.label(egui::RichText::new(label).monospace().size(9.5).color(t.text2));
                    });
                }
            });
        });
        // dB labels sit outside the glass, right of it, so the trace never covers them.
        let (outer, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), height), egui::Sense::hover());
        let rect = egui::Rect::from_min_max(outer.min, egui::pos2(outer.right() - 24.0, outer.bottom()));
        let painter = ui.painter_at(outer);
        ui_kit::paint_glass(&painter, rect);
        let inner = rect.shrink(2.0);
        let y = |frac: f32| inner.top() + frac.clamp(0.0, 1.0) * inner.height();
        let step = 6.0;
        let mut db = step;
        while db < full_db + 0.01 {
            let yy = y(db / full_db);
            painter.line_segment([egui::pos2(inner.left(), yy), egui::pos2(inner.right(), yy)], Stroke::new(1.0_f32, t.lcd_dim));
            let align = if yy > outer.bottom() - 6.0 { egui::Align2::RIGHT_BOTTOM } else { egui::Align2::RIGHT_CENTER };
            painter.text(egui::pos2(outer.right(), yy), align, format!("-{db:.0}"), egui::FontId::monospace(8.5), t.text3);
            db += step;
        }
        let n = self.ring.len();
        if n >= 2 {
            let dx = inner.width() / (self.cap - 1) as f32;
            let pts: Vec<Pos2> =
                self.ring.iter().enumerate().map(|(i, &v)| egui::pos2(inner.right() - (n - 1 - i) as f32 * dx, y(v))).collect();
            fill_under(&painter, &pts, inner.top(), t.lcd_ink.gamma_multiply(0.12));
            glow_line(&painter, pts, t.lcd_ink, 1.4);
        }
    }
}

/// Spectra stacked back to front (newest in front), pseudo-3D. Push band
/// levels every few frames; `draw` paints the whole stack.
pub struct Waterfall {
    rows: std::collections::VecDeque<[f32; BANDS]>,
    cap: usize,
    tick: f32,
}

impl Waterfall {
    pub fn new(cap: usize) -> Self {
        Self { rows: std::collections::VecDeque::with_capacity(cap), cap: cap.max(2), tick: 0.0 }
    }

    /// Feed from a scope; a row is added every `every_s` seconds.
    pub fn feed(&mut self, ui: &egui::Ui, scope: &LiveScope, sr: f32, every_s: f32) {
        self.tick += ui.input(|i| i.stable_dt).clamp(0.0, 0.1);
        if self.tick >= every_s {
            self.tick = 0.0;
            let row = band_levels(scope, sr).unwrap_or([0.0; BANDS]);
            if self.rows.len() == self.cap {
                self.rows.pop_back();
            }
            self.rows.push_front(row);
        }
    }

    pub fn draw(&self, ui: &mut egui::Ui, height: f32, tint: Color32, label: &str) {
        let inner = ui_kit::lcd_frame(ui, height);
        let t = tokens();
        let painter = ui.painter_at(inner);
        let n = self.rows.len();
        let sx = inner.width() * 0.74;
        for k in (0..n).rev() {
            let row = &self.rows[k];
            let ox = inner.left() + k as f32 * inner.width() * 0.26 / self.cap as f32;
            let oy = inner.bottom() - k as f32 * inner.height() * 0.5 / self.cap as f32;
            let pts: Vec<Pos2> = row
                .iter()
                .enumerate()
                .map(|(b, v)| egui::pos2(ox + b as f32 / (BANDS - 1) as f32 * sx, oy - v * inner.height() * 0.5))
                .collect();
            // Occlude the rows behind.
            fill_under(&painter, &pts, oy, t.lcd);
            let age = 1.0 - k as f32 / n.max(1) as f32;
            if k == 0 {
                glow_line(&painter, pts, t.lcd_ink, 1.6);
            } else {
                let c = lerp_color(tint, t.lcd_ink, age).gamma_multiply(0.15 + 0.7 * age * age);
                painter.add(egui::Shape::line(pts, Stroke::new(1.0_f32, c)));
            }
        }
        ui_kit::lcd_text(&painter, inner.left_top() + egui::vec2(6.0, 2.0), egui::Align2::LEFT_TOP, label, 15.0);
    }
}

fn lerp_color(a: Color32, b: Color32, f: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * f.clamp(0.0, 1.0)) as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tone_lights_its_own_band_and_silence_lights_none() {
        let scope = LiveScope::new(4096);
        let sr = 48_000.0;
        assert!(band_levels(&scope, sr).is_none(), "silence skips the FFT");
        for i in 0..4096 {
            scope.push(0.5 * (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / sr).sin());
        }
        let b = band_levels(&scope, sr).expect("tone");
        let top = b.iter().enumerate().max_by(|x, y| x.1.total_cmp(y.1)).map(|(i, _)| i).unwrap();
        let lo = 25.0_f32 * (20_000.0_f32 / 25.0).powf(top as f32 / BANDS as f32);
        let hi = 25.0_f32 * (20_000.0_f32 / 25.0).powf((top + 1) as f32 / BANDS as f32);
        assert!(lo <= 1000.0 && 1000.0 <= hi * 1.05, "1 kHz landed in band {top} ({lo:.0}–{hi:.0} Hz)");
        assert!(b[0] < b[top] - 0.3, "far bands stay dark");
    }

    #[test]
    fn history_keeps_its_capacity() {
        let mut h = History::new(4);
        for k in 0..10 {
            h.push(k as f32 / 10.0);
        }
        assert_eq!(h.ring.len(), 4);
        assert!((h.ring.back().unwrap() - 0.9).abs() < 1e-6);
    }
}
