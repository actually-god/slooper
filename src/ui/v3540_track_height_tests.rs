//! v3540 (card t_9cadd673): a track nobody resized is as tall as the shortest
//! mixer strip whose rows keep their places.

use super::tests::{frame, headless_app, test_time};
use super::*;
use egui::{pos2, vec2, Context, Pos2, Rect};

/// Default docks, 1440x853, built-in theme.
fn rig(tag: &str) -> (App, Context) {
    let mut app = headless_app(tag);
    let ctx = Context::default();
    settle(&mut app, &ctx);
    assert!(!mixer_independent(&app), "the docked mixer follows the tracks");
    (app, ctx)
}

fn settle(app: &mut App, ctx: &Context) {
    for _ in 0..3 {
        frame(app, ctx, vec![]);
    }
}

fn strip(app: &App, t: usize) -> Rect {
    app.mix_strip_rects.iter().find(|(i, _)| *i == t).expect("strip").1
}

/// Distance from the top of track 0's strip to one painted text of each row.
fn rows(app: &mut App, ctx: &Context) -> [f32; 6] {
    let raw = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    out.textures_delta.clear();
    let strip = strip(app, 0);
    ["Track 1", "vol ", "gain", "pan ", "FX", "Route"].map(|want| {
        out.shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == want && strip.contains(t.pos) => {
                    Some(t.visual_bounding_rect().center().y - strip.min.y)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("{want:?} is not in the strip {strip:?}"))
    })
}

fn same(a: &[f32; 6], b: &[f32; 6]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.05)
}

#[test]
fn v3540_auto_height_is_the_first_still_strip() {
    let (mut app, ctx) = rig("v3540-still");
    let auto = app.track_h(0);
    let at_auto = rows(&mut app, &ctx);
    let mut at = |h: f32| {
        app.trk_height[0] = h;
        settle(&mut app, &ctx);
        assert!((strip(&app, 0).height() - h).abs() < 0.05);
        rows(&mut app, &ctx)
    };
    let still = at(300.0);
    let first = (90..300).map(|h| h as f32).find(|h| same(&at(*h), &still)).unwrap();
    assert_eq!(auto, first, "automatic height, first height whose rows stay put");
    assert!(same(&at_auto, &still), "the default strip: {at_auto:?}, a tall one: {still:?}");

    let (below, above) = (at(auto - 1.0), at(auto + 1.0));
    assert!(same(&above, &still), "1 px taller moves nothing: {above:?}");
    assert!(below[5] < still[5] - 0.5, "1 px shorter pulls the last row up: {below:?}");
}

/// Only automatic heights changed. Every strip still sits beside its track.
#[test]
fn v3540_saved_heights_and_alignment_stay() {
    let (mut app, ctx) = rig("v3540-saved");
    app.show_master = false; // the whole dock height for the strips
    app.arr.add_lane(2);
    for _ in 0..3 {
        app.arr.add_lane(4);
    }
    for (t, h) in [(1, 96.0), (3, 20.0)] {
        app.trk_height[t] = h;
    }
    settle(&mut app, &ctx);
    let auto = app.track_h(0);
    assert_eq!(
        [1, 2, 3, 4].map(|t| app.track_h(t)),
        [96.0, auto, 20.0, 4.0 * LANE_H],
        "saved 96, two lanes, saved 20, four lanes"
    );
    for t in 0..5 {
        let lanes: Vec<Rect> =
            app.lane_rects.iter().filter(|((i, _), _)| *i == t).map(|(_, r)| *r).collect();
        let (top, bottom) = (lanes[0].min.y, lanes.last().unwrap().max.y);
        let s = strip(&app, t);
        assert!(
            (s.min.y - top).abs() < 0.5 && (s.max.y - bottom).abs() < 0.5,
            "track {t}: strip {s:?}, lanes {top}..{bottom}"
        );
        assert!(app.grid_vis.contains(pos2(app.grid_vis.center().x, top)), "track {t} is on screen");
    }
}

/// The mixer's own layout keeps its 96 px strips, and a jack plate still
/// starts to grow at 96 px.
#[test]
fn v3540_own_layout_and_jack_plates_stay() {
    let (mut app, ctx) = rig("v3540-own");
    for (h, plate) in [(96.0, MIX_JACK_PLATE_H), (120.0, MIX_JACK_PLATE_H * 120.0 / 96.0)] {
        app.trk_height[0] = h;
        settle(&mut app, &ctx);
        let got = app.mix_geom.strip_jack[0].height();
        assert!((got - plate).abs() < 0.05, "plate on a {h} px strip: {got}");
    }
    app.mixer_follow_tracks = false;
    settle(&mut app, &ctx);
    assert!(mixer_independent(&app));
    for t in 0..3 {
        assert!((strip(&app, t).height() - 96.0).abs() < 0.05, "strip {t}: {:?}", strip(&app, t));
    }
}
