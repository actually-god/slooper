//! The stock Filter script driven through the live callback and editor.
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
        app.backend.engine.set_sample_rate(SR as u32);
        app.sample_rate = SR as u32;
        app.add_fx_script(0, "vfilter");
        let inst = app.mcp05_fx_live(0, 0).expect("seeded Filter instance");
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
}

fn label(shapes: &[ClippedShape], name: &str) -> Option<(Rect, Color32)> {
    shapes.iter().rev().find_map(|s| {
        let Shape::Text(t) = &s.shape else { return None };
        let rect = t.galley.rect.translate(t.pos.to_vec2());
        (t.galley.text() == name && s.clip_rect.contains_rect(rect))
            .then(|| (rect, t.galley.job.sections[0].format.color))
    })
}

fn trace(shapes: &[ClippedShape], legend: &str) -> Option<Vec<Pos2>> {
    let (rect, color) = label(shapes, legend)?;
    shapes.iter().find_map(|s| match &s.shape {
        Shape::Path(p) if s.clip_rect.contains(rect.center()) && p.stroke.color == ColorMode::Solid(color) => {
            assert!(p.points.iter().all(|pt| s.clip_rect.contains(*pt)), "clipped {legend} trace");
            Some(p.points.clone())
        }
        _ => None,
    })
}

#[test]
fn v1228_vfilter_response_is_readable_in_the_default_editor() {
    let mut rig = Rig::new("v1228-filter-layout");
    let shapes = rig.open();
    let names = ["Filter response", "Cutoff 4000 Hz", "Follower (input)", "No audio yet",
        "+24", "-48", "20", "20k Hz", "3 s ago", "Now"];
    let dark = egui::Visuals::dark();
    let light = egui::Visuals::light();
    for name in names {
        let (_, color) = label(&shapes, name).unwrap_or_else(|| panic!("missing or clipped {name}"));
        for bg in [crate::kit::KIT_BG, dark.panel_fill, dark.window_fill, light.panel_fill, light.window_fill] {
            let ratio = crate::kit::contrast_ratio(color, bg);
            assert!(ratio >= 3.0, "{name}: {ratio:.2}:1 on {bg:?}");
        }
    }
    // Enum rows show the selected choice, not the parameter name.
    for name in ["Save", "cutoff", "low pass", "24 dB/oct", "ext sc"] {
        assert!(label(&shapes, name).is_some(), "original editor control missing: {name}");
    }
    let rect = |name| label(&shapes, name).unwrap().0;
    assert!(rect("Save").bottom() < rect("Filter response").top());
    assert!(rect("Now").bottom() < rect("low pass").top());
    assert!(rect("Filter response").right() < rect("Cutoff 4000 Hz").left());
    assert!(rect("Follower (input)").right() < rect("No audio yet").left());
    assert!(trace(&shapes, "Filter response").is_some(), "static response absent before playback");
    assert!(trace(&shapes, "Follower (input)").is_none(), "no follower samples yet");
}

fn feed(inst: &fx::Instance, twin: &fx::Instance, input: f32, key: f32, buckets: usize) {
    let mut params = [0.0; fx::MAX_PARAMS];
    inst.read_params(&mut params);
    for i in 0..BUCKET * buckets {
        let sign = if i % 24 < 12 { 1.0 } else { -1.0 };
        // The same live mono/key dispatch as the chain uses. Only one twin
        // has an armed editor; drive both with exactly the same schedule.
        let a = unsafe { inst.call_sample_st(input * sign, input * sign, &params, key * sign) };
        let b = unsafe { twin.call_sample_st(input * sign, input * sign, &params, key * sign) };
        assert_eq!((a.0.to_bits(), a.1.to_bits()), (b.0.to_bits(), b.1.to_bits()), "sample {i}");
    }
}

#[test]
fn v1228_vfilter_response_follows_the_detector_without_changing_audio() {
    let mut rig = Rig::new("v1228-filter-detector");
    for (k, value) in [(1, 500.0), (3, 1.0), (4, 0.1), (5, 5.0)] {
        rig.inst.set_param(k, value);
    }
    let twin = rig.inst.spawn_fresh(rig.inst.editor_desc()).unwrap();
    feed(&rig.inst, &twin, 0.25, 0.9, 2);
    assert!(label(&rig.open(), "Cutoff 500 Hz").is_some(), "do not display closed samples");
    feed(&rig.inst, &twin, 0.01, 0.5, 4);
    let quiet = rig.paint();
    assert!(label(&quiet, "Cutoff 545 Hz").is_some(), "unselected key must not move the cutoff");
    assert!(label(&quiet, "-40.0 dBFS").is_some());
    let quiet_curve = trace(&quiet, "Filter response").unwrap();
    let quiet_level = trace(&quiet, "Follower (input)").unwrap();

    feed(&rig.inst, &twin, 0.1, 0.5, 1);
    let loud = rig.paint();
    assert!(label(&loud, "Cutoff 950 Hz").is_some());
    assert!(label(&loud, "-20.0 dBFS").is_some());
    let loud_level = trace(&loud, "Follower (input)").unwrap();
    assert!(loud_level.last().unwrap().y < quiet_level.last().unwrap().y);
    assert_ne!(trace(&loud, "Filter response").unwrap(), quiet_curve);

    rig.inst.set_param(10, 1.0);
    feed(&rig.inst, &twin, 0.01, 0.5, 1);
    let keyed = rig.paint();
    assert!(label(&keyed, "Cutoff 2750 Hz").is_some());
    assert!(label(&keyed, "-6.0 dBFS").is_some());
    assert!(trace(&keyed, "Follower (SC key)").is_some());
    assert!(trace(&keyed, "Follower (input)").is_none());
    feed(&rig.inst, &twin, 0.01, 0.0, 4);
    let decayed = rig.paint();
    assert!(label(&decayed, "Cutoff 500 Hz").is_some(), "key release must bring the cutoff back");
    assert_eq!(trace(&decayed, "Follower (SC key)").unwrap().len(), 10);

    rig.app.fx_editors.clear();
    feed(&rig.inst, &twin, 0.01, 0.9, 3);
    let reopened = rig.open();
    assert!(label(&reopened, "Cutoff 500 Hz").is_some());
    assert!(label(&reopened, "No audio yet").is_some());
    assert!(trace(&reopened, "Follower (SC key)").is_none());
}

