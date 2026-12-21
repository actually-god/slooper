use super::tests::{headless_app, test_time};
use super::*;

fn check_marker_drag(edge: f32, limit: f32) {
    let mut app = headless_app("v1163-stretch-range");
    let ctx = egui::Context::default();
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    app.sample_rate = 48_000;
    let path = app.record_dir().join("stretch-range.wav");
    let key = path.to_string_lossy().into_owned();
    let ai = app.assets.len();
    let original = Arc::from(vec![0.25; 4_800]);
    app.assets.push(Asset::audio(ai as u32, "stretch-range".into(), path, Arc::clone(&original), false));
    app.sample_edit_win = Some(key.clone());
    app.sample_edits.insert(key.clone(), SampleEdit { preserve_pitch: false, ..Default::default() });

    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(780.0, 480.0));
    let frame = |app: &mut App, events| {
        let mut out = ctx.run_ui(egui::RawInput {
            screen_rect: Some(screen),
            time: Some(test_time()),
            events,
            ..Default::default()
        }, |ui| app.ui_root(ui));
        out.textures_delta.clear();
        out
    };
    for _ in 0..4 {
        frame(&mut app, vec![]);
    }
    let output = frame(&mut app, vec![]);
    let strip = app.se_geom.expect("sample editor paints").strip;
    let from = output.shapes.iter().find_map(|cs| match &cs.shape {
        egui::Shape::Circle(c) if c.fill == COL_SE_WAVE && strip.contains(c.center)
            && cs.clip_rect.contains(c.center) => Some(c.center),
        _ => None,
    }).expect("visible edited-end marker at unity");
    let to = egui::pos2(edge, from.y);
    assert!(screen.contains(from) && screen.contains(to));
    assert_eq!(app.sample_edits[&key].stretch, 1.0);
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let moved = egui::Event::PointerMoved;
    frame(&mut app, vec![moved(from)]);
    frame(&mut app, vec![button(from, true)]);
    frame(&mut app, vec![moved(from.lerp(to, 0.5))]);
    let mid = app.sample_edits[&key].stretch;
    assert!(1.0_f32.min(limit) < mid && mid < 1.0_f32.max(limit), "intermediate edit: {mid}");
    frame(&mut app, vec![moved(to)]);
    assert_eq!(app.sample_edits[&key].stretch, limit, "drag from {from:?} to {to:?}");
    frame(&mut app, vec![moved(from + egui::vec2(0.0, 12.0))]);
    assert_eq!(app.sample_edits[&key].stretch, 1.0, "same x as acquisition restores unity");
    // The release, not an earlier held frame, delivers the final x.
    frame(&mut app, vec![button(to, false)]);
    assert_eq!(app.sample_edits[&key].stretch, limit, "release commits the exact ratio");
    frame(&mut app, vec![]);
    assert_eq!(app.assets[ai].data.len(), (original.len() as f32 * limit) as usize);
}

#[test]
fn v1163_stretch_marker_reaches_full_range_in_minimum_viewport() {
    check_marker_drag(779.0, 4.0);
    check_marker_drag(1.0, 0.25);
}
