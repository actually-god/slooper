//! v3510 (card t_35010d18): a carried window docks only when it is released on
//! a target that is on screen. Coming near an edge, crossing it or letting go
//! beside it leaves the window alone, and Escape puts it back.
//! Driven through the app's own key handling and paint, as in the app.
use super::tests::{headless_app, moved, test_time};
use super::*;
use egui::{pos2, vec2, Pos2, Rect};

const SCREEN: egui::Vec2 = vec2(1440.0, 853.0);
const HOME: [f32; 4] = [420.0, 240.0, 520.0, 360.0];
/// Per edge: a point on its target, and one near the edge but off the target.
const ON: [Pos2; 4] = [pos2(12.0, 500.0), pos2(1428.0, 500.0), pos2(700.0, 840.0), pos2(700.0, 12.0)];
const NEAR: [Pos2; 4] = [pos2(90.0, 500.0), pos2(1350.0, 500.0), pos2(700.0, 770.0), pos2(700.0, 80.0)];
const MIDDLE: Pos2 = pos2(700.0, 420.0);

fn press(pos: Pos2, pressed: bool) -> egui::Event {
    let (button, modifiers) = (egui::PointerButton::Primary, egui::Modifiers::NONE);
    egui::Event::PointerButton { pos, button, pressed, modifiers }
}

fn esc_key(pressed: bool) -> egui::Event {
    egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed, repeat: false, modifiers: Default::default() }
}

/// One frame. Returns the accent frames painted on the dock layer, as
/// `(rect, is the landing preview)`: the preview has the thicker outline.
fn step(app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>) -> Vec<(Rect, bool)> {
    let raw = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, SCREEN)),
        time: Some(test_time()),
        events,
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| {
        app.handle_shortcuts(ui.ctx());
        app.ui_root(ui);
    });
    out.textures_delta.clear();
    let fill = crate::kit::ACCENT.linear_multiply(0.22);
    out.shapes
        .iter()
        .enumerate()
        .filter_map(|(k, s)| {
            let egui::Shape::Rect(r) = &s.shape else { return None };
            if r.stroke.color != crate::kit::ACCENT {
                return None;
            }
            // Every dock overlay is a wash with its outline right behind it.
            let egui::Shape::Rect(w) = &out.shapes[k.checked_sub(1)?].shape else { return None };
            (w.fill == fill && w.rect == r.rect).then_some((r.rect, r.stroke.width > 1.0))
        })
        .collect()
}

fn settle(app: &mut App, ctx: &egui::Context) {
    for _ in 0..4 {
        step(app, ctx, vec![]);
    }
}

/// The mixer floats in the middle; the rack is docked left.
fn rig(tag: &str) -> (App, egui::Context) {
    let mut app = headless_app(tag);
    app.drain_events();
    app.show_rack = true;
    app.show_mixer = false;
    app.show_binds = false;
    app.show_midi = false;
    app.show_master = false;
    app.side_wins.dock = [[1, 0, 0], [0, 2, 1], [0, 2, 0], [0, 1, 0]];
    let ctx = egui::Context::default();
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    settle(&mut app, &ctx);
    app.side_wins.mixer = HOME;
    app.show_mixer = true;
    settle(&mut app, &ctx);
    (app, ctx)
}

fn title(app: &App) -> Pos2 {
    let r = win_rect(app, 3);
    pos2(r[0] + 120.0, r[1] + 12.0)
}

/// Press on `from` and move to each point in turn, still holding.
fn carry(app: &mut App, ctx: &egui::Context, from: Pos2, path: &[Pos2]) -> Vec<(Rect, bool)> {
    step(app, ctx, vec![moved(from)]);
    step(app, ctx, vec![press(from, true)]);
    let (mut at, mut seen) = (from, vec![]);
    for &to in path {
        for k in 1..=6 {
            seen = step(app, ctx, vec![moved(at.lerp(to, k as f32 / 6.0))]);
        }
        at = to;
    }
    assert!(app.free_drag.is_some(), "the window is being carried");
    seen
}

fn release(app: &mut App, ctx: &egui::Context, at: Pos2) {
    step(app, ctx, vec![press(at, false)]);
    settle(app, ctx);
    assert!(app.free_drag.is_none(), "the carry ended");
}

