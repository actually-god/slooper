//! Exercise the bundled Shifter through the real script bridge and auto editor.
use super::{tests::{frame, headless_app, test_time}, *};
use egui::{Color32, Pos2, Rect, Shape, epaint::ClippedShape};

const SR: u32 = 48_000;

struct ShifterRig {
    app: App,
    ctx: egui::Context,
    inst: std::sync::Arc<fx::Instance>,
}

impl ShifterRig {
    fn new(tag: &str) -> Self {
        let mut app = headless_app(tag);
        app.backend.engine.set_sample_rate(SR);
        app.sample_rate = SR;
        app.add_fx_script(0, "shifter");
        let inst = app.mcp05_fx_live(0, 0).expect("bundled Shifter");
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

    fn drag(&mut self, label: &str, to_right: bool) {
        crate::fxgui::KIT_PROBE.lock().unwrap().borrow_mut().clear();
        self.paint();
        let row = crate::fxgui::KIT_PROBE.lock().unwrap().borrow().iter()
            .find(|(name, _)| name == label).expect("unchanged auto slider").1;
        let start = Pos2::new(row.left() + 55.0, row.center().y);
        let end = Pos2::new(row.left() + if to_right { 160.0 } else { -10.0 }, row.center().y);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos, pressed, button: egui::PointerButton::Primary, modifiers: egui::Modifiers::NONE,
        };
        frame(&mut self.app, &self.ctx, vec![egui::Event::PointerMoved(start)]);
        frame(&mut self.app, &self.ctx, vec![button(start, true)]);
        frame(&mut self.app, &self.ctx, vec![egui::Event::PointerMoved(end)]);
        frame(&mut self.app, &self.ctx, vec![button(end, false)]);
    }
}

fn shifter_label(shapes: &[ClippedShape], name: &str) -> (Rect, Color32) {
    shapes.iter().rev().find_map(|s| {
        let Shape::Text(t) = &s.shape else { return None };
        let rect = t.galley.rect.translate(t.pos.to_vec2());
        (t.galley.text() == name && s.clip_rect.contains_rect(rect))
            .then(|| (rect, t.galley.job.sections[0].format.color))
    }).unwrap_or_else(|| panic!("missing or clipped default Shifter editor label: {name}"))
}

#[test]
fn v1240_shifter_spectrum_fits_above_stock_controls() {
    let shapes = ShifterRig::new("v1240-shifter-layout").open();
    let input = shifter_label(&shapes, "Input").0;
    let bottom = shifter_label(&shapes, "20 Hz").0;
    assert!(shifter_label(&shapes, "Save").0.bottom() < input.top());
    for control in ["shift Hz", "feedback", "mix", "out", "spread"] {
        assert!(shifter_label(&shapes, control).0.top() > bottom.bottom());
    }
    let dark = egui::Visuals::dark();
    let light = egui::Visuals::light();
    for label in ["Input", "Output", "Max L/R (dBFS)", "0", "-30", "-60", "-90", "20 Hz", "100", "1k", "5k", "20 kHz"] {
        let (_, color) = shifter_label(&shapes, label);
        for bg in [crate::kit::KIT_BG, dark.panel_fill, dark.window_fill, light.panel_fill, light.window_fill] {
            let ratio = crate::kit::contrast_ratio(color, bg);
            assert!(ratio >= 3.0, "{label}: {ratio:.2}:1 against {bg:?}");
        }
    }
}


#[derive(Debug, PartialEq)]
struct ShifterBar { x: f32, top: f32, width: f32 }

fn shifter_bars(shapes: &[ClippedShape], label: &str) -> Vec<ShifterBar> {
    let (legend, color) = shifter_label(shapes, label);
    shapes.iter().filter_map(|s| match s.shape {
        Shape::LineSegment { points: [a, b], stroke }
            if stroke.color == color && a.x == b.x && a.y.min(b.y) > legend.bottom()
                && s.clip_rect.contains(legend.center()) => {
            assert!(s.clip_rect.contains(a) && s.clip_rect.contains(b), "clipped {label} bar");
            Some(ShifterBar { x: a.x, top: a.y.min(b.y), width: stroke.width })
        }
        _ => None,
    }).collect()
}

fn shifter_peak(shapes: &[ClippedShape], label: &str, hz: f32) -> f32 {
    let left = shifter_label(shapes, "20 Hz").0.left();
    let right = shifter_label(shapes, "20 kHz").0.right();
    let x = left + (right - left) * (hz / 20.0).log10() / 3.0;
    let zero = shifter_label(shapes, "0").0.center().y;
    let floor = shifter_label(shapes, "-90").0.center().y;
    shifter_bars(shapes, label).iter().filter(|b| (b.x - x).abs() < 6.0)
        .map(|b| -90.0 * (b.top - zero) / (floor - zero)).fold(-90.0, f32::max)
}

fn shifter_feed(inst: &fx::Instance, twin: Option<&fx::Instance>, amp: f32) -> Vec<(f32, f32)> {
    let p = inst.frozen_params();
    let window_samples = 4096;
    (0..window_samples * 3).filter_map(|i| {
        let x = amp * (std::f64::consts::TAU * (i % 32) as f64 / 32.0).sin() as f32;
        let out = unsafe { inst.call_sample_st(x, -x, &p, 0.0) };
        if let Some(twin) = twin {
            let other = unsafe { twin.call_sample_st(x, -x, &p, 0.0) };
            assert_eq!([out.0.to_bits(), out.1.to_bits()], [other.0.to_bits(), other.1.to_bits()], "frame {i}");
        }
        (i >= window_samples * 2).then_some(out)
    }).collect()
}

