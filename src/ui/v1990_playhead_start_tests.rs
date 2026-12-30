//! v1990 (card t_f48cc5ac): the playhead is easy to drag back to the start.
//! The null-audio engine never drains `Cmd::Seek`, so `goto_pos` is the seek.

use super::tests::{clear_canvas, frame, headless_app};
use super::*;
use egui::{Event, PointerButton, Pos2};

const SR: u32 = 48_000;
/// 120 bpm: a 32nd note is 3000 samples, 30 px at this zoom.
const PX: f32 = 480.0;
const PER_PX: u64 = 100;

fn rig(tag: &str) -> (App, egui::Context) {
    let mut app = headless_app(tag);
    clear_canvas(&mut app);
    app.sample_rate = SR;
    app.metro_bpm = "120".into();
    app.px_per_sec = PX;
    app.snap_on = true;
    app.loop_tl = false;
    let ctx = egui::Context::default();
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    (app, ctx)
}

fn button(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() }
}

/// Point on the ruler `x` px right of its left edge.
fn on_ruler(app: &App, x: f32) -> Pos2 {
    let r = app.ruler_rect.expect("ruler painted");
    egui::pos2(r.min.x + x, r.center().y)
}

/// Drag from `a` to `b`, hold, release in place. Returns the final seek.
fn drag(app: &mut App, ctx: &egui::Context, a: Pos2, b: Pos2) -> Option<u64> {
    app.goto_pos = None;
    frame(app, ctx, vec![Event::PointerMoved(a), button(a, true)]);
    frame(app, ctx, vec![Event::PointerMoved(a.lerp(b, 0.5))]);
    frame(app, ctx, vec![Event::PointerMoved(b)]);
    frame(app, ctx, vec![button(b, false)]);
    frame(app, ctx, vec![]);
    app.goto_pos
}

fn near(got: Option<u64>, px: u64) -> bool {
    got.is_some_and(|p| p.abs_diff(px * PER_PX) <= 2)
}

#[test]
fn v1990_snap_takes_the_last_32nd_note_to_zero() {
    let (mut app, ctx) = rig("v1990-snap");
    let from = on_ruler(&app, 400.0);
    let (inside, outside) = (on_ruler(&app, 29.0), on_ruler(&app, 31.0));
    assert_eq!(drag(&mut app, &ctx, from, inside), Some(0), "inside a 32nd note");
    let out = drag(&mut app, &ctx, from, outside);
    assert!(near(out, 31), "just outside stays put: {out:?}");
    let far = on_ruler(&app, 217.0);
    let free = drag(&mut app, &ctx, from, far);
    assert!(near(free, 217), "no grid snapping elsewhere: {free:?}");

    app.snap_on = false;
    let off = drag(&mut app, &ctx, from, inside);
    assert!(near(off, 29), "snap off: {off:?}");
}

#[test]
fn v1990_overshooting_the_left_edge_arrives_at_it() {
    let (mut app, ctx) = rig("v1990-edge");
    for snap in [true, false] {
        app.snap_on = snap;
        let from = on_ruler(&app, 400.0);
        let past = on_ruler(&app, -40.0);
        assert_eq!(drag(&mut app, &ctx, from, past), Some(0), "snap {snap}");
        // The hand drifts off the 20 px strip as well.
        let low = past + egui::vec2(0.0, 60.0);
        assert_eq!(drag(&mut app, &ctx, from, low), Some(0), "drift, snap {snap}");
        // One flick: the last move and the release share a frame.
        let mid = on_ruler(&app, 300.0);
        app.goto_pos = None;
        frame(&mut app, &ctx, vec![Event::PointerMoved(from), button(from, true)]);
        frame(&mut app, &ctx, vec![Event::PointerMoved(mid)]);
        frame(&mut app, &ctx, vec![Event::PointerMoved(past), button(past, false)]);
        assert_eq!(app.goto_pos, Some(0), "flick, snap {snap}");
        frame(&mut app, &ctx, vec![]);
    }

    app.hscroll = 200.0;
    frame(&mut app, &ctx, vec![]);
    assert_eq!(app.hscroll, 200.0, "the view is scrolled");
    let (from, past) = (on_ruler(&app, 400.0), on_ruler(&app, -40.0));
    for snap in [true, false] {
        app.snap_on = snap;
        let got = drag(&mut app, &ctx, from, past);
        assert!(near(got, 200), "left edge of the view: {got:?}");
    }
}

