//! v3600 (card t_20d085f7): overlapping clips show the fades playback gives
//! them. Expected ranges and gains come from the project as the mixer plays it,
//! through `xf_table` and `xf_ramp`, which the audio callback uses; the edits
//! are real clicks, drags and keys.
use super::tests::{frame, test_time};
use super::v3060_paired_fades_pins::{at, copy_paste, drag, rig, settle};
use super::*;
use crate::arrange::{xf_ramp, XfRow};
use crate::xfcurve::XfCurve;
use egui::{epaint::ColorMode, vec2, Context, Event, Modifiers, PointerButton, Pos2, Rect, Shape};

/// One painted frame. The numbers are places in the paint order.
#[derive(Default)]
struct Painted {
    curves: Vec<(usize, Vec<Pos2>)>,
    wedges: Vec<Vec<Pos2>>,
    bodies: Vec<(usize, Rect)>,
    texts: Vec<(usize, String)>,
}

fn paint(app: &mut App, ctx: &Context) -> Painted {
    let raw = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    let mut got = Painted::default();
    for (i, s) in out.shapes.iter().enumerate() {
        match &s.shape {
            Shape::Path(p) if !p.closed && matches!(p.stroke.color, ColorMode::Solid(c) if c == COL_SMAP_ROOT) => {
                got.curves.push((i, p.points.clone()));
            }
            Shape::Path(p) if p.closed && p.fill == COL_FADE_WEDGE => got.wedges.push(p.points.clone()),
            Shape::Rect(r) if r.fill.a() > 0 => got.bodies.push((i, r.rect)),
            Shape::Text(t) => got.texts.push((i, t.galley.text().to_string())),
            _ => {}
        }
    }
    drop(ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point));
    out.textures_delta.clear();
    got
}

/// Every fade of the audio table is painted once, in the lane of its clip,
/// from its first to its last sample, at the gain the callback computes; and
/// nothing else is. Returns the ranges that fade out and those that fade in.
#[track_caller]
fn matches_audio(app: &mut App, ctx: &Context, curve: XfCurve) -> [Vec<(u64, u64)>; 2] {
    let got = paint(app, ctx).curves;
    let (table, played) = app.backend.engine.playback_project(
        Arc::new(app.assets.iter().map(|a| a.data.clone()).collect()),
        Arc::new(app.arr.clone()),
    );
    let rows: Vec<XfRow> = played.xf_table(&|id| table[id as usize].len() as u64);
    assert_eq!(got.len(), rows.len(), "curves for {rows:?}");
    let lanes: Vec<usize> = app.arr.tracks[0].lanes.iter().enumerate()
        .flat_map(|(k, l)| l.clips.iter().map(move |_| k)).collect();
    let scale = f64::from(app.px_per_sec) / app.sample_rate as f64;
    for r in &rows {
        let lane = app.lane_rects.iter().find(|(id, _)| *id == (0, lanes[r.clip as usize])).unwrap().1;
        let x = |s: u64| lane.min.x - app.hscroll + (s as f64 * scale) as f32;
        let y = |s: u64| egui::lerp(lane.max.y - 1.0..=lane.min.y + 1.0, xf_ramp(curve, &[], r.range, r.fade_in, s));
        let (a, b) = r.range;
        let hits = got.iter().filter(|(_, l)| {
            let (first, last) = (l[0], l[l.len() - 1]);
            (first.x - x(a)).abs() < 0.1
                && (last.x - x(b)).abs() < 0.1
                && (first.y - y(a)).abs() < 0.1
                && l[1..l.len() - 1].iter().all(|p| {
                    let s = a + (f64::from(p.x - x(a)) / scale) as u64;
                    (p.y - y(s)).abs() < 0.5
                })
        });
        assert_eq!(hits.count(), 1, "{r:?} spans {}..{} in {lane:?}: {got:?}", x(a), x(b));
    }
    [false, true].map(|fade_in| rows.iter().filter(|r| r.fade_in == fade_in).map(|r| r.range).collect())
}

