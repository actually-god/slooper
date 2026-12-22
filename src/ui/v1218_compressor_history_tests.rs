//! Stock compressor: exercise the live script callback and real editor frames.
use super::tests::{frame, headless_app, test_time};
use super::*;
use egui::epaint::{ClippedShape, ColorMode};
use egui::{Color32, Pos2, Rect, Shape};

const SR: usize = 48_000;
const BUCKET: usize = SR / 50;

struct Rig {
    app: App,
    ctx: egui::Context,
    inst: std::sync::Arc<fx::Instance>,
}

impl Rig {
    fn new(tag: &str) -> Self {
        let mut app = headless_app(tag);
        // Use the bundled script seeded by the real Registry, never a GUI fixture.
        app.backend.engine.set_sample_rate(SR as u32);
        app.sample_rate = SR as u32;
        app.add_fx_script(0, "compressor");
        let inst = app.mcp05_fx_live(0, 0).expect("bundled compressor instance");
        assert_eq!(inst.sample_rate(), SR as f64);
        for (k, v) in [(0, -20.0), (1, 4.0), (2, 0.1), (3, 10.0), (4, 0.0), (5, 1.0)] {
            inst.set_param(k, v);
        }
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

    fn change_threshold(&mut self) {
        // Drive the existing threshold slider through egui, not a setter.
        crate::fxgui::KIT_PROBE.lock().unwrap().borrow_mut().clear();
        self.paint();
        let row = crate::fxgui::KIT_PROBE.lock().unwrap().borrow().iter()
            .find(|(label, _)| label == "threshold").expect("native threshold slider").1;
        // The probe covers the slider, numeric box and label as a union.
        // Grab the track, then drag past its upper end with primary held.
        let start = Pos2::new(row.left() + 55.0, row.center().y);
        let end = Pos2::new(row.left() + 180.0, row.center().y);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos, pressed, button: egui::PointerButton::Primary, modifiers: egui::Modifiers::NONE,
        };
        frame(&mut self.app, &self.ctx, vec![egui::Event::PointerMoved(start)]);
        frame(&mut self.app, &self.ctx, vec![button(start, true)]);
        frame(&mut self.app, &self.ctx, vec![egui::Event::PointerMoved(end)]);
        frame(&mut self.app, &self.ctx, vec![button(end, false)]);
        assert!(self.inst.param(0) > -6.1, "threshold slider should move above the hot input, got {}", self.inst.param(0));
    }
}

fn label(shapes: &[ClippedShape], name: &str) -> Option<(Rect, Color32)> {
    shapes.iter().rev().find_map(|s| {
        let Shape::Text(t) = &s.shape else { return None };
        let rect = t.galley.rect.translate(t.pos.to_vec2());
        (t.galley.text() == name && s.clip_rect.contains_rect(rect))
            .then(|| (rect, t.galley.job.sections[0].format.color))
    })
}

fn path(shapes: &[ClippedShape], legend: &str) -> Option<Vec<Pos2>> {
    let (rect, color) = label(shapes, legend)?;
    shapes.iter().find_map(|s| match &s.shape {
        Shape::Path(p) if s.clip_rect.contains(rect.center()) && p.stroke.color == ColorMode::Solid(color) => {
            assert!(p.points.iter().all(|pt| s.clip_rect.contains(*pt)), "clipped {legend} trace");
            Some(p.points.clone())
        }
        _ => None,
    })
}

fn level_at(shapes: &[ClippedShape], y: f32) -> f32 {
    let zero = label(shapes, "0").expect("0 dBFS axis marking").0.center().y;
    let floor = label(shapes, "-60").expect("-60 dBFS axis marking").0.center().y;
    assert!(floor > zero + 65.0, "default history plot is too short");
    -60.0 * (y - zero) / (floor - zero)
}

fn latest(shapes: &[ClippedShape], name: &str) -> f32 {
    let trace = path(shapes, name).unwrap_or_else(|| panic!("no {name} trace"));
    level_at(shapes, trace.last().unwrap().y)
}

fn near(got: f32, want: f32) {
    assert!((got - want).abs() < 0.55, "expected {want:.2} dB, got {got:.2} dB");
}

// A constant-magnitude bipolar waveform makes each absolute-window level
// unambiguous. Each call stands for complete 20 ms audio buckets, not GUI frames.
fn feed(inst: &fx::Instance, twin: Option<&fx::Instance>, input: f32, key: f32, buckets: usize) -> f32 {
    let mut params = [0.0; fx::MAX_PARAMS];
    inst.read_params(&mut params);
    let mut power = 0.0f64;
    for i in 0..BUCKET * buckets {
        let sign = if i % 24 < 12 { 1.0 } else { -1.0 };
        let x = input * sign;
        let sc = key * sign;
        let y = unsafe { inst.call_sample_st(x, x, &params, sc) };
        if let Some(twin) = twin {
            let b = unsafe { twin.call_sample_st(x, x, &params, sc) };
            assert_eq!((y.0.to_bits(), y.1.to_bits()), (b.0.to_bits(), b.1.to_bits()),
                "open or closed visualizer changed audio at sample {i}");
        }
        if i >= BUCKET * (buckets - 1) { power += f64::from(y.0).powi(2); }
    }
    (10.0 * (power / BUCKET as f64).log10()) as f32
}

