//! Bundled Flanger: drive the real auto editor and native DSP callback.
use super::tests::{frame, headless_app, test_time};
use super::*;
use egui::epaint::{ClippedShape, ColorMode};
use egui::{Color32, Pos2, Rect, Shape};

const SR: u32 = 48_000;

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
        app.add_fx_script(0, "flanger");
        let inst = app.mcp05_fx_live(0, 0).expect("bundled Flanger");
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

    fn dry_mix(&mut self) {
        crate::fxgui::KIT_PROBE.lock().unwrap().borrow_mut().clear();
        self.paint();
        let row = crate::fxgui::KIT_PROBE.lock().unwrap().borrow().iter()
            .find(|(name, _)| name == "mix").expect("existing Mix slider").1;
        let start = Pos2::new(row.left() + 55.0, row.center().y);
        let end = Pos2::new(row.left() - 8.0, row.center().y);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos, pressed, button: egui::PointerButton::Primary, modifiers: egui::Modifiers::NONE,
        };
        frame(&mut self.app, &self.ctx, vec![egui::Event::PointerMoved(start)]);
        frame(&mut self.app, &self.ctx, vec![button(start, true)]);
        frame(&mut self.app, &self.ctx, vec![egui::Event::PointerMoved(end)]);
        frame(&mut self.app, &self.ctx, vec![button(end, false)]);
        assert_eq!(self.inst.param(5), 0.0, "drag the real Mix slider to dry");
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

fn trace<'a>(shapes: &'a [ClippedShape], channel: &str) -> &'a [Pos2] {
    let (legend, color) = label(shapes, channel).expect("channel legend must paint unclipped");
    shapes.iter().find_map(|s| match &s.shape {
        Shape::Path(p) if s.clip_rect.contains(legend.center()) && p.stroke.color == ColorMode::Solid(color)
            && p.points.len() > 100 => {
            assert!(p.points.iter().all(|pt| s.clip_rect.contains(*pt)), "clipped {channel} curve");
            Some(p.points.as_slice())
        }
        _ => None,
    }).expect("channel response path")
}

fn feed(inst: &fx::Instance, twin: &fx::Instance, frames: usize) {
    let mut params = [0.0; fx::MAX_PARAMS];
    inst.read_params(&mut params);
    for i in 0..frames {
        let l = 0.17 * (i as f32 * 0.13).sin();
        let r = 0.11 * (i as f32 * 0.19).cos();
        let (a, b) = unsafe { inst.call_sample_st(l, r, &params, 0.0) };
        let (c, d) = unsafe { twin.call_sample_st(l, r, &params, 0.0) };
        assert_eq!([a.to_bits(), b.to_bits()], [c.to_bits(), d.to_bits()], "viz changed frame {i}");
    }
}

fn curve_db(shapes: &[ClippedShape], hz: f32) -> f32 {
    let p = trace(shapes, "Left");
    let frac = (hz / 20.0).log10() / 3.0; // 20 Hz through 20 kHz at 48 kHz.
    let x = p.first().unwrap().x + frac * (p.last().unwrap().x - p.first().unwrap().x);
    let i = p.partition_point(|pt| pt.x < x).clamp(1, p.len() - 1);
    let f = (x - p[i - 1].x) / (p[i].x - p[i - 1].x);
    let y = p[i - 1].y + f * (p[i].y - p[i - 1].y);
    let zero = label(shapes, "0").unwrap().0.center().y;
    let low = label(shapes, "-36").unwrap().0.center().y;
    -36.0 * (y - zero) / (low - zero)
}

#[test]
fn v1227_flanger_comb_is_legible_in_the_default_editor() {
    let mut rig = Rig::new("v1227-flanger-layout");
    let shapes = rig.open();
    let labels = ["Comb response", "Left", "Right", "Centered input", "Preview", "dB", "20 Hz", "20 kHz", "0", "-36"];
    for name in labels.into_iter().chain(["Save", "rate", "depth", "base ms", "feedback", "voices", "mix", "out", "spread"]) {
        assert!(label(&shapes, name).is_some(), "missing/clipped {name} in default Flanger editor");
    }
    assert!(label(&shapes, "Save").unwrap().0.bottom() < label(&shapes, "Comb response").unwrap().0.top());
    assert!(label(&shapes, "20 Hz").unwrap().0.bottom() < label(&shapes, "rate").unwrap().0.top());
    let dark = egui::Visuals::dark();
    let light = egui::Visuals::light();
    for name in labels {
        let (_, color) = label(&shapes, name).unwrap();
        for bg in [crate::kit::KIT_BG, dark.panel_fill, dark.window_fill, light.panel_fill, light.window_fill] {
            let ratio = crate::kit::contrast_ratio(color, bg);
            assert!(ratio >= 3.0, "{name}: {ratio:.2}:1 against {bg:?}");
        }
    }
    assert!(trace(&shapes, "Left")[0].distance(*trace(&shapes, "Left").last().unwrap()) > 280.0);
}

