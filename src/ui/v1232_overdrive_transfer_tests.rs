//! Overdrive's bundled script, exercised through the real inline editor.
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
        app.add_fx_script(0, "overdrive");
        let inst = app.mcp05_fx_live(0, 0).expect("bundled Overdrive instance");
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

    fn control_rect(&mut self, name: &str) -> Rect {
        crate::fxgui::KIT_PROBE.lock().unwrap().borrow_mut().clear();
        self.paint();
        crate::fxgui::KIT_PROBE.lock().unwrap().borrow().iter()
            .find(|(label, _)| label == name).unwrap_or_else(|| panic!("native {name} control")).1
    }

    fn slider_to_end(&mut self, name: &str, direction: f32) {
        let row = self.control_rect(name);
        let start = Pos2::new(row.left() + 55.0, row.center().y);
        let end = start + egui::vec2(direction * 180.0, 0.0);
        frame(&mut self.app, &self.ctx, vec![egui::Event::PointerMoved(start)]);
        self.button(start, true);
        frame(&mut self.app, &self.ctx, vec![egui::Event::PointerMoved(end)]);
        self.button(end, false);
    }

    fn button(&mut self, pos: Pos2, pressed: bool) {
        frame(&mut self.app, &self.ctx, vec![egui::Event::PointerButton {
            pos, pressed, button: egui::PointerButton::Primary, modifiers: egui::Modifiers::NONE,
        }]);
    }

    fn click(&mut self, pt: Pos2) {
        frame(&mut self.app, &self.ctx, vec![egui::Event::PointerMoved(pt)]);
        self.button(pt, true);
        self.button(pt, false);
    }
}

fn label_where(shapes: &[ClippedShape], name: &str, take: impl Fn(Rect) -> bool) -> Option<(Rect, Color32)> {
    shapes.iter().rev().find_map(|s| {
        let Shape::Text(t) = &s.shape else { return None };
        let rect = t.galley.rect.translate(t.pos.to_vec2());
        (t.galley.text() == name && s.clip_rect.contains_rect(rect) && take(rect))
            .then(|| (rect, t.galley.job.sections[0].format.color))
    })
}

fn label(shapes: &[ClippedShape], name: &str) -> (Rect, Color32) {
    label_where(shapes, name, |_| true).unwrap_or_else(|| panic!("missing or clipped Overdrive label {name}"))
}

fn transfer(shapes: &[ClippedShape]) -> Vec<Pos2> {
    let (legend, color) = label(shapes, "Nominal transfer");
    shapes.iter().find_map(|s| match &s.shape {
        Shape::Path(p) if s.clip_rect.contains(legend.center()) && p.stroke.color == ColorMode::Solid(color) => {
            assert!(p.points.iter().all(|pt| s.clip_rect.contains(*pt)), "clipped transfer curve");
            Some(p.points.clone())
        }
        _ => None,
    }).expect("nominal Overdrive transfer path")
}

fn marker(shapes: &[ClippedShape], name: &str, filled: bool) -> Option<Pos2> {
    let (legend, color) = label(shapes, name);
    shapes.iter().find_map(|s| match &s.shape {
        Shape::Rect(r) if s.clip_rect.contains(legend.center()) && r.rect.center().y > legend.bottom()
            && if filled { r.fill == color } else { r.stroke.color == color } => {
            assert!(s.clip_rect.contains_rect(r.rect), "clipped {name} marker");
            Some(r.rect.center())
        }
        _ => None,
    })
}

fn axes(shapes: &[ClippedShape], curve: &[Pos2]) -> Rect {
    let x0 = curve.first().unwrap().x;
    let x1 = curve.last().unwrap().x;
    let y = |db| label_where(shapes, db, |r| r.right() < x0).expect("output-axis tick").0.center().y;
    Rect::from_min_max(Pos2::new(x0, y("+12")), Pos2::new(x1, y("-60")))
}

fn db(peak: f32) -> f32 { 20.0 * peak.log10() }

fn paint_level(bounds: Rect, pos: Pos2) -> (f32, f32) {
    (-60.0 + 72.0 * (pos.x - bounds.left()) / bounds.width(),
      12.0 - 72.0 * (pos.y - bounds.top()) / bounds.height())
}

fn near(got: f32, want: f32) {
    assert!((got - want).abs() < 0.65, "expected {want:.2} dBFS, got {got:.2}");
}

// A constant-magnitude alternating waveform gives exact input peaks and
// a deterministic measured output over a complete 20 ms window.
fn feed(rig: &Rig, twin: Option<&fx::Instance>, amplitude: f32, samples: usize) -> f32 {
    let mut params = [0.0; fx::MAX_PARAMS];
    rig.inst.read_params(&mut params);
    let mut peak = 0.0f32;
    for i in 0..samples {
        let x = if i % 2 == 0 { amplitude } else { -amplitude };
        let y = unsafe { rig.inst.call_sample_st(x, x, &params, 0.0) };
        if let Some(twin) = twin {
            let b = unsafe { twin.call_sample_st(x, x, &params, 0.0) };
            assert_eq!((y.0.to_bits(), y.1.to_bits()), (b.0.to_bits(), b.1.to_bits()), "audio at sample {i}");
        }
        peak = peak.max(y.0.abs());
    }
    db(peak)
}

