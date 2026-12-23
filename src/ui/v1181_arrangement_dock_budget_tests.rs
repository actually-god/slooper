use super::tests::{headless_app, test_time};
use super::*;

const MINIMUM: [f32; 2] = [780.0, 480.0];
const DEFAULT: [f32; 2] = [1080.0, 640.0];

fn frame_at(app: &mut App, ctx: &egui::Context, size: [f32; 2], events: Vec<egui::Event>) -> egui::FullOutput {
    ctx.run_ui(egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size.into())),
        time: Some(test_time()),
        events,
        ..Default::default()
    }, |ui| app.ui_root(ui))
}

fn tick(app: &mut App, ctx: &egui::Context, size: [f32; 2], events: Vec<egui::Event>) {
    frame_at(app, ctx, size, events).textures_delta.clear();
}

fn button(pos: egui::Pos2, button: egui::PointerButton, pressed: bool) -> egui::Event {
    egui::Event::PointerButton { pos, button, pressed, modifiers: egui::Modifiers::NONE }
}

fn click(app: &mut App, ctx: &egui::Context, size: [f32; 2], at: egui::Pos2, which: egui::PointerButton) {
    tick(app, ctx, size, vec![egui::Event::PointerMoved(at)]);
    tick(app, ctx, size, vec![button(at, which, true)]);
    tick(app, ctx, size, vec![button(at, which, false)]);
}

#[test]
fn v1181_minimum_window_keeps_arrangement_usable() {
    let mut app = headless_app("v1181-minimum");
    let ctx = egui::Context::default();
    for _ in 0..3 {
        tick(&mut app, &ctx, MINIMUM, vec![]);
    }
    let mut out = frame_at(&mut app, &ctx, MINIMUM, vec![]);
    out.textures_delta.clear();
    let toolbar = out.shapes.iter().find_map(|s| {
        let egui::Shape::Text(text) = &s.shape else { return None };
        if text.galley.text() != "Automation" || text.galley.elided {
            return None;
        }
        let bounds = text.galley.rect.translate(text.pos.to_vec2());
        s.clip_rect.contains_rect(bounds).then_some(bounds.center())
    });
    let grid = app.grid_vis;
    let left_edge = app.dock_rects[0][0] + app.dock_rects[0][2];
    let right_edge = app.dock_rects[3][0];
    assert!(right_edge - left_edge >= 152.0 && grid.width() >= 128.0 && grid.height() >= 40.0,
        "stock docks must leave a usable timeline, got {grid:?}; docks={:?}", &app.dock_rects[..5]);
    let toolbar = toolbar.expect("the arrangement toolbar is visible, not clipped");
    assert!(toolbar.x >= grid.left() && toolbar.x <= grid.right() && toolbar.y < grid.top());
    let master = (4..win_count(&app)).find(|&i| win_title(&app, i) == "MASTER OUT").expect("stock master dock");
    for i in [0, 1, 2, 3, master] {
        let [_, _, w, h] = app.dock_rects[i];
        assert!(win_visible(&app, i) && is_docked(&app, i) && w >= 32.0 && h >= 32.0,
            "each stock dock stays open and laid out: {} = {:?}", win_title(&app, i), app.dock_rects[i]);
    }
    click(&mut app, &ctx, MINIMUM, toolbar, egui::PointerButton::Secondary);
    assert!(egui::Popup::is_id_open(&ctx, egui::Id::new("main_toolbar_tool_picker")), "the visible toolbar opens its picker by right-click");
    click(&mut app, &ctx, MINIMUM, egui::pos2(grid.left() - 30.0, grid.top()), egui::PointerButton::Primary);
    let first_lane = app.lane_rects.iter().find(|(lane, _)| *lane == (0, 0)).unwrap().1.intersect(app.grid_vis);
    assert!(first_lane.is_positive(), "first timeline lane actually intersects the visible grid");
    click(&mut app, &ctx, MINIMUM, first_lane.center(), egui::PointerButton::Secondary);
    assert!(matches!(app.grid_menu_anchor, Some(((0, 0), _))), "the visible lane accepts a grid click");
}

#[test]
fn v1181_default_window_keeps_dock_divider_and_recovers_after_squeeze() {
    let mut app = headless_app("v1181-default");
    let ctx = egui::Context::default();
    for _ in 0..3 {
        tick(&mut app, &ctx, DEFAULT, vec![]);
    }
    let [left, y, w, _] = app.dock_rects[0];
    let [mixer_x, _, mixer_w, _] = app.dock_rects[3];
    assert!((w - 323.0).abs() <= 3.0 && (mixer_x - 537.0).abs() <= 3.0 && (mixer_w - 527.0).abs() <= 3.0,
        "stock viewport should keep its stock rack/mixer band: rack {w}, mixer {mixer_x}+{mixer_w}");
    let from = egui::pos2(left + w + 8.0, y + 60.0);
    let to = from - egui::vec2(40.0, 0.0);
    tick(&mut app, &ctx, DEFAULT, vec![egui::Event::PointerMoved(from)]);
    tick(&mut app, &ctx, DEFAULT, vec![button(from, egui::PointerButton::Primary, true)]);
    tick(&mut app, &ctx, DEFAULT, vec![egui::Event::PointerMoved(to)]);
    tick(&mut app, &ctx, DEFAULT, vec![button(to, egui::PointerButton::Primary, false)]);
    tick(&mut app, &ctx, DEFAULT, vec![]);
    let resized = app.dock_rects[0][2];
    assert!((resized - (w - 40.0)).abs() <= 4.0, "stock divider still resizes: {w} -> {resized}");

    tick(&mut app, &ctx, MINIMUM, vec![]);
    tick(&mut app, &ctx, MINIMUM, vec![]);
    assert!(app.grid_vis.width() >= 128.0, "a live squeeze also leaves the arrangement usable");
    tick(&mut app, &ctx, DEFAULT, vec![]);
    tick(&mut app, &ctx, DEFAULT, vec![]);
    assert!((app.dock_rects[0][2] - resized).abs() <= 2.0 && (app.dock_rects[3][2] - mixer_w).abs() <= 2.0,
        "temporary squeeze must not forget either normal side thickness: resized rack {resized}, mixer {mixer_w}, now {:?} and {:?}",
        app.dock_rects[0], app.dock_rects[3]);
}
