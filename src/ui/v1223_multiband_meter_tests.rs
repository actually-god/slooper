//! Drive the stock script and collect the real editor's painted meters.
use super::tests::{frame, headless_app, test_time};
use super::*;
use egui::epaint::ClippedShape;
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
        app.add_fx_script(0, "multiband");
        let inst = app.mcp05_fx_live(0, 0).expect("stock Multiband instance");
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

    fn drag_crossover(&mut self) {
        crate::fxgui::KIT_PROBE.lock().unwrap().borrow_mut().clear();
        self.paint();
        let row = crate::fxgui::KIT_PROBE.lock().unwrap().borrow().iter()
            .find(|(name, _)| name == "low/mid Hz").expect("original crossover slider").1;
        // The probe includes the numeric box and label; press in the track.
        let start = Pos2::new(row.left() + 55.0, row.center().y);
        let end = Pos2::new(row.left() + 180.0, row.center().y);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos, pressed, button: egui::PointerButton::Primary, modifiers: egui::Modifiers::NONE,
        };
        frame(&mut self.app, &self.ctx, vec![egui::Event::PointerMoved(start)]);
        frame(&mut self.app, &self.ctx, vec![button(start, true)]);
        frame(&mut self.app, &self.ctx, vec![egui::Event::PointerMoved(end)]);
        frame(&mut self.app, &self.ctx, vec![button(end, false)]);
    }

    fn feed(&self, tone_hz: f32, amplitude: f32, key: f32, buckets: usize, twin: Option<&fx::Instance>) {
        let mut params = [0.0; fx::MAX_PARAMS];
        self.inst.read_params(&mut params);
        for i in 0..buckets * BUCKET {
            let x = amplitude * (std::f32::consts::TAU * tone_hz * i as f32 / SR as f32).sin();
            // Real v4 mono path, including the slot's independently routed key.
            let y = unsafe { self.inst.call_sample_sc(x, &params, key) };
            if let Some(twin) = twin {
                let control = unsafe { twin.call_sample_sc(x, &params, key) };
                assert_eq!(y.to_bits(), control.to_bits(), "meter changed audio at sample {i}");
            }
        }
    }
}

const LEVEL: &str = "Band input (dBFS)";
const GR: &str = "Gain reduction (dB)";
const BANDS: [&str; 3] = ["Low", "Mid", "High"];

fn label(shapes: &[ClippedShape], name: &str) -> (Rect, Color32) {
    shapes.iter().rev().find_map(|s| {
        let Shape::Text(t) = &s.shape else { return None };
        let rect = t.galley.rect.translate(t.pos.to_vec2());
        (t.galley.text() == name && s.clip_rect.contains_rect(rect))
            .then(|| (rect, t.galley.job.sections[0].format.color))
    }).unwrap_or_else(|| panic!("missing or clipped default editor label {name}"))
}

fn bars(shapes: &[ClippedShape], legend: &str) -> Vec<Rect> {
    let (caption, color) = label(shapes, legend);
    let mut bars: Vec<_> = shapes.iter().filter_map(|s| match &s.shape {
        Shape::Rect(r) if r.fill == color && s.clip_rect.contains(caption.center()) => {
            assert!(s.clip_rect.contains_rect(r.rect), "clipped {legend} bar");
            Some(r.rect)
        }
        _ => None,
    }).collect();
    bars.sort_by(|a, b| a.center().x.total_cmp(&b.center().x));
    bars
}

fn input_db(shapes: &[ClippedShape], bar: Rect) -> f32 {
    let floor = label(shapes, "-60").0.center().y;
    let top = label(shapes, "-20").0.center().y - (floor - label(shapes, "-20").0.center().y) / 2.0;
    assert!(floor - top > 60.0, "too little vertical space for the dB scale");
    -60.0 * (bar.top() - top) / (floor - top)
}

#[test]
fn v1223_multiband_canvas_leaves_the_existing_controls_legible() {
    let mut rig = Rig::new("v1223-multiband-layout");
    let shapes = rig.open();
    let names = [LEVEL, GR, "Low", "Mid", "High", "20 Hz", "20k", "-20", "-60"];
    // Use the actual painted colors against the script bed and both surrounding panels.
    let dark = egui::Visuals::dark();
    let light = egui::Visuals::light();
    let legends: Vec<_> = names.into_iter().map(|name| {
        let (r, color) = label(&shapes, name);
        for bg in [crate::kit::KIT_BG, dark.panel_fill, dark.window_fill, light.panel_fill, light.window_fill] {
            let ratio = crate::kit::contrast_ratio(color, bg);
            assert!(ratio >= 3.0, "{name}: {ratio:.2}:1 against {bg:?}");
        }
        r
    }).collect();
    for (i, r) in legends.iter().enumerate() {
        assert!(legends[..i].iter().all(|prior| !r.intersects(*prior)), "overlapping canvas labels: {}", names[i]);
    }
    let save = label(&shapes, "Save").0;
    let first = label(&shapes, "low/mid Hz").0;
    for caption in legends {
        assert!(save.bottom() < caption.top() && caption.bottom() < first.top());
    }
    for name in ["mid/high Hz", "low thr dB", "ratio"] { label(&shapes, name); }
    // With the shared sidechain header, the mode picker joins the last
    // parameter below the fold. Both must remain reachable by scrolling.
    let p = first.center();
    for _ in 0..5 {
        frame(&mut rig.app, &rig.ctx, vec![egui::Event::PointerMoved(p), egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            phase: egui::TouchPhase::Move,
            delta: egui::vec2(0.0, -110.0),
            modifiers: egui::Modifiers::NONE,
        }]);
    }
    let scrolled = rig.paint();
    label(&scrolled, "compress");
    label(&scrolled, "ext sc");
}

