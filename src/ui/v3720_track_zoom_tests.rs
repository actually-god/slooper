//! v3720 (card t_087f50ac): Alt+wheel over the arranger zooms the track
//! heights around the track under the pointer, and does nothing else.

use super::tests::{clear_canvas, frame, headless_app, moved};
use super::*;
use egui::{pos2, Context, Event, Modifiers, MouseWheelUnit, Pos2, Rect};

const CTRL: Modifiers = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };

/// 12 tracks of different heights in a 1440x853 window, scrolled to the
/// middle. Only the docked mixer is open.
fn rig(tag: &str) -> (App, Context) {
    let mut app = headless_app(tag);
    clear_canvas(&mut app);
    app.show_master = false;
    app.n_tracks = 12;
    for t in 0..12 {
        app.trk_height[t] = [0.0, 60.0, 150.0][t % 3]; // 0 = automatic
    }
    app.arr.add_lane(4);
    let ctx = Context::default();
    settle(&mut app, &ctx);
    scroll_to(&mut app, &ctx, 400.0);
    (app, ctx)
}

fn settle(app: &mut App, ctx: &Context) {
    for _ in 0..3 {
        frame(app, ctx, vec![]);
    }
}

fn scroll_to(app: &mut App, ctx: &Context, y: f32) {
    let id = app.grid_scroll_id.unwrap();
    ctx.data_mut(|d| d.get_temp_mut_or_default::<egui::scroll_area::State>(id).offset.y = y);
    settle(app, ctx);
    assert!((app.vscroll - y).abs() < 0.5, "scrolled: {}", app.vscroll);
}

fn wheel(unit: MouseWheelUnit, dy: f32, modifiers: Modifiers) -> Event {
    Event::MouseWheel { unit, delta: egui::vec2(0.0, dy), phase: egui::TouchPhase::Move, modifiers }
}

/// One notch at `p`, modifier held, then the frames egui smooths it over.
fn notch(app: &mut App, ctx: &Context, p: Pos2, dy: f32, m: Modifiers) {
    frame(app, ctx, vec![Event::ModifiersChanged(m), moved(p)]);
    frame(app, ctx, vec![wheel(MouseWheelUnit::Line, dy, m)]);
    for _ in 0..30 {
        frame(app, ctx, vec![]);
    }
}

fn heights(app: &App) -> Vec<f32> {
    (0..app.n_tracks).map(|t| app.track_h(t)).collect()
}

/// Track `t`'s painted block: all its lanes.
fn block(app: &App, t: usize) -> Rect {
    app.lane_rects.iter().filter(|((i, _), _)| *i == t).fold(Rect::NOTHING, |r, (_, l)| r.union(*l))
}

/// The track under `p` and how far down it `p` is, 0..1.
fn under(app: &App, p: Pos2) -> (usize, f32) {
    let t = (0..app.n_tracks).find(|t| block(app, *t).y_range().contains(p.y)).expect("a track");
    (t, (p.y - block(app, t).top()) / block(app, t).height())
}

/// A point in the lanes, `f` of the way down the visible grid.
fn at(app: &App, f: f32) -> Pos2 {
    pos2(app.grid_vis.left() + 80.0, app.grid_vis.top() + app.grid_vis.height() * f)
}

/// Everything but the heights and the scroll that a wheel can move.
fn rest(app: &App) -> [f32; 3] {
    [app.px_per_sec, app.hscroll, app.gui_scale]
}

