//! The shipped phaser through the real loader, process callbacks and editor.
use super::tests::{frame, headless_app, test_time};
use super::*;
use egui::epaint::{ClippedShape, ColorMode};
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
        app.add_fx_script(0, "phaser");
        let inst = app.mcp05_fx_live(0, 0).expect("bundled phaser instance");
        assert_eq!(inst.sample_rate(), SR as f64);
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

    fn drag_mix_to_dry(&mut self) {
        crate::fxgui::KIT_PROBE.lock().unwrap().borrow_mut().clear();
        self.paint();
        let row = crate::fxgui::KIT_PROBE.lock().unwrap().borrow().iter()
            .find(|(label, _)| label == "mix").expect("native mix slider").1;
        let start = Pos2::new(row.left() + 55.0, row.center().y);
        let end = Pos2::new(row.left() - 20.0, row.center().y);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos, pressed, button: egui::PointerButton::Primary, modifiers: egui::Modifiers::NONE,
        };
        frame(&mut self.app, &self.ctx, vec![egui::Event::PointerMoved(start)]);
        frame(&mut self.app, &self.ctx, vec![button(start, true)]);
        frame(&mut self.app, &self.ctx, vec![egui::Event::PointerMoved(end)]);
        frame(&mut self.app, &self.ctx, vec![button(end, false)]);
        assert_eq!(self.inst.param(5), 0.0, "mix slider did not reach dry");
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
    let (rect, color) = label(shapes, name)?;
    shapes.iter().find_map(|s| match &s.shape {
        Shape::Path(p) if s.clip_rect.contains(rect.center()) && p.stroke.color == ColorMode::Solid(color) => {
            assert!(p.points.iter().all(|pt| s.clip_rect.contains(*pt)), "clipped {name} trace");
            Some(p.points.clone())
        }
        _ => None,
    })
}

fn response_db(shapes: &[ClippedShape], y: f32) -> f32 {
    let zero = label(shapes, "0").expect("unity gain marking").0.center().y;
    let floor = label(shapes, "-36").expect("floor marking").0.center().y;
    assert!(floor > zero + 55.0, "default response plot is too short");
    -36.0 * (y - zero) / (floor - zero)
}

fn feed(inst: &fx::Instance, twin: Option<&fx::Instance>, frames: usize) {
    let mut params = [0.0; fx::MAX_PARAMS];
    inst.read_params(&mut params);
    for i in 0..frames {
        let x = ((i % 37) as f32 / 37.0 - 0.5) * 0.4;
        let got = unsafe { inst.call_sample_st(x, x * -0.6, &params, 0.0) };
        if let Some(twin) = twin {
            let want = unsafe { twin.call_sample_st(x, x * -0.6, &params, 0.0) };
            assert_eq!((got.0.to_bits(), got.1.to_bits()), (want.0.to_bits(), want.1.to_bits()), "frame {i}");
        }
    }
}

#[test]
fn v1230_phaser_response_sweeps_only_on_audio_and_keeps_controls() {
    let mut rig = Rig::new("v1230-phaser-sweep");
    let initial = rig.open();
    for name in ["Left", "Right", "Gain (dB)", "20", "200", "2k", "20k Hz", "+12", "0", "-36",
        "Save", "rate", "depth", "base Hz", "feedback", "stages", "mix", "out", "spread"] {
        assert!(label(&initial, name).is_some(), "missing/clipped default label {name}");
    }
    assert!(trace(&initial, "Left").is_none(), "no snapshot before a processed frame");
    assert!(label(&initial, "Save").unwrap().0.bottom() < label(&initial, "Left").unwrap().0.top());
    assert!(label(&initial, "20k Hz").unwrap().0.bottom() < label(&initial, "rate").unwrap().0.top());

    rig.inst.set_param(0, 2.0);
    rig.inst.set_param(3, 0.0);
    rig.inst.set_param(5, 0.5);
    feed(&rig.inst, None, SR / 8);
    let first = rig.paint();
    let left = trace(&first, "Left").expect("live left response");
    let right = trace(&first, "Right").expect("live right response");
    let deepest = |line: &[Pos2]| line.iter().max_by(|a, b| a.y.total_cmp(&b.y)).unwrap().y;
    assert!(response_db(&first, deepest(&left)) < -18.0, "left response has no visible notch");
    assert_ne!(left, right, "stereo spread must separate the two traces");
    assert_eq!(trace(&rig.paint(), "Left").unwrap(), left, "repainting alone moved the sweep");
    feed(&rig.inst, None, SR / 4);
    let swept = trace(&rig.paint(), "Left").unwrap();
    assert!(left.iter().zip(&swept).any(|(a, b)| (a.y - b.y).abs() > 10.0), "audio LFO did not move the notches");

    rig.drag_mix_to_dry();
    feed(&rig.inst, None, SR / 40);
    let dry = rig.paint();
    let dry_trace = trace(&dry, "L + R").expect("overlapping dry response");
    assert!(dry_trace.iter().all(|p| response_db(&dry, p.y).abs() < 0.1), "dry control must paint a flat 0 dB response");

    let dark = egui::Visuals::dark();
    let light = egui::Visuals::light();
    for name in ["Left", "Right", "Gain (dB)", "20", "200", "2k", "20k Hz", "+12", "0", "-36"] {
        let color = label(&first, name).unwrap().1;
        for bg in [crate::kit::KIT_BG, dark.panel_fill, dark.window_fill, light.panel_fill, light.window_fill] {
            let ratio = crate::kit::contrast_ratio(color, bg);
            assert!(ratio >= 3.0, "{name}: {ratio:.2}:1 against {bg:?}");
        }
    }
}

