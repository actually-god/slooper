//! Stock limiter: feed the live script instance and inspect the real native editor.
use super::tests::{frame, headless_app, test_time};
use super::*;
use egui::epaint::{ClippedShape, ColorMode};
use egui::{Color32, Pos2, Rect, Shape};

const SR: u32 = 48_000;
const BUCKET: usize = SR as usize / 50;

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
        app.add_fx_script(0, "limiter");
        let inst = app.mcp05_fx_live(0, 0).expect("bundled limiter instance");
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
}

fn label(shapes: &[ClippedShape], name: &str) -> Option<(Rect, Color32)> {
    shapes.iter().rev().find_map(|s| {
        let Shape::Text(t) = &s.shape else { return None };
        let rect = t.galley.rect.translate(t.pos.to_vec2());
        (t.galley.text() == name && s.clip_rect.contains_rect(rect))
            .then(|| (rect, t.galley.job.sections[0].format.color))
    })
}

fn trace(shapes: &[ClippedShape], name: &str) -> Option<Vec<Pos2>> {
    let (rect, tone) = label(shapes, name)?;
    shapes.iter().find_map(|s| match &s.shape {
        Shape::Path(p) if s.clip_rect.contains(rect.center()) && p.stroke.color == ColorMode::Solid(tone) => {
            assert!(p.points.iter().all(|pt| s.clip_rect.contains(*pt)), "{name} trace is clipped");
            Some(p.points.clone())
        }
        _ => None,
    })
}

fn db_at(shapes: &[ClippedShape], y: f32) -> f32 {
    let zero = label(shapes, "0").expect("0 dBFS axis label").0.center().y;
    let floor = label(shapes, "-60").expect("-60 dBFS axis label").0.center().y;
    assert!(floor > zero + 65.0, "default chart is too short");
    -60.0 * (y - zero) / (floor - zero)
}

fn latest(shapes: &[ClippedShape], name: &str) -> f32 {
    let path = trace(shapes, name).unwrap_or_else(|| panic!("missing {name} trace"));
    db_at(shapes, path.last().unwrap().y)
}

fn near(got: f32, expected: f32) {
    assert!((got - expected).abs() < 0.18, "expected {expected:.2} dB, got {got:.2} dB");
}

// Constant-magnitude bipolar audio gives absolute dBFS windows without
// conflating meter accuracy with sine-wave crest factor.
fn feed(inst: &fx::Instance, twin: Option<&fx::Instance>, input: f32, key: f32, buckets: usize) -> f32 {
    let mut params = [0.0; fx::MAX_PARAMS];
    inst.read_params(&mut params);
    let mut power = 0.0;
    for i in 0..BUCKET * buckets {
        let sign = if i % 24 < 12 { 1.0 } else { -1.0 };
        let y = unsafe { inst.call_sample_st(sign * input, sign * input, &params, sign * key) };
        if let Some(twin) = twin {
            let b = unsafe { twin.call_sample_st(sign * input, sign * input, &params, sign * key) };
            assert_eq!((y.0.to_bits(), y.1.to_bits()), (b.0.to_bits(), b.1.to_bits()), "sample {i}");
        }
        if i >= BUCKET * (buckets - 1) { power += f64::from(y.0).powi(2); }
    }
    (10.0 * (power / BUCKET as f64).log10()) as f32
}

#[test]
fn v1225_limiter_history_shows_ceiling_attenuation() {
    let mut rig = Rig::new("v1225-limiter-safety");
    let twin = rig.inst.spawn_fresh(rig.inst.editor_desc()).unwrap();
    // Key-only and silent => unity gain computer. Over-ceiling reduction
    // must come from the final soft knee, not the detector or gain slider.
    rig.inst.set_param(6, 1.0);
    feed(&rig.inst, Some(&twin), 1.4, 0.0, 2);
    let first = rig.open();
    assert!(label(&first, "Soft knee -0.18 dBFS").is_some(), "missing soft-ceiling reference");
    assert!(trace(&first, "Input").is_none(), "recorded audio before the editor opened");

    near(feed(&rig.inst, Some(&twin), 0.25, 0.0, 2), -12.04);
    let quiet = rig.paint();
    near(latest(&quiet, "Input"), -12.04);
    near(latest(&quiet, "Output"), -12.04);
    assert!(trace(&quiet, "Reduction").is_none(), "sub-ceiling negative control must not show reduction");
    let quiet_path = trace(&quiet, "Input").unwrap();

    let output_db = feed(&rig.inst, Some(&twin), 1.4, 0.0, 2);
    near(output_db, -0.105);
    let hot = rig.paint();
    near(latest(&hot, "Input"), 2.92);
    near(latest(&hot, "Output"), output_db);
    near(latest(&hot, "Reduction"), output_db - 2.92);
    let points = trace(&hot, "Input").unwrap();
    assert_eq!(points.len(), 4, "one point per 20 ms audio bucket");
    assert!(points[1].x < quiet_path[1].x, "new audio must push earlier peaks left");
    near(db_at(&hot, points[1].y), -12.04);
    assert_eq!(trace(&rig.paint(), "Input").unwrap(), points, "a GUI repaint alone must not scroll history");

    rig.app.fx_editors.clear();
    feed(&rig.inst, Some(&twin), 1.0, 0.0, 2);
    let reopened = rig.open();
    assert!(trace(&reopened, "Input").is_none(), "reopen must not replay previous or closed samples");
    feed(&rig.inst, Some(&twin), 0.25, 0.0, 2);
    let fresh = rig.paint();
    near(latest(&fresh, "Input"), -12.04);
    assert!(trace(&fresh, "Reduction").is_none(), "the old hit leaked into the new session");
}

