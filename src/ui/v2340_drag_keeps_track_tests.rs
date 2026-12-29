//! v2340 (card t_14beca2b): the grid stays still under the pointer while a
//! press on it is held. Selecting a clip shows the clip row above the grid;
//! that used to push the lanes down mid-drag, so a sideways drag moved the
//! clip to the track above.

use super::tests::{frame, headless_app};
use super::*;
use egui::{pos2, vec2, Context, Event, PointerButton, Pos2, Rect};

const T: usize = 2;
const TRACK_PX: f32 = 96.0;

/// Default docks, 1440x853, 96 px tracks, one unselected audio clip at 0 on
/// lane `lane` of the third track, which has `lanes` lanes.
fn rig(tag: &str, lanes: usize, lane: usize) -> (App, Context) {
    let mut app = headless_app(tag);
    let ctx = Context::default();
    app.snap_on = false;
    for h in app.trk_height.iter_mut() {
        *h = TRACK_PX;
    }
    for _ in 1..lanes {
        app.arr.add_lane(T);
    }
    let path = app.rack[0].files[0].path.clone();
    let a = app.ensure_asset(Path::new(&path)).unwrap() as u32;
    app.arr.insert(T, lane, Clip::new(a, 0));
    settle(&mut app, &ctx);
    assert_eq!(app.track_h(T), TRACK_PX);
    (app, ctx)
}

fn settle(app: &mut App, ctx: &Context) {
    for _ in 0..3 {
        frame(app, ctx, vec![]);
    }
}

fn button(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() }
}

fn lane_rect(app: &App, t: usize, k: usize) -> Rect {
    app.lane_rects.iter().find(|(id, _)| *id == (t, k)).expect("painted lane").1
}

fn press(app: &mut App, ctx: &Context, p: Pos2) {
    frame(app, ctx, vec![Event::PointerMoved(p)]);
    frame(app, ctx, vec![button(p, true)]);
}

/// Move to `to` in steps with the button held. Returns whether the grid
/// stayed where it was.
#[must_use]
fn hold_to(app: &mut App, ctx: &Context, from: Pos2, to: Pos2) -> bool {
    let top = app.grid_anchor;
    let mut still = true;
    for i in 0..=4 {
        frame(app, ctx, vec![Event::PointerMoved(from.lerp(to, i as f32 / 4.0))]);
        still &= app.grid_anchor == top;
    }
    still
}

fn release(app: &mut App, ctx: &Context, p: Pos2) {
    frame(app, ctx, vec![button(p, false)]);
    settle(app, ctx);
}

/// `(track, lane, pos)` of the only clip.
fn only_clip(app: &App) -> (usize, usize, u64) {
    let mut all = Vec::new();
    for (t, tr) in app.arr.tracks.iter().enumerate() {
        for (k, l) in tr.lanes.iter().enumerate() {
            all.extend(l.clips.iter().map(|c| (t, k, c.pos)));
        }
    }
    assert_eq!(all.len(), 1, "one clip: {all:?}");
    all[0]
}

#[test]
fn v2340_sideways_drag_keeps_the_track_and_lane_from_any_height() {
    for (lanes, lane) in [(1, 0), (2, 0), (2, 1)] {
        let (mut app, ctx) = rig(&format!("v2340-side-{lanes}-{lane}"), lanes, lane);
        let h = lane_rect(&app, T, lane).height();
        for y in [2.0, 8.0, h * 0.25, h * 0.5, h * 0.75, h - 2.0] {
            app.arr.move_clip(T, lane, 0, 0);
            app.sel_clips.clear();
            settle(&mut app, &ctx);
            let top = app.grid_anchor;
            let from = lane_rect(&app, T, lane).left_top() + vec2(150.0, y);
            let to = from + vec2(60.0, 0.0);
            press(&mut app, &ctx, from);
            let still = hold_to(&mut app, &ctx, from, to);
            let (t, k, pos) = only_clip(&app);
            assert_eq!((t, k), (T, lane), "held, grabbed {y} px below the top of {h}");
            assert!(still, "the grid moved under the drag");
            assert!(pos > 0, "the clip moved sideways");
            release(&mut app, &ctx, to);
            assert_eq!(only_clip(&app), (T, lane, pos), "released, grabbed at {y}");
            assert_eq!(app.sel_clips, [(T, lane, 0)]);
            // The row does show once the button is up, and it moves the grid
            // by more than the smallest grab height above.
            assert!(app.grid_anchor > top + 8.0, "clip row shows after the drag");
        }
    }
}