#[test]
fn v3600_both_curves_span_the_overlap_follow_a_drag_and_leave_manual_fades() {
    let (mut app, ctx, len) = rig("v3600drag");
    let pair = |from: u64| [vec![(from, len)], vec![(from, len)]];
    let none = [vec![], vec![]];
    copy_paste(&mut app, &ctx, (0, 0, 0), 96_000);
    let c = &mut app.arr.tracks[0].lanes[0].clips[0];
    (c.fade_in, c.fade_out) = (9_000, 20_000);
    settle(&mut app, &ctx);
    let wedges = paint(&mut app, &ctx).wedges;
    assert_eq!(wedges.len(), 2, "the two fades set by hand");
    assert_eq!(matches_audio(&mut app, &ctx, XfCurve::Root), pair(96_000));

    // While the button is held the curves are where the clip is now.
    let btn = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    let from = at(&app, (0, 1), 96_000, 30.0);
    frame(&mut app, &ctx, vec![Event::PointerMoved(from)]);
    frame(&mut app, &ctx, vec![btn(from, true)]);
    for dx in [5.0, 12.0, 20.0] {
        frame(&mut app, &ctx, vec![Event::PointerMoved(from + vec2(dx, 0.0))]);
    }
    let held = app.arr.tracks[0].lanes[1].clips[0].pos;
    assert!(held > 96_000, "moved to {held} while held");
    assert_eq!(matches_audio(&mut app, &ctx, XfCurve::Root), pair(held));
    frame(&mut app, &ctx, vec![btn(from + vec2(20.0, 0.0), false)]);
    settle(&mut app, &ctx);
    let pos = app.arr.tracks[0].lanes[1].clips[0].pos;
    assert_eq!(matches_audio(&mut app, &ctx, XfCurve::Root), pair(pos));
    assert_eq!(paint(&mut app, &ctx).wedges, wedges, "manual fades beside the automatic ones");

    // Apart: the curves go, the fades set by hand stay.
    let (grab, away) = (at(&app, (0, 1), pos, 30.0), at(&app, (0, 1), len + 24_000, 30.0));
    drag(&mut app, &ctx, &[grab, away]);
    assert!(app.arr.tracks[0].lanes[1].clips[0].pos > len, "apart");
    assert_eq!(matches_audio(&mut app, &ctx, XfCurve::Root), none);
    assert_eq!(paint(&mut app, &ctx).wedges, wedges);
    let c = app.arr.tracks[0].lanes[0].clips[0];
    assert_eq!((c.fade_in, c.fade_out), (9_000, 20_000));
}

#[test]
fn v3600_the_curve_is_the_one_in_force_and_off_shows_none() {
    let (mut app, ctx, len) = rig("v3600curve");
    copy_paste(&mut app, &ctx, (0, 0, 0), 96_000);
    app.arr.tracks[0].lanes[0].clips[0].fade_out = 20_000;
    for curve in [XfCurve::Linear, XfCurve::Cosine, XfCurve::ExpIn, XfCurve::Root] {
        app.set_auto_xf(true, curve);
        matches_audio(&mut app, &ctx, curve);
    }
    // The track's own curve wins over the global one.
    app.track_xf[0].0 = XfCurve::Log.id();
    app.publish_clip_xf(0);
    matches_audio(&mut app, &ctx, XfCurve::Log);

    app.set_auto_xf(false, XfCurve::Root);
    let off = paint(&mut app, &ctx);
    assert_eq!((off.curves.len(), off.wedges.len()), (0, 1), "off keeps the fade set by hand");
    app.set_auto_xf(true, XfCurve::Root);

    // Zoomed and scrolled into the overlap: only the part in view is drawn.
    app.px_per_sec = ZOOM_MAX;
    app.hscroll = ((96_000 + len) / 2) as f32 / app.sample_rate as f32 * app.px_per_sec;
    let part = paint(&mut app, &ctx).curves;
    assert_eq!(part.len(), 2);
    assert!(part.iter().all(|(_, l)| l.len() < 800), "{} points", part[0].1.len());
}

