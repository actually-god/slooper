//! Exercise the bundled Enhancer through its real audio callbacks and editor.
use super::tests::{frame, headless_app, test_time};
use super::*;
use egui::epaint::ClippedShape;
use egui::{Color32, Pos2, Rect, Shape};

const SR: usize = 48_000;

struct Rig {
    app: App,
    ctx: egui::Context,
    inst: std::sync::Arc<fx::Instance>,
}

impl Rig {
    fn new(tag: &str) -> Self {
        let mut app = headless_app(tag);
        app.backend.engine.set_sample_rate(SR as u32);
        app.sample_rate = SR as u32;
        app.add_fx_script(0, "enhancer");
        let inst = app.mcp05_fx_live(0, 0).expect("bundled enhancer instance");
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

    fn drag_amount_down(&mut self) {
        crate::fxgui::KIT_PROBE.lock().unwrap().borrow_mut().clear();
        self.paint();
        let row = crate::fxgui::KIT_PROBE.lock().unwrap().borrow().iter()
            .find(|(label, _)| label == "amount").expect("native amount slider").1;
        let start = Pos2::new(row.left() + 55.0, row.center().y);
        let end = Pos2::new(row.left() - 10.0, row.center().y);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos, pressed, button: egui::PointerButton::Primary, modifiers: egui::Modifiers::NONE,
        };
        frame(&mut self.app, &self.ctx, vec![egui::Event::PointerMoved(start)]);
        frame(&mut self.app, &self.ctx, vec![button(start, true)]);
        frame(&mut self.app, &self.ctx, vec![egui::Event::PointerMoved(end)]);
        frame(&mut self.app, &self.ctx, vec![button(end, false)]);
        assert!(self.inst.param(1) < 0.001, "drag should lower the amount, got {}", self.inst.param(1));
    }
}

fn label(shapes: &[ClippedShape], name: &str) -> (Rect, Color32) {
    shapes.iter().rev().find_map(|s| {
        let Shape::Text(t) = &s.shape else { return None };
        let rect = t.galley.rect.translate(t.pos.to_vec2());
        (t.galley.text() == name && s.clip_rect.contains_rect(rect))
            .then(|| (rect, t.galley.job.sections[0].format.color))
    }).unwrap_or_else(|| panic!("missing or clipped default editor label {name}"))
}

#[derive(Debug, PartialEq)]
struct Bar {
    x: f32,
    top: f32,
    bottom: f32,
    width: f32,
}

fn bars(shapes: &[ClippedShape], name: &str) -> Vec<Bar> {
    let (legend, color) = label(shapes, name);
    shapes.iter().filter_map(|s| match s.shape {
        Shape::LineSegment { points: [a, b], stroke }
            if stroke.color == color && (a.x - b.x).abs() < 0.001
                && s.clip_rect.contains(legend.center()) && a.y.min(b.y) > legend.bottom() => {
            assert!(s.clip_rect.contains(a) && s.clip_rect.contains(b), "clipped {name} spectrum bar");
            Some(Bar { x: a.x, top: a.y.min(b.y), bottom: a.y.max(b.y), width: stroke.width })
        }
        _ => None,
    }).collect()
}

fn peak_db(shapes: &[ClippedShape], name: &str, hz: f32) -> f32 {
    let left = label(shapes, "20 Hz").0.left();
    let right = label(shapes, "20 kHz").0.right();
    let x = left + (right - left) * (hz / 20.0).ln() / 1000.0_f32.ln();
    let zero = label(shapes, "0").0.center().y;
    let floor = label(shapes, "-90").0.center().y;
    bars(shapes, name).into_iter().filter(|b| (b.x - x).abs() < 7.0)
        .map(|b| -90.0 * (b.top - zero) / (floor - zero)).fold(-90.0, f32::max)
}

// Last 4096 consecutive samples are the absolute measurement window.
// Check the third partial separately from paint using a coherent projection.
fn feed(inst: &fx::Instance, twin: Option<&fx::Instance>, amplitude: f32) -> f32 {
    let window = 4096;
    let mut params = [0.0; fx::MAX_PARAMS];
    inst.read_params(&mut params);
    let (mut re, mut im) = (0.0, 0.0);
    for i in 0..window * 4 {
        let phase = std::f64::consts::TAU * (i % 64) as f64 / 64.0;
        let x = amplitude * phase.sin() as f32;
        let y = unsafe { inst.call_sample(x, &params) };
        if let Some(twin) = twin {
            let other = unsafe { twin.call_sample(x, &params) };
            assert_eq!(y.to_bits(), other.to_bits(), "capturing changed audio at {i}");
        }
        if i >= window * 3 {
            let (s, c) = (phase * 3.0).sin_cos();
            re += c * f64::from(y);
            im += s * f64::from(y);
        }
    }
    (20.0 * (2.0 * re.hypot(im) / window as f64).max(1e-9).log10()) as f32
}