#[test]
fn v1228_vfilter_response_follows_the_existing_cutoff_slider_while_idle() {
    let mut rig = Rig::new("v1228-filter-slider");
    let before = trace(&rig.open(), "Filter response").expect("response before the drag");
    crate::fxgui::KIT_PROBE.lock().unwrap().borrow_mut().clear();
    rig.paint();
    let row = crate::fxgui::KIT_PROBE.lock().unwrap().borrow().iter()
        .find(|(label, _)| label == "cutoff").expect("existing cutoff slider").1;
    let start = Pos2::new(row.left() + 55.0, row.center().y);
    let end = Pos2::new(row.left() + 180.0, row.center().y);
    let button = |pos, pressed| egui::Event::PointerButton {
        pos, pressed, button: egui::PointerButton::Primary, modifiers: egui::Modifiers::NONE,
    };
    frame(&mut rig.app, &rig.ctx, vec![egui::Event::PointerMoved(start)]);
    frame(&mut rig.app, &rig.ctx, vec![button(start, true)]);
    frame(&mut rig.app, &rig.ctx, vec![egui::Event::PointerMoved(end)]);
    frame(&mut rig.app, &rig.ctx, vec![button(end, false)]);
    let cutoff = rig.inst.param(1);
    assert!(cutoff > 4000.0, "cutoff slider did not increase: {cutoff}");
    let after = rig.paint();
    assert!(label(&after, &format!("Cutoff {cutoff:.0} Hz")).is_some());
    let curve = trace(&after, "Filter response").unwrap();
    assert!(curve.iter().zip(before).any(|(a, b)| a.y < b.y - 10.0), "LP passband did not widen");
    assert!(label(&after, "No audio yet").is_some());
}

#[test]
fn v1228_vfilter_response_matches_the_audio_passbands() {
    let mut rig = Rig::new("v1228-filter-passbands");
    let probe = rig.inst.spawn_fresh(rig.inst.editor_desc()).unwrap();
    rig.open();
    rig.inst.set_param(1, 1800.0);
    rig.inst.set_param(2, 0.65);
    rig.inst.set_param(6, 2.0);
    rig.inst.set_param(9, 0.8);
    for mode in 0..4 {
        rig.inst.set_param(0, mode as f32);
        for (slope, mix) in [(0.0, 1.0), (1.0, 0.65)] {
            rig.inst.set_param(7, slope);
            rig.inst.set_param(8, mix);
            let shapes = rig.paint();
            let curve = trace(&shapes, "Filter response").expect("painted filter response");
            let top = label(&shapes, "+24").unwrap().0.center().y;
            let bottom = label(&shapes, "-48").unwrap().0.center().y;
            let left = label(&shapes, "20").unwrap().0.left();
            assert!((curve[0].x - left).abs() < 2.0, "curve must start at the 20 Hz tick");
            let mut params = [0.0; fx::MAX_PARAMS];
            rig.inst.read_params(&mut params);
            for frac in [0.4_f64, 0.6, 0.8] {
                let x = curve[0].x + frac as f32 * (curve.last().unwrap().x - curve[0].x);
                let i = curve.partition_point(|p| p.x < x);
                let (a, b) = (curve[i - 1], curve[i]);
                let y = egui::lerp(a.y..=b.y, (x - a.x) / (b.x - a.x));
                let plotted = 24.0 - 72.0 * (y - top) / (bottom - top);
                // Nearest whole-Hz bin so the one-second RMS window has
                // whole cycles. The source is well inside tanh's linear range.
                let hz = (20.0 * 1000.0_f64.powf(frac)).round();
                let mut in_power = 0.0;
                let mut out_power = 0.0;
                for i in 0..SR + 2400 {
                    let phase = std::f64::consts::TAU * hz * i as f64 / SR as f64;
                    let input = (0.0001 * phase.sin()) as f32;
                    let output = unsafe { probe.call_sample(input, &params) };
                    if i >= 2400 {
                        in_power += f64::from(input).powi(2);
                        out_power += f64::from(output).powi(2);
                    }
                }
                let input_db = 10.0 * (in_power / SR as f64).log10();
                let output_db = 10.0 * (out_power / SR as f64).log10();
                let expected_output_db = input_db + f64::from(plotted);
                // The display has a -48 dB floor; below it, compare against
                // that same absolute floor instead of extrapolating pixels.
                let output_db = output_db.max(input_db - 48.0);
                assert!((output_db - expected_output_db).abs() < 1.25,
                    "mode={mode} slope={slope} {hz}Hz: audio {output_db:.2} dBFS, plot predicts {expected_output_db:.2} dBFS");
            }
        }
    }
}
