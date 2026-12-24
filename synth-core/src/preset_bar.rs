//! The shared header + preset bar every SuperDuper window opens with.
//!
//! One call — [`preset_header`] — draws: family dot, plugin name, build, theme
//! switch, mix-map toggle, bypass; then the preset row: ◀ ▶, the name (with a
//! "modified" dot and a browser: search, All / Factory / User / ★ tabs,
//! categories), ★, Save, Save as, A | B, A→B, ↶ ↷, Init.
//!
//! Factory presets stay the plugin's own static table, applied by the
//! plugin's own `apply_preset` (the header returns the index to apply, so the
//! selector param, `active_preset` and dirty flags keep working as before).
//! They are read-only: Save on one becomes Save as. User presets are JSON files
//! in `~/.superduper-dsp/<slug>/presets/` (the folder Wave and Kubyz already
//! use), favourites in `~/.superduper-dsp/<slug>/favourites.json`.
//!
//! Threading: all of it runs on the GUI thread. File I/O happens only on a
//! click (save, delete, favourite) or once when the bar is created; loading a
//! preset writes param atomics + dirty flags exactly like a knob move.

use std::collections::{BTreeSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use atomic_float::AtomicF32;
use egui::{RichText, Stroke};
use superduper_dsp_sdk::clap_helpers::ParamDef;

use crate::gui::{ab_copy_to_other, ab_swap, init_params, AbSnapshot, LiveScope, UserPreset, USER_PRESET_VERSION};
use crate::ui_kit::{self, Family, Theme};

const UNDO_DEPTH: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Selected {
    Factory(usize),
    User(String),
}

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
enum Tab {
    All,
    Factory,
    User,
    Favourites,
}

/// What the header needs from the plugin every frame.
#[derive(Copy, Clone)]
pub struct PresetIo<'a> {
    pub params: &'a [AtomicF32],
    pub defs: &'static [ParamDef],
    pub dirty: &'a [AtomicBool],
    pub ab: &'a AbSnapshot,
    pub bypass: &'a AtomicBool,
    /// Params that never make the sound "modified" and are never written by a
    /// user preset — the stepped `Preset` selector, typically.
    pub ignore: &'a [usize],
}

/// GUI-thread state of one window's preset bar. Keep it in the plugin's
/// `GuiState`.
pub struct PresetBar {
    slug: String,
    factory: Vec<&'static str>,
    categories: Vec<&'static str>,
    user: Vec<String>,
    favourites: BTreeSet<String>,
    selected: Option<Selected>,
    /// Param values right after the last load/save; differs → modified.
    baseline: Vec<f32>,
    /// Frames until the baseline is captured (a factory preset is applied by
    /// the plugin after this call returns, so it lands next frame).
    capture_in: u8,
    last_stable: Vec<f32>,
    undo: VecDeque<Vec<f32>>,
    redo: Vec<Vec<f32>>,
    search: String,
    tab: Tab,
    save_as: Option<String>,
    status: Option<String>,
}

impl PresetBar {
    /// `slug` names the folder (`reverb`, `pad`, …); `factory` the plugin's
    /// static preset names in index order; `initial` the preset the plugin
    /// state says is active.
    pub fn new(slug: &str, factory: Vec<&'static str>, initial: Option<usize>) -> Self {
        let categories = factory.iter().map(|n| category_of(n)).collect();
        let mut bar = Self {
            slug: slug.to_string(),
            factory,
            categories,
            user: Vec::new(),
            favourites: BTreeSet::new(),
            selected: initial.map(Selected::Factory),
            baseline: Vec::new(),
            capture_in: 2,
            last_stable: Vec::new(),
            undo: VecDeque::new(),
            redo: Vec::new(),
            search: String::new(),
            tab: Tab::All,
            save_as: None,
            status: None,
        };
        bar.rescan();
        bar.favourites = load_favourites(&bar.slug);
        bar
    }

