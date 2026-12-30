//! v2610 (card t_3fbe3891): a dragged clip stays under the point it was
//! grabbed at. Its start used to jump to the pointer.

use super::tests::{frame, headless_app};
use super::*;
use egui::{vec2, Context, Event, Modifiers, PointerButton, Pos2, Vec2};

/// Default docks, 96 px tracks, one 3 s clip per `(track, pos)`, all on the
/// parent lane, nothing selected.
fn rig(tag: &str, snap: bool, clips: &[(usize, u64)]) -> (App, Context) {
    let mut app = headless_app(tag);
    let ctx = Context::default();
    app.snap_on = snap;
    app.trk_height.fill(96.0);
    let path = app.rack[0].files[0].path.clone();
    let a = app.ensure_asset(Path::new(&path)).unwrap() as u32;
    for &(t, pos) in clips {
        app.arr.insert(t, 0, Clip::new(a, pos));
    }
    settle(&mut app, &ctx);
    (app, ctx)
}

fn settle(app: &mut App, ctx: &Context) {
    for _ in 0..3 {
        frame(app, ctx, vec![]);
    }
}

fn button(pos: Pos2, pressed: bool, modifiers: Modifiers) -> Event {
    Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers }
}

fn samples(app: &App, px: f32) -> i64 {
    (px as f64 / app.px_per_sec as f64 * app.sample_rate as f64).round() as i64
}

/// The point `into` px right of the start of a clip at `pos` on track `t`.
fn on_clip(app: &App, t: usize, pos: u64, into: f32) -> Pos2 {
    let r = app.lane_rects.iter().find(|(id, _)| *id == (t, 0)).expect("painted lane").1;
    let x = pos as f64 / app.sample_rate as f64 * app.px_per_sec as f64;
    r.left_center() + vec2(x as f32 + into, 0.0)
}

/// Hold the button at `from` and visit `from + d` for each `d`; returns the
/// clip starts after each stop, ordered by track. The last stop is released.
fn drag(app: &mut App, ctx: &Context, from: Pos2, stops: &[Vec2]) -> Vec<Vec<u64>> {
    frame(app, ctx, vec![Event::PointerMoved(from)]);
    frame(app, ctx, vec![button(from, true, Modifiers::NONE)]);
    assert!(app.drag_clip.is_some(), "the press grabbed a clip");
    let mut seen = Vec::new();
    let mut at = from;
    for &d in stops {
        let to = from + d;
        for i in 1..=4 {
            frame(app, ctx, vec![Event::PointerMoved(at.lerp(to, i as f32 / 4.0))]);
        }
        at = to;
        seen.push(starts(app));
    }
    frame(app, ctx, vec![button(at, false, Modifiers::NONE)]);
    settle(app, ctx);
    assert_eq!(&starts(app), seen.last().unwrap(), "the release keeps the position");
    seen
}

fn starts(app: &App) -> Vec<u64> {
    let lanes = app.arr.tracks.iter().flat_map(|t| &t.lanes);
    lanes.flat_map(|l| l.clips.iter().map(|c| c.pos)).collect()
}

/// Pointer pixels convert to samples in f32, so allow a rounding error.
#[track_caller]
fn near(got: u64, want: i64) {
    assert!((got as i64 - want).abs() <= 2, "start {got}, want {want}");
}

#[test]
fn v2610_snap_off_clip_moves_by_the_pointer_travel() {
    for base in [0, 37_123] {
        for into in [12.0, 150.0, 300.0] {
            let (mut app, ctx) = rig("v2610-one", false, &[(2, base)]);
            let from = on_clip(&app, 2, base, into);
            let stops = [vec2(60.0, 0.0), vec2(-30.0, 0.0), vec2(7.0, 0.0), vec2(0.0, 0.0)];
            let seen = drag(&mut app, &ctx, from, &stops);
            for (d, s) in stops.iter().zip(&seen) {
                near(s[0], (base as i64 + samples(&app, d.x)).max(0));
            }
            assert_eq!(seen[3], [base], "back at the grab point, grabbed {into} px in");
        }
    }
}

#[test]
fn v2610_vertical_drag_keeps_the_time() {
    // Snap on includes a clip that is off the grid.
    for (snap, base) in [(false, 0), (false, 37_123), (true, 0), (true, 37_123)] {
        let (mut app, ctx) = rig("v2610-vert", snap, &[(2, base)]);
        let from = on_clip(&app, 2, base, 150.0);
        let up = on_clip(&app, 1, base, 150.0) - from;
        assert_eq!(drag(&mut app, &ctx, from, &[up]), [[base]], "snap {snap}");
        assert_eq!(app.arr.tracks[1].lanes[0].clips.len(), 1, "it did change track");
    }
}

