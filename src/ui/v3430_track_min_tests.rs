//! v3430 (card t_f7f5abda): a track can be dragged down to 1 px of content,
//! whatever its lane count, and back. The separator keeps its size.

use super::tests::{frame, headless_app};
use super::*;
use egui::epaint::{ClippedShape, Shape};
use egui::{pos2, vec2, Context, Event, Modifiers, PointerButton, Pos2, Rect};

const T: usize = 2;

/// Default docks, 1440x853, one clip at 0 on every lane of the third track
/// (`lanes` of them) and on the tracks around it, nothing selected.
fn rig(tag: &str, lanes: usize) -> (App, Context) {
    let mut app = headless_app(tag);
    let ctx = Context::default();
    app.snap_on = false;
    for _ in 1..lanes {
        app.arr.add_lane(T);
    }
    let path = app.rack[0].files[0].path.clone();
    let a = app.ensure_asset(Path::new(&path)).unwrap() as u32;
    for t in [T - 1, T + 1] {
        app.arr.insert(t, 0, Clip::new(a, 0));
    }
    for k in 0..lanes {
        app.arr.insert(T, k, Clip::new(a, 0));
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

fn drag(app: &mut App, ctx: &Context, from: Pos2, to: Pos2) {
    frame(app, ctx, vec![Event::PointerMoved(from)]);
    frame(app, ctx, vec![button(from, true, Modifiers::NONE)]);
    for i in 1..=4 {
        frame(app, ctx, vec![Event::PointerMoved(from.lerp(to, i as f32 / 4.0))]);
    }
    frame(app, ctx, vec![button(to, false, Modifiers::NONE)]);
    settle(app, ctx);
}

fn click(app: &mut App, ctx: &Context, p: Pos2, modifiers: Modifiers) {
    frame(app, ctx, vec![Event::PointerMoved(p), Event::ModifiersChanged(modifiers)]);
    frame(app, ctx, vec![button(p, true, modifiers)]);
    frame(app, ctx, vec![button(p, false, modifiers)]);
    frame(app, ctx, vec![Event::ModifiersChanged(Modifiers::NONE)]);
    settle(app, ctx);
}

fn lane(app: &App, t: usize, k: usize) -> Rect {
    app.lane_rects.iter().find(|(id, _)| *id == (t, k)).expect("lane").1
}

/// A point on lane `(t, k)`, `x` px from the left edge.
fn on(app: &App, t: usize, k: usize, x: f32) -> Pos2 {
    lane(app, t, k).left_center() + vec2(x, 0.0)
}

/// The middle of the separator under track `t`.
fn sep(app: &App, t: usize) -> Pos2 {
    let last = app.arr.tracks[t].lanes.len() - 1;
    pos2(lane(app, t, 0).min.x + 60.0, lane(app, t, last).max.y + TRACK_SEP_HIT * 0.5)
}

/// Everything one idle frame paints, groups unpacked: `(clip, shape)`.
fn paint(app: &mut App, ctx: &Context) -> Vec<(Rect, Shape)> {
    fn flat(clip: Rect, s: Shape, out: &mut Vec<(Rect, Shape)>) {
        match s {
            Shape::Vec(v) => v.into_iter().for_each(|s| flat(clip, s, out)),
            s => out.push((clip, s)),
        }
    }
    let raw = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 853.0))),
        time: Some(super::tests::test_time()),
        ..Default::default()
    };
    let mut full = ctx.run_ui(raw, |ui| app.ui_root(ui));
    full.textures_delta.clear();
    let mut out = Vec::new();
    for ClippedShape { clip_rect, shape } in full.shapes {
        flat(clip_rect, shape, &mut out);
    }
    out
}

fn clips_on(app: &App, t: usize) -> Vec<usize> {
    app.arr.tracks[t].lanes.iter().map(|l| l.clips.len()).collect()
}

#[test]
fn v3430_separator_drags_a_track_to_one_pixel_and_back() {
    for lanes in [1, 2, 5] {
        let (mut app, ctx) = rig(&format!("v3430-drag-{lanes}"), lanes);
        app.trk_height[0] = 40.0; // keeps five lanes and their bar on screen
        settle(&mut app, &ctx);
        let auto = app.track_h(T);
        let others = [app.track_h(T - 1), app.track_h(T + 1)];
        let from = sep(&app, T);
        drag(&mut app, &ctx, from, from - vec2(0.0, auto + 150.0));
        assert_eq!(app.track_h(T), 1.0, "{lanes} lanes: one pixel of content");
        let all: f32 = (0..lanes).map(|k| lane(&app, T, k).height()).sum();
        // egui rounds each lane to 1/32 px.
        assert!((all - 1.0).abs() <= lanes as f32 / 64.0, "{lanes} lanes share it: {all}");
        let gap = lane(&app, T + 1, 0).min.y - lane(&app, T, lanes - 1).max.y;
        assert!((gap - TRACK_SEP_HIT).abs() < 0.01, "the grab band keeps its size: {gap}");

        // Every row of the band still resizes THIS track, and nothing else.
        for dy in [-3.0, 0.0, 3.0] {
            let from = sep(&app, T) + vec2(0.0, dy);
            drag(&mut app, &ctx, from, from + vec2(0.0, 80.0));
            assert!((app.track_h(T) - 81.0).abs() < 0.5, "opened from {dy}: {}", app.track_h(T));
            let from = sep(&app, T);
            drag(&mut app, &ctx, from, from - vec2(0.0, 300.0));
            assert_eq!(app.track_h(T), 1.0, "closed again");
        }
        assert_eq!([app.track_h(T - 1), app.track_h(T + 1)], others, "neighbours unchanged");
        assert_eq!(clips_on(&app, T), vec![1; lanes], "the clips are still there");
        assert!(app.sel_clips.is_empty(), "no clip took a press meant for the band");
    }
}