    /// Override the name-derived categories (same length as `factory`).
    pub fn with_categories(mut self, cats: &[&'static str]) -> Self {
        if cats.len() == self.factory.len() {
            self.categories = cats.to_vec();
        }
        self
    }

    pub fn selected(&self) -> Option<&Selected> {
        self.selected.as_ref()
    }

    fn dir(&self) -> PathBuf {
        crate::gui::user_preset_dir(&self.slug)
    }

    fn rescan(&mut self) {
        self.user = crate::gui::list_user_presets(&self.slug)
            .iter()
            .filter_map(|p| p.file_stem().and_then(|s| s.to_str()).map(str::to_string))
            .collect();
        self.user.sort_by_key(|s| s.to_lowercase());
    }

    /// The stepped `Preset` selector param names the preset; it never makes
    /// the sound "modified" and a user preset never writes it.
    fn ignored(io: &PresetIo<'_>, i: usize) -> bool {
        io.ignore.contains(&i) || io.defs.get(i).is_some_and(|d| ui_kit::param_name(d) == "Preset")
    }

    fn snapshot(io: &PresetIo<'_>) -> Vec<f32> {
        io.params.iter().map(|a| a.load(Ordering::Relaxed)).collect()
    }

    fn differs(a: &[f32], b: &[f32], io: &PresetIo<'_>) -> bool {
        a.len() != b.len()
            || a.iter().zip(b).enumerate().any(|(i, (x, y))| !Self::ignored(io, i) && (x - y).abs() > 1e-6)
    }

    /// True while any param differs from the loaded preset.
    pub fn is_modified(&self, io: &PresetIo<'_>) -> bool {
        !self.baseline.is_empty() && self.capture_in == 0 && Self::differs(&Self::snapshot(io), &self.baseline, io)
    }

    fn restore(io: &PresetIo<'_>, values: &[f32]) {
        for (i, (a, v)) in io.params.iter().zip(values).enumerate() {
            if Self::ignored(io, i) {
                continue;
            }
            a.store(*v, Ordering::Relaxed);
            if let Some(d) = io.dirty.get(i) {
                d.store(true, Ordering::Relaxed);
            }
        }
    }

    /// Track edits for undo. A change counts as one step once the pointer is
    /// up; changes with no user input this frame (host automation) move the
    /// reference point without filling the undo stack.
    fn track(&mut self, ui: &egui::Ui, io: &PresetIo<'_>) {
        let now = Self::snapshot(io);
        if self.last_stable.is_empty() {
            self.last_stable = now.clone();
        }
        if self.capture_in > 0 {
            self.capture_in -= 1;
            if self.capture_in == 0 {
                self.baseline = now.clone();
            }
        }
        let (down, user_input) = ui.input(|i| {
            (
                i.pointer.any_down(),
                i.pointer.any_released() || i.pointer.any_click() || i.raw_scroll_delta != egui::Vec2::ZERO || !i.keys_down.is_empty(),
            )
        });
        if down || !Self::differs(&now, &self.last_stable, io) {
            return;
        }
        if user_input {
            self.undo.push_back(std::mem::take(&mut self.last_stable));
            if self.undo.len() > UNDO_DEPTH {
                self.undo.pop_front();
            }
            self.redo.clear();
        }
        self.last_stable = now;
    }

    fn visible(&self) -> Vec<Selected> {
        let q = self.search.to_lowercase();
        let hit = |name: &str, cat: &str| q.is_empty() || name.to_lowercase().contains(&q) || cat.to_lowercase().contains(&q);
        let mut out = Vec::new();
        if matches!(self.tab, Tab::All | Tab::Factory | Tab::Favourites) {
            for (i, n) in self.factory.iter().enumerate() {
                if hit(n, self.categories[i]) && (self.tab != Tab::Favourites || self.favourites.contains(&fav_key_f(n))) {
                    out.push(Selected::Factory(i));
                }
            }
        }
        if matches!(self.tab, Tab::All | Tab::User | Tab::Favourites) {
            for n in &self.user {
                if hit(n, "user") && (self.tab != Tab::Favourites || self.favourites.contains(&fav_key_u(n))) {
                    out.push(Selected::User(n.clone()));
                }
            }
        }
        out
    }

    fn name_of(&self, s: &Selected) -> String {
        match s {
            Selected::Factory(i) => self.factory.get(*i).copied().unwrap_or("?").to_string(),
            Selected::User(n) => n.clone(),
        }
    }

    fn fav_key(&self, s: &Selected) -> String {
        match s {
            Selected::Factory(i) => fav_key_f(self.factory.get(*i).copied().unwrap_or("")),
            Selected::User(n) => fav_key_u(n),
        }
    }

    fn toggle_fav(&mut self, s: &Selected) {
        let k = self.fav_key(s);
        if !self.favourites.remove(&k) {
            self.favourites.insert(k);
        }
        save_favourites(&self.slug, &self.favourites);
    }

    fn push_undo(&mut self, io: &PresetIo<'_>) {
        self.undo.push_back(Self::snapshot(io));
        if self.undo.len() > UNDO_DEPTH {
            self.undo.pop_front();
        }
        self.redo.clear();
    }

    fn undo_step(&mut self, io: &PresetIo<'_>) {
        if let Some(prev) = self.undo.pop_back() {
            self.redo.push(Self::snapshot(io));
            Self::restore(io, &prev);
            self.last_stable = prev;
        }
    }

    fn redo_step(&mut self, io: &PresetIo<'_>) {
        if let Some(next) = self.redo.pop() {
            self.undo.push_back(Self::snapshot(io));
            Self::restore(io, &next);
            self.last_stable = next;
        }
    }

    /// Load `s`. Returns the factory index the plugin must apply.
    fn load(&mut self, s: Selected, io: &PresetIo<'_>) -> Option<usize> {
        self.status = None;
        self.push_undo(io);
        match &s {
            Selected::Factory(i) => {
                let i = *i;
                self.selected = Some(s);
                self.capture_in = 2;
                Some(i)
            }
            Selected::User(name) => {
                let path = self.dir().join(format!("{name}.json"));
                match read_user_preset(&path, io.params.len()) {
                    Ok(p) => {
                        Self::restore(io, &p.params);
                        self.selected = Some(s);
                        self.capture_in = 1;
                    }
                    Err(e) => self.status = Some(format!("can't load {name}: {e}")),
                }
                None
            }
        }
    }

    /// Write a user preset; `replace` is Save on the loaded one, otherwise a
    /// new file. False when nothing was written (the status line says why).
    fn save_user(&mut self, name: &str, io: &PresetIo<'_>, replace: bool) -> bool {
        let write = if replace { crate::gui::replace_user_preset } else { crate::gui::save_user_preset };
        match write(&self.slug, name, io.params, serde_json::Value::Null) {
            Ok(path) => {
                let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or(name).to_string();
                self.rescan();
                self.selected = Some(Selected::User(stem.clone()));
                self.baseline = Self::snapshot(io);
                self.capture_in = 0;
                self.status = Some(format!("saved {stem}"));
                true
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                self.status = Some(format!("{e}: pick another name, or load it and press Save"));
                false
            }
            Err(e) => {
                self.status = Some(format!("save failed: {e}"));
                false
            }
        }
    }

    fn delete_user(&mut self, name: &str) {
        let _ = std::fs::remove_file(self.dir().join(format!("{name}.json")));
        self.favourites.remove(&fav_key_u(name));
        save_favourites(&self.slug, &self.favourites);
        if self.selected == Some(Selected::User(name.to_string())) {
            self.selected = None;
        }
        self.rescan();
    }

    fn step(&mut self, dir: i32, io: &PresetIo<'_>) -> Option<usize> {
        let list = self.visible();
        if list.is_empty() {
            return None;
        }
        let pos = self.selected.as_ref().and_then(|s| list.iter().position(|x| x == s));
        let n = list.len() as i32;
        let next = match pos {
            Some(p) => (p as i32 + dir).rem_euclid(n),
            None => if dir > 0 { 0 } else { n - 1 },
        };
        self.load(list[next as usize].clone(), io)
    }

    /// Draw the preset row. Returns the factory preset index to apply.
    pub fn show(&mut self, ui: &mut egui::Ui, io: PresetIo<'_>) -> Option<usize> {
        self.track(ui, &io);
        let t = ui_kit::tokens();
        let fam = ui_kit::family(ui.ctx());
        let acc = fam.accent();
        let mut apply = None;
        let modified = self.is_modified(&io);

        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if icon(ui, "◀", "previous preset").clicked() {
                apply = apply.or(self.step(-1, &io));
            }
            if icon(ui, "▶", "next preset").clicked() {
                apply = apply.or(self.step(1, &io));
            }

            if let Some(buf) = self.save_as.as_mut() {
                let r = ui.add(egui::TextEdit::singleline(buf).desired_width(170.0).hint_text("preset name"));
                r.request_focus();
                let (enter, esc) = ui.input(|i| (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape)));
                let name = buf.trim().to_string();
                if (enter || ui.button("Save").clicked()) && !name.is_empty() {
                    // Nothing written: the field stays open with the name in it.
                    self.save_as = if self.save_user(&name, &io, false) { None } else { Some(name) };
                } else if esc || ui.button("Cancel").clicked() {
                    self.save_as = None;
                }
            } else {
                apply = apply.or(self.name_button(ui, &io, modified, acc));
                let fav_on = self.selected.as_ref().is_some_and(|s| self.favourites.contains(&self.fav_key(s)));
                let star = ui.add(
                    egui::Button::new(RichText::new("★").color(if fav_on { t.warn } else { t.text3 }))
                        .min_size(egui::vec2(26.0, 24.0)),
                );
                if star.on_hover_text("favourite").clicked() {
                    if let Some(s) = self.selected.clone() {
                        self.toggle_fav(&s);
                    }
                }
                let is_user = matches!(self.selected, Some(Selected::User(_)));
                if ui
                    .button("Save")
                    .on_hover_text(if is_user { "overwrite this user preset" } else { "factory presets are read-only: saves a copy" })
                    .clicked()
                {
                    match self.selected.clone() {
                        Some(Selected::User(n)) => {
                            self.save_user(&n, &io, true);
                        }
                        other => self.save_as = Some(other.map(|s| format!("{} copy", self.name_of(&s))).unwrap_or_default()),
                    }
                }
                if ui.button("Save as…").clicked() {
                    self.save_as = Some(self.selected.as_ref().map(|s| self.name_of(s)).unwrap_or_default());
                }
            }

            ui.add_space(4.0);
            // A | B
            let on_b = io.ab.current_is_b.load(Ordering::Relaxed);
            // Wrap A/B as a pair before either button crosses the window edge.
            ui.allocate_ui_with_layout(egui::vec2(48.0, 24.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                for (label, is_b) in [("A", false), ("B", true)] {
                    let on = on_b == is_b;
                    let b = egui::Button::new(RichText::new(label).color(if on { fam.accent_ink() } else { t.text2 }).strong())
                        .fill(if on { acc } else { t.raised })
                        .min_size(egui::vec2(24.0, 24.0))
                        .corner_radius(if is_b {
                            egui::CornerRadius { nw: 0, sw: 0, ne: 6, se: 6 }
                        } else {
                            egui::CornerRadius { nw: 6, sw: 6, ne: 0, se: 0 }
                        });
                    if ui.add(b).on_hover_text("compare two settings").clicked() && !on {
                        self.push_undo(&io);
                        ab_swap(io.ab, io.params, io.dirty);
                    }
                }
            });
            let copy = if on_b { "B→A" } else { "A→B" };
            if ui.button(copy).on_hover_text("copy what you hear into the other slot").clicked() {
                ab_copy_to_other(io.ab, io.params, io.dirty);
                self.status = Some(format!("copied {}", if on_b { "B to A" } else { "A to B" }));
            }
            ui.add_space(4.0);
            let can_undo = !self.undo.is_empty();
            if ui.add_enabled(can_undo, egui::Button::new(RichText::new("↶").size(16.0)).min_size(egui::vec2(24.0, 24.0))).on_hover_text("undo").clicked() {
                self.undo_step(&io);
            }
            let can_redo = !self.redo.is_empty();
            if ui.add_enabled(can_redo, egui::Button::new(RichText::new("↷").size(16.0)).min_size(egui::vec2(24.0, 24.0))).on_hover_text("redo").clicked() {
                self.redo_step(&io);
            }
            if ui.button("Init").on_hover_text("every parameter to its default (undo with ↶)").clicked() {
                self.push_undo(&io);
                init_params(io.params, io.defs, io.dirty);
                self.selected = None;
                self.baseline = io.defs.iter().map(|d| d.default as f32).collect();
            }
        });
        if let Some(s) = &self.status {
            ui.label(RichText::new(s).small().color(t.text3));
        }
        apply
    }

    fn name_button(&mut self, ui: &mut egui::Ui, io: &PresetIo<'_>, modified: bool, acc: egui::Color32) -> Option<usize> {
        let t = ui_kit::tokens();
        let (name, cat) = match &self.selected {
            Some(Selected::Factory(i)) => (self.name_of(&Selected::Factory(*i)), self.categories.get(*i).copied().unwrap_or("")),
            Some(Selected::User(n)) => (n.clone(), "user"),
            None => ("—".to_string(), ""),
        };
        // The rest of the row (★ Save, Save as, A|B, A→B, ↶ ↷, Init) takes ~420 px:
        // leave it that, so the whole bar stays one line at a 600 px window.
        let w = (ui.available_width() - 424.0).clamp(110.0, 280.0);
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 24.0), egui::Sense::click());
        let p = ui.painter();
        // The preset name is an LCD: black glass, lit VT323 text.
        p.rect_filled(rect, 3, t.lcd);
        ui_kit::bevel(p, rect, true);
        if resp.hovered() {
            p.rect_stroke(rect, 3, Stroke::new(1.0_f32, acc.gamma_multiply(0.5)), egui::StrokeKind::Inside);
        }
        let mut x = rect.left() + 8.0;
        if modified {
            p.circle_filled(egui::pos2(x + 3.0, rect.center().y), 3.5, t.warn);
            x += 12.0;
        }
        let font = |sz: f32| ui_kit::lcd_font(ui.ctx(), sz);
        let name_galley = p.layout_no_wrap(name.to_uppercase(), font(19.0), t.lcd_ink);
        if !cat.is_empty() {
            let g = p.layout_no_wrap(cat.to_uppercase(), font(14.0), t.lcd_ink.gamma_multiply(0.45));
            let gw = g.size().x;
            if x + gw + 7.0 + name_galley.size().x <= rect.right() - 18.0 {
                p.galley(egui::pos2(x, rect.center().y - g.size().y / 2.0), g, t.lcd_ink);
                x += gw + 7.0;
            }
        }
        let g = name_galley;
        let gw = g.size().x;
        let clip = egui::Rect::from_x_y_ranges(x..=(rect.right() - 18.0), rect.y_range());
        p.with_clip_rect(clip).galley(egui::pos2(x, rect.center().y - g.size().y / 2.0), g, t.lcd_ink);
        if modified && x + gw + 6.0 < rect.right() - 40.0 {
            p.text(egui::pos2(x + gw + 6.0, rect.center().y), egui::Align2::LEFT_CENTER, "*MOD", font(15.0), t.warn);
        }
        ui_kit::paint_chevron(p, egui::pos2(rect.right() - 9.0, rect.center().y), 7.0, t.lcd_ink.gamma_multiply(0.7));
        let resp = resp.on_hover_text(format!("{name} — browse presets"));

        let mut apply = None;
        egui::Popup::from_toggle_button_response(&resp)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .width(300.0)
            .show(|ui| {
                apply = self.browser(ui, io, acc);
            });
        apply
    }

    fn browser(&mut self, ui: &mut egui::Ui, io: &PresetIo<'_>, acc: egui::Color32) -> Option<usize> {
        let t = ui_kit::tokens();
        ui.set_min_width(290.0);
        let total = self.factory.len() + self.user.len();
        let search = ui.add(
            egui::TextEdit::singleline(&mut self.search)
                .hint_text(format!("Search {total} presets…"))
                .desired_width(f32::INFINITY),
        );
        if !search.has_focus() && self.search.is_empty() && ui.memory(|m| m.focused().is_none()) {
            search.request_focus();
        }
        ui.horizontal(|ui| {
            for (tab, label) in [(Tab::All, "All"), (Tab::Factory, "Factory"), (Tab::User, "User"), (Tab::Favourites, "★")] {
                if ui.selectable_label(self.tab == tab, label).clicked() {
                    self.tab = tab;
                }
            }
        });
        ui.separator();
        let list = self.visible();
        let mut apply = None;
        let mut pick: Option<Selected> = None;
        let mut fav: Option<Selected> = None;
        let mut delete: Option<String> = None;
        // Keyboard: ↑ ↓ move the selection and load, Enter closes.
        let (up, down, enter) = ui.input(|i| (i.key_pressed(egui::Key::ArrowUp), i.key_pressed(egui::Key::ArrowDown), i.key_pressed(egui::Key::Enter)));
        if (up || down) && !list.is_empty() {
            let pos = self.selected.as_ref().and_then(|s| list.iter().position(|x| x == s));
            let n = list.len() as i32;
            let next = match pos {
                Some(p) => (p as i32 + if down { 1 } else { -1 }).rem_euclid(n),
                None => 0,
            };
            pick = Some(list[next as usize].clone());
        }
        if enter {
            if self.selected.as_ref().is_none_or(|s| !list.contains(s)) {
                pick = list.first().cloned();
            }
            ui.close();
        }
        egui::ScrollArea::vertical().max_height(280.0).show(ui, |ui| {
            if list.is_empty() {
                ui.label(RichText::new("nothing matches").color(t.text3));
            }
            for s in &list {
                let cur = self.selected.as_ref() == Some(s);
                let is_fav = self.favourites.contains(&self.fav_key(s));
                ui.horizontal(|ui| {
                    if ui
                        .add(egui::Button::new(RichText::new("★").color(if is_fav { t.warn } else { t.text3 })).frame(false))
                        .clicked()
                    {
                        fav = Some(s.clone());
                    }
                    let (name, cat) = match s {
                        Selected::Factory(i) => (self.factory[*i].to_string(), self.categories[*i]),
                        Selected::User(n) => (n.clone(), "user"),
                    };
                    let text = RichText::new(name).color(if cur { acc } else { t.text });
                    let r = ui.add(egui::Button::selectable(cur, text).min_size(egui::vec2(ui.available_width() - 58.0, 20.0)));
                    ui.label(RichText::new(cat.to_uppercase()).size(9.5).color(t.text3));
                    if r.clicked() {
                        pick = Some(s.clone());
                    }
                    if let Selected::User(n) = s {
                        r.context_menu(|ui| {
                            if ui.button(format!("Delete \"{n}\"")).clicked() {
                                delete = Some(n.clone());
                                ui.close();
                            }
                        });
                    }
                });
            }
        });
        ui.separator();
        ui.label(
            RichText::new(format!("↑↓ load · Enter close · right-click a user preset to delete\n{}", self.dir().display()))
                .size(10.0)
                .color(t.text3),
        );
        if let Some(s) = fav {
            self.toggle_fav(&s);
        }
        if let Some(n) = delete {
            self.delete_user(&n);
        }
        if let Some(s) = pick {
            apply = self.load(s, io);
        }
        apply
    }
}