fn escape(app: &mut App, ctx: &egui::Context) -> Vec<(Rect, bool)> {
    step(app, ctx, vec![esc_key(true)]);
    step(app, ctx, vec![esc_key(false)])
}

fn at_home(app: &App, what: &str) {
    let r = win_rect(app, 3);
    assert!((r[0] - HOME[0]).abs() < 1.0 && (r[1] - HOME[1]).abs() < 1.0, "{what}: the window is at {r:?}");
}

#[test]
fn v3510_near_an_edge_or_across_it_does_not_dock() {
    for edge in 0..4 {
        let (mut app, ctx) = rig("v3510near");
        // Released near the edge: the target shows, the window was not on it.
        let from = title(&app);
        let seen = carry(&mut app, &ctx, from, &[NEAR[edge]]);
        assert_eq!(seen.len(), 1, "edge {edge}: one target shows: {seen:?}");
        assert!(!seen[0].1 && seen[0].0.contains(ON[edge]), "edge {edge}: the edge's target: {seen:?}");
        assert!(!seen[0].0.contains(NEAR[edge]), "edge {edge}: the pointer is beside it: {seen:?}");
        release(&mut app, &ctx, NEAR[edge]);
        assert!(!is_docked(&app, 3), "edge {edge}: docked from beside the target");

        // Over the target, out of the window and back to the middle.
        let out = NEAR[edge] + (ON[edge] - NEAR[edge]) * 2.0;
        let from = title(&app);
        let seen = carry(&mut app, &ctx, from, &[MIDDLE, ON[edge], out, ON[edge], MIDDLE]);
        assert!(seen.is_empty(), "edge {edge}: nothing shows in the middle: {seen:?}");
        release(&mut app, &ctx, MIDDLE);
        assert!(!is_docked(&app, 3), "edge {edge}: docked by crossing the edge");

        // Let go outside the window.
        let from = title(&app);
        carry(&mut app, &ctx, from, &[MIDDLE, out]);
        release(&mut app, &ctx, out);
        assert!(!is_docked(&app, 3), "edge {edge}: docked from outside the window");
    }
}

#[test]
fn v3510_release_on_the_target_docks_once() {
    for edge in 0..4 {
        let (mut app, ctx) = rig("v3510on");
        let from = title(&app);
        let seen = carry(&mut app, &ctx, from, &[MIDDLE, ON[edge]]);
        assert_eq!(seen.len(), 1, "edge {edge}: only the landing preview: {seen:?}");
        assert!(seen[0].1, "edge {edge}: the landing preview shows: {seen:?}");
        assert!(!is_docked(&app, 3), "edge {edge}: nothing docks before the release");
        release(&mut app, &ctx, ON[edge]);
        assert!(is_docked(&app, 3) && dock_edge(&app, 3) == edge as i16, "edge {edge}: docked there");
        let after = app.side_wins.dock;
        // Later moves and a click elsewhere change nothing.
        for e in [ON[(edge + 1) % 4], MIDDLE] {
            assert!(step(&mut app, &ctx, vec![moved(e)]).is_empty(), "edge {edge}: a target is left over");
        }
        assert_eq!(app.side_wins.dock, after, "edge {edge}: docked once");
    }
}

#[test]
fn v3510_escape_puts_a_floating_window_back() {
    for on in [ON[1], NEAR[1], MIDDLE] {
        let (mut app, ctx) = rig("v3510esc");
        at_home(&app, "before");
        let from = title(&app);
        carry(&mut app, &ctx, from, &[pos2(900.0, 420.0), on]);
        app.show_tpl = true; // the next Escape would close this window
        let seen = escape(&mut app, &ctx);
        assert!(seen.is_empty(), "no target after Escape: {seen:?}");
        at_home(&app, "on Escape");
        assert!(std::mem::take(&mut app.show_tpl), "Escape closed something else too");
        // Still holding: further moves do nothing, nor does the release.
        for p in [MIDDLE, ON[1]] {
            assert!(step(&mut app, &ctx, vec![moved(p)]).is_empty(), "a target shows after Escape");
        }
        at_home(&app, "moved on after Escape");
        release(&mut app, &ctx, ON[1]);
        assert!(!is_docked(&app, 3), "the release after Escape docked");
        at_home(&app, "released after Escape");
        // The next drag works again.
        let from = title(&app);
        carry(&mut app, &ctx, from, &[MIDDLE, ON[1]]);
        release(&mut app, &ctx, ON[1]);
        assert!(is_docked(&app, 3), "the next drag docks");
    }
}

