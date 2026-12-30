//! Crusher: drive the bundled script with audio and the existing sliders with pointer events.
use super::tests::{frame, headless_app, test_time};
use super::*;
use egui::epaint::{ClippedShape, ColorMode};
use egui::{Color32, Pos2, Rect, Shape};

const SR: usize = 48_000;
const WINDOW: usize = SR * 80 / 1000;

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
        app.add_fx_script(0, "crush");
        let inst = app.mcp05_fx_live(0, 0).expect("bundled Crusher instance");
        assert_eq!(inst.sample_rate(), SR as f64);
        for (k, v) in [16.0, 0.0, 0.0, 1.0, 1.0, 1.0].into_iter().enumerate() {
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

    fn drag(&mut self, label: &str, right: bool) {
        crate::fxgui::KIT_PROBE.lock().unwrap().borrow_mut().clear();
        self.paint();
        let row = crate::fxgui::KIT_PROBE.lock().unwrap().borrow().iter()
            .find(|(name, _)| name == label).unwrap_or_else(|| panic!("missing control {label}")).1;
        let start = Pos2::new(row.left() + 55.0, row.center().y);
        let end = Pos2::new(row.left() + if right { 175.0 } else { 1.0 }, row.center().y);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos, pressed, button: egui::PointerButton::Primary, modifiers: egui::Modifiers::NONE,
        };
        frame(&mut self.app, &self.ctx, vec![egui::Event::PointerMoved(start)]);
        frame(&mut self.app, &self.ctx, vec![button(start, true)]);
        frame(&mut self.app, &self.ctx, vec![egui::Event::PointerMoved(end)]);
        frame(&mut self.app, &self.ctx, vec![button(end, false)]);
    }

    fn feed(&self, samples: usize, start: usize, twin: Option<&fx::Instance>) -> (Vec<f32>, Vec<f32>) {
        let mut params = [0.0; fx::MAX_PARAMS];
        self.inst.read_params(&mut params);
        (start..start + samples).map(|i| {
            let x = -0.72 + 1.44 * (i % WINDOW) as f32 / (WINDOW - 1) as f32;
            let y = unsafe { self.inst.call_sample_st(x, x, &params, 0.0) }.0;
            if let Some(twin) = twin {
                let b = unsafe { twin.call_sample_st(x, x, &params, 0.0) }.0;
                assert_eq!(y.to_bits(), b.to_bits(), "scope changed audio at sample {i}");
            }
            (x, y)
        }).unzip()
    }
}

fn text(shapes: &[ClippedShape], name: &str) -> (Rect, Color32) {
    shapes.iter().rev().find_map(|s| {
        let Shape::Text(t) = &s.shape else { return None };
        let rect = t.galley.rect.translate(t.pos.to_vec2());
        (t.galley.text() == name && s.clip_rect.contains_rect(rect))
            .then(|| (rect, t.galley.job.sections[0].format.color))
    }).unwrap_or_else(|| panic!("missing or clipped default editor label {name}"))
}

fn trace(shapes: &[ClippedShape], name: &str) -> Option<Vec<Pos2>> {
    let (rect, color) = text(shapes, name);
    shapes.iter().find_map(|s| match &s.shape {
        Shape::Path(p) if s.clip_rect.contains(rect.center()) && p.stroke.color == ColorMode::Solid(color) => {
            assert!(p.points.iter().all(|pt| s.clip_rect.contains(*pt)), "clipped {name} trace");
            Some(p.points.clone())
        }
        _ => None,
    })
}

fn assert_painted(shapes: &[ClippedShape], legend: &str, signal: &[f32]) -> Vec<Pos2> {
    let points = trace(shapes, legend).unwrap_or_else(|| panic!("missing live {legend} trace"));
    let top = text(shapes, "+1").0.center().y;
    let bottom = text(shapes, "-1").0.center().y;
    assert!(bottom - top > 75.0);
    let stride = signal.len() / points.len();
    assert_eq!(stride * points.len(), signal.len());
    assert!((200..=480).contains(&points.len()), "scope must resolve short steps without flooding paint");
    assert!(points.windows(2).all(|p| p[0].x < p[1].x));
    for (pt, block) in points.iter().zip(signal.chunks_exact(stride)) {
        let measured = 1.0 - 2.0 * (pt.y - top) / (bottom - top);
        let expected = block[stride - 1];
        assert!((measured - expected).abs() < 0.025, "{legend}: painted {measured:.3}, actual {expected:.3}");
    }
    points
}