/// Clips sharing a lane, in either list order: no body lies over a curve, and
/// the name of the upper clip is not crossed out.
#[test]
fn v3600_same_lane_curves_lie_over_both_bodies_and_under_the_name() {
    for later_first in [false, true] {
        let (mut app, ctx, len) = rig("v3600lane");
        let base = app.arr.tracks[0].lanes[0].clips[0];
        let later = Clip { pos: 60_000, ..base };
        app.arr.tracks[0].lanes[0].clips = if later_first { vec![later, base] } else { vec![base, later] };
        settle(&mut app, &ctx);
        let want = [vec![(60_000, len)], vec![(60_000, len)]];
        assert_eq!(matches_audio(&mut app, &ctx, XfCurve::Root), want);

        let got = paint(&mut app, &ctx);
        let lane = app.lane_rects.iter().find(|(id, _)| *id == (0, 0)).unwrap().1;
        let scale = app.px_per_sec / app.sample_rate as f32;
        let body = |c: Clip| {
            let (x0, x1) = (lane.min.x + c.pos as f32 * scale, lane.min.x + (c.pos + len) as f32 * scale);
            got.bodies.iter().filter(|(_, r)| (r.min.x - x0).abs() < 0.1 && (r.max.x - x1).abs() < 0.1)
                .map(|b| b.0).max().expect("the clip's body")
        };
        let first = got.curves.iter().map(|c| c.0).min().unwrap();
        assert!(body(base).max(body(later)) < first, "a body covers a curve");
        let name = &app.assets[base.asset as usize].name;
        let name = got.texts.iter().filter(|(_, t)| t == name).map(|t| t.0).max().expect("the clip's name");
        assert!(got.curves.iter().all(|c| c.0 < name), "a curve covers the name");
    }
}

/// A third clip on top of a pair does not hide its curves.
#[test]
fn v3600_a_third_clip_gets_the_covered_part_of_the_curves_again() {
    let (mut app, ctx, len) = rig("v3600third");
    let base = app.arr.tracks[0].lanes[0].clips[0];
    let top = Clip { pos: 80_000, play_len: Some(20_000), ..base };
    app.arr.tracks[0].lanes[0].clips = vec![base, Clip { pos: 60_000, ..base }, top];
    settle(&mut app, &ctx);
    let got = paint(&mut app, &ctx);
    let lane = app.lane_rects.iter().find(|(id, _)| *id == (0, 0)).unwrap().1;
    let x = |s: u64| lane.min.x + s as f32 * app.px_per_sec / app.sample_rate as f32;
    let near = |a: f32, s: u64| (a - x(s)).abs() < 0.1;
    let body = got.bodies.iter().filter(|(_, r)| near(r.min.x, 80_000) && near(r.max.x, 100_000));
    let body = body.map(|b| b.0).max().expect("the third clip's body");
    let spans = |from, to, after| {
        got.curves.iter().filter(|(i, l)| *i > after && near(l[0].x, from) && near(l[l.len() - 1].x, to)).count()
    };
    // Both curves of the pair, then over the third clip those and its own two.
    assert_eq!((spans(60_000, len, 0), spans(80_000, 100_000, body)), (2, 4));
}

/// A stretched clip overlaps, and fades, by its stretched length.
#[test]
fn v3600_a_stretched_clip_shows_its_stretched_overlap() {
    let (mut app, ctx, len) = rig("v3600stretch");
    copy_paste(&mut app, &ctx, (0, 0, 0), 96_000);
    let end = len + 24_000;
    let c = &mut app.arr.tracks[0].lanes[0].clips[0];
    *c = c.stretch_right_to(end, len);
    app.px_per_sec = 80.0; // all of it in view
    settle(&mut app, &ctx);
    let want = [vec![(96_000, end)], vec![(96_000, end)]];
    assert_eq!(matches_audio(&mut app, &ctx, XfCurve::Root), want);
}