fn shifter_project_db(samples: &[(f32, f32)], hz: f32, right: bool) -> f32 {
    let mut sum = (0.0, 0.0);
    for (i, &(yl, yr)) in samples.iter().enumerate() {
        let (sin, cos) = (std::f64::consts::TAU * f64::from(hz) * i as f64 / f64::from(SR)).sin_cos();
        let x = f64::from(if right { yr } else { yl });
        sum.0 += x * cos;
        sum.1 += x * sin;
    }
    (20.0 * (2.0 * sum.0.hypot(sum.1) / samples.len() as f64).max(1e-12).log10()) as f32
}

#[test]
fn v1240_shifter_spectrum_follows_shift_and_mix() {
    let mut rig = ShifterRig::new("v1240-shifter-live");
    rig.inst.set_param(0, 750.0); // both L and R shifted partials are coherent FFT bins.
    rig.open();
    let input_hz = 1500.0;
    let check = |shapes: &[ClippedShape], audio: &[(f32, f32)], shift: f32, tolerance: f32| {
        let input = shifter_peak(shapes, "Input", input_hz);
        assert!((input - (-12.04)).abs() < 1.0, "opposite polarity input must remain visible: {input:.2} dBFS");
        for (ratio, right) in [(1.0, false), (1.5, true)] {
            let hz = input_hz + shift * ratio;
            let measured = shifter_project_db(audio, hz, right);
            let painted = shifter_peak(shapes, "Output", hz);
            assert!((-19.0..-15.0).contains(&measured), "{hz} Hz measured {measured:.2} dBFS");
            assert!((painted - measured).abs() < tolerance, "{hz} Hz painted {painted:.2} vs measured {measured:.2} dBFS");
        }
    };
    let before = shifter_feed(&rig.inst, None, 0.25);
    check(&rig.paint(), &before, 750.0, 1.0);
    rig.drag("shift Hz", true);
    let shift = rig.inst.param(0);
    assert!(shift > 6000.0, "Shift drag only got to {shift} Hz");
    let after = shifter_feed(&rig.inst, None, 0.25);
    let shapes = rig.paint();
    check(&shapes, &after, shift, 2.0);
    assert!(shifter_peak(&shapes, "Output", 2250.0) < -60.0, "the old shifted peak must move");
    assert_eq!(shifter_bars(&shapes, "Output"), shifter_bars(&rig.paint(), "Output"), "repaint alone must not advance the spectrum");

    rig.drag("mix", false);
    assert_eq!(rig.inst.param(2), 0.0);
    let dry = shifter_feed(&rig.inst, None, 0.25);
    let shapes = rig.paint();
    assert!(shifter_project_db(&dry, input_hz + shift, false) < -60.0);
    assert!(shifter_peak(&shapes, "Output", input_hz + shift) < -60.0, "Mix=0 must remove the shifted peak");
    assert!((shifter_peak(&shapes, "Output", input_hz) - (-12.04)).abs() < 1.0);

    let width = shifter_label(&shapes, "20 kHz").0.right() - shifter_label(&shapes, "20 Hz").0.left();
    let pitch = width / (2.0 * (width / (2.0 * crate::meter::SPEC_BAR_PITCH_PX)).floor());
    let inputs = shifter_bars(&shapes, "Input");
    let outputs = shifter_bars(&shapes, "Output");
    for b in inputs.iter().chain(&outputs) { assert!((b.width - (pitch - 1.0)).abs() < 0.05, "{b:?}"); }
    let top = inputs.iter().min_by(|a, b| a.top.total_cmp(&b.top)).expect("visible input peak");
    assert!(outputs.iter().any(|b| (b.x - top.x - pitch).abs() < 0.05), "dry input and output should be adjacent equal-width bars");
}

#[test]
fn v1240_shifter_spectrum_reopens_empty_without_touching_audio() {
    let mut rig = ShifterRig::new("v1240-shifter-lifecycle");
    let twin = rig.inst.spawn_fresh(rig.inst.editor_desc()).expect("closed comparison instance");
    let empty = |shapes: &[ClippedShape]| ["Input", "Output"].iter().all(|label| shifter_bars(shapes, label).is_empty());
    shifter_feed(&rig.inst, Some(&twin), 0.25);
    assert!(empty(&rig.open()));
    shifter_feed(&rig.inst, Some(&twin), 0.25);
    assert!(!empty(&rig.paint()));
    shifter_feed(&rig.inst, Some(&twin), 0.0);
    assert!(empty(&rig.paint()), "processed silence must clear the spectrum");
    shifter_feed(&rig.inst, Some(&twin), 0.25);
    rig.app.fx_editors.clear();
    shifter_feed(&rig.inst, Some(&twin), 0.25);
    assert!(empty(&rig.open()), "a new editor cannot display old or closed-session data");
    shifter_feed(&rig.inst, Some(&twin), 0.25);
    assert!(!empty(&rig.paint()));
}
