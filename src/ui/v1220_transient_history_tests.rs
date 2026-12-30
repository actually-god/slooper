//! Stock Transient: drive the live script and paint its real editor.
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
        app.add_fx_script(0, "transient");
        let inst = app.mcp05_fx_live(0, 0).expect("bundled Transient instance");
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

    fn raise_gain(&mut self, label: &str, param: usize) {
        crate::fxgui::KIT_PROBE.lock().unwrap().borrow_mut().clear();
        self.paint();
        let row = crate::fxgui::KIT_PROBE.lock().unwrap().borrow().iter()
            .find(|(name, _)| name == label).unwrap_or_else(|| panic!("no slider for {label}")).1;
        // KIT_PROBE reports track + number box + label. Grab the track.
        let start = Pos2::new(row.left() + 55.0, row.center().y);
        let end = Pos2::new(row.left() + 180.0, row.center().y);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos, pressed, button: egui::PointerButton::Primary, modifiers: egui::Modifiers::NONE,
        };
        frame(&mut self.app, &self.ctx, vec![egui::Event::PointerMoved(start)]);
        frame(&mut self.app, &self.ctx, vec![button(start, true)]);
        frame(&mut self.app, &self.ctx, vec![egui::Event::PointerMoved(end)]);
        frame(&mut self.app, &self.ctx, vec![button(end, false)]);
        assert_eq!(self.inst.param(param), 2.5, "{label} slider did not reach maximum");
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

fn level_at(shapes: &[ClippedShape], pt: Pos2) -> f32 {
    let zero = label(shapes, "0").expect("0 dBFS tick").0.center().y;
    let floor = label(shapes, "-60").expect("-60 dBFS tick").0.center().y;
    assert!(floor > zero + 65.0, "default editor plot is too short");
    -60.0 * (pt.y - zero) / (floor - zero)
}

fn near(got: f32, want: f32) {
    assert!((got - want).abs() < 0.55, "expected {want:.2} dBFS, got {got:.2} dBFS");
}

// Constant-magnitude bipolar waveform. Return measured absolute-window
// peak dBFS (the plot reports peaks, not RMS). The optional twin runs the
// same parameter sequence without an editor.
fn feed(inst: &fx::Instance, twin: Option<&fx::Instance>, amp: f32, samples: usize) -> f32 {
    let mut params = [0.0; fx::MAX_PARAMS];
    inst.read_params(&mut params);
    let mut peak = 0.0f32;
    for i in 0..samples {
        let x = if i % 24 < 12 { amp } else { -amp };
        let y = unsafe { inst.call_sample_st(x, x, &params, 0.0) };
        if let Some(twin) = twin {
            let clean = unsafe { twin.call_sample_st(x, x, &params, 0.0) };
            assert_eq!((y.0.to_bits(), y.1.to_bits()), (clean.0.to_bits(), clean.1.to_bits()),
                "editor changed audio at sample {i}");
        }
        peak = peak.max(y.0.abs());
    }
    20.0 * peak.log10()
}

#[test]
fn v1220_transient_history_is_readable_above_unchanged_controls() {
    let mut rig = Rig::new("v1220-transient-layout");
    let shapes = rig.open();
    let legends = ["Input", "Output", "dBFS", "3 s ago", "Now", "+12", "0", "-60"];
    for name in legends.into_iter().chain(["Save", "detect ms", "smooth ms", "transient", "sustain", "mix", "out"]) {
        assert!(label(&shapes, name).is_some(), "missing or clipped default editor label {name}");
    }
    assert!(label(&shapes, "Save").unwrap().0.bottom() < label(&shapes, "Input").unwrap().0.top());
    assert!(label(&shapes, "Now").unwrap().0.bottom() < label(&shapes, "detect ms").unwrap().0.top());
    let dark = egui::Visuals::dark();
    let light = egui::Visuals::light();
    for name in legends {
        let (_, color) = label(&shapes, name).unwrap();
        for bg in [crate::kit::KIT_BG, dark.panel_fill, dark.window_fill, light.panel_fill, light.window_fill] {
            let ratio = crate::kit::contrast_ratio(color, bg);
            assert!(ratio >= 3.0, "{name}: {ratio:.2}:1 against {bg:?}");
        }
    }
}