#[test]
fn v1231_enhancer_spectrum_shows_added_harmonics_and_follows_amount() {
    let third_hz = 2250.0; // 3 × 750 Hz; integer periods in the measurement window.
    let mut rig = Rig::new("v1231-enhancer-harmonics");
    rig.inst.set_param(1, 1.0);
    let first = rig.open();
    assert!(bars(&first, "Input").is_empty());
    let hot = feed(&rig.inst, None, 0.22);
    assert!((-17.0..-10.0).contains(&hot), "expected strong third harmonic, got {hot:.2} dBFS");
    let shapes = rig.paint();
    let near = |got: f32, want: f32| assert!((got - want).abs() < 1.0, "plot {got:.2} vs measured {want:.2} dBFS");
    near(peak_db(&shapes, "Input", 750.0), -13.15);
    assert!(peak_db(&shapes, "Input", third_hz) < -85.0, "pure input has no third partial");
    near(peak_db(&shapes, "Output", third_hz), hot);
    near(peak_db(&rig.paint(), "Output", third_hz), hot);
    rig.drag_amount_down();
    let low = feed(&rig.inst, None, 0.22);
    assert!(low < -54.0, "amount-zero negative control: {low:.2} dBFS");
    let shapes = rig.paint();
    near(peak_db(&shapes, "Output", third_hz), low);
    near(peak_db(&shapes, "Input", 750.0), -13.15);
}

#[test]
fn v1231_enhancer_spectrum_fits_above_unchanged_controls() {
    let mut rig = Rig::new("v1231-enhancer-layout");
    rig.open();
    feed(&rig.inst, None, 0.22);
    let shapes = rig.paint();
    for (name, token) in [("Input", crate::kit::SPEC_RAMP_LO), ("Output", crate::kit::METER_HOT), ("dBFS", crate::kit::SPEC_TXT)] {
        assert_eq!(label(&shapes, name).1, token, "standalone script must mirror the kit");
    }
    let labels = ["Input", "Output", "dBFS", "0", "-30", "-60", "-90", "20 Hz", "100", "1k", "5k", "20 kHz"];
    let dark = egui::Visuals::dark();
    let light = egui::Visuals::light();
    for name in labels {
        let (_, color) = label(&shapes, name);
        for bg in [crate::kit::KIT_BG, dark.panel_fill, dark.window_fill, light.panel_fill, light.window_fill] {
            let ratio = crate::kit::contrast_ratio(color, bg);
            assert!(ratio >= 3.0, "{name}: {ratio:.2}:1 against {bg:?}");
        }
    }
    for name in ["Save", "C presence", "amount", "air", "out"] { label(&shapes, name); }
    assert!(label(&shapes, "Save").0.bottom() < label(&shapes, "Input").0.top());
    assert!(label(&shapes, "20 Hz").0.bottom() < label(&shapes, "C presence").0.top());

    let width = label(&shapes, "20 kHz").0.right() - label(&shapes, "20 Hz").0.left();
    // The input/output pairs tile on the master spectrum's nominal pitch.
    let pitch = width / (2.0 * (width / (2.0 * crate::meter::SPEC_BAR_PITCH_PX)).floor());
    let inputs = bars(&shapes, "Input");
    let outputs = bars(&shapes, "Output");
    assert!(!inputs.is_empty() && !outputs.is_empty());
    for b in inputs.iter().chain(&outputs) {
        assert!((b.width - (pitch - 1.0)).abs() < 0.05, "unequal spectrum bar: {b:?}");
    }
    let x = inputs.iter().min_by(|a, b| a.top.total_cmp(&b.top)).unwrap().x;
    assert!(outputs.iter().any(|b| (b.x - x - pitch).abs() < 0.05), "one gap between paired channels");
}

#[test]
fn v1231_enhancer_spectrum_starts_fresh_and_does_not_change_audio() {
    let mut rig = Rig::new("v1231-enhancer-lifecycle");
    let twin = rig.inst.spawn_fresh(rig.inst.editor_desc()).unwrap();
    feed(&rig.inst, Some(&twin), 0.22);
    let first = rig.open();
    assert!(bars(&first, "Input").is_empty(), "closed audio must not appear on open");
    // No complete post-open window, even if we closed mid-spectrum before.
    let mut params = [0.0; fx::MAX_PARAMS];
    rig.inst.read_params(&mut params);
    for _ in 0..64 {
        let a = unsafe { rig.inst.call_sample(0.12, &params) };
        let b = unsafe { twin.call_sample(0.12, &params) };
        assert_eq!(a.to_bits(), b.to_bits());
    }
    assert!(bars(&rig.paint(), "Input").is_empty());
    feed(&rig.inst, Some(&twin), 0.22);
    assert!(!bars(&rig.paint(), "Output").is_empty());
    feed(&rig.inst, Some(&twin), 0.0);
    assert!(bars(&rig.paint(), "Output").is_empty(), "live silence must clear output bars");
    feed(&rig.inst, Some(&twin), 0.22);
    rig.app.fx_editors.clear();
    feed(&rig.inst, Some(&twin), 0.22);
    let reopened = rig.open();
    assert!(bars(&reopened, "Input").is_empty() && bars(&reopened, "Output").is_empty());
    feed(&rig.inst, Some(&twin), 0.22);
    assert!(!bars(&rig.paint(), "Output").is_empty());
}