#[test]
fn v2340_vertical_drag_lands_on_the_lane_under_the_pointer() {
    // Third track with two lanes: up a track, down a track, across lanes.
    for (lane, target) in [(0, (1, 0)), (0, (0, 0)), (0, (3, 0)), (0, (T, 1)), (1, (T, 0)), (1, (1, 0))] {
        let (mut app, ctx) = rig("v2340-vert", 2, lane);
        let from = lane_rect(&app, T, lane).left_top() + vec2(150.0, 8.0);
        for y in [6.0, 0.5 * lane_rect(&app, target.0, target.1).height()] {
            let to = pos2(from.x, lane_rect(&app, target.0, target.1).min.y + y);
            press(&mut app, &ctx, from);
            let still = hold_to(&mut app, &ctx, from, to);
            let (t, k, _) = only_clip(&app);
            assert_eq!((t, k), target, "from lane {lane}, {y} px into the target");
            assert!(lane_rect(&app, t, k).contains(to), "painted under the pointer");
            // And back: one held press can return the clip.
            let still = hold_to(&mut app, &ctx, to, from) && still;
            let (t, k, _) = only_clip(&app);
            assert_eq!((t, k), (T, lane), "dragged back");
            assert!(still, "the grid moved under the drag");
            release(&mut app, &ctx, from);
            app.arr.move_clip(T, lane, 0, 0);
            app.sel_clips.clear();
            settle(&mut app, &ctx);
        }
    }
}

#[test]
fn v2340_edge_drag_of_an_unselected_clip_keeps_working() {
    let (mut app, ctx) = rig("v2340-edge", 1, 0);
    let a = app.arr.tracks[T].lanes[0].clips[0].asset;
    let r = lane_rect(&app, T, 0);
    let from = r.left_top() + vec2(2.0, 8.0);
    let to = from + vec2(80.0, 0.0);
    press(&mut app, &ctx, from);
    assert!(app.clip_resize.is_some(), "edge grabbed");
    let still = hold_to(&mut app, &ctx, from, to);
    release(&mut app, &ctx, to);
    let c = app.arr.tracks[T].lanes[0].clips[0];
    assert!(c.pos > 0 && c.end(app.asset_len(a)) == app.asset_len(a), "left edge trimmed: {c:?}");
    assert!(still, "the grid moved under the drag");
}

/// A press can also take the clip row away, and a box selection can do both.
#[test]
fn v2340_box_selection_does_not_move_the_grid() {
    let (mut app, ctx) = rig("v2340-box", 1, 0);
    // Move the clip right so the box can start on empty grid.
    let sr = app.sample_rate.max(1) as f32;
    app.arr.move_clip(T, 0, 0, (200.0 / app.px_per_sec * sr) as u64);
    app.select_one((T, 0, 0));
    settle(&mut app, &ctx);
    let shown = app.grid_anchor;
    let r = lane_rect(&app, T, 0);
    let from = r.left_top() + vec2(60.0, 8.0);
    let to = r.left_top() + vec2(260.0, 8.0);
    press(&mut app, &ctx, from);
    assert!(app.sel_clips.is_empty(), "a press on empty grid deselects");
    assert!(hold_to(&mut app, &ctx, from, to), "the grid moved under the box");
    assert_eq!(app.sel_clips, [(T, 0, 0)], "the box covers the clip");
    assert!(hold_to(&mut app, &ctx, to, from), "the grid moved under the box");
    assert!(app.sel_clips.is_empty(), "the box left the clip");
    release(&mut app, &ctx, from);
    assert!(app.grid_anchor < shown - 8.0, "the row goes once the button is up");
}