fn icon(ui: &mut egui::Ui, glyph: &str, hint: &str) -> egui::Response {
    ui.add(egui::Button::new(glyph).min_size(egui::vec2(24.0, 24.0))).on_hover_text(hint)
}

fn fav_key_f(n: &str) -> String {
    format!("f:{n}")
}
fn fav_key_u(n: &str) -> String {
    format!("u:{n}")
}

fn favourites_path(slug: &str) -> PathBuf {
    crate::gui::superduper_home().join(slug).join("favourites.json")
}

fn load_favourites(slug: &str) -> BTreeSet<String> {
    std::fs::read_to_string(favourites_path(slug))
        .ok()
        .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
        .map(|v| v.into_iter().collect())
        .unwrap_or_default()
}

fn save_favourites(slug: &str, favs: &BTreeSet<String>) {
    let path = favourites_path(slug);
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    if let Ok(s) = serde_json::to_string_pretty(&favs.iter().collect::<Vec<_>>()) {
        let _ = std::fs::write(path, s);
    }
}

/// Read a user preset; tolerate a few appended/removed params (same rule as
/// `user_preset::PARAM_COUNT_TOLERANCE`), reject another plugin's file.
pub fn read_user_preset(path: &std::path::Path, n_params: usize) -> Result<UserPreset, String> {
    let s = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let p: UserPreset = serde_json::from_str(&s).map_err(|e| e.to_string())?;
    if p.version != USER_PRESET_VERSION {
        return Err(format!("format version {}", p.version));
    }
    if p.params.len().abs_diff(n_params) > crate::user_preset::PARAM_COUNT_TOLERANCE {
        return Err(format!("{} params, this plugin has {n_params}", p.params.len()));
    }
    if p.params.iter().any(|v| !v.is_finite()) {
        return Err("non-finite value".into());
    }
    Ok(p)
}