fn reference_db(shapes: &[ClippedShape], name: &str, dashed: bool) -> f32 {
    let (rect, tone) = label(shapes, name).unwrap_or_else(|| panic!("missing {name}"));
    let y = shapes.iter().find_map(|s| match s.shape {
        Shape::LineSegment { points: [a, b], stroke }
            if s.clip_rect.contains(rect.center()) && stroke.color == tone && a.y == b.y
                && (if dashed { (5.9..=6.1).contains(&(b.x - a.x)) } else { b.x - a.x > 180.0 }) => Some(a.y),
        _ => None,
    }).unwrap_or_else(|| panic!("missing {name} reference line"));
    db_at(shapes, y)
}

#[test]
fn v1225_limiter_history_follows_the_detector_slider() {
    let mut rig = Rig::new("v1225-limiter-detector");
    let twin = rig.inst.spawn_fresh(rig.inst.editor_desc()).unwrap();
    rig.inst.set_param(3, 0.05);
    rig.inst.set_param(5, 1.5);
    let first = rig.open();
    near(reference_db(&first, "Detector -0.9 dBFS", false), -0.90);
    near(reference_db(&first, "Soft knee -0.18 dBFS", true), -0.1755);
    near(feed(&rig.inst, Some(&twin), 0.5, 0.9, 2), -2.50);
    assert!(trace(&rig.paint(), "Reduction").is_none(), "makeup alone is not reduction");

    crate::fxgui::KIT_PROBE.lock().unwrap().borrow_mut().clear();
    rig.paint();
    let slider = crate::fxgui::KIT_PROBE.lock().unwrap().borrow().iter()
        .find(|(label, _)| label == "threshold dB").expect("original threshold slider").1;
    let start = Pos2::new(slider.left() + 55.0, slider.center().y);
    let end = Pos2::new(slider.left() + 5.0, slider.center().y);
    let button = |pos, pressed| egui::Event::PointerButton {
        pos, pressed, button: egui::PointerButton::Primary, modifiers: egui::Modifiers::NONE,
    };
    for e in [egui::Event::PointerMoved(start), button(start, true), egui::Event::PointerMoved(end), button(end, false)] {
        frame(&mut rig.app, &rig.ctx, vec![e]);
    }
    // The historical knob law is 2^(knob * 0.05), not 10^(knob / 20).
    let detector_db = rig.inst.param(1) * (20.0 * 0.05 * 2.0_f32.log10());
    assert!(detector_db < -8.0, "threshold drag did not engage limiting: {detector_db:.2} dBFS");
    let moved = rig.paint();
    near(reference_db(&moved, &format!("Detector {detector_db:.1} dBFS"), false), detector_db);
    near(reference_db(&moved, "Soft knee -0.18 dBFS", true), -0.1755);

    let out_db = feed(&rig.inst, Some(&twin), 0.5, 0.9, 2);
    near(out_db, detector_db + 20.0 * 1.5_f32.log10());
    let hot = rig.paint();
    near(latest(&hot, "Input"), -6.02);
    near(latest(&hot, "Output"), out_db);
    near(latest(&hot, "Reduction"), detector_db + 6.02);
    assert!(label(&hot, "SC key").is_none(), "unselected key must not be shown");
}

#[test]
fn v1225_limiter_history_is_legible_in_the_default_editor() {
    let mut rig = Rig::new("v1225-limiter-layout");
    rig.inst.set_param(6, 1.0);
    let shapes = rig.open();
    for name in ["Save", "limit", "threshold dB", "ratio", "attack ms", "release ms", "gain", "ext sc"] {
        assert!(label(&shapes, name).is_some(), "missing or clipped original control: {name}");
    }
    let dark = egui::Visuals::dark();
    let light = egui::Visuals::light();
    let backgrounds = [crate::kit::KIT_BG, dark.panel_fill, dark.window_fill, light.panel_fill, light.window_fill];
    let check_tone = |name: &str, tone| {
        for bg in backgrounds {
            let ratio = crate::kit::contrast_ratio(tone, bg);
            assert!(ratio >= 3.0, "{name}: {ratio:.2}:1 against {bg:?}");
        }
    };
    for name in ["Input", "Output", "Reduction", "SC key", "Detector -0.9 dBFS", "Soft knee -0.18 dBFS",
        "dBFS", "+20", "0", "-20", "-40", "-60", "3 s ago", "Now"]
    {
        let (_, tone) = label(&shapes, name).unwrap_or_else(|| panic!("missing or clipped chart label: {name}"));
        check_tone(name, tone);
    }
    let (axis, _) = label(&shapes, "-60").unwrap();
    let grid = shapes.iter().find_map(|s| match s.shape {
        Shape::LineSegment { points: [a, b], stroke }
            if s.clip_rect.contains(axis.center()) && (a.y - axis.center().y).abs() < 1.0
                && a.y == b.y && b.x - a.x > 180.0 => Some(stroke.color),
        _ => None,
    }).expect("default chart grid");
    check_tone("Grid", grid);
    assert!(label(&shapes, "Save").unwrap().0.bottom() < label(&shapes, "Input").unwrap().0.top());
    assert!(label(&shapes, "Now").unwrap().0.bottom() < label(&shapes, "threshold dB").unwrap().0.top());
}