#[test]
fn v1223_multiband_live_tones_light_their_own_band() {
    let mut rig = Rig::new("v1223-multiband-audio");
    rig.open();
    rig.inst.set_param(10, 5.0);
    // The existing thresholds use exp2(dB * 0.05): at -30 the
    // detector crosses 0.354, safely between our two signal amplitudes.
    for k in 2..=4 { rig.inst.set_param(k, -30.0); }
    rig.feed(800.0, 0.15, 0.0, 8, None);
    assert!(bars(&rig.paint(), GR).is_empty(), "a below-threshold tone must not show reduction");
    for (active, hz) in [40.0, 800.0, 12_000.0].into_iter().enumerate() {
        rig.feed(hz, 0.7, 0.0, 8, None);
        let shapes = rig.paint();
        let live = bars(&shapes, LEVEL);
        let dominant = live.iter().max_by(|a, b| a.height().total_cmp(&b.height())).expect("live input bar");
        let band_x = label(&shapes, BANDS[active]).0.center().x;
        assert!((dominant.center().x - band_x).abs() < 8.0, "{hz} Hz did not light its own band");
        let db = input_db(&shapes, *dominant);
        // At exactly a quarter of the sample rate the four sampled phases
        // of the high-band waveform can miss its continuous-time peak.
        let expected = [-3.15, -3.15, -4.77][active];
        assert!((db - expected).abs() < 0.65, "{hz} Hz absolute peak: {db:.2} dBFS, expected {expected:.2}");
        let reduction = bars(&shapes, GR);
        assert_eq!(reduction.len(), 1, "only the hot band should show attenuation at {hz} Hz");
        assert!((reduction[0].center().x - band_x).abs() < 8.0);
    }
    rig.feed(0.0, 0.0, 0.0, 8, None);
    let silent = rig.paint();
    assert!(bars(&silent, LEVEL).is_empty());
    assert!(bars(&silent, GR).is_empty());
}

#[test]
fn v1223_multiband_plot_tracks_the_existing_crossover_slider() {
    let mut rig = Rig::new("v1223-multiband-crossover");
    let before = rig.open();
    let old = rig.inst.param(0);
    let old_low = label(&before, "Low").0.center().x;
    let old_mid = label(&before, "Mid").0.center().x;
    let old_high = label(&before, "High").0.center().x;
    rig.drag_crossover();
    let after = rig.paint();
    let current = rig.inst.param(0);
    assert!(current > old * 2.0, "slider did not move far enough: {old} -> {current}");
    // Each caption is centered between the current log-frequency boundaries.
    let dx = (label(&after, "20k").0.right() - label(&after, "20 Hz").0.left())
        * (current / old).ln() / (1000.0f32.ln() * 2.0);
    for (name, start, shift) in [("Low", old_low, dx), ("Mid", old_mid, dx), ("High", old_high, 0.0)] {
        let actual = label(&after, name).0.center().x - start;
        assert!((actual - shift).abs() < 1.5, "{name}: expected {shift:.2}px shift, got {actual:.2}px");
    }
}

#[test]
fn v1223_multiband_key_reduction_before_mix_and_empty_reopen() {
    let mut rig = Rig::new("v1223-multiband-lifecycle");
    let twin = rig.inst.spawn_fresh(rig.inst.editor_desc()).unwrap();
    // With no selected key, silence cannot cause reduction.
    rig.feed(800.0, 0.5, 1.0, 8, Some(&twin));
    let first = rig.open();
    assert!(bars(&first, LEVEL).is_empty() && bars(&first, GR).is_empty());
    rig.inst.set_param(11, 0.0); // dry output despite gain computer activity
    rig.inst.set_param(14, 0.0);
    rig.feed(0.0, 0.0, 1.0, 48, Some(&twin));
    assert!(bars(&rig.paint(), GR).is_empty(), "unselected key must not reduce gain");
    rig.inst.set_param(14, 1.0);
    rig.feed(0.0, 0.0, 1.0, 8, Some(&twin));
    let keyed = rig.paint();
    assert!(bars(&keyed, LEVEL).is_empty(), "key is not band audio");
    let gr = bars(&keyed, GR);
    assert_eq!(gr.len(), 3, "the same external key feeds all band detectors");
    let span = label(&keyed, "-60").0.center().y - label(&keyed, "-20").0.center().y;
    for (r, want) in gr.iter().zip([3.61, 4.01, 4.42]) {
        let db = 40.0 * r.height() / span;
        assert!((db - want).abs() < 0.35, "expected {want:.2} dB of actual keyed attenuation, got {db:.2}");
    }
    rig.app.fx_editors.clear();
    rig.feed(800.0, 0.5, 1.0, 8, Some(&twin));
    let reopened = rig.open();
    assert!(bars(&reopened, LEVEL).is_empty() && bars(&reopened, GR).is_empty());
    rig.feed(800.0, 0.5, 1.0, 1, Some(&twin));
    let once = rig.paint();
    assert!(!bars(&once, LEVEL).is_empty());
    assert_eq!(bars(&once, GR).len(), 3);
}
