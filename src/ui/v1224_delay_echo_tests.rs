//! Stock Delay: real editor frames and the bundled stereo process callback.
use super::tests::{frame, headless_app, test_time};
use super::*;
use egui::epaint::{ClippedShape, ColorMode};
use egui::{Color32, Pos2, Rect, Shape};

const SR: u32 = 48_000;
const BUCKET: usize = SR as usize / 50;

struct DelayEditor {
    app: App,
    ctx: egui::Context,
    inst: std::sync::Arc<fx::Instance>,
}

impl DelayEditor {
    fn new(tag: &str) -> Self {
        let mut app = headless_app(tag);
        app.backend.engine.set_sample_rate(SR);
        app.sample_rate = SR;
        app.add_fx_script(0, "delay");
        let inst = app.mcp05_fx_live(0, 0).expect("bundled Delay instance");
        assert_eq!(inst.sample_rate(), f64::from(SR));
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

    fn drag_time_left(&mut self) {
        crate::fxgui::KIT_PROBE.lock().unwrap().borrow_mut().clear();
        self.paint();
        let row = crate::fxgui::KIT_PROBE.lock().unwrap().borrow().iter()
            .find(|(label, _)| label == "time ms").expect("original time slider").1;
        let start = Pos2::new(row.left() + 60.0, row.center().y);
        let end = Pos2::new(row.left() + 3.0, row.center().y);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos, pressed, button: egui::PointerButton::Primary, modifiers: egui::Modifiers::NONE,
        };
        frame(&mut self.app, &self.ctx, vec![egui::Event::PointerMoved(start)]);
        frame(&mut self.app, &self.ctx, vec![button(start, true)]);
        frame(&mut self.app, &self.ctx, vec![egui::Event::PointerMoved(end)]);
        frame(&mut self.app, &self.ctx, vec![button(end, false)]);
        assert!(self.inst.param(0) < 160.0, "time slider did not move: {}", self.inst.param(0));
    }
}

fn delay_label(shapes: &[ClippedShape], name: &str) -> (Rect, Color32) {
    shapes.iter().rev().find_map(|s| {
        let Shape::Text(t) = &s.shape else { return None };
        let rect = t.galley.rect.translate(t.pos.to_vec2());
        (t.galley.text() == name && s.clip_rect.contains_rect(rect))
            .then(|| (rect, t.galley.job.sections[0].format.color))
    }).unwrap_or_else(|| panic!("missing or clipped Delay label: {name}"))
}

fn tap_stems(shapes: &[ClippedShape], channel: &str) -> Vec<[Pos2; 2]> {
    let (legend, color) = delay_label(shapes, channel);
    let mut stems: Vec<_> = shapes.iter().filter_map(|s| match &s.shape {
        Shape::LineSegment { points, stroke } if stroke.color == color && s.clip_rect.contains(legend.center())
            && (points[0].x - points[1].x).abs() < 0.01 => {
            assert!(points.iter().all(|pt| s.clip_rect.contains(*pt)), "clipped {channel} tap");
            Some(*points)
        }
        _ => None,
    }).collect();
    stems.sort_by(|a, b| a[0].x.total_cmp(&b[0].x));
    stems
}

#[test]
fn v1224_delay_tap_preview_tracks_the_existing_time_slider() {
    let mut rig = DelayEditor::new("v1224-delay-taps");
    let shapes = rig.open();
    let labels = ["Nominal echo taps", "Left", "Right", "dB rel", "0 ms", "Wet level", "Duck", "dBFS / dB", "3 s ago", "Now"];
    for name in labels {
        let (_, color) = delay_label(&shapes, name);
        let dark = egui::Visuals::dark();
        let light = egui::Visuals::light();
        for bg in [crate::kit::KIT_BG, dark.panel_fill, dark.window_fill, light.panel_fill, light.window_fill] {
            let ratio = crate::kit::contrast_ratio(color, bg);
            assert!(ratio >= 3.0, "{name}: {ratio:.2}:1 against {bg:?}");
        }
    }
    assert!(delay_label(&shapes, "Save").0.bottom() < delay_label(&shapes, "Nominal echo taps").0.top());
    assert!(delay_label(&shapes, "Now").0.bottom() < delay_label(&shapes, "time ms").0.top());
    delay_label(&shapes, "ext sc");

    let l = tap_stems(&shapes, "Left");
    let r = tap_stems(&shapes, "Right");
    assert_eq!((l.len(), r.len()), (6, 6));
    let step = l[1][0].x - l[0][0].x;
    for (l, r) in l.iter().zip(&r) {
        assert!(((r[0].x - l[0].x) / step - 0.7).abs() < 0.01, "right tap should lag by 70% of the period");
    }
    let height = |tap: [Pos2; 2]| (tap[0].y - tap[1].y).abs();
    assert!(l.windows(2).all(|two| height(two[0]) > height(two[1])), "each repeat must decay");
    assert!((l.last().unwrap()[0].x - l[0][0].x - 5.0 * step).abs() < 0.1);
    let first_tap_ms = |shapes: &[ClippedShape]| {
        let (origin, color) = delay_label(shapes, "0 ms");
        let (end, text) = shapes.iter().filter_map(|s| {
            let Shape::Text(t) = &s.shape else { return None };
            let rect = t.galley.rect.translate(t.pos.to_vec2());
            if t.galley.job.sections[0].format.color != color || (rect.center().y - origin.center().y).abs() >= 1.0
                || !s.clip_rect.contains_rect(rect) { return None; }
            Some((rect, t.galley.text().strip_suffix(" ms")?.parse::<f32>().ok()?))
        }).max_by(|a, b| a.0.right().total_cmp(&b.0.right())).expect("millisecond extent");
        let x = tap_stems(shapes, "Left")[0][0].x;
        text * (x - origin.left()) / (end.right() - origin.left())
    };
    assert!((first_tap_ms(&shapes) - 320.0).abs() < 2.0);
    rig.drag_time_left();
    let moved = rig.paint();
    let ms = first_tap_ms(&moved);
    assert!((ms - rig.inst.param(0)).abs() < 2.0 && ms < 160.0,
        "the time axis and taps must rescale before new audio; got {ms} ms");

    rig.inst.set_param(1, 0.0);
    let no_feedback = rig.paint();
    assert_eq!(tap_stems(&no_feedback, "Left").len(), 1);
    assert_eq!(tap_stems(&no_feedback, "Right").len(), 1);
}