#[test]
fn v1218_compressor_history_is_legible_in_the_default_editor() {
    let mut rig = Rig::new("v1218-compressor-layout");
    let shapes = rig.open();
    let labels = ["Input", "Output", "Reduction", "Threshold -20.0 dB", "dBFS", "3 s ago", "Now"];
    let controls = ["Save", "threshold", "ratio", "ext sc"];
    for name in labels.into_iter().chain(controls) {
        assert!(label(&shapes, name).is_some(), "missing or clipped default editor label {name}");
    }
    assert!(label(&shapes, "Save").unwrap().0.bottom() < label(&shapes, "Input").unwrap().0.top());
    assert!(label(&shapes, "Now").unwrap().0.bottom() < label(&shapes, "threshold").unwrap().0.top());
    let dark = egui::Visuals::dark();
    let light = egui::Visuals::light();
    for name in labels.into_iter().chain(["0", "-60"]) {
        let (_, color) = label(&shapes, name).unwrap();
        for bg in [crate::kit::KIT_BG, dark.panel_fill, dark.window_fill, light.panel_fill, light.window_fill] {
            let ratio = crate::kit::contrast_ratio(color, bg);
            assert!(ratio >= 3.0, "{name}: {ratio:.2}:1 against {bg:?}");
        }
    }
}

#[test]
fn v1218_compressor_history_follows_audio_and_threshold_control() {
    let mut rig = Rig::new("v1218-compressor-threshold");
    rig.open();
    near(feed(&rig.inst, None, 0.01, 0.9, 2), -40.0);
    let quiet = rig.paint();
    near(latest(&quiet, "Input"), -40.0);
    near(latest(&quiet, "Output"), -40.0);
    assert!(path(&quiet, "Reduction").is_none(), "under threshold, no attenuation");
    assert!(path(&quiet, "SC key").is_none(), "loud unselected key must not be shown");

    let out_db = feed(&rig.inst, None, 0.5, 0.9, 2);
    near(out_db, -16.5);
    let hot = rig.paint();
    near(latest(&hot, "Input"), -6.02);
    near(latest(&hot, "Output"), out_db);
    near(latest(&hot, "Reduction"), -10.485);
    let points = path(&hot, "Input").unwrap();
    assert_eq!(points.len(), 4, "one point per completed audio bucket");
    near(level_at(&hot, points[0].y), -40.0);
    assert!(points.windows(2).all(|p| p[0].x < p[1].x), "history must move left with new audio");
    assert_eq!(path(&rig.paint(), "Input").unwrap(), points, "painting alone cannot scroll the audio history");
    near(threshold_line(&hot, "Threshold -20.0 dB"), -20.0);

    rig.change_threshold();
    let threshold = rig.inst.param(0);
    let raised = rig.paint();
    near(threshold_line(&raised, &format!("Threshold {threshold:.1} dB")), threshold);
    near(feed(&rig.inst, None, 0.5, 0.9, 2), -6.02);
    near(latest(&rig.paint(), "Reduction"), 0.0);
}

fn threshold_line(shapes: &[ClippedShape], legend: &str) -> f32 {
    let (rect, color) = label(shapes, legend).expect("live threshold caption");
    let y = shapes.iter().find_map(|s| match s.shape {
        Shape::LineSegment { points, stroke } if s.clip_rect.contains(rect.center()) && stroke.color == color
            && (points[0].y - points[1].y).abs() < f32::EPSILON => Some(points[0].y),
        _ => None,
    }).expect("threshold reference line");
    level_at(shapes, y)
}

#[test]
fn v1218_compressor_history_meters_the_selected_key_without_changing_audio() {
    let mut rig = Rig::new("v1218-compressor-key");
    let twin = rig.inst.spawn_fresh(rig.inst.editor_desc()).unwrap();
    feed(&rig.inst, Some(&twin), 0.01, 0.5, 2);
    let first = rig.open();
    assert!(path(&first, "Input").is_none(), "opening must not show history captured while closed");
    rig.inst.set_param(7, 1.0);
    // Wet gain and parallel dry leg deliberately mask the gain reduction in
    // the audible output. The red trace must still measure the gain computer.
    rig.inst.set_param(5, 2.0);
    rig.inst.set_param(6, 0.25);
    rig.inst.set_param(8, 0.5);
    let mixed_db = feed(&rig.inst, Some(&twin), 0.01, 0.5, 2);
    let keyed = rig.paint();
    near(latest(&keyed, "Input"), -40.0);
    near(latest(&keyed, "Output"), mixed_db);
    near(latest(&keyed, "SC key"), -6.02);
    near(latest(&keyed, "Reduction"), -5.242);

    rig.inst.set_param(7, 0.0);
    let disabled = rig.paint();
    assert!(label(&disabled, "SC key").is_none(), "ext sc off must immediately hide the key trace and label");
    rig.app.fx_editor = None;
    rig.inst.set_param(0, 0.0);
    rig.inst.set_param(5, 1.0);
    feed(&rig.inst, Some(&twin), 0.5, 0.0, 2);
    let reopened = rig.open();
    assert!(path(&reopened, "Input").is_none(), "reopen paints neither the previous session nor closed samples");
    near(feed(&rig.inst, Some(&twin), 0.5, 0.0, 1), -6.02);
    let bypass = rig.paint();
    near(latest(&bypass, "Input"), -6.02);
    near(latest(&bypass, "Output"), -6.02);
    assert!(path(&bypass, "Reduction").is_none(), "unity bypass must meter but never show reduction");
}