#[test]
fn v3720_alt_wheel_zooms_every_track_around_the_hovered_point() {
    let (mut app, ctx) = rig("v3720-zoom");
    // Near the top of the two-lane track, in the middle of one, near a bottom.
    for (t, f) in [(4, 0.1), (5, 0.5), (7, 0.9)] {
        scroll_to(&mut app, &ctx, 400.0);
        let p = pos2(at(&app, 0.5).x, block(&app, t).top() + block(&app, t).height() * f);
        assert!(app.grid_vis.contains(p), "premise: track {t} is on screen, {p:?}");
        let (h0, hit0, v0, rest0) = (heights(&app), under(&app, p), app.vscroll, rest(&app));
        for dy in [1.0, 3.0, -4.0, -2.0, 2.0] {
            let h = heights(&app);
            frame(&mut app, &ctx, vec![Event::ModifiersChanged(Modifiers::ALT), moved(p)]);
            frame(&mut app, &ctx, vec![wheel(MouseWheelUnit::Line, dy, Modifiers::ALT)]);
            let k = app.track_h(0) / h[0];
            assert!(if dy > 0.0 { k > 1.1 } else { k < 0.9 }, "{dy} notches: factor {k}");
            for (t, (a, b)) in heights(&app).iter().zip(&h).enumerate() {
                assert!((a / b - k).abs() < 1e-3, "track {t}: {b} -> {a}, track 0 by {k}");
            }
            // The mixer strips move in the same frame.
            for (t, s) in app.mix_strip_rects.clone() {
                let b = block(&app, t);
                if app.grid_vis.contains_rect(b) {
                    assert!((s.top() - b.top()).abs() < 0.6, "track {t}: strip {s:?}, lanes {b:?}");
                }
            }
            // Nothing scrolls, now or while egui plays out the notch.
            let v = app.vscroll;
            for i in 0..30 {
                let (t, y) = under(&app, p);
                assert!(
                    t == hit0.0 && (y - hit0.1).abs() < 0.02,
                    "{dy} notches, frame {i}: {hit0:?} under the pointer became {:?}",
                    (t, y)
                );
                assert!((app.vscroll - v).abs() < 0.1, "frame {i}: scrolled {v} -> {}", app.vscroll);
                frame(&mut app, &ctx, vec![]);
            }
            assert_eq!(rest(&app), rest0, "{dy} notches: time zoom, pan or GUI scale moved");
        }
        for (a, b) in heights(&app).iter().zip(&h0) {
            assert!((a - b).abs() < 0.01, "in and out again: {b} -> {a}");
        }
        assert!((app.vscroll - v0).abs() < 1.0, "and back in place: {v0} -> {}", app.vscroll);
    }
    // A trackpad reports pixels: 1 % each.
    let h = app.track_h(1);
    frame(&mut app, &ctx, vec![wheel(MouseWheelUnit::Point, 5.0, Modifiers::ALT)]);
    assert!((app.track_h(1) / h - 0.05f32.exp()).abs() < 1e-3, "{h} -> {}", app.track_h(1));
}

#[test]
fn v3720_heights_stop_at_both_limits() {
    let (mut app, ctx) = rig("v3720-limits");
    let p = at(&app, 0.5);
    for (dy, limit) in [(-10.0, TRACK_FLOOR_H), (10.0, 1600.0)] {
        for _ in 0..8 {
            notch(&mut app, &ctx, p, dy, Modifiers::ALT);
        }
        assert_eq!(heights(&app), vec![limit; 12], "{dy}");
        // One more is still the zoom's: it must not scroll instead.
        let (v, rest0) = (app.vscroll, rest(&app));
        notch(&mut app, &ctx, p, dy, Modifiers::ALT);
        assert_eq!(heights(&app), vec![limit; 12], "{dy}, once more");
        assert!((app.vscroll - v).abs() < 0.5, "{dy} at the limit scrolled {v} -> {}", app.vscroll);
        assert_eq!(rest(&app), rest0);
    }
}

