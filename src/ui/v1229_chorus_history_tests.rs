//! Exercise the bundled chorus through the real script callback and editor.
use super::tests::{frame, headless_app, test_time};
use super::*;
use egui::epaint::{ClippedShape, ColorMode};
use egui::{Color32, Pos2, Rect, Shape};
use std::sync::Arc;

const SR: u32 = 48_000;
const BUCKET: usize = SR as usize / 50;
const VOICES: [&str; 4] = ["Voice 1", "Voice 2", "Voice 3", "Voice 4"];

struct Rig {
    app: App,
    ctx: egui::Context,
    inst: Arc<fx::Instance>,
    twin: Arc<fx::Instance>,
    frames: usize,
}

impl Rig {
    fn new(tag: &str) -> Self {
        let mut app = headless_app(tag);
        app.backend.engine.set_sample_rate(SR);
        app.sample_rate = SR;
        app.add_fx_script(0, "chorus");
        let inst = app.mcp05_fx_live(0, 0).expect("bundled chorus instance");
        assert_eq!(inst.sample_rate(), f64::from(SR));
        let twin = inst.spawn_fresh(inst.editor_desc()).expect("independent closed chorus");
        let ctx = egui::Context::default();
        ctx.global_style_mut(|s| s.animation_time = 0.0);
        Self { app, ctx, inst, twin, frames: 0 }
    }

    fn open(&mut self) -> Vec<ClippedShape> {
        self.app.open_fx_editor(0, 0);
        assert!(!self.app.fx_editors.last().expect("chorus editor").is_custom());
        for _ in 0..4 { frame(&mut self.app, &self.ctx, vec![]); }
        self.paint()
    }

    fn paint(&mut self) -> Vec<ClippedShape> {
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1440.0, 853.0))),
            time: Some(test_time()),
            ..Default::default()
        };
        let mut out = self.ctx.run_ui(raw, |ui| self.app.ui_root(ui));
        out.textures_delta.clear();
        out.shapes
    }

    fn feed(&mut self, n: usize) {
        let mut params = [0.0; fx::MAX_PARAMS];
        self.inst.read_params(&mut params);
        for i in self.frames..self.frames + n {
            let l = ((i as f32) * 0.023).sin() * 0.38;
            let r = ((i as f32) * 0.047).cos() * 0.29;
            let (a, b) = unsafe { self.inst.call_sample_st(l, r, &params, 0.0) };
            let (open_l, open_r) = (a.to_bits(), b.to_bits());
            let (a, b) = unsafe { self.twin.call_sample_st(l, r, &params, 0.0) };
            assert_eq!((open_l, open_r), (a.to_bits(), b.to_bits()), "editor changed audio at frame {i}");
        }
        self.frames += n;
    }

    fn raise_base(&mut self) {
        crate::fxgui::KIT_PROBE.lock().unwrap().borrow_mut().clear();
        self.paint();
        let (_, row) = crate::fxgui::KIT_PROBE.lock().unwrap().borrow().iter()
            .find(|(name, _)| name == "base ms").expect("native base slider").clone();
        let start = Pos2::new(row.left() + 55.0, row.center().y);
        let end = Pos2::new(row.left() + 180.0, row.center().y);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos, pressed, button: egui::PointerButton::Primary, modifiers: egui::Modifiers::NONE,
        };
        for event in [egui::Event::PointerMoved(start), button(start, true),
            egui::Event::PointerMoved(end), button(end, false)]
        {
            frame(&mut self.app, &self.ctx, vec![event]);
        }
        assert!(self.inst.param(2) > 27.0, "base gesture landed at {} ms", self.inst.param(2));
    }
}

fn label(s: &[ClippedShape], name: &str, canvas: Option<Rect>) -> (Rect, Color32, Rect) {
    s.iter().rev().find_map(|s| {
        let Shape::Text(t) = &s.shape else { return None };
        let r = t.galley.rect.translate(t.pos.to_vec2());
        (t.galley.text() == name && s.clip_rect.contains_rect(r)
            && canvas.is_none_or(|clip| s.clip_rect == clip))
            .then(|| (r, t.galley.job.sections[0].format.color, s.clip_rect))
    }).unwrap_or_else(|| panic!("missing or clipped chorus label: {name}"))
}

fn traces(shapes: &[ClippedShape], name: &str) -> Vec<Vec<Pos2>> {
    let (_, _, canvas) = label(shapes, "Delay (ms)", None);
    let (_, color, _) = label(shapes, name, Some(canvas));
    shapes.iter().filter_map(|s| match &s.shape {
        Shape::Path(p) if s.clip_rect == canvas && p.stroke.color == ColorMode::Solid(color) => {
            assert!(p.points.iter().all(|pt| canvas.contains(*pt)), "clipped {name} path");
            Some(p.points.clone())
        }
        _ => None,
    }).collect()
}

fn delay_at(s: &[ClippedShape], y: f32) -> f64 {
    let (_, _, canvas) = label(s, "Delay (ms)", None);
    let top = label(s, "45", Some(canvas)).0.center().y;
    let bottom = label(s, "0", Some(canvas)).0.center().y;
    assert!(bottom > top + 90.0, "not enough vertical room for the chorus trace");
    f64::from(45.0 * (bottom - y) / (bottom - top))
}