#[test]
fn v1990_empty_grid_follows_the_same_rule() {
    let (mut app, ctx) = rig("v1990-lane");
    let lane = app.lane_rects[0].1;
    let at = |x: f32| egui::pos2(lane.min.x + x, lane.center().y);
    let press = |app: &mut App, x: f32| drag(app, &ctx, at(x), at(x));
    assert_eq!(press(&mut app, 29.0), Some(0));
    let out = press(&mut app, 31.0);
    assert!(near(out, 31), "{out:?}");
    app.snap_on = false;
    let off = press(&mut app, 29.0);
    assert!(near(off, 29), "{off:?}");
    // Under 6 px sideways a drag scrubs; past that it is the selection box.
    let past = at(-2.0) + egui::vec2(0.0, 12.0);
    assert_eq!(drag(&mut app, &ctx, at(3.0), past), Some(0), "past the edge");
}

#[test]
fn v1990_tempo_map_uses_the_tempo_at_the_start() {
    let (mut app, ctx) = rig("v1990-map");
    let mut m = crate::tempo::TempoMap::single(60, 4, 1);
    let i = m.insert(1).expect("second section");
    m.set(i, 240, 4, 4, 1).expect("240 bpm");
    app.set_tempo_map(m);
    // The playhead stands in the fast section; the start is still 60 bpm.
    app.backend.engine.seek_to(5 * 4 * SR as u64);
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![]);
    let from = on_ruler(&app, 400.0);
    let (inside, outside) = (on_ruler(&app, 59.0), on_ruler(&app, 61.0));
    assert_eq!(drag(&mut app, &ctx, from, inside), Some(0), "60 bpm 32nd = 60 px");
    let out = drag(&mut app, &ctx, from, outside);
    assert!(near(out, 61), "{out:?}");
}

#[test]
fn v1990_loop_handles_keep_their_presses() {
    let (mut app, ctx) = rig("v1990-loop");
    let bar = app.bar_samples();
    app.loop_tl = true;
    app.loop_mode = 0;
    app.loop_area = (0, bar / 2);
    app.send_loop_region();
    frame(&mut app, &ctx, vec![]);
    // Start handle at 0, dragged a quarter bar right, then back past the edge.
    let quarter = (bar / 4 / PER_PX) as f32;
    let (a, b) = (on_ruler(&app, 2.0), on_ruler(&app, quarter));
    assert_eq!(drag(&mut app, &ctx, a, b), None, "the handle never seeks");
    assert_eq!(app.loop_area, (bar / 4, bar / 2));
    let past = on_ruler(&app, -40.0);
    assert_eq!(drag(&mut app, &ctx, b, past), None);
    assert_eq!(app.loop_area, (0, bar / 2));
    let end = on_ruler(&app, (bar / 2 / PER_PX) as f32);
    assert_eq!(drag(&mut app, &ctx, end, b), None);
    assert_eq!(app.loop_area, (0, bar / 4));
    // egui also hands the ruler a press that lands just above the strip.
    let above = egui::pos2(b.x, app.ruler_rect.unwrap().min.y - 1.0);
    assert_eq!(drag(&mut app, &ctx, above, end), None, "still the end handle");
    assert_eq!(app.loop_area, (0, bar / 2));
    // A scrub started elsewhere still passes over the start handle to 0.
    let mid = on_ruler(&app, 300.0);
    assert_eq!(drag(&mut app, &ctx, mid, past), Some(0));
    assert_eq!(app.loop_area, (0, bar / 2));
}