/// Clips that follow the tempo sound longer or shorter than they are drawn
/// once they cross a tempo change. The curves are where the sound fades: past
/// the end of the body at a slower tempo, and nowhere if a faster one parts
/// the clips.
#[test]
fn v3600_clips_that_follow_the_tempo_fade_where_they_sound() {
    use crate::tempo::{Follow, TempoMap};
    let (mut app, ctx, len) = rig("v3600rhythm");
    app.px_per_sec = 80.0;
    app.sample_rate = 48_000;
    app.backend.engine.set_sample_rate(48_000);
    // Bar 2 starts at 96 000.
    let tempo_from_bar_2 = |app: &mut App, bpm| {
        let mut m = TempoMap::single(120, 4, 1);
        let i = m.insert(1).unwrap();
        m.set(i, bpm, 4, 4, 1).unwrap();
        app.set_tempo_map(m);
        settle(app, &ctx);
    };
    let base = Clip { follow: Follow::Rhythm, ..app.arr.tracks[0].lanes[0].clips[0] };
    let late = Clip { pos: 120_000, follow: Follow::Time, ..base };
    let pair = |s: u64, e: u64| [vec![(s, e)], vec![(s, e)]];
    for (lane, spill) in [(0, false), (1, true)] {
        app.arr.tracks[0].lanes[0].clips = vec![base];
        app.arr.tracks[0].lanes.truncate(1);
        app.arr.insert(0, lane, Clip { spill, ..late });
        // The last 48 000 of its 144 000 samples take twice as long.
        tempo_from_bar_2(&mut app, 60);
        assert_eq!(matches_audio(&mut app, &ctx, XfCurve::Root), pair(120_000, len + 48_000), "lane {lane}");
        // ... and half as long: it is over when the next one starts.
        tempo_from_bar_2(&mut app, 240);
        assert_eq!(matches_audio(&mut app, &ctx, XfCurve::Root), [vec![], vec![]], "lane {lane}");
        // A stretch comes on top: 192 000 samples, half of them twice as long.
        tempo_from_bar_2(&mut app, 60);
        app.arr.tracks[0].lanes[0].clips[0] = base.stretch_right_to(len + 48_000, len);
        app.px_per_sec = 60.0;
        settle(&mut app, &ctx);
        assert_eq!(matches_audio(&mut app, &ctx, XfCurve::Root), pair(120_000, 264_000), "lane {lane}");
        app.px_per_sec = 80.0;
    }

    // The clip that follows the tempo is the one a paste moved to a child lane.
    app.arr.tracks[0].lanes.truncate(1);
    app.arr.tracks[0].lanes[0].clips = vec![late];
    app.arr.insert(0, 1, Clip { spill: true, ..base });
    settle(&mut app, &ctx);
    assert_eq!(matches_audio(&mut app, &ctx, XfCurve::Root), pair(120_000, len + 48_000));

    // Scrolled past the drawn end of the first clip, its fade is still there.
    app.arr.tracks[0].lanes.truncate(1);
    app.arr.tracks[0].lanes[0].clips = vec![base];
    app.arr.insert(0, 1, Clip { spill: true, ..late });
    app.px_per_sec = 400.0;
    app.hscroll = len as f32 / 48_000.0 * 400.0 + 50.0;
    settle(&mut app, &ctx);
    assert!(app.hscroll > len as f32 / 48_000.0 * 400.0, "scrolled to {}", app.hscroll);
    assert_eq!(paint(&mut app, &ctx).curves.len(), 2);
}

/// A lane too flat for a waveform shows no curve, and the line reads on every
/// clip color.
#[test]
fn v3600_flat_lanes_stay_plain_and_the_line_reads_on_every_clip_color() {
    let (mut app, ctx, _) = rig("v3600flat");
    copy_paste(&mut app, &ctx, (0, 0, 0), 96_000);
    assert_eq!(paint(&mut app, &ctx).curves.len(), 2);
    app.trk_height[0] = 12.0;
    settle(&mut app, &ctx);
    assert!(paint(&mut app, &ctx).curves.is_empty(), "bodies of 4 px");

    for fill in CLIP_PALETTE.into_iter().chain([COL_CLIP]) {
        let body = crate::kit::SPEC_BG.blend(fill.linear_multiply(0.45));
        let ratio = crate::kit::contrast_ratio(COL_SMAP_ROOT, body);
        assert!(ratio >= 3.0, "{fill:?}: {ratio}");
    }
}
