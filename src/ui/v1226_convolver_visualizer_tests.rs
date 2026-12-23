//! Exercise the bundled convolver's real inline canvas, parameters and DSP.
use super::tests::{frame, headless_app, test_time};
use super::*;
use egui::epaint::{ClippedShape, ColorMode};
use egui::{Color32, Pos2, Rect, Shape};

const SR: u32 = 48_000;
const BUCKET: usize = SR as usize / 50;

struct Rig {
    app: App,
    ctx: egui::Context,
    inst: std::sync::Arc<fx::Instance>,
    closed_twin: std::sync::Arc<fx::Instance>,
}

impl Rig {
    fn new(tag: &str, reported_rate: u32) -> Self {
        let mut app = headless_app(tag);
        let dir = std::env::temp_dir().join(format!("sp-uity-{tag}")).join("impulses");
        std::fs::create_dir_all(&dir).unwrap();
        let wav = |name, sr, samples: &[f32]| {
            crate::audio_io::export(&dir.join(name), sr, samples, crate::audio_io::ExportFormat::Wav).unwrap();
        };
        wav("a-delta.wav", SR, &[0.5]);
        // 200 ms at the file rate, starting 50 ms into the IR. Use an
        // opposite-sign, quieter reflection so the shape is not a ramp.
        let mut delayed = [0.0; 4800];
        delayed[1200] = 0.5;
        delayed[3000] = -0.125;
        wav("b-delayed.wav", SR / 2, &delayed);

        let prior = std::env::var_os("SLOOPER_IMPULSES_DIR");
        std::env::set_var("SLOOPER_IMPULSES_DIR", dir);
        app.backend.engine.set_sample_rate(SR);
        app.sample_rate = reported_rate;
        app.add_fx_script(0, "convolver");
        let inst = app.mcp05_fx_live(0, 0);
        let closed_twin = inst.as_ref().and_then(|inst| inst.spawn_fresh(inst.editor_desc()));
        match prior {
            Some(value) => std::env::set_var("SLOOPER_IMPULSES_DIR", value),
            None => std::env::remove_var("SLOOPER_IMPULSES_DIR"),
        }
        let inst = inst.expect("live bundled convolver");
        let closed_twin = closed_twin.expect("matching convolver with editor closed");
        let ctx = egui::Context::default();
        ctx.global_style_mut(|s| s.animation_time = 0.0);
        Self { app, ctx, inst, closed_twin }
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

    fn drag_ir_to_last_index(&mut self) {
        crate::fxgui::KIT_PROBE.lock().unwrap().borrow_mut().clear();
        self.paint();
        let row = crate::fxgui::KIT_PROBE.lock().unwrap().borrow().iter()
            .find(|(name, _)| name == "ir (index)").expect("unchanged IR slider").1;
        let start = Pos2::new(row.left() + 32.0, row.center().y);
        let end = Pos2::new(row.left() + 176.0, row.center().y);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos, pressed, button: egui::PointerButton::Primary, modifiers: egui::Modifiers::NONE,
        };
        frame(&mut self.app, &self.ctx, vec![egui::Event::PointerMoved(start)]);
        frame(&mut self.app, &self.ctx, vec![button(start, true)]);
        frame(&mut self.app, &self.ctx, vec![egui::Event::PointerMoved(end)]);
        frame(&mut self.app, &self.ctx, vec![button(end, false)]);
        assert_eq!(self.inst.param(0), 7.0, "IR slider must retain its full index range");
    }
}

const HALL: &str = "Built-in hall - IR peak (dBFS)";
const LOADED: &str = "IR 2 - peak (dBFS)";
const WET: &str = "Wet level (peak dBFS)";

fn label(shapes: &[ClippedShape], name: &str) -> (Rect, Color32) {
    shapes.iter().rev().find_map(|s| {
        let Shape::Text(t) = &s.shape else { return None };
        let rect = t.galley.rect.translate(t.pos.to_vec2());
        (t.galley.text() == name && s.clip_rect.contains_rect(rect))
            .then(|| (rect, t.galley.job.sections[0].format.color))
    }).unwrap_or_else(|| panic!("missing or clipped caption {name:?}"))
}

fn trace(shapes: &[ClippedShape], name: &str) -> Option<Vec<Pos2>> {
    let (caption, color) = label(shapes, name);
    shapes.iter().find_map(|s| match &s.shape {
        Shape::Path(path) if s.clip_rect.contains(caption.center()) && path.stroke.color == ColorMode::Solid(color) => {
            assert!(path.points.iter().all(|pos| s.clip_rect.contains(*pos)), "clipped {name} trace");
            Some(path.points.clone())
        }
        _ => None,
    })
}

