//! Real bundled Auto Pan, its stereo ABI, and existing custom editor.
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
        app.add_fx_script(0, "autopan");
        let inst = app.mcp05_fx_live(0, 0).expect("bundled Auto Pan instance");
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

    fn drag_right(&mut self, label: &str) {
        crate::fxgui::KIT_PROBE.lock().unwrap().borrow_mut().clear();
        self.paint();
        let row = crate::fxgui::KIT_PROBE.lock().unwrap().borrow().iter()
            .find(|(name, _)| name == label).expect("unchanged native slider").1;
        let start = Pos2::new(row.left() + 50.0, row.center().y);
        let end = Pos2::new(row.left() + 125.0, row.center().y);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos, pressed, button: egui::PointerButton::Primary, modifiers: egui::Modifiers::NONE,
        };
        frame(&mut self.app, &self.ctx, vec![egui::Event::PointerMoved(start)]);
        frame(&mut self.app, &self.ctx, vec![button(start, true)]);
        frame(&mut self.app, &self.ctx, vec![egui::Event::PointerMoved(end)]);
        frame(&mut self.app, &self.ctx, vec![button(end, false)]);
    }

    // Bipolar, unequal input rails make the exact peaks of each completed
    // window measurable. Compare an unopened twin using the same parameters.
    fn feed(&self, l: f32, r: f32, frames: usize, twin: Option<&fx::Instance>) -> ([f32; 2], (f32, f32)) {
        let mut params = [0.0; fx::MAX_PARAMS];
        self.inst.read_params(&mut params);
        let mut peaks = [0.0f32; 2];
        let mut out = (0.0, 0.0);
        for i in 0..frames {
            let sign = if i % 24 < 12 { 1.0 } else { -1.0 };
            out = unsafe { self.inst.call_sample_st(l * sign, r * sign, &params, 0.0) };
            if let Some(twin) = twin {
                let cmp = unsafe { twin.call_sample_st(l * sign, r * sign, &params, 0.0) };
                assert_eq!((out.0.to_bits(), out.1.to_bits()), (cmp.0.to_bits(), cmp.1.to_bits()), "audio changed at frame {i}");
            }
            peaks[0] = peaks[0].max(out.0.abs());
            peaks[1] = peaks[1].max(out.1.abs());
        }
        (peaks, out)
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

fn pan_path(shapes: &[ClippedShape]) -> Option<Vec<Pos2>> {
    let (legend, color) = label(shapes, "Pan position")?;
    shapes.iter().find_map(|s| match &s.shape {
        Shape::Path(p) if s.clip_rect.contains(legend.center()) && p.stroke.color == ColorMode::Solid(color) => {
            assert!(p.points.iter().all(|pt| s.clip_rect.contains(*pt)), "clipped pan trace");
            Some(p.points.clone())
        }
        _ => None,
    })
}

fn latest_pan(shapes: &[ClippedShape]) -> f32 {
    let top = label(shapes, "Right").expect("right pan axis").0.center().y;
    let bottom = label(shapes, "Left").expect("left pan axis").0.center().y;
    let path = pan_path(shapes).expect("completed live pan history");
    1.0 - 2.0 * (path.last().unwrap().y - top) / (bottom - top)
}

fn near(got: f32, want: f32, tol: f32) {
    assert!((got - want).abs() <= tol, "expected {want:.3}, got {got:.3}");
}

#[test]
fn v1245_autopan_default_custom_canvas_keeps_controls_and_contrast() {
    let mut rig = Rig::new("v1245-autopan-layout");
    let shapes = rig.open();
    assert!(rig.app.fx_editor.as_ref().unwrap().is_custom());
    let dark = egui::Visuals::dark();
    let light = egui::Visuals::light();
    let mut labels = Vec::new();
    for name in ["Pan position", "Right", "Center", "Left", "3 s ago", "Now", "Output peaks", "L -- dBFS", "R -- dBFS"] {
        let (rect, tone) = label(&shapes, name).unwrap_or_else(|| panic!("missing or clipped visualizer label: {name}"));
        for bg in [crate::kit::KIT_BG, dark.panel_fill, dark.window_fill, light.panel_fill, light.window_fill] {
            assert!(crate::kit::contrast_ratio(tone, bg) >= 3.0, "{name} fails contrast against {bg:?}");
        }
        assert!(!labels.iter().any(|r: &Rect| r.intersects(rect)), "overlapping visualizer label {name}");
        labels.push(rect);
    }
    assert!(label(&shapes, "Save").unwrap().0.bottom() < labels[0].top());
    for name in ["pan 0sin 1tri 2sq 3saw", "vol 0sin 1tri 2sq 3saw 4hold", "pan rate hz", "vol rate hz",
        "pan depth", "vol depth", "centre", "phase off", "slew ms", "gain", "host 0 free / 1 song"] {
        let (rect, _) = label(&shapes, name).unwrap_or_else(|| panic!("missing or clipped slider: {name}"));
        assert!(rect.bottom() < labels[0].top(), "visualizer overlaps existing {name} slider");
    }
}

#[test]
fn v1245_autopan_pan_trace_uses_slewed_stereo_gains_and_follows_slider() {
    let mut rig = Rig::new("v1245-autopan-position");
    rig.open();
    // The pan position is derived from the gains, not the unmatched inputs
    // or their output balance. Tremolo is off at the default preset.
    let (l, r) = (0.125, 0.5);
    let mut audio_pan = Vec::new();
    for _ in 0..12 {
        let (_, (yl, yr)) = rig.feed(l, r, BUCKET, None);
        audio_pan.push((yr / r).abs().atan2((yl / l).abs()) * (4.0 / std::f32::consts::PI) - 1.0);
    }
    let moving = rig.paint();
    let path = pan_path(&moving).expect("sample-clock pan trace");
    assert_eq!(path.len(), 12, "one point per completed bucket");
    assert!(path.windows(2).all(|p| p[0].x < p[1].x));
    let top = label(&moving, "Right").unwrap().0.center().y;
    let bottom = label(&moving, "Left").unwrap().0.center().y;
    for (point, measured) in path.iter().zip(audio_pan) {
        near(1.0 - 2.0 * (point.y - top) / (bottom - top), measured, 0.035);
    }
    assert!(latest_pan(&moving) > 0.35);
    assert_eq!(pan_path(&rig.paint()).unwrap(), path, "GUI paint cannot scroll the history");

    // Stop the song LFO at its sine minimum and hold it there; the centre
    // slider should bias that held pan, without needing to advance transport.
    rig.inst.set_param(2, 0.25);
    rig.inst.set_param(10, 1.0);
    rig.inst.push_sync(&fx::SyncInfoV1::block(0, false, 120.0, 4.0, SR as f64));
    rig.feed(l, r, BUCKET * 6, None);
    near(latest_pan(&rig.paint()), -0.25, 0.035);
    rig.drag_right("centre");
    let bias = rig.inst.param(3);
    assert!(bias > 0.4, "real centre drag must shift the image, got {bias}");
    rig.feed(l, r, BUCKET * 6, None);
    near(latest_pan(&rig.paint()), bias - 0.25, 0.035);
}

#[test]
fn v1245_autopan_reports_independent_output_peaks_and_clears_capture() {
    let mut rig = Rig::new("v1245-autopan-levels");
    let twin = rig.inst.spawn_fresh(rig.inst.editor_desc()).unwrap();
    rig.inst.set_param(2, 0.0); // Hold pan center to distinguish L/R and input/output.
    rig.feed(0.9, 0.9, BUCKET * 3, Some(&twin));
    assert!(pan_path(&rig.open()).is_none(), "closed samples must not show on open");
    let (peaks, _) = rig.feed(0.125, 0.5, BUCKET / 2, Some(&twin));
    assert!(pan_path(&rig.paint()).is_none(), "partial bucket must not publish");
    rig.feed(0.0, 0.0, BUCKET / 2, Some(&twin)); // Measure peaks, not the bucket's final PCM sample.
    let shapes = rig.paint();
    for (rail, peak, expected) in [("L", peaks[0], -21.07), ("R", peaks[1], -9.03)] {
        let db = 20.0 * peak.log10();
        near(db, expected, 0.1);
        let text = format!("{rail} {db:.1} dBFS");
        assert!(label(&shapes, &text).is_some(), "meter must match actual output: {text}");
    }
    rig.feed(0.0, 0.0, BUCKET, Some(&twin));
    let silent = rig.paint();
    for name in ["L -inf dBFS", "R -inf dBFS"] { assert!(label(&silent, name).is_some(), "missing silent level: {name}"); }
    assert!(pan_path(&silent).is_some(), "position is independent of signal amplitude");

    rig.feed(1.0, 1.0, BUCKET / 2, Some(&twin));
    rig.app.fx_editor = None; // Real script destroy callback disarms capture.
    rig.feed(1.0, 1.0, BUCKET * 3, Some(&twin));
    assert!(pan_path(&rig.open()).is_none(), "reopen must not display past samples");
    rig.feed(0.0, 0.0, BUCKET / 2, Some(&twin));
    assert!(pan_path(&rig.paint()).is_none(), "a partial old bucket must be discarded");
    rig.feed(0.0, 0.0, BUCKET / 2, Some(&twin));
    let fresh = rig.paint();
    assert!(pan_path(&fresh).is_some());
    assert!(label(&fresh, "L -inf dBFS").is_some() && label(&fresh, "R -inf dBFS").is_some());
}
