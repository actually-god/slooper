//! Drive the actual bundled Spread stereo callback and custom editor.
use super::tests::{frame, headless_app, test_time};
use super::*;
use egui::epaint::{ClippedShape, ColorMode};
use egui::{Color32, Pos2, Rect, Shape};

const SR: usize = 48_000;
const WINDOW: usize = SR / 50;
const TITLE: &str = "Output stereo field";

struct Rig {
    app: App,
    ctx: egui::Context,
    inst: std::sync::Arc<fx::Instance>,
    closed: std::sync::Arc<fx::Instance>,
}

impl Rig {
    fn new(tag: &str) -> Self {
        let mut app = headless_app(tag);
        app.backend.engine.set_sample_rate(SR as u32);
        app.sample_rate = SR as u32;
        app.add_fx_script(0, "spread");
        let inst = app.mcp05_fx_live(0, 0).expect("stock Spread");
        let closed = inst.spawn_fresh(inst.editor_desc()).expect("closed twin");
        let ctx = egui::Context::default();
        ctx.global_style_mut(|s| s.animation_time = 0.0);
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

    fn drag_mix_to_dry(&mut self) {
        crate::fxgui::KIT_PROBE.lock().unwrap().borrow_mut().clear();
        self.paint();
        let row = crate::fxgui::KIT_PROBE.lock().unwrap().borrow().iter()
            .find(|(name, _)| name == "mix").expect("existing Mix slider").1;
        let start = Pos2::new(row.left() + 83.0, row.center().y);
        let end = Pos2::new(row.left() - 2.0, row.center().y);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos, pressed, button: egui::PointerButton::Primary, modifiers: egui::Modifiers::NONE,
        };
        frame(&mut self.app, &self.ctx, vec![egui::Event::PointerMoved(start)]);
        frame(&mut self.app, &self.ctx, vec![button(start, true)]);
        frame(&mut self.app, &self.ctx, vec![egui::Event::PointerMoved(end)]);
        frame(&mut self.app, &self.ctx, vec![button(end, false)]);
        assert_eq!(self.inst.param(5), 0.0, "Mix drag must reach dry");
    }

    fn play(&self, n: usize, right_sign: f32) -> Vec<[f32; 2]> {
        let mut params = [0.0; fx::MAX_PARAMS];
        self.inst.read_params(&mut params);
        (0..n).map(|i| {
            // 700 Hz: whole cycles over 20 ms, not aligned with capture decimation.
            let l = 0.5 * (i as f32 * std::f32::consts::TAU * 700.0 / SR as f32).sin();
            let r = l * right_sign;
            let (yl, yr) = unsafe { self.inst.call_sample_st(l, r, &params, 0.0) };
            let (cl, cr) = unsafe { self.closed.call_sample_st(l, r, &params, 0.0) };
            assert_eq!([yl.to_bits(), yr.to_bits()], [cl.to_bits(), cr.to_bits()], "frame {i}");
            [(yl - yr) * 0.5, (yl + yr) * 0.5]
        }).collect()
    }
}

fn label(shapes: &[ClippedShape], name: &str) -> (Rect, Color32) {
    shapes.iter().rev().find_map(|s| {
        let Shape::Text(t) = &s.shape else { return None };
        let r = t.galley.rect.translate(t.pos.to_vec2());
        (t.galley.text() == name && s.clip_rect.contains_rect(r))
            .then(|| (r, t.galley.job.sections[0].format.color))
    }).unwrap_or_else(|| panic!("missing or clipped label: {name}"))
}

fn trace(shapes: &[ClippedShape]) -> Option<Vec<Pos2>> {
    let (title, tone) = label(shapes, TITLE);
    shapes.iter().find_map(|s| match &s.shape {
        Shape::Path(p) if s.clip_rect.contains(title.center()) && p.stroke.color == ColorMode::Solid(tone) => {
            assert!(p.points.iter().all(|pt| s.clip_rect.contains(*pt)), "clipped scope trace");
            Some(p.points.clone())
        }
        _ => None,
    })
}

fn peak_db(samples: &[[f32; 2]], axis: usize) -> f32 {
    20.0 * samples.iter().map(|p| p[axis].abs()).fold(0.0, f32::max).log10()
}

fn span(points: &[Pos2], axis: fn(&Pos2) -> f32) -> f32 {
    let (lo, hi) = points.iter().map(axis).fold((f32::INFINITY, f32::NEG_INFINITY),
        |(lo, hi), p| (lo.min(p), hi.max(p)));
    hi - lo
}

