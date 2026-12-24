//! The A/B slots, through the functions and through a real click.

use super::*;

/// Click the widget whose text is exactly `label` in a headless window, the
/// way a user does (move, press, release).
pub(crate) fn click_label(label: &str, mut draw: impl FnMut(&mut egui::Ui)) {
    fn find(shape: &egui::Shape, label: &str) -> Option<egui::Pos2> {
        match shape {
            egui::Shape::Text(t) if t.galley.text() == label => Some(t.pos + t.galley.rect.center().to_vec2()),
            egui::Shape::Vec(v) => v.iter().find_map(|s| find(s, label)),
            _ => None,
        }
    }
    let ctx = egui::Context::default();
    let mut frame = |events: Vec<egui::Event>| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 300.0))),
            events,
            ..Default::default()
        };
        ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| draw(ui));
        })
    };
    frame(vec![]);
    let out = frame(vec![]);
    let pos = out.shapes.iter().find_map(|s| find(&s.shape, label)).unwrap_or_else(|| panic!("no {label:?} on screen"));
    let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    frame(vec![egui::Event::PointerMoved(pos)]);
    frame(vec![button(true)]);
    frame(vec![button(false)]);
}

static DEFS: &[ParamDef] = &[
    ParamDef { id: 0, name: b"Freq", min: 20.0, max: 20_000.0, default: 1000.0, unit: "Hz" },
    ParamDef { id: 1, name: b"Mix", min: 0.0, max: 1.0, default: 1.0, unit: "" },
];

struct Live { params: Vec<AtomicF32>, dirty: Vec<AtomicBool>, ab: AbSnapshot }

impl Live {
    fn new() -> Self {
        Self {
            params: [440.0, 0.7].map(AtomicF32::new).into(),
            dirty: DEFS.iter().map(|_| AtomicBool::new(false)).collect(),
            ab: AbSnapshot::new(DEFS.len()),
        }
    }
    fn values(&self) -> Vec<f32> { self.params.iter().map(|a| a.load(Ordering::Relaxed)).collect() }
    fn any_dirty(&self) -> bool { self.dirty.iter().any(|d| d.load(Ordering::Relaxed)) }
    fn on_b(&self) -> bool { self.ab.current_is_b.load(Ordering::Relaxed) }
}

#[test]
fn first_switch_to_b_keeps_the_sound_and_tells_the_host_nothing() {
    let l = Live::new();
    ab_swap(&l.ab, &l.params, &l.dirty);
    assert!(l.on_b());
    assert_eq!(l.values(), [440.0, 0.7], "B starts as a copy of A");
    assert!(!l.any_dirty(), "nothing moved, nothing to record");
    // From here on it is an ordinary compare.
    l.params[0].store(900.0, Ordering::Relaxed);
    ab_swap(&l.ab, &l.params, &l.dirty);
    assert_eq!(l.values(), [440.0, 0.7], "A is as it was left");
    assert!(l.any_dirty(), "a real switch reaches the host");
    ab_swap(&l.ab, &l.params, &l.dirty);
    assert_eq!(l.values(), [900.0, 0.7], "and so is B");
}

#[test]
fn a_copy_made_before_the_first_switch_is_what_b_holds() {
    let l = Live::new();
    ab_copy_to_other(&l.ab, &l.params, &l.dirty);
    assert!(!l.on_b(), "a copy does not switch");
    l.params[1].store(0.2, Ordering::Relaxed);
    ab_swap(&l.ab, &l.params, &l.dirty);
    assert_eq!(l.values(), [440.0, 0.7]);
}

#[test]
fn the_old_bar_s_b_button_keeps_the_sound() {
    let l = Live::new();
    click_label("B", |ui| ab_init_bar(ui, &l.ab, &l.params, DEFS, &l.dirty));
    assert!(l.on_b(), "the click landed");
    assert_eq!(l.values(), [440.0, 0.7]);
    assert!(!l.any_dirty());
}