#[test]
fn v1232_overdrive_transfer_is_legible_above_the_stock_controls() {
    let mut rig = Rig::new("v1232-overdrive-layout");
    let shapes = rig.open();
    let labels = ["Nominal transfer", "Input peak", "Output peak", "Tone and presence not modeled", "Input dBFS", "Output dBFS"];
    let mut colors: Vec<_> = labels.iter().map(|name| label(&shapes, name).1).collect();
    for control in ["Save", "drive", "soft sat", "tone", "presence", "mix", "out"] {
        label(&shapes, control);
    }
    let picker = rig.control_rect("curve");
    assert!(label_where(&rig.paint(), "soft sat", |r| picker.contains(r.center())).is_some(),
        "stock curve picker missing");
    let curve = transfer(&shapes);
    let bounds = axes(&shapes, &curve);
    assert!(bounds.width() > 200.0 && bounds.height() > 80.0, "default plot {bounds:?}");
    assert!(label(&shapes, "Save").0.bottom() < label(&shapes, "Nominal transfer").0.top());
    assert!(label(&shapes, "Input dBFS").0.bottom() < label(&shapes, "drive").0.top());
    let grid = shapes.iter().find_map(|s| match s.shape {
        Shape::LineSegment { points, stroke } if points[0].distance(bounds.min) < 1.0
            && points[1].distance(bounds.left_bottom()) < 1.0 => Some(stroke.color),
        _ => None,
    }).expect("transfer grid aligned to output-axis ticks");
    colors.push(grid);
    let dark = egui::Visuals::dark();
    let light = egui::Visuals::light();
    for color in colors {
        for bg in [crate::kit::KIT_BG, dark.panel_fill, dark.window_fill, light.panel_fill, light.window_fill] {
            let ratio = crate::kit::contrast_ratio(color, bg);
            assert!(ratio >= 3.0, "{color:?}: {ratio:.2}:1 against {bg:?}");
        }
    }
}

#[test]
fn v1232_overdrive_transfer_follows_drive_curve_mix_and_trim_before_audio() {
    let mut rig = Rig::new("v1232-overdrive-controls");
    let before = transfer(&rig.open());
    rig.slider_to_end("drive", 1.0);
    assert!(rig.inst.param(0) > 0.95, "drive slider didn't reach the hot end");
    let driven = transfer(&rig.paint());
    assert!(before[32].y - driven[32].y > 8.0, "drive did not lift small-signal gain");
    let picker = rig.control_rect("curve");
    rig.click(picker.center());
    let choice = label(&rig.paint(), "fold").0.center();
    rig.click(choice);
    assert_eq!(rig.inst.param(1), 2.0);
    let folded = transfer(&rig.paint());
    assert!(folded.windows(2).any(|pair| pair[1].y - pair[0].y > 4.0), "wavefolder should reflect peaks");
    rig.slider_to_end("mix", -1.0);
    assert_eq!(rig.inst.param(4), 0.0);
    let dry = rig.paint();
    let curve = transfer(&dry);
    let bounds = axes(&dry, &curve);
    for point in &curve[4..] {
        let (input_db, output_db) = paint_level(bounds, *point);
        near(output_db, input_db + db(rig.inst.param(5)));
    }
    rig.slider_to_end("out", 1.0);
    assert!(rig.inst.param(5) > 1.95, "out slider didn't reach the hot end");
    let trimmed = rig.paint();
    let curve = transfer(&trimmed);
    let (input_db, output_db) = paint_level(axes(&trimmed, &curve), curve[32]);
    near(output_db, input_db + db(rig.inst.param(5)));
}

#[test]
fn v1232_overdrive_live_peaks_reset_on_reopen_without_changing_audio() {
    let mut rig = Rig::new("v1232-overdrive-live");
    let twin = rig.inst.spawn_fresh(rig.inst.editor_desc()).expect("unopened control");
    feed(&rig, Some(&twin), 0.9, BUCKET);
    let cold = rig.open();
    assert!(marker(&cold, "Input peak", true).is_none());
    assert!(marker(&cold, "Output peak", false).is_none());

    for amplitude in [0.02, 0.6] {
        // Tilt and presence make measured output distinct from the nominal
        // transfer. The output marker must be measured, not projected.
        rig.inst.set_param(2, 0.0);
        rig.inst.set_param(3, 0.6);
        let output_db = feed(&rig, Some(&twin), amplitude, BUCKET);
        let shapes = rig.paint();
        let curve = transfer(&shapes);
        let bounds = axes(&shapes, &curve);
        let input = marker(&shapes, "Input peak", true).expect("live input peak on the curve");
        let output = marker(&shapes, "Output peak", false).expect("measured output peak");
        let (in_db, nominal_db) = paint_level(bounds, input);
        near(in_db, db(amplitude));
        let around = curve.windows(2).find(|pair| pair[0].x <= input.x && pair[1].x >= input.x).unwrap();
        let t = (input.x - around[0].x) / (around[1].x - around[0].x);
        near(nominal_db, paint_level(bounds, around[0].lerp(around[1], t)).1);
        let (out_x, actual_db) = paint_level(bounds, output);
        near(out_x, in_db);
        near(actual_db, output_db);
        assert!((actual_db - nominal_db).abs() > 3.0, "measured peak is not the nominal one");
    }

    rig.app.fx_editors.clear();
    feed(&rig, Some(&twin), 0.9, BUCKET * 2);
    let reopened = rig.open();
    assert!(marker(&reopened, "Input peak", true).is_none(), "reopen hid neither old nor closed audio");
    feed(&rig, Some(&twin), 0.1, BUCKET - 1);
    assert!(marker(&rig.paint(), "Input peak", true).is_none(), "a partial window must not publish");
    feed(&rig, Some(&twin), 0.1, 1);
    assert!(marker(&rig.paint(), "Input peak", true).is_some(), "a complete fresh window should publish");
}