#[test]
fn v1226_convolver_plots_the_selected_ir_at_default_size() {
    // Without a backend rate, convolver builds its IR at 48 kHz. The
    // time axis must still use that effective rate, not the host zero.
    let mut rig = Rig::new("v1226-convolver-shape", 0);
    let shapes = rig.open();
    let hall = trace(&shapes, HALL).expect("built-in hall envelope");
    let floor = label(&shapes, "-80").0.center().y;
    assert!(hall.iter().any(|p| p.y < floor - 20.0), "hall must have a raised early envelope");
    assert!(hall.last().unwrap().y > floor - 1.0, "hall must decay to the displayed floor");
    assert!(label(&shapes, "Save").0.bottom() < label(&shapes, HALL).0.top());
    assert!(label(&shapes, "Now").0.bottom() < label(&shapes, "ir (index)").0.top());
    for name in ["mix", "gain", "damp Hz"] { label(&shapes, name); }
    let dark = egui::Visuals::dark();
    let light = egui::Visuals::light();
    for name in [HALL, WET, "0 ms", "1150 ms", "-80", "-60", "3 s ago", "Now"] {
        let color = label(&shapes, name).1;
        for bg in [crate::kit::KIT_BG, dark.panel_fill, dark.window_fill, light.panel_fill, light.window_fill] {
            let ratio = crate::kit::contrast_ratio(color, bg);
            assert!(ratio >= 3.0, "{name} contrast {ratio:.2}:1 against {bg:?}");
        }
    }

    // No audio processing between frames. Index 7 must display IR 2, the
    // same fallback the DSP uses when only two external files are loaded.
    rig.drag_ir_to_last_index();
    let changed = rig.paint();
    label(&changed, "200 ms");
    let delayed = trace(&changed, LOADED).expect("loaded IR envelope");
    let floor = label(&changed, "-80").0.center().y;
    let first_peak = delayed.iter().find(|p| p.y < floor - 10.0).expect("IR has an onset");
    let x0 = delayed.first().unwrap().x;
    let x1 = delayed.last().unwrap().x;
    let onset = (first_peak.x - x0) / (x1 - x0);
    assert!((0.23..0.27).contains(&onset), "50 ms of leading silence in a 200 ms IR: {onset}");
    let second_peak = delayed.iter().any(|p| p.y < floor - 10.0 && (0.61..0.64).contains(&((p.x - x0) / (x1 - x0))));
    assert!(second_peak, "the quiet reflection at 125 ms must be visible");
}

// Process one bucket at a time; the GUI reports its peak of the audible
// wet contribution, not the dry input or total output at reduced mix.
fn feed(inst: &fx::Instance, twin: &fx::Instance, input: impl Fn(usize) -> f32) -> f32 {
    let mut params = [0.0; fx::MAX_PARAMS];
    inst.read_params(&mut params);
    let mut peak = 0.0f32;
    for i in 0..BUCKET {
        let x = input(i);
        let out = unsafe { inst.call_sample(x, &params) };
        let control = unsafe { twin.call_sample(x, &params) };
        assert_eq!(out.to_bits(), control.to_bits(), "visualizer changed the audio at sample {i}");
        peak = peak.max(out.abs());
    }
    20.0 * peak.log10()
}

fn wet_db(shapes: &[ClippedShape], y: f32) -> f32 {
    // The two panels share the same top label; the last is the wet axis.
    let top = label(shapes, "0").0.center().y;
    let floor = label(shapes, "-60").0.center().y;
    assert!(floor - top > 50.0, "wet plot is too short at default size");
    -60.0 * (y - top) / (floor - top)
}

#[test]
fn v1226_convolver_wet_history_excludes_dry_and_resets_on_close() {
    let mut rig = Rig::new("v1226-convolver-wet", SR);
    for (k, v) in [(0, 1.0), (1, 1.0), (2, 1.0), (3, 20_000.0)] { rig.inst.set_param(k, v); }
    let twin = rig.closed_twin.clone();
    // Finish slider smoothing before measuring. Capture should start empty.
    for _ in 0..10 { feed(&rig.inst, &twin, |_| 0.0); }
    assert!(trace(&rig.open(), WET).is_none(), "closed audio must not pre-fill wet history");
    feed(&rig.inst, &twin, |i| if i == 0 { 0.5 } else { 0.0 });
    let peak_db = feed(&rig.inst, &twin, |_| 0.0);
    assert!((-8.0..-6.0).contains(&peak_db), "full-wet delta peak was {peak_db:.2} dBFS");
    let wet = rig.paint();
    let points = trace(&wet, WET).expect("wet audio history");
    assert_eq!(points.len(), 2, "20 ms per bucket, independent of frames");
    assert!(wet_db(&wet, points[0].y) < -59.0, "convolution latency must precede the wet peak");
    assert!((wet_db(&wet, points[1].y) - peak_db).abs() < 0.55);
    assert_eq!(trace(&rig.paint(), WET).unwrap(), points, "repainting must not scroll time");

    rig.app.fx_editor = None;
    rig.inst.set_param(1, 0.0);
    for _ in 0..40 { feed(&rig.inst, &twin, |_| 0.0); }
    assert!(trace(&rig.open(), WET).is_none(), "stale or closed history survived reopening");
    let dry_db = feed(&rig.inst, &twin, |i| if i == 0 { 0.5 } else { 0.0 });
    feed(&rig.inst, &twin, |_| 0.0);
    assert!((dry_db + 6.0206).abs() < 0.01, "control must still send audible dry signal");
    let dry = rig.paint();
    let points = trace(&dry, WET).expect("wet floor with dry mix");
    assert!(points.iter().all(|p| wet_db(&dry, p.y) < -59.0), "dry signal leaked into wet history");
}