#[test]
fn v1220_transient_history_shows_onset_and_sustain_after_edits() {
    let mut rig = Rig::new("v1220-transient-edit");
    rig.open();
    // Negative control: unity attack and sustain give identical envelopes.
    rig.inst.set_param(1, 1.0);
    rig.inst.set_param(2, 1.0);
    rig.inst.set_param(3, 1.0);
    near(feed(&rig.inst, None, 0.5, 2 * BUCKET), -6.02);
    let unity = rig.paint();
    let before = trace(&unity, "Input").expect("no live Input envelope");
    assert_eq!(before, trace(&unity, "Output").expect("no live Output envelope"));
    near(level_at(&unity, before[0]), -6.02);
    assert_eq!(trace(&rig.paint(), "Input").unwrap(), before, "GUI frames must not advance time");

    rig.raise_gain("transient", 2);
    feed(&rig.inst, None, 0.0, 30 * BUCKET);
    let onset_db = feed(&rig.inst, None, 0.5, BUCKET);
    feed(&rig.inst, None, 0.5, 30 * BUCKET);
    let tail_db = feed(&rig.inst, None, 0.5, BUCKET);
    near(onset_db, 1.94);
    near(tail_db, -6.02);
    let shaped = rig.paint();
    let input = trace(&shaped, "Input").unwrap();
    let output = trace(&shaped, "Output").unwrap();
    assert_eq!(input.len(), 64, "history should advance exactly one point per completed bucket");
    assert_eq!(input.len(), output.len());
    assert!(input.windows(2).all(|p| p[0].x < p[1].x));
    assert!(input[0].x < before[0].x, "new audio should scroll old samples left");
    near(level_at(&shaped, input[31]), -60.0); // Last silent bucket.
    near(level_at(&shaped, input[32]), -6.02);
    near(level_at(&shaped, output[32]), onset_db);
    near(level_at(&shaped, *output.last().unwrap()), tail_db);

    rig.raise_gain("sustain", 3);
    near(feed(&rig.inst, None, 0.5, BUCKET), 1.94);
    let raised = rig.paint();
    for (name, db) in [("Input", -6.02), ("Output", 1.94)] {
        let points = trace(&raised, name).unwrap();
        near(level_at(&raised, *points.last().unwrap()), db);
    }
}

#[test]
fn v1220_transient_history_reopens_empty_without_changing_audio() {
    let mut rig = Rig::new("v1220-transient-reopen");
    let twin = rig.inst.spawn_fresh(rig.inst.editor_desc()).unwrap();
    feed(&rig.inst, Some(&twin), 0.9, 2 * BUCKET);
    assert!(trace(&rig.open(), "Input").is_none(), "cold editor should not show closed audio");
    feed(&rig.inst, Some(&twin), 0.4, 2 * BUCKET);
    assert!(trace(&rig.paint(), "Input").is_some(), "open editor should capture audio");
    rig.app.fx_editors.clear(); // The owner drops the bridge when the window closes.
    feed(&rig.inst, Some(&twin), 0.9, 2 * BUCKET);
    let reopened = rig.open();
    for name in ["Input", "Output"] {
        assert!(trace(&reopened, name).is_none(), "{name} retained audio after closing");
    }
    feed(&rig.inst, Some(&twin), 0.01, BUCKET - 1);
    assert!(trace(&rig.paint(), "Input").is_none(), "partial bucket should not paint");
    feed(&rig.inst, Some(&twin), 0.01, 1);
    let fresh = rig.paint();
    near(level_at(&fresh, *trace(&fresh, "Input").unwrap().last().unwrap()), -40.0);
}