/// At any height: no rectangle inside out, no cut text, no child divider
/// reaching out of the track, and one 3 px separator bar.
#[test]
fn v3430_short_tracks_paint_inside_their_own_rows() {
    for lanes in [1, 3] {
        let (mut app, ctx) = rig(&format!("v3430-paint-{lanes}"), lanes);
        app.trk_color[T] = Some(1);
        for l in &mut app.arr.tracks[T].lanes {
            l.clips[0].cut = 1000;
        }
        for h in [1.0, 1.5, 2.0, 3.0, 5.0, 9.0, 14.0, 20.0, 40.0, 70.0] {
            app.trk_height[T] = h;
            for sel in [false, true] {
                app.sel_clips = if sel { (0..lanes).map(|k| (T, k, 0)).collect() } else { vec![] };
                settle(&mut app, &ctx);
                let shapes = paint(&mut app, &ctx);
                let top = lane(&app, T, 0).min.y;
                let track = Rect::from_x_y_ranges(app.grid_vis.x_range(), top..=top + h);
                let mut bars = 0;
                for (clip, s) in &shapes {
                    let b = s.visual_bounding_rect();
                    if !app.grid_vis.contains_rect(*clip) && !app.grid_vis.contains(b.center()) {
                        continue;
                    }
                    match s {
                        Shape::Rect(r) => {
                            assert!(!r.rect.is_negative(), "{h} px, {lanes} lanes: inside out {r:?}");
                            bars += usize::from(
                                r.fill == COL_SEP_BAR
                                    && (r.rect.center().y - track.max.y - 3.5).abs() < 0.6
                                    && r.rect.height() == TRACK_SEP,
                            );
                            if r.fill == COL_LANE_DIVIDER {
                                assert!(r.rect.min.y > top && r.rect.max.y < track.max.y, "{h} px: {r:?}");
                            }
                        }
                        Shape::Text(t) if track.y_range().contains(clip.center().y) => {
                            let ink = Rect::from_min_size(t.pos, t.galley.size());
                            assert!(
                                clip.y_range().contains(ink.min.y) && ink.max.y <= clip.max.y + 0.01,
                                "{h} px, {lanes} lanes: cut text {:?} {ink:?} in {clip:?}",
                                t.galley.text()
                            );
                        }
                        _ => {}
                    }
                }
                assert_eq!(bars, 1, "{h} px, {lanes} lanes: one separator bar");
            }
        }
    }
}

/// Three 1 px tracks 8 px apart: clicks and drags act on the track under the
/// pointer.
#[test]
fn v3430_one_pixel_tracks_take_their_own_clicks_and_drags() {
    let (mut app, ctx) = rig("v3430-hits", 1);
    app.trk_height.fill(1.0);
    settle(&mut app, &ctx);
    for t in [T - 1, T, T + 1] {
        let p = on(&app, t, 0, 100.0);
        click(&mut app, &ctx, p, Modifiers::NONE);
        assert_eq!(app.sel_clips, [(t, 0, 0)], "a click on track {t}");
        app.sel_clips.clear();
        settle(&mut app, &ctx);
    }
    // Sideways with a shaky hand: same track, later time.
    for dy in [-3.0, 0.0, 3.0] {
        let from = on(&app, T, 0, 100.0);
        drag(&mut app, &ctx, from, from + vec2(60.0, dy));
        assert_eq!(clips_on(&app, T), [1], "{dy} px off the row");
        assert!(app.arr.tracks[T].lanes[0].clips[0].pos > 0, "moved sideways");
        app.arr.move_clip(T, 0, 0, 0);
        app.sel_clips.clear();
        settle(&mut app, &ctx);
    }
    // One track down.
    let (from, to) = (on(&app, T, 0, 100.0), on(&app, T + 1, 0, 100.0));
    drag(&mut app, &ctx, from, to);
    assert_eq!((clips_on(&app, T), clips_on(&app, T + 1)), (vec![0], vec![2]));
}

