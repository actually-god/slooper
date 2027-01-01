//! v3560 (card t_d4b3883e): only a deliberate title-bar drag moves or docks a
//! window. Clicks, jitter, resizing and controls that cover a title bar don't.
//! Driven through the app's own key handling and paint, as in the app.
use super::tests::{galley_at, headless_app, moved, test_time};
use super::*;
use egui::{pos2, vec2, Pos2, Rect};

const HOME: [f32; 4] = [420.0, 240.0, 520.0, 360.0];

fn button(pos: Pos2, button: egui::PointerButton, pressed: bool) -> egui::Event {
    egui::Event::PointerButton { pos, button, pressed, modifiers: egui::Modifiers::NONE }
}
fn press(pos: Pos2, pressed: bool) -> egui::Event {
    button(pos, egui::PointerButton::Primary, pressed)
}

// 70 frames is well past the quarter second that arms a carry, and past egui's
// own click time.
fn step(app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>) {
    let raw = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 853.0))),
        time: Some(test_time()),
        events,
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| {
        app.handle_shortcuts(ui.ctx());
        app.ui_root(ui);
    });
    out.textures_delta.clear();
}

fn settle(app: &mut App, ctx: &egui::Context) {
    for _ in 0..4 {
        step(app, ctx, vec![]);
    }
}

/// The mixer floats in the middle (or sits on `edge`); the rack is docked left.
fn rig(tag: &str, edge: Option<i16>) -> (App, egui::Context) {
    let mut app = headless_app(tag);
    app.drain_events();
    app.show_rack = true;
    app.show_mixer = false;
    app.show_binds = false;
    app.show_midi = false;
    app.show_master = false;
    app.side_wins.dock = [[1, 0, 0], [0, 2, 1], [0, 2, 0], [0, 1, 0]];
    if let Some(e) = edge {
        app.side_wins.dock[3] = [1, e, 0];
    }
    let ctx = egui::Context::default();
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    settle(&mut app, &ctx);
    app.side_wins.mixer = HOME;
    app.show_mixer = true;
    settle(&mut app, &ctx);
    (app, ctx)
}

/// Press on `from`, hold for `hold` frames, drag to `to` and let go.
fn drag(app: &mut App, ctx: &egui::Context, from: Pos2, to: Pos2, hold: usize) {
    step(app, ctx, vec![moved(from)]);
    step(app, ctx, vec![press(from, true)]);
    for _ in 0..hold {
        step(app, ctx, vec![]);
    }
    for k in 1..=8 {
        step(app, ctx, vec![moved(from.lerp(to, k as f32 / 8.0))]);
    }
    step(app, ctx, vec![press(to, false)]);
    // Long enough that the next press is not a double click.
    for _ in 0..40 {
        step(app, ctx, vec![]);
    }
}

fn assert_rect(app: &App, idx: usize, want: [f32; 4], what: &str) {
    let r = win_rect(app, idx);
    assert!((0..4).all(|k| (r[k] - want[k]).abs() < 1.0), "{what}: {want:?} -> {r:?}");
}

fn grip(app: &App, idx: usize) -> Pos2 {
    let r = win_rect(app, idx);
    pos2(r[0] + 120.0, r[1] + 12.0)
}

/// The mixer, and the drum machine: the other floating painter.
fn both_painters(tag: &str) -> Vec<(App, egui::Context, usize)> {
    let (app, ctx) = rig(tag, None);
    let mixer = (app, ctx, 3);
    let (mut app, ctx) = rig(tag, None);
    app.show_mixer = false;
    app.show_drums = true;
    settle(&mut app, &ctx);
    let idx = 4 + app.dyn_wins.iter().position(|w| w.kind == DynKind::Drums).expect("drum machine");
    vec![mixer, (app, ctx, idx)]
}

#[test]
fn v3560_click_and_jitter_leave_a_floating_window_alone() {
    for (mut app, ctx, idx) in both_painters("v3560jitter") {
        let before = win_rect(&app, idx);
        let from = grip(&app, idx);
        for (hold, by) in [(0, vec2(0.0, 0.0)), (0, vec2(4.0, 3.0)), (20, vec2(-4.0, 3.0)), (70, vec2(4.0, -3.0))] {
            drag(&mut app, &ctx, from, from + by, hold);
            assert_rect(&app, idx, before, &format!("window {idx}, hold {hold}, jitter {by:?}"));
            assert!(!is_docked(&app, idx), "window {idx} docked");
        }
        // Repeated jitter while held must not creep.
        step(&mut app, &ctx, vec![moved(from)]);
        step(&mut app, &ctx, vec![press(from, true)]);
        for k in 0..70 {
            step(&mut app, &ctx, vec![moved(from + vec2((k % 2) as f32 * 4.0, 0.0))]);
        }
        assert_rect(&app, idx, before, &format!("window {idx} while held"));
    }
}