#[test]
fn v1229_chorus_canvas_and_host_controls_fit_default_editor() {
    let mut rig = Rig::new("v1229-chorus-layout");
    let shapes = rig.open();
    let (axis, _, canvas) = label(&shapes, "Delay (ms)", None);
    let left = label(&shapes, "Left", Some(canvas)).0;
    let right = label(&shapes, "Right", Some(canvas)).0;
    assert!(left.right() < right.left());
    assert!(label(&shapes, "Save", None).0.bottom() < canvas.top());
    for name in ["rate", "depth ms", "base ms", "feedback", "tone", "mix", "out", "voices", "spread"] {
        assert!(label(&shapes, name, None).0.top() >= canvas.bottom(), "overlapping control {name}");
    }
    let mut previous = axis;
    for name in VOICES {
        let next = label(&shapes, name, Some(canvas)).0;
        assert!(previous.right() < next.left(), "overlapping legend {name}");
        previous = next;
    }
    let dark = egui::Visuals::dark();
    let light = egui::Visuals::light();
    let backgrounds = [crate::kit::KIT_BG, dark.panel_fill, dark.window_fill, light.panel_fill, light.window_fill];
    let check_contrast = |color| {
        for bg in backgrounds {
            let ratio = crate::kit::contrast_ratio(color, bg);
            assert!(ratio >= 3.0, "chorus canvas tone {color:?} at {ratio:.2}:1 against {bg:?}");
        }
    };
    for name in VOICES.into_iter().chain(["Delay (ms)", "Left", "Right", "45", "30", "15", "0", "3 s ago", "Now"]) {
        check_contrast(label(&shapes, name, Some(canvas)).1);
    }
    let grids: Vec<_> = shapes.iter().filter_map(|s| match s.shape {
        Shape::LineSegment { stroke, .. } if s.clip_rect == canvas => Some(stroke.color),
        _ => None,
    }).collect();
    assert!(!grids.is_empty(), "both plots need grid marks");
    grids.into_iter().for_each(check_contrast);
}

#[test]
fn v1229_chorus_traces_follow_both_tap_banks_and_the_base_slider() {
    let mut rig = Rig::new("v1229-chorus-taps");
    rig.inst.set_param(0, 2.0);
    rig.inst.set_param(1, 12.0);
    let empty = rig.open();
    assert!(traces(&empty, "Voice 1").is_empty(), "no fabricated history before audio");
    rig.feed(10 * BUCKET);
    let first = rig.paint();
    let left_right = traces(&first, "Voice 1");
    assert_eq!(left_right.len(), 2);
    assert_eq!(traces(&first, "Voice 2").len(), 2);
    assert!(traces(&first, "Voice 3").is_empty());
    assert!(traces(&first, "Voice 4").is_empty());
    for (bank, path) in left_right.iter().enumerate() {
        assert_eq!(path.len(), 10, "one point per 20 ms of processed audio");
        assert!(path.windows(2).all(|w| w[0].x < w[1].x));
        for (i, p) in path.iter().enumerate() {
            let phase = std::f64::consts::TAU * 2.0 * (i + 1) as f64 * 0.02
                + bank as f64 * std::f64::consts::PI;
            let expected = 12.0 + 6.0 * (1.0 - phase.cos());
            let got = delay_at(&first, p.y);
            assert!((got - expected).abs() < 0.6, "bank {bank}, tick {i}: got {got:.2} ms, expected {expected:.2}");
        }
    }
    assert_eq!(traces(&rig.paint(), "Voice 1"), left_right, "GUI time must not scroll the graph");

    rig.raise_base();
    rig.inst.set_param(7, 4.0);
    rig.feed(5 * BUCKET);
    let shifted = rig.paint();
    for path in traces(&shifted, "Voice 1") {
        assert_eq!(path.len(), 15);
        assert!(delay_at(&shifted, path.last().unwrap().y) >= 27.0);
    }
    for name in ["Voice 3", "Voice 4"] {
        let paths = traces(&shifted, name);
        assert_eq!(paths.len(), 2);
        assert!(paths.iter().all(|p| p.len() == 5), "{name} must not appear before it is active");
    }
}

#[test]
fn v1229_chorus_close_and_reopen_discards_history_without_touching_audio() {
    let mut rig = Rig::new("v1229-chorus-reopen");
    rig.feed(3 * BUCKET);
    assert!(traces(&rig.open(), "Voice 1").is_empty());
    rig.feed(3 * BUCKET - 1);
    assert_eq!(traces(&rig.paint(), "Voice 1").len(), 2);
    rig.app.fx_editors.clear();
    rig.feed(4 * BUCKET);
    assert!(traces(&rig.open(), "Voice 1").is_empty());
    rig.feed(BUCKET - 1);
    assert!(traces(&rig.paint(), "Voice 1").is_empty(), "partial pre-close bucket leaked on reopen");
    rig.feed(1);
    assert_eq!(traces(&rig.paint(), "Voice 1").len(), 2, "capture must rearm in a fresh session");
}