#[test]
fn v1230_phaser_response_matches_the_frozen_audio_transfer() {
    let mut rig = Rig::new("v1230-phaser-transfer");
    // Freeze the all-pass coefficients without disabling the DSP clock.
    for (k, v) in [(1, 0.0), (2, 310.0), (3, -0.65), (4, 5.0), (5, 0.47), (6, 1.4)] {
        rig.inst.set_param(k, v);
    }
    rig.open();
    let mut params = [0.0; fx::MAX_PARAMS];
    rig.inst.read_params(&mut params);
    let impulse: Vec<_> = (0..4096).map(|i| {
        let x = if i == 0 { 0.25 } else { 0.0 };
        f64::from(unsafe { rig.inst.call_sample_st(x, 0.0, &params, 0.0) }.0)
    }).collect();
    let shapes = rig.paint();
    let curve = trace(&shapes, "L + R").expect("frozen response");
    for frac in [0.05, 0.22, 0.35, 0.49, 0.62, 0.7, 0.88, 0.99] {
        let i = (frac * (curve.len() - 1) as f64).round() as usize;
        let hz = 20.0 * 1000.0f64.powf(i as f64 / (curve.len() - 1) as f64);
        let angle = std::f64::consts::TAU * hz / SR as f64;
        // Independent oracle: DFT of the real callback's impulse output,
        // divided by the input. It includes the actual feedback delay.
        let (re, im) = impulse.iter().enumerate().fold((0.0, 0.0), |(re, im), (n, y)| {
            let (s, c) = (angle * n as f64).sin_cos();
            (re + y * c, im - y * s)
        });
        let want = (20.0 * (re.hypot(im) / 0.25).log10()).clamp(-36.0, 12.0) as f32;
        let got = response_db(&shapes, curve[i].y);
        assert!((got - want).abs() < 0.35, "{hz:.0} Hz: rendered {got:.2} dB, impulse response {want:.2} dB");
    }
}

#[test]
fn v1230_phaser_response_reopen_is_fresh_and_audio_is_bit_exact() {
    let mut rig = Rig::new("v1230-phaser-lifecycle");
    let twin = rig.inst.spawn_fresh(rig.inst.editor_desc()).unwrap();
    feed(&rig.inst, Some(&twin), SR / 20);
    assert!(trace(&rig.open(), "Left").is_none(), "closed samples must not become visible");
    feed(&rig.inst, Some(&twin), SR / 20);
    assert!(trace(&rig.paint(), "Left").is_some(), "processing did not publish the response");
    rig.app.fx_editors.clear();
    // Reopen both with and without audio running in the closed interval.
    for closed_frames in [0, SR / 10] {
        feed(&rig.inst, Some(&twin), closed_frames);
        assert!(trace(&rig.open(), "Left").is_none(), "reopen must await a new snapshot");
        feed(&rig.inst, Some(&twin), SR / 20);
        assert!(trace(&rig.paint(), "Left").is_some(), "publishing did not resume");
        rig.app.fx_editors.clear();
    }
}
