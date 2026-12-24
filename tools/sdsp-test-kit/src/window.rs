//! A plugin window without a host: draw it, click what is on screen, type.

/// `draw` is a whole window (a plugin's `Headless::draw`, or a panel around the
/// widget under test). One egui context for its life, so focus survives.
pub struct Window<F: FnMut(&egui::Context)> {
    ctx: egui::Context,
    draw: F,
}

impl<F: FnMut(&egui::Context)> Window<F> {
    pub fn new(draw: F) -> Self {
        Self { ctx: egui::Context::default(), draw }
    }

    fn frame(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 1100.0))),
            events,
            ..Default::default()
        };
        self.ctx.run(input, |ctx| (self.draw)(ctx))
    }

    /// Click the text that is exactly `label` the way a user does: move, press, release.
    pub fn click(&mut self, label: &str) {
        fn find(shape: &egui::Shape, label: &str) -> Option<egui::Pos2> {
            match shape {
                egui::Shape::Text(t) if t.galley.text() == label => Some(t.pos + t.galley.rect.center().to_vec2()),
                egui::Shape::Vec(v) => v.iter().find_map(|s| find(s, label)),
                _ => None,
            }
        }
        self.frame(vec![]);
        let out = self.frame(vec![]);
        let pos = out.shapes.iter().find_map(|s| find(&s.shape, label)).unwrap_or_else(|| panic!("no {label:?} on screen"));
        let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        self.frame(vec![egui::Event::PointerMoved(pos)]);
        self.frame(vec![button(true)]);
        self.frame(vec![button(false)]);
    }

    /// Type into whatever has the focus.
    pub fn type_text(&mut self, text: &str) {
        self.frame(vec![egui::Event::Text(text.into())]);
    }
}
