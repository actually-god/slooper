//! Exercise the bundled script, its actual key input, and the inline editor.
use super::tests::{frame, headless_app, test_time};
use super::*;
use egui::epaint::ClippedShape;
use egui::{Color32, Event, Pos2, Rect, Shape};

const SR: u32 = 48_000;
const BUCKET: usize = SR as usize / 50;
const TITLE: &str = "Key envelopes (dBFS)";

struct Rig {
    app: App,
    ctx: egui::Context,
    inst: std::sync::Arc<fx::Instance>,
}

impl Rig {
    fn new(tag: &str) -> Self {
        let mut app = headless_app(tag);
        app.backend.engine.set_sample_rate(SR);
        app.sample_rate = SR;
        app.add_fx_script(0, "vocoder");
        let inst = app.mcp05_fx_live(0, 0).expect("stock Vocoder instance");
        let ctx = egui::Context::default();
        ctx.global_style_mut(|s| s.animation_time = 0.0);
        Self { app, ctx, inst }
    }

    fn open(&mut self) -> Vec<ClippedShape> {
        self.app.open_fx_editor(0, 0);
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

    fn drag_slider(&mut self, label: &str) {
        crate::fxgui::KIT_PROBE.lock().unwrap().borrow_mut().clear();
        self.paint();
        let row = crate::fxgui::KIT_PROBE.lock().unwrap().borrow().iter()
            .find(|(name, _)| name == label).expect("original slider row").1;
        let start = Pos2::new(row.left() + 55.0, row.center().y);
        let end = Pos2::new(row.left() + 180.0, row.center().y);
        let button = |pos, pressed| Event::PointerButton {
            pos, pressed, button: egui::PointerButton::Primary, modifiers: egui::Modifiers::NONE,
        };
        frame(&mut self.app, &self.ctx, vec![Event::PointerMoved(start)]);
        frame(&mut self.app, &self.ctx, vec![button(start, true)]);
        frame(&mut self.app, &self.ctx, vec![Event::PointerMoved(end)]);
        frame(&mut self.app, &self.ctx, vec![button(end, false)]);
    }

    fn feed(&self, hz: f32, amplitude: f32, frames: usize, stereo: bool, twin: Option<&fx::Instance>) {
        let mut p = [0.0; fx::MAX_PARAMS];
        self.inst.read_params(&mut p);
        for i in 0..frames {
            let sine = |f: f32| (std::f32::consts::TAU / SR as f32 * i as f32 * f).sin();
            let key = amplitude * sine(hz);
            let left = 0.6 * sine(620.0);
            let right = 0.3 * sine(1600.0);
            let render = |inst: &fx::Instance| unsafe {
                if stereo { inst.call_sample_st(left, right, &p, key) }
                else { (inst.call_sample_sc(left, &p, key), 0.0) }
            };
            let (l, r) = render(&self.inst);
            if let Some(twin) = twin {
                let (tl, tr) = render(twin);
                assert_eq!([l.to_bits(), r.to_bits()], [tl.to_bits(), tr.to_bits()], "editor changed audio at frame {i}");
            }
        }
    }
}

fn label(shapes: &[ClippedShape], name: &str) -> (Rect, Color32) {
    shapes.iter().rev().find_map(|s| {
        let Shape::Text(t) = &s.shape else { return None };
        let rect = t.galley.rect.translate(t.pos.to_vec2());
        (t.galley.text() == name && s.clip_rect.contains_rect(rect))
            .then(|| (rect, t.galley.job.sections[0].format.color))
    }).unwrap_or_else(|| panic!("missing or clipped Vocoder label {name}"))
}

fn bars(shapes: &[ClippedShape]) -> Vec<(f32, f32)> {
    let (caption, color) = label(shapes, TITLE);
    let floor = label(shapes, "-60").0.center().y;
    let px_per_db = (floor - label(shapes, "-20").0.center().y) / 40.0;
    assert!(px_per_db > 1.0);
    shapes.iter().filter_map(|s| {
        let Shape::LineSegment { points: [a, b], stroke } = &s.shape else { return None };
        if stroke.color != color || a.x != b.x || !s.clip_rect.contains(caption.center()) { return None; }
        assert_eq!(stroke.width, 2.0, "meter bars must have equal width");
        assert!(s.clip_rect.contains(*a) && s.clip_rect.contains(*b));
        assert!((a.y.max(b.y) - floor).abs() < 1.5, "bar should grow upward from the dBFS floor");
        Some((a.x, (a.y.min(b.y) - floor) / -px_per_db - 60.0))
    }).collect()
}

fn x_at(shapes: &[ClippedShape], hz: f32) -> f32 {
    let (left, right) = (label(shapes, "20 Hz").0.left(), label(shapes, "20k").0.right());
    left + (right - left) * (hz / 20.0).log10() / 3.0
}

fn dominant(bars: &[(f32, f32)]) -> (f32, f32) {
    bars.iter().copied().max_by(|a, b| a.1.total_cmp(&b.1)).expect("live key bars")
}

#[test]
fn v1243_vocoder_live_bands_follow_the_key_and_frequency_slider() {
    let mut rig = Rig::new("v1243-vocoder-live");
    rig.open();
    rig.feed(0.0, 0.0, BUCKET * 10, true, None);
    assert!(bars(&rig.paint()).is_empty(), "carrier alone must not light the key meter");

    // Two actual band centers, with the carrier unaltered. The detector's
    // steady level for a -6.02 dBFS sine is below its raw peak.
    for (band, stereo) in [(2, true), (12, false)] {
        let hz = 220.0 * (7500.0f32 / 220.0).powf(band as f32 / 17.0);
        rig.feed(hz, 0.5, BUCKET * 25, stereo, None);
        let shapes = rig.paint();
        let (x, db) = dominant(&bars(&shapes));
        assert!((x - x_at(&shapes, hz)).abs() < 1.5, "key at {hz:.1} Hz lit the wrong band");
        assert!((-10.0..-6.0).contains(&db), "unexpected absolute detector level: {db:.2} dBFS");
    }

    rig.drag_slider("freq low");
    let low = rig.inst.param(3);
    assert!(low > 660.0, "frequency slider did not move far enough: {low}");
    assert!(bars(&rig.paint()).is_empty(), "old detector packet was relabelled after retuning");
    rig.feed(low, 0.5, BUCKET * 30, true, None);
    let retuned = rig.paint();
    let (x, db) = dominant(&bars(&retuned));
    assert!((x - x_at(&retuned, low)).abs() < 1.5, "the first band did not follow the low-frequency slider");
    assert!((-10.0..-6.0).contains(&db), "retuned detector level: {db:.2} dBFS");

    rig.feed(0.0, 0.0, BUCKET, true, None);
    let (_, decay) = dominant(&bars(&rig.paint()));
    assert!(decay < db - 1.5 && decay > db - 6.0, "one key-off window should show release, not instantaneous silence: {db:.2} to {decay:.2} dBFS");
    rig.feed(0.0, 0.0, BUCKET * 30, true, None);
    assert!(bars(&rig.paint()).is_empty(), "meter never released to the floor");
}

#[test]
fn v1243_vocoder_canvas_is_readable_at_the_default_size() {
    let mut rig = Rig::new("v1243-vocoder-layout");
    let shapes = rig.open();
    let dark = egui::Visuals::dark();
    let light = egui::Visuals::light();
    let save = label(&shapes, "Save").0;
    let first = label(&shapes, "attack ms").0;
    let mut seen: Vec<Rect> = Vec::new();
    for name in [TITLE, "-20", "-40", "-60", "20 Hz", "100", "1k", "10k", "20k"] {
        let (rect, color) = label(&shapes, name);
        for bg in [crate::kit::KIT_BG, dark.panel_fill, dark.window_fill, light.panel_fill, light.window_fill] {
            let ratio = crate::kit::contrast_ratio(color, bg);
            assert!(ratio >= 3.0, "{name}: {ratio:.2}:1 against {bg:?}");
        }
        assert!(save.bottom() < rect.top() && rect.bottom() < first.top(), "{name} overlaps controls");
        assert!(seen.iter().all(|other| !rect.intersects(*other)), "overlapping canvas label {name}");
        seen.push(rect);
    }
    for name in ["release ms", "peakiness", "freq low", "freq high", "brightness", "mix", "out", "spread"] {
        label(&shapes, name);
    }
}

#[test]
fn v1243_vocoder_reopens_empty_and_capture_is_bit_transparent() {
    let mut rig = Rig::new("v1243-vocoder-lifecycle");
    let twin = rig.inst.spawn_fresh(rig.inst.editor_desc()).unwrap();
    rig.feed(500.0, 0.7, BUCKET * 4, true, Some(&twin));
    assert!(bars(&rig.open()).is_empty(), "closed-window audio must not appear on first open");
    rig.feed(900.0, 0.7, BUCKET, true, Some(&twin));
    let live = bars(&rig.paint());
    assert!(!live.is_empty());
    assert_eq!(bars(&rig.paint()), live, "repainting must not advance the meter");
    rig.feed(1300.0, 0.7, BUCKET - 1, false, Some(&twin));
    rig.app.fx_editors.clear();
    rig.feed(6500.0, 0.7, BUCKET * 4, false, Some(&twin));
    assert!(bars(&rig.open()).is_empty(), "a new editor must not show the old session's data");
    rig.feed(500.0, 0.7, BUCKET - 1, false, Some(&twin));
    assert!(bars(&rig.paint()).is_empty(), "the old session must not advance the next tick");
    rig.feed(500.0, 0.7, 1, false, Some(&twin));
    assert!(!bars(&rig.paint()).is_empty(), "mono key processing did not publish a fresh frame");
}
