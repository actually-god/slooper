use super::tests::{frame, headless_app};

#[test]
fn v1190_plain_wheel_scrolls_overflowing_timeline() {
    let mut app = headless_app("v1190wheel");
    app.n_tracks = 12;
    app.show_rack = false;
    app.show_binds = false;
    app.show_midi = false;
    app.show_mixer = false;
    app.show_master = false;
    let ctx = egui::Context::default();
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    let pointer = app.grid_vis.center();
    assert!(app.lane_rects.last().unwrap().1.max.y > app.grid_vis.max.y + 100.0);
    frame(&mut app, &ctx, vec![egui::Event::PointerMoved(pointer)]);
    let before = app.vscroll;
    frame(&mut app, &ctx, vec![]);
    assert_eq!(app.vscroll, before, "idle control before wheel");
    frame(&mut app, &ctx, vec![egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -120.0),
        phase: egui::TouchPhase::Move,
        modifiers: egui::Modifiers::NONE,
    }]);
    for _ in 0..4 {
        frame(&mut app, &ctx, vec![]);
    }
    eprintln!("v1190 timeline offset: {before:.1} -> {:.1} pt", app.vscroll);
    assert!(app.vscroll > before + 1.0, "plain wheel: {before} -> {}", app.vscroll);
}