#[test]
fn v3560_a_deliberate_title_drag_still_moves_the_window() {
    for hold in [0, 70] {
        for (mut app, ctx, idx) in both_painters("v3560move") {
            let b = win_rect(&app, idx);
            let from = grip(&app, idx);
            let by = vec2(70.0, 55.0);
            drag(&mut app, &ctx, from, from + by, hold);
            assert_rect(&app, idx, [b[0] + by.x, b[1] + by.y, b[2], b[3]], &format!("window {idx}, hold {hold}"));
        }
    }
}

/// Dock membership: a click, jitter, the header's buttons and the body keep
/// it. A header drag past the slop, dropped on a target, changes it.
#[test]
fn v3560_only_a_deliberate_header_drag_changes_dock_membership() {
    let (mut app, ctx) = rig("v3560docked", None);
    let r = app.dock_rects[0];
    let from = pos2(r[0] + 60.0, r[1] + 12.0);
    let right_edge = pos2(1428.0, 500.0);
    let was = app.side_wins.dock;
    for (hold, by) in [(0, vec2(0.0, 0.0)), (0, vec2(4.0, 3.0)), (70, vec2(4.0, -3.0))] {
        drag(&mut app, &ctx, from, from + by, hold);
        assert_eq!(app.side_wins.dock, was, "hold {hold}, jitter {by:?}");
    }
    let (_, buttons) = *app.head_btn_rects.iter().find(|(m, _)| *m == 0).expect("header buttons");
    let mut x = buttons.min.x + 3.0;
    while x < buttons.max.x {
        drag(&mut app, &ctx, pos2(x, buttons.center().y), right_edge, 0);
        assert_eq!(app.side_wins.dock, was, "a drag from the header button at {x}");
        assert!(app.show_rack, "the button at {x} closed the window");
        x += 8.0;
    }
    drag(&mut app, &ctx, pos2(r[0] + r[2] * 0.5, r[1] + r[3] - 40.0), right_edge, 0);
    assert_eq!(app.side_wins.dock, was, "a drag in the body");

    // The slop is the shared one: inside it nothing is carried.
    step(&mut app, &ctx, vec![moved(from)]);
    step(&mut app, &ctx, vec![press(from, true)]);
    step(&mut app, &ctx, vec![moved(from + vec2(DOCK_CARRY_ARM_PX - 1.0, 0.0))]);
    assert!(app.free_drag.is_none(), "carried inside the slop");
    step(&mut app, &ctx, vec![moved(from + vec2(DOCK_CARRY_ARM_PX + 2.0, 0.0))]);
    assert!(app.free_drag.is_some(), "not carried past the slop");
    step(&mut app, &ctx, vec![moved(right_edge)]);
    step(&mut app, &ctx, vec![press(right_edge, false)]);
    settle(&mut app, &ctx);
    assert!(is_docked(&app, 0) && dock_edge(&app, 0) == 1, "the rack moved to the right edge");
}

/// The title bar's own buttons: a drag that starts on one moves nothing.
#[test]
fn v3560_dragging_from_a_title_bar_button_moves_nothing() {
    let r = HOME;
    let chip = win_link_chip_rect(&r).center();
    let collapse = pos2(r[0] + 14.0, r[1] + 17.0);
    let close = pos2(r[0] + r[2] - 16.0, r[1] + 17.0);
    let dock = win_dock_btn_rect(&r).center();
    for (name, at) in [("link", chip), ("dock", dock), ("collapse", collapse), ("close", close)] {
        let (mut app, ctx) = rig("v3560btn", None);
        let was = app.side_wins.dock;
        drag(&mut app, &ctx, at, at + vec2(-90.0, 130.0), 0);
        assert!(app.show_mixer, "{name}: the window closed");
        assert_rect(&app, 3, HOME, name);
        assert_eq!(app.side_wins.dock, was, "{name}: dock membership changed");
    }
    // A click on the dock button still docks.
    let (mut app, ctx) = rig("v3560btn", None);
    drag(&mut app, &ctx, dock, dock + vec2(2.0, 1.0), 0);
    assert!(is_docked(&app, 3), "a click on the dock button");
}