fn latest_delay_db(shapes: &[ClippedShape], legend: &str) -> Option<f32> {
    let (label, color) = delay_label(shapes, legend);
    let y = shapes.iter().find_map(|s| match &s.shape {
        Shape::Path(p) if s.clip_rect.contains(label.center()) && p.stroke.color == ColorMode::Solid(color) => {
            assert!(p.points.iter().all(|pt| s.clip_rect.contains(*pt)), "clipped {legend} history");
            p.points.last().map(|pt| pt.y)
        }
        _ => None,
    })?;
    let y0 = delay_label(shapes, "0").0.center().y;
    let floor = delay_label(shapes, "-60").0.center().y;
    Some(-60.0 * (y - y0) / (floor - y0))
}

// The ring's DC feedback is off. Its right tap preserves the +0.125 dry
// signal, so each steady 20 ms window has a known absolute wet peak.
fn feed_delay(inst: &fx::Instance, twin: &fx::Instance, key: f32, buckets: usize) -> f32 {
    let mut params = [0.0; fx::MAX_PARAMS];
    inst.read_params(&mut params);
    let mut peak = 0.0f32;
    for i in 0..BUCKET * buckets {
        let a = unsafe { inst.call_sample_st(0.125, 0.125, &params, key) };
        let b = unsafe { twin.call_sample_st(0.125, 0.125, &params, key) };
        assert_eq!((a.0.to_bits(), a.1.to_bits()), (b.0.to_bits(), b.1.to_bits()), "metering changed audio at {i}");
        if i >= BUCKET * (buckets - 1) { peak = peak.max(a.0.abs()).max(a.1.abs()); }
    }
    20.0 * peak.log10()
}

#[test]
fn v1224_delay_wet_history_shows_keyed_duck_without_changing_audio() {
    let mut rig = DelayEditor::new("v1224-delay-wet");
    let twin = rig.inst.spawn_fresh(rig.inst.editor_desc()).unwrap();
    for (k, v) in [(0, 5.0), (1, 0.0), (4, 0.0), (5, 0.75), (7, 1.0), (9, 0.0), (10, 1.0)] {
        rig.inst.set_param(k, v);
    }
    let near = |got: f32, want: f32| assert!((got - want).abs() < 0.75, "expected {want:.2} dB, got {got:.2} dB");
    feed_delay(&rig.inst, &twin, 0.5, 10);
    let first = rig.open();
    assert!(latest_delay_db(&first, "Wet level").is_none(), "closed audio must not appear on open");
    near(feed_delay(&rig.inst, &twin, 0.0, 16), -18.06);
    let clear = rig.paint();
    near(latest_delay_db(&clear, "Wet level").unwrap(), -18.06);
    near(latest_delay_db(&clear, "Duck").unwrap(), 0.0);
    near(feed_delay(&rig.inst, &twin, 0.5, 3), -30.10);
    let keyed = rig.paint();
    near(latest_delay_db(&keyed, "Wet level").unwrap(), -30.10);
    near(latest_delay_db(&keyed, "Duck").unwrap(), -12.04);

    // The hot external key is ignored with its blend off. The built-in dry
    // duck still applies: 1 - .75 * (.125 * 6) = .4375 of the wet signal.
    rig.inst.set_param(10, 0.0);
    near(feed_delay(&rig.inst, &twin, 0.5, 24), -25.24);
    let dry_keyed = rig.paint();
    near(latest_delay_db(&dry_keyed, "Wet level").unwrap(), -25.24);
    near(latest_delay_db(&dry_keyed, "Duck").unwrap(), -7.18);

    // With wet mix zero, the plot must not mistake audible dry for wet.
    rig.inst.set_param(7, 0.0);
    near(feed_delay(&rig.inst, &twin, 0.5, 3), -18.06);
    near(latest_delay_db(&rig.paint(), "Wet level").unwrap(), -60.0);

    rig.app.fx_editors.clear();
    feed_delay(&rig.inst, &twin, 0.5, 3);
    let reopened = rig.open();
    assert!(latest_delay_db(&reopened, "Wet level").is_none(), "new editor must start with an empty history");
}
