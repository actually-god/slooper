use super::tests::{frame, headless_app, test_time};
use super::*;

// Inspect the strip while the input state is still held, not after a
// press-to-release helper has already flushed the render.
fn stretch_strip(app: &mut App, ctx: &egui::Context) -> (SeGeom, Vec<String>, egui::Pos2) {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    let geom = app.se_geom.expect("sample editor canvas painted");
    let mut texts = Vec::new();
    let mut grip = None;
    for cs in &out.shapes {
        match &cs.shape {
            egui::epaint::Shape::Text(t) => {
                let rect = t.galley.rect.translate(t.pos.to_vec2());
                if geom.strip.contains_rect(rect) && cs.clip_rect.contains_rect(rect) {
                    texts.push(t.galley.text().to_owned());
                }
            }
            egui::epaint::Shape::Circle(c) if c.radius == 4.5 && geom.strip.contains(c.center) => {
                grip = Some(c.center);
            }
            _ => {}
        }
    }
    let _ = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
    out.textures_delta.clear();
    (geom, texts, grip.expect("painted stretch grip"))
}

#[test]
fn v1162_stretch_ratio_is_pending_until_the_canvas_drag_releases() {
    let mut app = headless_app("v1162-stretch-pending");
    let ctx = egui::Context::default();
    app.sample_rate = 48_000;
    let path = crate::paths::data_dir().join("v1162.wav");
    let key = path.to_string_lossy().into_owned();
    let original: Arc<[f32]> = (0..96_000).map(|i| (i as f32 * 0.1).sin() * 0.4).collect();
    let ai = app.assets.len();
    app.assets.push(Asset::audio(ai as u32, "v1162".into(), path, original.clone(), false));
    app.sample_edit_win = Some(key.clone());
    for _ in 0..4 {
        frame(&mut app, &ctx, vec![]);
    }
    let (_, idle, from) = stretch_strip(&mut app, &ctx);
    assert!(idle.iter().any(|t| t.starts_with("edited 2.00 s")), "idle strip: {idle:?}");
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(&mut app, &ctx, vec![egui::Event::PointerMoved(from)]);
    frame(&mut app, &ctx, vec![button(from, true)]);
    let (_, pressed, _) = stretch_strip(&mut app, &ctx);
    assert!(pressed.iter().all(|t| !t.contains("on release")), "an unmoved press is not pending: {pressed:?}");
    // From unity, x0.69 is this fraction of the log travel to x0.25.
    let fraction = 0.69_f32.ln() / 0.25_f32.ln();
    let to = egui::pos2(egui::lerp(from.x..=(ctx.viewport_rect().left() + 1.0), fraction), from.y);
    frame(&mut app, &ctx, vec![egui::Event::PointerMoved(to)]);
    let (_, held, held_grip) = stretch_strip(&mut app, &ctx);
    let ratio = app.sample_edits[&key].stretch;
    assert!((ratio - 0.69).abs() < 0.005, "drag did not reach the target ratio: {ratio}");
    assert!(Arc::ptr_eq(&original, &app.assets[ai].data), "holding must not render");
    assert_eq!(held_grip, from, "the marker still describes the committed output");
    let cue = format!("\u{d7}{ratio:.2} (on release)");
    assert!(held.iter().any(|t| t.starts_with("edited 2.00 s") && t.contains(&cue)),
        "held strip must distinguish the rendered duration and pending ratio: {held:?}");

    frame(&mut app, &ctx, vec![button(to, false)]);
    assert!(app.se_defer.is_none(), "release consumed the deferred render");
    let new_len = app.assets[ai].data.len();
    assert!(new_len < original.len(), "release commits a shorter buffer");
    let duration = format!("edited {:.2} s", new_len as f64 / f64::from(app.sample_rate));
    assert_ne!(duration, "edited 2.00 s");
    let (_, released, released_grip) = stretch_strip(&mut app, &ctx);
    assert!(released_grip.x < from.x, "the marker now reflects the shorter buffer");
    assert!(released.iter().any(|t| t.starts_with(&duration)), "released strip: {released:?}");
    assert!(released.iter().all(|t| !t.contains("on release")), "stale pending feedback: {released:?}");
}
