//! Meters and bare LCD glass: segmented level / GR bars, the labelled dB
//! meter column with its scale, and glass for plots that draw their own axes.
//! Split out of `ui_kit` (re-exported there) to keep that module under the
//! 1000-line limit.

use super::{bevel, lcd_readout, tokens};

/// Vertical segmented LED meter, `level` 0..1: ok / warn / hot zones on LCD
/// glass, never the accent, so red means "too loud" everywhere.
pub fn meter_v(ui: &mut egui::Ui, level: f32, height: f32) -> egui::Response {
    let t = tokens();
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(10.0, height), egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 2, t.lcd);
    bevel(p, rect, true);
    let lv = level.clamp(0.0, 1.0);
    let seg = 4.0;
    let n = ((rect.height() - 2.0) / seg).floor() as usize;
    for k in 0..n {
        let f = (k as f32 + 0.5) / n as f32;
        let c = if f < 0.6 { t.ok } else if f < 0.85 { t.warn } else { t.hot };
        let y1 = rect.bottom() - 1.0 - k as f32 * seg;
        let r = egui::Rect::from_x_y_ranges(rect.left() + 2.0..=rect.right() - 2.0, y1 - seg + 1.0..=y1);
        p.rect_filled(r, 0, if f <= lv { c } else { c.gamma_multiply(0.12) });
    }
    resp
}

/// Gain-reduction meter: segments light from the top down.
pub fn meter_gr(ui: &mut egui::Ui, amount: f32, height: f32) -> egui::Response {
    let t = tokens();
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(10.0, height), egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 2, t.lcd);
    bevel(p, rect, true);
    let a = amount.clamp(0.0, 1.0);
    let seg = 4.0;
    let n = ((rect.height() - 2.0) / seg).floor() as usize;
    for k in 0..n {
        let f = (k as f32 + 0.5) / n as f32;
        let y0 = rect.top() + 1.0 + k as f32 * seg;
        let r = egui::Rect::from_x_y_ranges(rect.left() + 2.0..=rect.right() - 2.0, y0..=y0 + seg - 1.0);
        p.rect_filled(r, 0, if f <= a { t.lcd_ink } else { t.lcd_dim });
    }
    resp
}

/// Height of the label row above a [`meter_db`] bar; [`meter_scale`] starts
/// its marks this far down so they line up with the bar.
pub const METER_LABEL_H: f32 = 14.0;
const METER_READOUT_H: f32 = 20.0;

/// LCD glass (no grid) on an exact rect: plots that own their axes.
pub fn paint_glass(painter: &egui::Painter, rect: egui::Rect) {
    painter.rect_filled(rect, 3, tokens().lcd);
    bevel(painter, rect, true);
}

/// A labelled vertical level meter in dB: label on top, segmented bar over
/// `floor_db..0`, value below. Level meters light ok / warn / hot by dB
/// (warn from -12, hot from -3), so red means "near clipping" everywhere.
/// `gr = true`: `db` is a reduction (≤ 0) hanging from the top over
/// `floor_db..0` of reduction, lit in LCD ink.
pub fn meter_db(ui: &mut egui::Ui, label: &str, db: f32, floor_db: f32, bar_h: f32, gr: bool) -> egui::Response {
    let t = tokens();
    let w = 54.0;
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, METER_LABEL_H + bar_h + METER_READOUT_H + 4.0), egui::Sense::hover());
    let p = ui.painter();
    p.text(egui::pos2(rect.center().x, rect.top()), egui::Align2::CENTER_TOP, label, egui::FontId::monospace(9.5), t.text2);
    let bar = egui::Rect::from_min_size(egui::pos2(rect.center().x - 7.0, rect.top() + METER_LABEL_H), egui::vec2(14.0, bar_h));
    paint_glass(p, bar);
    let seg = 4.0;
    let n = ((bar.height() - 2.0) / seg).floor().max(1.0) as usize;
    let lit = if gr { (db / floor_db).clamp(0.0, 1.0) } else { (1.0 - db / floor_db).clamp(0.0, 1.0) };
    for k in 0..n {
        let f = (k as f32 + 0.5) / n as f32;
        let (y0, colour) = if gr {
            (bar.top() + 1.0 + k as f32 * seg, t.lcd_ink)
        } else {
            let seg_db = floor_db * (1.0 - f);
            (bar.bottom() - 1.0 - (k + 1) as f32 * seg, if seg_db >= -3.0 { t.hot } else if seg_db >= -12.0 { t.warn } else { t.ok })
        };
        let r = egui::Rect::from_x_y_ranges(bar.left() + 3.0..=bar.right() - 3.0, y0 + 1.0..=y0 + seg);
        p.rect_filled(r, 0, if f <= lit { colour } else { colour.gamma_multiply(0.12) });
    }
    let shown = if db <= floor_db + 0.05 && !gr { "-inf".to_string() } else { format!("{db:.1}") };
    lcd_readout(p, egui::pos2(rect.center().x, bar.bottom() + 4.0 + METER_READOUT_H / 2.0), &shown, 14.0, false);
    resp
}

/// dB marks beside a row of [`meter_db`] bars of the same `floor_db` and height.
pub fn meter_scale(ui: &mut egui::Ui, floor_db: f32, bar_h: f32, marks: &[f32]) {
    let t = tokens();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(24.0, METER_LABEL_H + bar_h + METER_READOUT_H + 4.0), egui::Sense::hover());
    let p = ui.painter();
    let top = rect.top() + METER_LABEL_H;
    for &db in marks {
        let y = top + bar_h * (db / floor_db).clamp(0.0, 1.0);
        p.text(egui::pos2(rect.left() + 2.0, y), egui::Align2::LEFT_CENTER, format!("{:.0}", db.abs().max(0.0) * db.signum()), egui::FontId::monospace(8.5), t.text3);
    }
}

/// Horizontal segmented level bar, `level` 0..1, `width` px (input / key level).
pub fn meter_h(ui: &mut egui::Ui, level: f32, width: f32) -> egui::Response {
    let t = tokens();
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, 10.0), egui::Sense::hover());
    let p = ui.painter();
    paint_glass(p, rect);
    let seg = 4.0;
    let n = ((rect.width() - 2.0) / seg).floor().max(1.0) as usize;
    for k in 0..n {
        let f = (k as f32 + 0.5) / n as f32;
        let c = if f < 0.6 { t.ok } else if f < 0.85 { t.warn } else { t.hot };
        let x0 = rect.left() + 1.0 + k as f32 * seg;
        let r = egui::Rect::from_x_y_ranges(x0..=x0 + seg - 1.0, rect.top() + 2.0..=rect.bottom() - 2.0);
        p.rect_filled(r, 0, if f <= level.clamp(0.0, 1.0) { c } else { c.gamma_multiply(0.12) });
    }
    resp
}