/// The third track holds an unselected automation clip with three points at
/// 0.5. Returns its asset index and the point on screen at time `frac` of the
/// clip and value 0.5.
fn auto_rig(tag: &str, frac: f32) -> (App, Context, usize, Pos2) {
    use crate::automation::{Automation, Node, TARGET_TRACK_VOL};
    let (mut app, ctx) = rig(tag, 1, 0);
    let len = app.sample_rate.max(1) as u64;
    let node = |t: u64, v| Node { t: t as i64, v, c: 0.0 };
    let mut auto = Automation {
        target: TARGET_TRACK_VOL.to_string(),
        len_samples: len as i64,
        nodes: vec![node(0, 0.5), node(len / 2, 0.5), node(len, 0.5)],
    };
    auto.normalize(0, f32::INFINITY);
    let idx = app.assets.len();
    app.assets.push(crate::assets::Asset {
        id: idx as u32 + 1000,
        name: "volride".into(),
        path: app.record_dir().join("volride.slauto"),
        data: Arc::from(Vec::<f32>::new()),
        dirty: false,
        pattern: None,
        automation: Some(Arc::new(auto)),
        project: false,
    });
    app.arr.remove_clip(T, 0, 0);
    app.arr.insert(T, 0, Clip::new(idx as u32, 0));
    settle(&mut app, &ctx);

    let r = lane_rect(&app, T, 0);
    let clip = app.arr.tracks[T].lanes[0].clips[0];
    let body = Rect::from_min_max(
        pos2(r.min.x, r.min.y + 1.0),
        pos2(r.min.x + app.px_per_sec, r.max.y - 1.0),
    );
    // The middle point's painted y, from the inverse mapping.
    let y = (0..=(body.height() as i32))
        .map(|d| body.min.y + d as f32)
        .min_by(|a, b| {
            let off = |y: &f32| (auto_val_at_y(&app, &clip, *y, body) - 0.5).abs();
            off(a).total_cmp(&off(b))
        })
        .unwrap();
    let p = pos2(body.min.x + body.width() * frac, y);
    (app, ctx, idx, p)
}

/// Pressing an unselected automation clip's point keeps the point's value.
#[test]
fn v2340_automation_point_drag_keeps_its_value() {
    let (mut app, ctx, idx, from) = auto_rig("v2340-auto", 0.5);
    let len = app.sample_rate.max(1) as u64;
    let to = from + vec2(20.0, 0.0);
    press(&mut app, &ctx, from);
    assert_eq!(app.auto_node, Some((T, 0, 0, 1)), "point grabbed");
    let still = hold_to(&mut app, &ctx, from, to);
    release(&mut app, &ctx, to);
    let n = app.assets[idx].automation.as_ref().unwrap().nodes[1];
    assert!(n.t > len as i64 / 2, "the point moved sideways");
    assert!((n.v - 0.5).abs() < 0.03, "and kept its value: {}", n.v);
    assert!(still, "the grid moved under the drag");
}

/// A click on an unselected automation clip adds the point where it was
/// clicked: the release still reads the pointer against the lanes.
#[test]
fn v2340_automation_click_adds_the_point_under_the_pointer() {
    let (mut app, ctx, idx, p) = auto_rig("v2340-click", 0.25);
    let top = app.grid_anchor;
    press(&mut app, &ctx, p);
    release(&mut app, &ctx, p);
    let nodes = &app.assets[idx].automation.as_ref().unwrap().nodes;
    assert_eq!(nodes.len(), 4, "one point added");
    assert!((nodes[1].v - 0.5).abs() < 0.03, "at the clicked value: {}", nodes[1].v);
    assert!(app.grid_anchor > top + 8.0, "the clip row shows after the click");
}

/// Only a press on the grid holds the row.
#[test]
fn v2340_a_press_off_the_grid_leaves_the_row_live() {
    let (mut app, ctx) = rig("v2340-off", 1, 0);
    let top = app.grid_anchor;
    press(&mut app, &ctx, pos2(700.0, 5.0));
    app.select_one((T, 0, 0));
    settle(&mut app, &ctx);
    assert!(app.grid_anchor > top + 8.0, "the row follows the selection");
}