#[test]
fn v3720_other_wheel_gestures_leave_the_heights_alone() {
    let (mut app, ctx) = rig("v3720-others");
    let p = at(&app, 0.5);
    let h = heights(&app);
    let (z, v) = (app.px_per_sec, app.vscroll);
    notch(&mut app, &ctx, p, -1.0, Modifiers::NONE);
    assert!(app.vscroll > v + 1.0, "plain wheel scrolls");
    notch(&mut app, &ctx, p, 1.0, CTRL);
    assert!(app.px_per_sec > z, "Ctrl zooms time");
    let z = app.px_per_sec;
    notch(&mut app, &ctx, p, 1.0, CTRL | Modifiers::ALT);
    assert!(app.px_per_sec > z, "Ctrl wins over Alt");
    app.px_per_sec = 1200.0;
    notch(&mut app, &ctx, p, -2.0, Modifiers::SHIFT);
    assert!(app.hscroll > 0.0, "Shift pans");
    let pan = app.hscroll;
    notch(&mut app, &ctx, p, -2.0, Modifiers::SHIFT | Modifiers::ALT);
    assert!(app.hscroll > pan, "Shift wins over Alt");
    assert_eq!(heights(&app), h);
    // A plain notch right after the zoom scrolls again.
    notch(&mut app, &ctx, p, 1.0, Modifiers::ALT);
    assert_ne!(heights(&app), h, "control");
    let v = app.vscroll;
    notch(&mut app, &ctx, p, -1.0, Modifiers::NONE);
    assert!(app.vscroll > v + 1.0, "plain wheel scrolls after a zoom");
}

#[test]
fn v3720_other_surfaces_keep_their_alt_wheel() {
    let (mut app, ctx) = rig("v3720-surfaces");
    let grid = at(&app, 0.5);
    let h = heights(&app);
    // The docked mixer and the ruler.
    let mixer = app.mix_panel_rect.center();
    assert!(docked_panel_at(&app, mixer), "premise: the mixer is docked");
    let ruler = app.ruler_rect.expect("ruler").center();
    for p in [mixer, ruler] {
        notch(&mut app, &ctx, p, 1.0, Modifiers::ALT);
        assert_eq!(heights(&app), h, "at {p:?}");
    }
    // A floating window over the lanes.
    app.synth_pick = Some(0);
    settle(&mut app, &ctx);
    let i = 4 + app.dyn_wins.iter().position(|w| w.kind == DynKind::Synths(0)).unwrap();
    let r = [grid.x - 60.0, grid.y - 110.0, 320.0, 220.0];
    *win_rect_mut(&mut app, i) = r;
    app.request_float_rect(i, r);
    settle(&mut app, &ctx);
    let v = app.vscroll;
    assert!(!is_docked(&app, i) && ctx.layer_id_at(grid).unwrap().order == egui::Order::Middle, "premise");
    notch(&mut app, &ctx, grid, 1.0, Modifiers::ALT);
    assert_eq!((heights(&app), app.vscroll), (h.clone(), v), "through a floating window");
    app.synth_pick = None;
    settle(&mut app, &ctx);
    // An open menu owns the wheel.
    app.value_menu = Some((0, crate::automation::TARGET_MASTER_TEMPO.to_string(), 120.0, pos2(20.0, 60.0)));
    settle(&mut app, &ctx);
    notch(&mut app, &ctx, grid, 1.0, Modifiers::ALT);
    assert_eq!(heights(&app), h, "behind an open menu");
    app.value_menu = None;
    settle(&mut app, &ctx);
    notch(&mut app, &ctx, grid, 1.0, Modifiers::ALT);
    assert_ne!(heights(&app), h, "control: the same point, uncovered");
}

/// Written once the wheel rests, not once per notch.
#[test]
fn v3720_zoomed_heights_are_saved_when_the_wheel_rests() {
    let (mut app, ctx) = rig("v3720-save");
    app.save_config();
    let p = at(&app, 0.5);
    let before = crate::config::Config::load().trk_h;
    frame(&mut app, &ctx, vec![moved(p)]);
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![wheel(MouseWheelUnit::Line, 1.0, Modifiers::ALT)]);
        assert_eq!(crate::config::Config::load().trk_h, before, "no write while the wheel turns");
    }
    for _ in 0..40 {
        frame(&mut app, &ctx, vec![]);
    }
    let saved = crate::config::Config::load().trk_h;
    assert_ne!(saved, before);
    assert_eq!(saved[..12], heights(&app)[..]);
}