fn rms_db(samples: &[f32]) -> f64 {
    10.0 * (samples.iter().map(|&x| f64::from(x).powi(2)).sum::<f64>() / samples.len() as f64).log10()
}

#[test]
fn v1239_crush_scope_fits_above_existing_preset_strip_controls() {
    let mut rig = Rig::new("v1239-crush-layout");
    let shapes = rig.open();
    let labels = ["Input", "Output", "Amplitude", "+1", "0", "-1", "80 ms ago", "Now"];
    let dark = egui::Visuals::dark();
    let light = egui::Visuals::light();
    for name in labels {
        let (_, color) = text(&shapes, name);
        for bg in [crate::kit::KIT_BG, dark.panel_fill, dark.window_fill, light.panel_fill, light.window_fill] {
            let ratio = crate::kit::contrast_ratio(color, bg);
            assert!(ratio >= 3.0, "{name}: {ratio:.2}:1 against {bg:?}");
        }
    }
    assert!(text(&shapes, "Save").0.bottom() < text(&shapes, "Input").0.top());
    for name in ["bits", "downsample ms", "smooth", "mix", "drive", "out"] {
        assert!(text(&shapes, "Now").0.bottom() < text(&shapes, name).0.top(), "{name} covered by scope");
    }
}

#[test]
fn v1239_crush_scope_paints_real_bit_steps_and_sample_holds() {
    let mut rig = Rig::new("v1239-crush-steps");
    rig.open();
    let (x, y) = rig.feed(WINDOW, 0, None);
    let fine = rig.paint();
    let ramp = assert_painted(&fine, "Input", &x);
    assert_painted(&fine, "Output", &y);
    assert!(y[1700..2140].iter().any(|y| y.abs() > 0.05), "fine bits retain the low-level ramp");
    assert_eq!(trace(&rig.paint(), "Input").unwrap(), ramp, "paint alone must not advance the scope");

    rig.drag("bits", false);
    assert_eq!(rig.inst.param(0), 1.0);
    let (x, y) = rig.feed(WINDOW, 0, None);
    let coarse = rig.paint();
    assert_painted(&coarse, "Input", &x);
    let steps = assert_painted(&coarse, "Output", &y);
    assert!(rms_db(&x[1700..2140]) > -30.0);
    assert!(rms_db(&y[1700..2140]) < -90.0, "one bit must quantize the quiet part of the ramp to zero");
    assert!((rms_db(&y[..200]) - 0.0).abs() < 0.01, "outer step should retain its full-scale signed level");

    rig.drag("downsample ms", true);
    assert!(rig.inst.param(1) > 20.0);
    let (x, y) = rig.feed(WINDOW, 0, None);
    let held = rig.paint();
    assert_painted(&held, "Input", &x);
    assert_ne!(assert_painted(&held, "Output", &y), steps, "hold time did not change the displayed steps");
    assert!(y[..SR / 50].iter().all(|&sample| sample == -1.0), "first 20 ms must be a single held value");

    rig.drag("mix", false);
    assert_eq!(rig.inst.param(3), 0.0);
    rig.feed(WINDOW, 0, None);
    let dry = rig.paint();
    assert_eq!(trace(&dry, "Input").unwrap(), trace(&dry, "Output").unwrap(), "zero mix should plot just dry audio");
}

#[test]
fn v1239_crush_scope_reopens_empty_without_changing_audio() {
    let mut rig = Rig::new("v1239-crush-reopen");
    let twin = rig.inst.spawn_fresh(rig.inst.editor_desc()).unwrap();
    rig.feed(WINDOW, 0, Some(&twin));
    assert!(trace(&rig.open(), "Input").is_none(), "should not show closed audio");
    rig.feed(WINDOW, 0, Some(&twin));
    assert!(trace(&rig.paint(), "Output").is_some());
    rig.feed(WINDOW / 2, 0, Some(&twin));
    rig.app.fx_editors.clear();
    rig.feed(WINDOW, 0, Some(&twin));
    assert!(trace(&rig.open(), "Input").is_none(), "should not reuse the previous session");
    rig.feed(WINDOW - 1, 0, Some(&twin));
    assert!(trace(&rig.paint(), "Output").is_none(), "must wait for a complete fresh capture");
    rig.feed(1, WINDOW - 1, Some(&twin));
    assert!(trace(&rig.paint(), "Output").is_some());
}