/// Resizing from an edge that runs along the title bar is not a carry, even
/// when it ends on a dock strip.
#[test]
fn v3560_resizing_from_the_title_edge_never_docks() {
    let r = HOME;
    for (name, from, to) in [
        ("left", pos2(r[0] + 1.0, r[1] + 18.0), pos2(20.0, r[1] + 18.0)),
        ("top", pos2(r[0] + 250.0, r[1] + 1.0), pos2(r[0] + 250.0, 20.0)),
        ("corner", pos2(r[0] + 5.0, r[1] + 5.0), pos2(20.0, 120.0)),
    ] {
        let (mut app, ctx) = rig("v3560size", None);
        step(&mut app, &ctx, vec![moved(from)]);
        step(&mut app, &ctx, vec![press(from, true)]);
        for k in 1..=8 {
            step(&mut app, &ctx, vec![moved(from.lerp(to, k as f32 / 8.0))]);
        }
        assert!(app.free_drag.is_none(), "{name}: a resize started a carry");
        step(&mut app, &ctx, vec![press(to, false)]);
        settle(&mut app, &ctx);
        assert!(!is_docked(&app, 3), "{name}: the resize docked the window");
        let now = win_rect(&app, 3);
        assert!(now[2] > r[2] + 100.0 || now[3] > r[3] + 100.0, "{name}: it still resizes: {now:?}");
    }
}

/// A menu that hangs over a title bar keeps its own presses.
#[test]
fn v3560_a_menu_over_a_title_bar_keeps_the_gesture() {
    for docked in [false, true] {
        let (mut app, ctx) = rig("v3560menu", docked.then_some(1));
        let r = app.dock_rects[0];
        let at = pos2(r[0] + 60.0, r[1] + 12.0);
        if !docked {
            app.side_wins.mixer = [at.x - 30.0, at.y + 30.0, HOME[2], HOME[3]];
            app.request_float_rect(3, app.side_wins.mixer);
            settle(&mut app, &ctx);
        }
        step(&mut app, &ctx, vec![moved(at)]);
        step(&mut app, &ctx, vec![button(at, egui::PointerButton::Secondary, true)]);
        step(&mut app, &ctx, vec![button(at, egui::PointerButton::Secondary, false)]);
        settle(&mut app, &ctx);
        assert!(galley_at(&mut app, &ctx, "dock to the bottom edge").is_some(), "the rack's menu is open");
        // The menu's left margin, level with the mixer's title bar and clear of
        // its resize edge.
        let head = if docked { app.dock_rects[3] } else { win_rect(&app, 3) };
        let menu = (0..40)
            .map(|k| pos2(at.x + 2.0, head[1] + 10.0 + k as f32))
            .find(|p| {
                p.y < head[1] + WIN_HEAD_H
                    && ctx.layer_id_at(*p).is_some_and(|l| l.order == egui::Order::Foreground)
            })
            .expect("the menu hangs over the mixer's title bar");
        let (rect, dock) = (win_rect(&app, 3), app.side_wins.dock);
        drag(&mut app, &ctx, menu, pos2(700.0, 840.0), 70);
        assert_eq!(app.side_wins.dock, dock, "docked {docked}: the window under the menu moved dock");
        assert_rect(&app, 3, rect, "the window under the menu");
    }
}

/// A floating window over a docked tab strip owns the presses on it.
#[test]
fn v3560_a_window_over_a_tab_keeps_its_presses() {
    let (mut app, ctx) = rig("v3560cover", Some(0));
    assert_eq!(tab_group(&app, 0), vec![0, 3], "one tab group");
    let (tab, q) = *app.tab_rects.last().expect("tabs");
    let at = pos2(q[0] + q[2] * 0.5, q[1] + q[3] * 0.5);
    app.show_midi = true;
    app.side_wins.monitor = [at.x - 150.0, at.y - 150.0, 400.0, 300.0];
    app.request_float_rect(2, app.side_wins.monitor);
    settle(&mut app, &ctx);
    assert!(ctx.layer_id_at(at).is_some_and(|l| l.order == egui::Order::Middle), "covered");
    let dock = app.side_wins.dock;
    drag(&mut app, &ctx, at, pos2(1428.0, 500.0), 0);
    assert_eq!(app.side_wins.dock, dock, "dragging over tab {tab} moved it");
    step(&mut app, &ctx, vec![moved(at)]);
    for _ in 0..2 {
        step(&mut app, &ctx, vec![press(at, true)]);
        step(&mut app, &ctx, vec![press(at, false)]);
    }
    settle(&mut app, &ctx);
    assert_eq!(app.side_wins.dock, dock, "double-clicking over tab {tab} floated it");
}

/// On a touch screen egui would drag a window by its body too.
#[test]
fn v3560_a_touch_drag_on_the_body_moves_nothing() {
    let (mut app, ctx) = rig("v3560touch", None);
    step(&mut app, &ctx, vec![egui::Event::Touch {
        device_id: egui::TouchDeviceId(1),
        id: egui::TouchId(1),
        phase: egui::TouchPhase::Cancel,
        pos: Pos2::ZERO,
        force: None,
    }]);
    settle(&mut app, &ctx);
    let body = pos2(HOME[0] + HOME[2] - 40.0, HOME[1] + HOME[3] - 40.0);
    drag(&mut app, &ctx, body, body + vec2(-90.0, -60.0), 0);
    assert_rect(&app, 3, HOME, "a body drag");
}