#[test]
fn v1227_flanger_comb_sweeps_with_audio_and_flattens_at_dry_mix() {
    let mut rig = Rig::new("v1227-flanger-sweep");
    for (k, v) in [(0, 2.0), (1, 0.85), (4, 1.0), (7, 0.5)] { rig.inst.set_param(k, v); }
    let twin = rig.inst.spawn_fresh(rig.inst.editor_desc()).unwrap();
    feed(&rig.inst, &twin, 3200);
    let preview = rig.open();
    assert!(label(&preview, "Preview").is_some(), "no live snapshot before open audio");
    feed(&rig.inst, &twin, 4200);
    let a = rig.paint();
    assert!(label(&a, "Preview").is_none());
    assert_ne!(trace(&a, "Left"), trace(&a, "Right"), "stereo spread separates the combs");
    assert_eq!(trace(&a, "Left"), trace(&rig.paint(), "Left"), "GUI repaint cannot advance the LFO");
    feed(&rig.inst, &twin, 5500);
    let b = rig.paint();
    assert!((curve_db(&a, 320.0) - curve_db(&b, 320.0)).abs() > 2.0, "audio phase should move the response");
    rig.app.fx_editors.clear();
    feed(&rig.inst, &twin, 4200);
    let reopened = rig.open();
    assert!(label(&reopened, "Preview").is_some(), "closed frames do not publish a snapshot");
    assert!((curve_db(&preview, 320.0) - curve_db(&reopened, 320.0)).abs() < 0.05);
    feed(&rig.inst, &twin, 2400);
    rig.dry_mix();
    let dry = rig.paint();
    let zero = label(&dry, "0").unwrap().0.center().y;
    for channel in ["Left", "Right"] {
        assert!(trace(&dry, channel).iter().all(|pt| (pt.y - zero).abs() < 0.1), "dry {channel} must be unity without new audio");
    }
}

#[test]
fn v1227_flanger_comb_matches_measured_static_tone_gain() {
    let mut rig = Rig::new("v1227-flanger-static");
    // Fractional delay, feedback and the post-increment wet read all affect
    // the transfer. Measure real DSP with the LFO stopped by zero depth.
    for (k, v) in [(1, 0.0), (2, 0.237), (3, 0.55), (4, 1.0), (5, 0.5), (6, 1.1)] {
        rig.inst.set_param(k, v);
    }
    rig.open();
    let mut params = [0.0; fx::MAX_PARAMS];
    rig.inst.read_params(&mut params);
    for (hz, peak_settings) in [(115.0, false), (2_100.0, false), (4_375.0, false), (7_000.0, false), (9_000.0, false), (20.0, true)] {
        if peak_settings {
            // The response scale must also show peaks above +12 dB.
            for (k, v) in [(2, 0.2), (3, 0.9), (5, 1.0), (6, 2.0)] { rig.inst.set_param(k, v); }
            rig.inst.read_params(&mut params);
        }
        let mut powers = [0.0; 2];
        // 20 ms settle, then an integral number of cycles over 200 ms.
        for i in 0..10_560 {
            let x = (0.1 * (std::f64::consts::TAU * hz * f64::from(i) / f64::from(SR)).sin()) as f32;
            let (y, _) = unsafe { rig.inst.call_sample_st(x, x, &params, 0.0) };
            if i >= 960 { powers[0] += f64::from(x).powi(2); powers[1] += f64::from(y).powi(2); }
        }
        let measured_db = (10.0 * (powers[1] / powers[0]).log10()) as f32;
        let plotted_db = curve_db(&rig.paint(), hz as f32);
        assert!((plotted_db - measured_db).abs() < 0.45,
            "{hz} Hz: plotted {plotted_db:.2} dB, measured {measured_db:.2} dB");
    }
}
