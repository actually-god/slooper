//! Drive the stock custom Wave Shaper editor and its real sample callback.
use super::tests::{frame, headless_app, test_time};
use super::*;
use egui::epaint::{ClippedShape, ColorMode};
use egui::{Color32, Event, Pos2, Rect, Shape};

const SR: u32 = 48_000;
const WINDOW: usize = SR as usize / 50;
const INPUT_MARK: &str = "Input peak on curve";
const OUTPUT_MARK: &str = "Output at input peak (after mix, trim, DC)";

struct Rig {
    app: App,
    ctx: egui::Context,
    inst: Arc<fx::Instance>,
    closed: Arc<fx::Instance>,
}

impl Rig {
    fn new(tag: &str) -> Self {
        let mut app = headless_app(tag);
        app.backend.engine.set_sample_rate(SR);
        app.sample_rate = SR;
        app.add_fx_script(0, "waveshaper");
        let inst = app.mcp05_fx_live(0, 0).expect("bundled Wave Shaper");
        assert_eq!(inst.sample_rate(), f64::from(SR));
        let closed = inst.spawn_fresh(inst.editor_desc()).expect("closed comparison instance");
        let ctx = egui::Context::default();
        ctx.global_style_mut(|style| style.animation_time = 0.0);
        // Isolate the memoryless transfer for absolute level checks.
        inst.set_param(12, 0.0);
        Self { app, ctx, inst, closed }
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

    fn drag(&mut self, start: Pos2, end: Pos2) {
        let button = |pos, pressed| Event::PointerButton {
            pos, pressed, button: egui::PointerButton::Primary, modifiers: egui::Modifiers::NONE,
        };
        for event in [Event::PointerMoved(start), button(start, true), Event::PointerMoved(end), button(end, false)] {
            frame(&mut self.app, &self.ctx, vec![event]);
        }
    }

    fn feed(&self, n: usize, input: impl Fn(usize) -> f32) -> f32 {
        let mut params = [0.0; fx::MAX_PARAMS];
        self.inst.read_params(&mut params);
        let mut power = 0.0;
        for i in 0..n {
            let x = input(i);
            let y = unsafe { self.inst.call_sample(x, &params) };
            let twin = unsafe { self.closed.call_sample(x, &params) };
            assert_eq!(y.to_bits(), twin.to_bits(), "capture changed sample {i}");
            power += f64::from(y).powi(2);
        }
        (10.0 * (power / n as f64).log10()) as f32
    }
}

fn caption(shapes: &[ClippedShape], text: &str, prefix: bool) -> (Rect, Color32) {
    shapes.iter().rev().find_map(|s| {
        let Shape::Text(t) = &s.shape else { return None };
        let rect = t.galley.rect.translate(t.pos.to_vec2());
        ((if prefix { t.galley.text().starts_with(text) } else { t.galley.text() == text })
            && s.clip_rect.contains_rect(rect)).then(|| (rect, t.galley.job.sections[0].format.color))
    }).unwrap_or_else(|| panic!("missing/clipped default Wave Shaper caption {text:?}"))
}

fn diamond(shapes: &[ClippedShape]) -> Option<Pos2> {
    let (_, ink) = caption(shapes, INPUT_MARK, false);
    shapes.iter().find_map(|s| match &s.shape {
        Shape::Path(p) if p.closed && p.points.len() == 4 && p.stroke.color == ColorMode::Solid(ink)
            && Rect::from_points(&p.points).height() > 12.0 => {
            let rect = Rect::from_points(&p.points);
            assert!(s.clip_rect.contains_rect(rect));
            Some(rect.center())
        }
        _ => None,
    })
}

fn measured_output(shapes: &[ClippedShape]) -> Pos2 {
    let (_, ink) = caption(shapes, OUTPUT_MARK, false);
    shapes.iter().find_map(|s| match &s.shape {
        Shape::Rect(r) if r.stroke.color == ink && r.fill == Color32::TRANSPARENT => {
            assert!(s.clip_rect.contains_rect(r.rect));
            Some(r.rect.center())
        }
        _ => None,
    }).expect("measured output marker")
}

fn curve(shapes: &[ClippedShape]) -> Rect {
    shapes.iter().find_map(|s| match &s.shape {
        Shape::Path(p) if !p.closed && p.points.len() >= 11 && p.stroke.width == 2.0 => {
            // The fixed first/last knots are the opposite corners of the plot.
            Some(Rect::from_two_pos(p.points[0], *p.points.last().unwrap()))
        }
        _ => None,
    }).expect("existing draggable curve")
}

fn point(rect: Rect, x: f32, y: f32) -> Pos2 {
    Pos2::new(rect.left() + (1.0 + x) * 0.5 * rect.width(), rect.top() + (1.0 - y) * 0.5 * rect.height())
}

fn near(got: Pos2, want: Pos2) {
    assert!(got.distance(want) <= 1.25, "expected {want:?}, got {got:?}");
}

#[test]
fn v1246_waveshaper_peak_moves_with_audio_drive_and_the_dragged_curve() {
    let mut rig = Rig::new("v1246-waveshaper-live");
    assert!(diamond(&rig.open()).is_none(), "wait for one real audio window");
    // Signed peak, not the final sample or the absolute value at +x.
    rig.feed(WINDOW, |i| if i == 19 { -0.15 } else { 0.05 });
    let scene = rig.paint();
    let rect = curve(&scene);
    near(diamond(&scene).unwrap(), point(rect, -0.6, -0.6));
    near(measured_output(&scene), point(rect, -0.6, -0.15));

    let level = rig.feed(WINDOW, |_| 0.1);
    assert!((level + 20.0).abs() < 0.01, "measured output = {level:.3} dBFS");
    let scene = rig.paint();
    let rect = curve(&scene);
    near(diamond(&scene).unwrap(), point(rect, 0.4, 0.4));

    // Real curve gesture while audio is stopped; the same input is remapped
    // through the current knot values, but the measured output is unchanged.
    rig.drag(point(rect, 0.4, 0.4), point(rect, 0.4, -0.45));
    assert!((rig.inst.param(6) + 0.45).abs() < 0.02, "knot must still be draggable");
    let scene = rig.paint();
    let rect = curve(&scene);
    near(diamond(&scene).unwrap(), point(rect, 0.4, -0.45));
    near(measured_output(&scene), point(rect, 0.4, 0.1));

    // The drive dial sits 30 points above the top of its painted caption.
    let drive = caption(&scene, "drive ", true).0;
    let start = Pos2::new(drive.center().x, drive.top() - 30.0);
    rig.drag(start, start + egui::vec2(0.0, -45.0));
    let drive = rig.inst.param(9);
    assert!(drive > 4.5, "existing Drive control did not move: {drive}");
    let x = (0.1 * drive).min(1.0);
    let scene = rig.paint();
    near(measured_output(&scene), point(curve(&scene), x, 0.1));
    near(diamond(&scene).unwrap(), diamond(&rig.paint()).unwrap());
}

#[test]
fn v1246_waveshaper_markers_reset_and_show_measured_output_independently() {
    let mut rig = Rig::new("v1246-waveshaper-reset");
    rig.feed(WINDOW * 2, |_| 0.5);
    assert!(diamond(&rig.open()).is_none(), "closed audio must not pre-fill the editor");
    rig.feed(WINDOW - 1, |_| 0.5);
    assert!(diamond(&rig.paint()).is_none(), "partial window must not be published");
    rig.feed(1, |_| 0.0);
    let scene = rig.paint();
    near(diamond(&scene).unwrap(), point(curve(&scene), 1.0, 1.0));
    rig.app.fx_editors.clear();
    rig.feed(WINDOW + 1, |_| 0.8);
    assert!(diamond(&rig.open()).is_none(), "reopen must not reuse old audio");

    rig.inst.set_param(11, 0.0);
    assert_eq!(rig.feed(WINDOW, |_| 0.2), f32::NEG_INFINITY, "zero trim must mute output");
    let scene = rig.paint();
    let rect = curve(&scene);
    near(diamond(&scene).unwrap(), point(rect, 0.8, 0.8));
    near(measured_output(&scene), point(rect, 0.8, 0.0));
}

#[test]
fn v1246_waveshaper_marks_are_legible_in_the_default_window() {
    let mut rig = Rig::new("v1246-waveshaper-contrast");
    rig.open();
    rig.feed(WINDOW, |_| 0.125);
    let scene = rig.paint();
    let rect = curve(&scene);
    let canvas = scene.iter().find_map(|s| match &s.shape {
        Shape::Rect(r) if r.rect.contains_rect(rect) && (r.rect.width() - rect.width() - 36.0).abs() < 0.1 => Some(r.fill),
        _ => None,
    }).expect("custom canvas background");
    let dark = egui::Visuals::dark();
    let light = egui::Visuals::light();
    let first_knob = caption(&scene, "drive ", true).0;
    let mut prev = rect.left();
    for legend in [INPUT_MARK, OUTPUT_MARK] {
        let (bounds, ink) = caption(&scene, legend, false);
        assert!(bounds.left() >= prev && bounds.right() <= rect.right());
        assert!(bounds.top() > rect.bottom() && bounds.bottom() < first_knob.top() - 52.0,
            "legend must fit between curve and controls: {bounds:?}, {first_knob:?}");
        prev = bounds.right();
        for bg in [canvas, dark.panel_fill, dark.window_fill, light.panel_fill, light.window_fill] {
            let contrast = crate::kit::contrast_ratio(ink, bg);
            assert!(contrast >= 3.0, "{legend}: {contrast:.2}:1 against {bg:?}");
        }
    }
    assert!(diamond(&scene).is_some());
    measured_output(&scene);
    for name in ["Save", "dc-removal", "Linear", "Tube", "Fuzz", "Hard", "3-Step", "Fold"] {
        caption(&scene, name, false);
    }
    for name in ["mix ", "out "] { caption(&scene, name, true); }
}