#[test]
fn v1247_spread_field_tracks_the_audio_and_the_existing_mix_slider() {
    let mut rig = Rig::new("v1247-spread-live");
    rig.open();
    // Opposite-polarity dry input with opposite rails must not disappear
    // through a mono sum. The trace lies horizontally (Side only).
    rig.inst.set_param(5, 0.0);
    let anti = rig.play(WINDOW, -1.0);
    assert!((peak_db(&anti, 0) + 6.02).abs() < 0.1);
    assert!(peak_db(&anti, 1) < -90.0);
    let anti_field = trace(&rig.paint()).expect("live Side-only input");
    assert!(span(&anti_field, |p| p.x) > 18.0);
    assert!(span(&anti_field, |p| p.y) < 0.01);

    // A mono tone grows horizontal spread when wet, but dry restores the
    // vertical Mid line. Compare the actual output's absolute peak dBFS.
    rig.inst.set_param(5, 1.0);
    rig.inst.set_param(0, 0.6); // Keep the Side extrema within the scope's +/-1 display.
    let wet = rig.play(WINDOW * 4, 1.0);
    let wet = &wet[wet.len() - WINDOW..];
    let side_db = peak_db(wet, 0);
    assert!((-10.0..0.0).contains(&side_db) && (peak_db(wet, 1) + 6.02).abs() < 0.1);
    let wet_field = trace(&rig.paint()).expect("live wet field");
    let expected_x = 40.0 * 10.0_f32.powf(side_db / 20.0);
    let measured_x = span(&wet_field, |p| p.x);
    assert!((measured_x - expected_x).abs() < 1.0, "Side span {measured_x} vs {expected_x} from output");
    assert!((span(&wet_field, |p| p.y) - 20.0).abs() < 1.0);

    rig.drag_mix_to_dry();
    let dry = rig.play(WINDOW, 1.0);
    assert!(peak_db(&dry, 0) < -90.0);
    let dry_field = trace(&rig.paint()).expect("live dry field");
    assert!(span(&dry_field, |p| p.x) < 0.01, "dry mono has no Side coordinate");
    assert!((span(&dry_field, |p| p.y) - 20.0).abs() < 1.0);
}

#[test]
fn v1247_spread_field_and_existing_controls_are_readable_at_default_size() {
    let mut rig = Rig::new("v1247-spread-layout");
    assert!(!rig.open().is_empty());
    assert!(rig.app.fx_editors.last().unwrap().is_custom());
    rig.play(WINDOW, 1.0);
    let shapes = rig.paint();
    let (title, _) = label(&shapes, TITLE);
    let dark = egui::Visuals::dark();
    let light = egui::Visuals::light();
    let canvas = shapes.iter().rev().find_map(|s| match &s.shape {
        Shape::Rect(r) if r.fill.is_opaque() && r.rect.contains_rect(title)
            && s.clip_rect.contains_rect(title) => Some(r.fill),
        _ => None,
    }).expect("painted Spread canvas");
    assert!(label(&shapes, "Save").0.bottom() < title.top());
    for name in ["width", "haas ms", "side lp", "rotate hz", "flip R", "mix", "gain"] {
        assert!(label(&shapes, name).0.top() > title.bottom(), "overlapped slider {name}");
    }
    for name in [TITLE, "Mid (L+R)", "Side (L-R)"] {
        let (rect, tone) = label(&shapes, name);
        for bg in [canvas, dark.panel_fill, dark.window_fill, light.panel_fill, light.window_fill] {
            assert!(crate::kit::contrast_ratio(tone, bg) >= 3.0, "{name} contrast against {bg:?}");
        }
        assert!(trace(&shapes).unwrap().iter().all(|p| !rect.contains(*p)), "trace overlaps {name}");
    }
}

#[test]
fn v1247_spread_field_reopens_empty_until_a_new_complete_audio_window() {
    let mut rig = Rig::new("v1247-spread-session");
    rig.play(WINDOW * 2, 1.0);
    assert!(trace(&rig.open()).is_none(), "no pre-open samples");
    rig.play(WINDOW - 1, 1.0);
    assert!(trace(&rig.paint()).is_none(), "no partial window");
    rig.play(1, 1.0);
    let field = trace(&rig.paint()).expect("completed window");
    assert_eq!(trace(&rig.paint()).unwrap(), field, "paint alone cannot move the scope");
    rig.play(WINDOW - 1, 1.0);
    rig.app.fx_editors.clear(); // Drop the real custom GUI; audio instance stays live.
    rig.play(WINDOW * 2, -1.0);
    assert!(trace(&rig.open()).is_none(), "no old-session samples");
    rig.play(WINDOW - 1, -1.0);
    assert!(trace(&rig.paint()).is_none(), "incomplete prior session cannot carry over");
    rig.play(1, -1.0);
    assert!(trace(&rig.paint()).is_some());
}