/// The lanes of one short track are told apart as long as they are apart.
#[test]
fn v3430_lanes_of_a_short_track_take_their_own_clicks() {
    let (mut app, ctx) = rig("v3430-lanes", 3);
    app.trk_height[T] = 6.0;
    settle(&mut app, &ctx);
    for k in 0..3 {
        let p = on(&app, T, k, 100.0);
        click(&mut app, &ctx, p, Modifiers::NONE);
        assert_eq!(app.sel_clips, [(T, k, 0)], "a click on lane {k}");
        app.sel_clips.clear();
        settle(&mut app, &ctx);
    }
}

/// A group grabbed on a 1 px track moves by rows, not by its own 1 px.
#[test]
fn v3430_group_drag_crosses_tracks_of_different_heights() {
    let (mut app, ctx) = rig("v3430-group", 1);
    app.trk_height[T] = 1.0;
    settle(&mut app, &ctx);
    for (t, m) in [(T - 1, Modifiers::NONE), (T, Modifiers::COMMAND)] {
        let p = on(&app, t, 0, 100.0);
        click(&mut app, &ctx, p, m);
    }
    assert_eq!(app.sel_clips.len(), 2);
    let from = on(&app, T, 0, 100.0);
    let to = on(&app, T + 1, 0, 100.0);
    drag(&mut app, &ctx, from, to);
    assert_eq!(
        [T - 1, T, T + 1, T + 2].map(|t| clips_on(&app, t)[0]),
        [0, 1, 2, 0],
        "both clips went down one track"
    );
}

/// A click on an automation clip too short to show its points adds none.
#[test]
fn v3430_short_automation_clip_ignores_point_clicks() {
    use crate::automation::{Automation, Node, TARGET_TRACK_VOL};
    // A fresh app per height: quick clicks on one spot are a double-click.
    for (h, points) in [(1.0, 2), (12.0, 2), (96.0, 3)] {
        let (mut app, ctx) = rig(&format!("v3430-auto-{h}"), 1);
        let len = app.sample_rate.max(1) as i64;
        let node = |t: i64| Node { t, v: 0.5, c: 0.0 };
        let mut auto = Automation {
            target: TARGET_TRACK_VOL.to_string(),
            len_samples: len,
            nodes: vec![node(0), node(len)],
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
            missing: None,
        });
        app.arr.remove_clip(T, 0, 0);
        app.arr.insert(T, 0, Clip::new(idx as u32, 0));
        app.trk_height[T] = h;
        settle(&mut app, &ctx);
        let p = on(&app, T, 0, app.px_per_sec * 0.5);
        click(&mut app, &ctx, p, Modifiers::NONE);
        let n = app.assets[idx].automation.as_ref().unwrap().nodes.len();
        assert_eq!(n, points, "points after a click at {h} px");
        assert_eq!(app.sel_clips, [(T, 0, 0)], "the click selects at {h} px");
    }
}

/// The tied mixer strip shows only rows that fit whole, and a strip with no
/// room for any is one track header.
#[test]
fn v3430_short_mixer_strips_keep_whole_rows() {
    let (mut app, ctx) = rig("v3430-mixer", 1);
    app.show_master = false; // the whole dock height for the strips
    assert!(!mixer_independent(&app), "the docked mixer follows the tracks");
    let strip = |app: &App, t: usize| app.mix_strip_rects.iter().find(|(i, _)| *i == t).expect("strip").1;
    let text = |app: &mut App, want: &str| {
        let r = strip(app, T);
        let shapes = paint(app, &ctx);
        shapes
            .iter()
            .filter(|(clip, s)| match s {
                Shape::Text(t) => t.galley.text() == want && r.contains(t.pos) && clip.intersects(r),
                _ => false,
            })
            .count()
    };
    for (h, rows) in [(1.0, 0), (14.0, 0), (20.0, 1), (40.0, 2), (50.0, 3), (70.0, 4), (80.0, 5), (96.0, 6)] {
        app.trk_height[T] = h;
        settle(&mut app, &ctx);
        let shown = ["REC", "vol ", "gain", "pan ", "FX", "+"].map(|w| text(&mut app, w));
        for (i, n) in shown.into_iter().enumerate() {
            assert_eq!(n > 0, i < rows, "row {i} at {h} px");
        }
    }

    // A click anywhere on a 1 px strip selects its track and changes nothing.
    app.trk_height.fill(1.0);
    settle(&mut app, &ctx);
    let before = (app.trk_vol, app.trk_gain, app.trk_pan);
    for t in [0, T, T + 1] {
        let r = strip(&app, t);
        for x in [30.0, 90.0, 180.0, 250.0] {
            app.select_track_click(5, false, false);
            settle(&mut app, &ctx);
            click(&mut app, &ctx, pos2(r.min.x + x, r.center().y), Modifiers::NONE);
            assert_eq!(app.selected, t, "{x} px into the strip of track {t}");
            assert!(app.backend.engine.track_on(t) && !app.backend.engine.track_solo(t));
        }
    }
    assert_eq!((app.trk_vol, app.trk_gain, app.trk_pan), before);
}