/// Snap on, a clip off the grid, dragged up a track: any sideways move puts
/// it on the grid, and going back to straight up restores its time.
#[test]
fn v2610_small_sideways_move_in_a_vertical_drag_snaps() {
    let base = 37_123;
    for x in [0.25, 0.5, 1.0, 3.0, 6.0, -0.25, -0.5, -1.0, -3.0, -6.0] {
        let (mut app, ctx) = rig("v2610-slant", true, &[(2, base)]);
        let grid = app.snap_to((base as i64 + samples(&app, x)) as u64);
        assert_ne!(grid, base);
        let from = on_clip(&app, 2, base, 150.0);
        let up = on_clip(&app, 1, base, 150.0) - from;
        let seen = drag(&mut app, &ctx, from, &[up, up + vec2(x, 0.0), up, up + vec2(x, 0.0)]);
        assert_eq!(seen, [[base], [grid], [base], [grid]], "{x} px sideways");
        assert_eq!(app.arr.tracks[1].lanes[0].clips.len(), 1, "it did change track");
    }
}

/// A click whose pointer wobbles is not a drag and moves nothing.
#[test]
fn v2610_wobbly_click_does_not_snap() {
    let (mut app, ctx) = rig("v2610-click", true, &[(2, 37_123)]);
    let from = on_clip(&app, 2, 37_123, 150.0);
    assert_eq!(drag(&mut app, &ctx, from, &[vec2(3.0, 0.0)]), [[37_123]]);
}

#[test]
fn v2610_snap_off_group_moves_by_the_pointer_travel() {
    let clips = [(1, 20_011), (2, 61_007)];
    for (t, pos) in clips {
        for into in [12.0, 200.0] {
            let (mut app, ctx) = rig("v2610-group", false, &clips);
            app.sel_clips = vec![(1, 0, 0), (2, 0, 0)];
            settle(&mut app, &ctx);
            let from = on_clip(&app, t, pos, into);
            // The last stop is past the start: the group stops there whole.
            let stops = [vec2(45.0, 0.0), vec2(0.0, 0.0), vec2(-50.0, 0.0), vec2(-100.0, 0.0)];
            let seen = drag(&mut app, &ctx, from, &stops);
            for (d, s) in stops.iter().zip(&seen) {
                near(s[0], (20_011 + samples(&app, d.x)).max(0));
                assert_eq!(s[1] - s[0], 61_007 - 20_011, "the group stays together");
            }
            assert_eq!(seen[1], [20_011, 61_007]);
            assert_eq!(seen[3][0], 0);
        }
    }
}

#[test]
fn v2610_snap_on_puts_the_first_start_on_the_grid() {
    let clips = [(1, 20_011), (2, 61_007)];
    for (t, pos) in clips {
        let (mut app, ctx) = rig("v2610-snap", true, &clips);
        app.sel_clips = vec![(1, 0, 0), (2, 0, 0)];
        settle(&mut app, &ctx);
        let from = on_clip(&app, t, pos, 200.0);
        let stops = [vec2(-9.0, 0.0), vec2(47.0, 0.0), vec2(130.0, 0.0)];
        let seen = drag(&mut app, &ctx, from, &stops);
        for (d, s) in stops.iter().zip(&seen) {
            assert_eq!(s[0], app.snap_to(s[0]), "on the grid");
            // The grid line nearest to where the pointer carried the start.
            let off = s[0] as i64 - (20_011 + samples(&app, d.x));
            assert!(off.abs() as f64 <= app.snap_unit() / 2.0 + 2.0, "{off} samples off");
            assert_eq!(s[1] - s[0], 61_007 - 20_011, "the group stays together");
        }
    }
}

/// Ctrl+press takes the pressed clip out of the selection; a drag from there
/// moves the rest, which start to the RIGHT of the pointer.
#[test]
fn v2610_group_right_of_the_pointer_moves_by_the_travel() {
    let (mut app, ctx) = rig("v2610-ctrl", false, &[(1, 0), (2, 61_007)]);
    app.sel_clips = vec![(1, 0, 0), (2, 0, 0)];
    settle(&mut app, &ctx);
    let from = on_clip(&app, 1, 0, 100.0);
    frame(&mut app, &ctx, vec![Event::PointerMoved(from)]);
    let ctrl = Modifiers::COMMAND;
    frame(&mut app, &ctx, vec![Event::ModifiersChanged(ctrl), button(from, true, ctrl)]);
    assert_eq!(app.sel_clips, [(2, 0, 0)]);
    for x in [10.0, 40.0] {
        frame(&mut app, &ctx, vec![Event::PointerMoved(from + vec2(x, 0.0))]);
    }
    let s: Vec<u64> = starts(&app);
    assert!(s.contains(&0), "the pressed clip stays: {s:?}");
    near(*s.iter().max().unwrap(), 61_007 + samples(&app, 40.0));
}