/// A category from the preset's name — good enough to group 5–20 factory
/// presets without touching every plugin's table.
pub fn category_of(name: &str) -> &'static str {
    let n = name.to_lowercase();
    let has = |w: &[&str]| w.iter().any(|x| n.contains(x));
    if has(&["init", "default", "flat", "clean slate"]) {
        "basic"
    } else if has(&["vocal", "vox", "voice", "sing", "rap", "de-ess", "sib"]) {
        "vocal"
    } else if has(&["drum", "kick", "snare", "hat", "perc", "room", "clap", "808"]) {
        "drums"
    } else if has(&["bass", "sub", "low"]) {
        "bass"
    } else if has(&["master", "mix bus", "bus", "glue", "polish", "loud"]) {
        "mix"
    } else if has(&["pad", "string", "choir", "hall", "ambient", "wash", "drone", "cloud", "freeze"]) {
        "ambient"
    } else if has(&["lead", "pluck", "key", "piano", "brass", "bell"]) {
        "lead"
    } else {
        "creative"
    }
}

// ---------------------------------------------------------------------------
// The header
// ---------------------------------------------------------------------------

/// Everything above the plugin's body: title row + preset row (+ the mix
/// strip when `scope` is given). Replaces `top_bar_mix` + `ab_init_bar`.
/// Returns the factory preset index the plugin must apply.
pub fn preset_header(
    ui: &mut egui::Ui,
    scope: Option<&LiveScope>,
    title: &str,
    build_num: &str,
    bar: &mut PresetBar,
    io: PresetIo<'_>,
) -> Option<usize> {
    let fam = Family::of(title);
    ui_kit::apply_style(ui.ctx(), fam);
    title_row(ui, scope, title, build_num, io.bypass, fam);
    let apply = bar.show(ui, io);
    if let Some(scope) = scope {
        crate::mix_view::mix_strip(ui, scope);
    }
    ui.add_space(4.0);
    apply
}

