//! Real bundled Gater instance and native editor (no mock canvas or audio clock).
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
    fn new() -> Self {
        let mut app = headless_app("v1221-gater-viz");
        app.backend.engine.set_sample_rate(SR as u32);
        app.sample_rate = SR as u32;
        app.add_fx_script(0, "gater");
        let inst = app.mcp05_fx_live(0, 0).expect("bundled Gater instance");
        for (k, v) in [(0, 5.0), (1, 2.0), (2, 0.25), (3, 0.1), (7, 0.0)] {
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

    fn drag_width(&mut self) {
        crate::fxgui::KIT_PROBE.lock().unwrap().borrow_mut().clear();
        self.paint();
        let row = crate::fxgui::KIT_PROBE.lock().unwrap().borrow().iter()
            .find(|(label, _)| label == "width/decay").expect("native width slider").1;
        let start = Pos2::new(row.left() + 45.0, row.center().y);
        let end = Pos2::new(row.left() + 140.0, row.center().y);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos, pressed, button: egui::PointerButton::Primary, modifiers: egui::Modifiers::NONE,
        };
        frame(&mut self.app, &self.ctx, vec![egui::Event::PointerMoved(start)]);
        frame(&mut self.app, &self.ctx, vec![button(start, true)]);
        frame(&mut self.app, &self.ctx, vec![egui::Event::PointerMoved(end)]);
        frame(&mut self.app, &self.ctx, vec![button(end, false)]);
        assert!(self.inst.param(2) > 0.5, "width slider must widen pulse, got {}", self.inst.param(2));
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

fn cursor(shapes: &[ClippedShape]) -> Option<f32> {
    let (legend, color) = label(shapes, "Playhead")?;
    let trace = trace(shapes, "L")?;
    let left = trace.first()?.x;
    let right = trace.last()?.x;
    shapes.iter().find_map(|s| match s.shape {
        Shape::LineSegment { points, stroke } if stroke.color == color && s.clip_rect.contains(legend.center())
            && points.iter().all(|p| s.clip_rect.contains(*p)) && points[0].x == points[1].x => {
                Some((points[0].x - left) / (right - left))
            }
        _ => None,
    })
}

fn feed(inst: &fx::Instance, twin: Option<&fx::Instance>, magnitude: f32, frames: usize) -> f32 {
    let mut params = [0.0; fx::MAX_PARAMS];
    inst.read_params(&mut params);
    let mut power = 0.0f64;
    for i in 0..frames {
        let r = if i % 24 < 12 { magnitude } else { -magnitude };
        let l = r * 0.25; // The output meter must see the louder R rail.
        let y = unsafe { inst.call_sample_st(l, r, &params, 0.0) };
        if let Some(twin) = twin {
            let b = unsafe { twin.call_sample_st(l, r, &params, 0.0) };
            assert_eq!((y.0.to_bits(), y.1.to_bits()), (b.0.to_bits(), b.1.to_bits()), "audio differs at sample {i}");
        }
        power += f64::from(y.1).powi(2);
    }
    (10.0 * (power / frames as f64).log10()) as f32
}

#[test]
fn v1221_gater_shape_is_legible_and_follows_the_native_width_slider() {
    let mut rig = Rig::new();
    let shapes = rig.open();
    for name in ["Gate target", "L", "R", "Playhead", "Output peak (dBFS)", "-60", "Now"] {
        let (_, color) = label(&shapes, name).unwrap_or_else(|| panic!("missing or clipped canvas label: {name}"));
        let dark = egui::Visuals::dark();
        let light = egui::Visuals::light();
        for bg in [crate::kit::KIT_BG, dark.panel_fill, dark.window_fill, light.panel_fill, light.window_fill] {
            assert!(crate::kit::contrast_ratio(color, bg) >= 3.0, "unreadable {name} against {bg:?}");
        }
    }
    let label_rect = |name| label(&shapes, name).unwrap_or_else(|| panic!("missing {name}")).0;
    assert!(label_rect("Save").bottom() < label_rect("Gate target").top());
    assert!(label_rect("Now").bottom() < label_rect("rate").top());
    for name in ["pulse", "free", "width/decay", "smooth ms", "phase", "mix", "out"] { label_rect(name); }

    // Find the first falling edge from actual path points, not a renderer constant.
    let width = |shapes: &[ClippedShape]| {
        let p = trace(shapes, "L").expect("left gate-target path");
        let start = p.first().unwrap();
        let end = p.last().unwrap();
        assert!(end.y > start.y + 25.0, "gate shape compressed at default size");
        let edge = p.iter().find(|q| q.y > (start.y + end.y) * 0.5).unwrap();
        (edge.x - start.x) / (end.x - start.x)
    };
    assert!((width(&shapes) - 0.25).abs() < 0.03);
    rig.drag_width();
    assert!((width(&rig.paint()) - rig.inst.param(2)).abs() < 0.03);
    rig.inst.set_param(7, 1.0);
    let spread = rig.paint();
    assert_ne!(trace(&spread, "L").unwrap(), trace(&spread, "R").unwrap(), "spread must displace the R lane");
}

#[test]
fn v1221_gater_playhead_tracks_audio_and_transport_not_gui_time() {
    let mut rig = Rig::new();
    feed(&rig.inst, None, 0.5, BUCKET);
    assert!(cursor(&rig.open()).is_none(), "closed-window audio is not displayed");
    feed(&rig.inst, None, 0.5, 2 * BUCKET);
    let moving = cursor(&rig.paint()).expect("live playhead after audio");
    assert!((moving - 0.30).abs() < 0.03, "free cycle must include time with the editor closed: {moving}");
    assert_eq!(cursor(&rig.paint()), Some(moving), "painting alone cannot drive the clock");

    rig.inst.set_param(8, 1.0);
    rig.inst.set_param(0, 1.0);
    rig.inst.set_param(4, 0.125);
    // 120 bpm => 6000 samples = 0.25 beats; stopped means no self-advance.
    rig.inst.push_sync(&fx::SyncInfoV1::block(6000, false, 120.0, 4.0, SR as f64));
    feed(&rig.inst, None, 0.1, 3 * BUCKET);
    let held = cursor(&rig.paint()).expect("song playhead");
    assert!((held - 0.375).abs() < 0.02, "stopped phase must be seek anchor + offset: {held}");
    rig.inst.push_sync(&fx::SyncInfoV1::block(18000, true, 120.0, 4.0, SR as f64));
    feed(&rig.inst, None, 0.1, 2 * BUCKET);
    let playing = cursor(&rig.paint()).expect("playing song mode");
    assert!((playing - 0.955).abs() < 0.025, "song playhead must self-advance after seek: {playing}");
}

#[test]
fn v1221_gater_output_meters_post_gate_audio_without_changing_it() {
    let mut rig = Rig::new();
    let twin = rig.inst.spawn_fresh(rig.inst.editor_desc()).unwrap();
    rig.inst.set_param(6, 0.5);
    feed(&rig.inst, Some(&twin), 0.5, 2 * BUCKET);
    let idle = rig.open();
    assert!(trace(&idle, "Output peak (dBFS)").is_none());
    let y_db = |shapes: &[ClippedShape]| {
        let floor = label(shapes, "-60").unwrap().0.center().y;
        let zero = label(shapes, "0").unwrap().0.center().y;
        let y = trace(shapes, "Output peak (dBFS)").expect("completed output bucket").last().unwrap().y;
        -60.0 * (y - zero) / (floor - zero)
    };
    let db = feed(&rig.inst, Some(&twin), 0.5, BUCKET / 2);
    assert!((db + 12.04).abs() < 0.1, "open pulse output was {db} dBFS");
    assert!(trace(&rig.paint(), "Output peak (dBFS)").is_none(), "partial bucket must stay unpublished");
    feed(&rig.inst, Some(&twin), 0.5, BUCKET / 2);
    assert!((y_db(&rig.paint()) + 12.04).abs() < 0.5, "meter must read post-gain R output");
    feed(&rig.inst, Some(&twin), 0.0, BUCKET);
    assert!(y_db(&rig.paint()) < -59.5, "silent input must reach the meter floor");

    rig.app.fx_editors.clear(); // Runs the real script destroy callback.
    feed(&rig.inst, Some(&twin), 0.9, 3 * BUCKET);
    let fresh = rig.open();
    assert!(trace(&fresh, "Output peak (dBFS)").is_none(), "reopen must clear old and closed audio");
    assert!(cursor(&fresh).is_none(), "reopen must also clear the stale phase");
}