/// Plugin, synth and editor windows are drawn by another painter.
#[test]
fn v3510_escape_puts_an_editor_window_back() {
    let (mut app, ctx) = rig("v3510escdyn");
    app.show_mixer = false;
    app.show_drums = true;
    settle(&mut app, &ctx);
    let idx = 4 + app.dyn_wins.iter().position(|w| w.kind == DynKind::Drums).expect("drum machine");
    let before = win_rect(&app, idx);
    let from = pos2(before[0] + 60.0, before[1] + 12.0);
    carry(&mut app, &ctx, from, &[from + vec2(-80.0, 90.0), ON[1]]);
    assert!((win_rect(&app, idx)[0] - before[0]).abs() > 100.0, "the window follows the pointer");
    escape(&mut app, &ctx);
    release(&mut app, &ctx, ON[1]);
    let r = win_rect(&app, idx);
    assert!(!is_docked(&app, idx), "docked after Escape");
    assert!((0..4).all(|k| (r[k] - before[k]).abs() < 1.0), "back where it was: {before:?} -> {r:?}");
}

#[test]
fn v3510_escape_and_release_in_one_frame_cancel() {
    let (mut app, ctx) = rig("v3510escrel");
    let from = title(&app);
    carry(&mut app, &ctx, from, &[MIDDLE, ON[1]]);
    step(&mut app, &ctx, vec![esc_key(true), press(ON[1], false)]);
    settle(&mut app, &ctx);
    assert!(app.free_drag.is_none() && !is_docked(&app, 3), "cancelled");
    at_home(&app, "Escape with the release");
}

#[test]
fn v3510_escape_keeps_a_docked_window_in_its_slot() {
    let (mut app, ctx) = rig("v3510escdock");
    let before = app.side_wins.dock;
    let r = app.dock_rects[0];
    let from = pos2(r[0] + 60.0, r[1] + 12.0);
    let seen = carry(&mut app, &ctx, from, &[MIDDLE, ON[1]]);
    assert_eq!(seen.len(), 1, "the preview shows: {seen:?}");
    assert!(escape(&mut app, &ctx).is_empty(), "no target after Escape");
    release(&mut app, &ctx, ON[1]);
    assert_eq!(app.side_wins.dock, before, "the rack kept its slot");
}

#[test]
fn v3510_header_drop_tabs_and_the_menu_still_docks() {
    let (mut app, ctx) = rig("v3510tab");
    let h = app.dock_rects[0];
    let on = pos2(h[0] + h[2] * 0.5, h[1] + 12.0);
    let from = title(&app);
    let seen = carry(&mut app, &ctx, from, &[MIDDLE, on]);
    assert!(seen.len() == 1 && seen[0].1, "the rack's slot shows: {seen:?}");
    release(&mut app, &ctx, on);
    assert_eq!(tab_group(&app, 0), vec![0, 3], "one tab group");

    // The slot menu docks without any target.
    let (mut app, ctx) = rig("v3510menu");
    let at = title(&app);
    let right = |pressed| egui::Event::PointerButton {
        pos: at, button: egui::PointerButton::Secondary, pressed, modifiers: Default::default(),
    };
    step(&mut app, &ctx, vec![moved(at)]);
    step(&mut app, &ctx, vec![right(true)]);
    step(&mut app, &ctx, vec![right(false)]);
    let row = super::tests::galley_at(&mut app, &ctx, "dock to the bottom edge").expect("menu row").center();
    step(&mut app, &ctx, vec![moved(row)]);
    step(&mut app, &ctx, vec![press(row, true)]);
    step(&mut app, &ctx, vec![press(row, false)]);
    settle(&mut app, &ctx);
    assert!(is_docked(&app, 3) && dock_edge(&app, 3) == 2, "the menu docked it");
}