/// The folder name for a plugin's user files, from its display title:
/// "SuperDuper Mid Side" → "mid-side".
pub fn slug_of(title: &str) -> String {
    title
        .strip_prefix("SuperDuper ")
        .unwrap_or(title)
        .trim()
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join("-")
}

/// [`preset_header`] for a GUI that keeps its older `selected_preset` +
/// `preset_names` fields: the bar is created on first use and the
/// selection is mirrored back, so the plugin's own code keeps working.
#[allow(clippy::too_many_arguments)]
pub fn header_compat(
    ui: &mut egui::Ui,
    scope: Option<&LiveScope>,
    title: &str,
    build_num: &str,
    bar: &mut Option<PresetBar>,
    names: &[&'static str],
    selected: &mut Option<usize>,
    io: PresetIo<'_>,
) -> Option<usize> {
    let bar = bar.get_or_insert_with(|| PresetBar::new(&slug_of(title), names.to_vec(), *selected));
    let picked = preset_header(ui, scope, title, build_num, bar, io);
    if let Some(i) = picked {
        *selected = Some(i);
    }
    picked
}

/// Title row and the window's footer strip: family dot · name · build · theme · mix · bypass.
pub fn title_row(ui: &mut egui::Ui, scope: Option<&LiveScope>, title: &str, build_num: &str, bypass: &AtomicBool, fam: Family) {
    let t = ui_kit::tokens();
    let acc = fam.accent();
    let led = fam.tint();
    let short = title.strip_prefix("SuperDuper ").unwrap_or(title);
    ui_kit::footer::footer(ui);
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(egui::vec2(12.0, 18.0), egui::Sense::hover());
        ui.painter().circle_filled(r.center(), 6.5, led.gamma_multiply(0.22));
        ui.painter().circle_filled(r.center(), 4.0, led);
        ui.label(RichText::new(short.to_uppercase()).size(14.0).strong().color(t.text));
        ui.label(RichText::new("SuperDuper").size(12.0).color(t.text3));
        ui.label(RichText::new(format!("b{build_num}")).monospace().size(10.5).color(t.text3));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let bypassed = bypass.load(Ordering::Relaxed);
            let power = ui
                .add(egui::Button::new("").min_size(egui::vec2(26.0, 24.0)).corner_radius(12))
                .on_hover_text(if bypassed { "bypassed: click to enable" } else { "on: click to bypass" });
            ui_kit::paint_power(ui.painter(), power.rect.center() + egui::vec2(0.0, 1.0), 6.0, if bypassed { t.text3 } else { acc });
            if power.clicked() {
                bypass.store(!bypassed, Ordering::Relaxed);
            }
            let (next, hint) = match ui_kit::theme() {
                Theme::Dark => (Theme::Light, "daylight theme"),
                Theme::Light => (Theme::Dark, "dark theme"),
            };
            let th = ui.add(egui::Button::new("").frame(false).min_size(egui::vec2(20.0, 20.0))).on_hover_text(hint);
            ui_kit::paint_theme(ui.painter(), th.rect.center(), 5.5, t.text2);
            if th.clicked() {
                ui_kit::set_theme(next);
                ui_kit::apply_style(ui.ctx(), fam);
            }
            if scope.is_some() {
                crate::mix_view::mix_toggle(ui);
            }
        });
    });
    let r = ui.available_rect_before_wrap();
    ui.painter().line_segment([egui::pos2(r.left(), r.top()), egui::pos2(r.right(), r.top())], Stroke::new(1.0_f32, t.border));
    ui.add_space(6.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    static DEFS: &[ParamDef] = &[
        ParamDef { id: 0, name: b"Mix", min: 0.0, max: 1.0, default: 0.5, unit: "" },
        ParamDef { id: 1, name: b"Decay", min: 0.0, max: 10.0, default: 2.0, unit: "s" },
        ParamDef { id: 2, name: b"Preset", min: 0.0, max: 3.0, default: 0.0, unit: "" },
    ];

    /// One headless egui frame with the bar in it (no renderer needed).
    fn frame(ctx: &egui::Context, bar: &mut PresetBar, io: PresetIo<'_>) -> Option<usize> {
        let mut out = None;
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| out = bar.show(ui, io));
        });
        out
    }

    #[test]
    fn modified_follows_the_sound_not_the_selector_and_undo_brings_it_back() {
        let params: Vec<AtomicF32> = DEFS.iter().map(|d| AtomicF32::new(d.default as f32)).collect();
        let dirty: Vec<AtomicBool> = DEFS.iter().map(|_| AtomicBool::new(false)).collect();
        let ab = AbSnapshot::new(DEFS.len());
        let bypass = AtomicBool::new(false);
        let io = PresetIo { params: &params, defs: DEFS, dirty: &dirty, ab: &ab, bypass: &bypass, ignore: &[] };
        let mut bar = PresetBar::new("sdsp-test-no-such-plugin", vec!["Init", "Big"], Some(0));
        let ctx = egui::Context::default();
        for _ in 0..3 {
            frame(&ctx, &mut bar, io);
        }
        assert!(!bar.is_modified(&io), "fresh load is the preset");
        params[2].store(1.0, Ordering::Relaxed);
        assert!(!bar.is_modified(&io), "the Preset selector is a label, not the sound");
        bar.push_undo(&io);
        params[1].store(7.5, Ordering::Relaxed);
        assert!(bar.is_modified(&io));
        assert!(!dirty[1].load(Ordering::Relaxed));
        bar.undo_step(&io);
        assert_eq!(params[1].load(Ordering::Relaxed), 2.0, "undo restores");
        assert!(dirty[1].load(Ordering::Relaxed), "and tells the host");
        assert!(!bar.is_modified(&io));
        bar.redo_step(&io);
        assert_eq!(params[1].load(Ordering::Relaxed), 7.5, "redo re-applies");
    }

    /// A real pointer click on the header's next button, not a call to `step`:
    /// the path a user takes in the plugin window. Scans the bar's first rows
    /// for the button so the test does not pin pixel positions.
    #[test]
    fn clicking_next_in_the_header_returns_the_next_preset() {
        let params: Vec<AtomicF32> = DEFS.iter().map(|d| AtomicF32::new(d.default as f32)).collect();
        let dirty: Vec<AtomicBool> = DEFS.iter().map(|_| AtomicBool::new(false)).collect();
        let ab = AbSnapshot::new(DEFS.len());
        let bypass = AtomicBool::new(false);
        let io = PresetIo { params: &params, defs: DEFS, dirty: &dirty, ab: &ab, bypass: &bypass, ignore: &[] };
        let mut bar = PresetBar::new("sdsp-test-no-such-plugin", vec!["Init", "Big", "Small"], Some(0));
        let ctx = egui::Context::default();
        let run = |bar: &mut PresetBar, events: Vec<egui::Event>| {
            let mut out = None;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(560.0, 300.0))),
                events,
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| out = bar.show(ui, io));
            });
            out
        };
        run(&mut bar, vec![]);
        let mut hits = Vec::new();
        for y in (0..60).step_by(4) {
            for x in (0..120).step_by(4) {
                let pos = egui::pos2(x as f32, y as f32);
                let press = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
                run(&mut bar, vec![egui::Event::PointerMoved(pos)]);
                run(&mut bar, vec![press(true)]);
                if let Some(i) = run(&mut bar, vec![press(false)]) {
                    hits.push(i);
                }
                run(&mut bar, vec![egui::Event::PointerGone]);
            }
        }
        assert!(hits.contains(&1), "clicking next from Init picks Big (index 1); got {hits:?}");
    }

    /// The first click on B in every plugin window used to load zeros.
    #[test]
    fn the_first_click_on_b_keeps_the_sound() {
        let params: Vec<AtomicF32> = [0.8, 4.0, 1.0].map(AtomicF32::new).into();
        let dirty: Vec<AtomicBool> = DEFS.iter().map(|_| AtomicBool::new(false)).collect();
        let ab = AbSnapshot::new(DEFS.len());
        let bypass = AtomicBool::new(false);
        let io = PresetIo { params: &params, defs: DEFS, dirty: &dirty, ab: &ab, bypass: &bypass, ignore: &[] };
        let mut bar = PresetBar::new("sdsp-test-no-such-plugin", vec!["Init"], Some(0));
        crate::gui::ab_tests::click_label("B", |ui| { bar.show(ui, io); });
        assert!(ab.current_is_b.load(Ordering::Relaxed), "the click landed");
        assert_eq!(PresetBar::snapshot(&io), [0.8, 4.0, 1.0]);
        assert!(dirty.iter().all(|d| !d.load(Ordering::Relaxed)), "no zeros into the automation lanes");
    }

    #[test]
    fn save_as_never_replaces_a_preset_and_save_does() {
        // An absolute slug keeps the files out of the user's home.
        let base = std::env::temp_dir().join(format!("sdsp-bar-{}", std::process::id()));
        std::fs::remove_dir_all(&base).ok();
        let params: Vec<AtomicF32> = [0.1, 1.0, 0.0].map(AtomicF32::new).into();
        let dirty: Vec<AtomicBool> = DEFS.iter().map(|_| AtomicBool::new(false)).collect();
        let ab = AbSnapshot::new(DEFS.len());
        let bypass = AtomicBool::new(false);
        let io = PresetIo { params: &params, defs: DEFS, dirty: &dirty, ab: &ab, bypass: &bypass, ignore: &[] };
        let mut bar = PresetBar::new(base.to_str().unwrap(), vec!["Init"], Some(0));
        let mix_in = |bar: &PresetBar, name: &str| read_user_preset(&bar.dir().join(format!("{name}.json")), 3).unwrap().params[0];
        assert!(bar.save_user("бас", &io, false));
        params[0].store(0.2, Ordering::Relaxed);
        assert!(bar.save_user("пэд", &io, false));
        assert_eq!(bar.user, ["бас", "пэд"]);

        params[0].store(0.3, Ordering::Relaxed);
        bar.save_as = Some("бас".into());
        crate::gui::ab_tests::click_label("Save", |ui| { bar.show(ui, io); });
        assert_eq!(mix_in(&bar, "бас"), 0.1, "Save as kept the old preset");
        assert_eq!(bar.save_as.as_deref(), Some("бас"), "and the field stays open");
        assert!(bar.status.as_ref().is_some_and(|s| s.contains("already exists")), "{:?}", bar.status);

        bar.save_as = None;
        bar.selected = Some(Selected::User("бас".into()));
        crate::gui::ab_tests::click_label("Save", |ui| { bar.show(ui, io); });
        assert_eq!(mix_in(&bar, "бас"), 0.3, "Save on the loaded preset updates it");
        assert_eq!(mix_in(&bar, "пэд"), 0.2);
        std::fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn stepping_wraps_and_returns_the_factory_index_to_apply() {
        let params: Vec<AtomicF32> = DEFS.iter().map(|d| AtomicF32::new(d.default as f32)).collect();
        let dirty: Vec<AtomicBool> = DEFS.iter().map(|_| AtomicBool::new(false)).collect();
        let ab = AbSnapshot::new(DEFS.len());
        let bypass = AtomicBool::new(false);
        let io = PresetIo { params: &params, defs: DEFS, dirty: &dirty, ab: &ab, bypass: &bypass, ignore: &[] };
        let mut bar = PresetBar::new("sdsp-test-no-such-plugin", vec!["Init", "Big", "Small"], Some(2));
        assert_eq!(bar.step(1, &io), Some(0), "next after the last wraps to the first");
        assert_eq!(bar.step(-1, &io), Some(2), "previous from the first wraps to the last");
        bar.search = "bi".into();
        assert_eq!(bar.step(1, &io), Some(1), "the search filter limits stepping");
        assert_eq!(slug_of("SuperDuper Mid Side"), "mid-side");
    }

    #[test]
    fn categories_from_names() {
        assert_eq!(category_of("Vocal Plate"), "vocal");
        assert_eq!(category_of("Drum Room"), "drums");
        assert_eq!(category_of("Default"), "basic");
        assert_eq!(category_of("808 Sub"), "drums");
        assert_eq!(category_of("Ambient Hall"), "ambient");
        assert_eq!(category_of("Weird Thing"), "creative");
    }

    #[test]
    fn user_preset_file_round_trips_and_rejects_another_plugin() {
        let dir = std::env::temp_dir().join(format!("sdsp-pb-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("x.json");
        let p = UserPreset { version: USER_PRESET_VERSION, name: "x".into(), params: vec![0.5; 10], extra: serde_json::Value::Null };
        std::fs::write(&path, serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(read_user_preset(&path, 10).unwrap().params.len(), 10);
        assert!(read_user_preset(&path, 11).is_ok(), "one appended param still loads");
        assert!(read_user_preset(&path, 30).is_err(), "another plugin's file is refused");
        std::fs::remove_file(&path).ok();
    }
}
