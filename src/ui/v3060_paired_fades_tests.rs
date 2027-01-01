//! v3060 (card t_137e24a5): which overlaps crossfade after real edits. The
//! pairing arithmetic itself is pinned in `arrange.rs`.
use super::tests::{frame, frame_keys, headless_app};
use super::*;
use crate::arrange::AutoFades;
use egui::{vec2, Context, Event, Modifiers, PointerButton, Pos2};

const NONE: AutoFades = AutoFades { fade_in: None, fade_out: Vec::new() };

/// Track 0 with one clip of a 3 s sample at 0, snap off.
pub(super) fn rig(tag: &str) -> (App, Context, u64) {
    let mut app = headless_app(tag);
    let ctx = Context::default();
    app.snap_on = false;
    app.trk_height.fill(96.0);
    let path = app.rack[0].files[0].path.clone();
    let a = app.ensure_asset(Path::new(&path)).unwrap() as u32;
    let len = app.assets[a as usize].samples();
    assert!(len > 96_000, "sample of {len}");
    app.arr.insert(0, 0, Clip::new(a, 0));
    settle(&mut app, &ctx);
    (app, ctx, len)
}

pub(super) fn settle(app: &mut App, ctx: &Context) {
    for _ in 0..3 {
        frame_keys(app, ctx, vec![]);
    }
}

fn fades(app: &App, t: usize) -> Vec<Vec<AutoFades>> {
    app.arr.auto_fades(t, &|id| app.assets[id as usize].samples())
}

/// Copy `id` and paste it at `at` with the real clipboard keys.
pub(super) fn copy_paste(app: &mut App, ctx: &Context, id: (usize, usize, usize), at: u64) {
    app.select_one(id);
    frame_keys(app, ctx, vec![Event::Copy]);
    app.last_click_track = Some(0);
    app.backend.engine.seek_to(at);
    frame_keys(app, ctx, vec![Event::Paste("slooper".into())]);
    settle(app, ctx);
}

type Range = (u64, u64);
type Shared = (Vec<Range>, Option<Range>);

/// What lane 0's first clip fades out over and lane 1's first fades in over.
fn shared(app: &App) -> Shared {
    let f = fades(app, 0);
    (f[0][0].fade_out.clone(), f[1][0].fade_in)
}

fn pair(s: u64, e: u64) -> Shared {
    (vec![(s, e)], Some((s, e)))
}

pub(super) fn at(app: &App, lane: (usize, usize), pos: u64, into: f32) -> Pos2 {
    let r = app.lane_rects.iter().find(|(id, _)| *id == lane).expect("painted lane").1;
    let x = pos as f64 / app.sample_rate as f64 * app.px_per_sec as f64;
    r.left_center() + vec2(x as f32 + into, 0.0)
}

/// Press at the first point, visit the others, release at the last.
pub(super) fn drag(app: &mut App, ctx: &Context, pts: &[Pos2]) {
    let btn = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    frame(app, ctx, vec![Event::PointerMoved(pts[0])]);
    frame(app, ctx, vec![btn(pts[0], true)]);
    for w in pts.windows(2) {
        for i in 1..=4 {
            frame(app, ctx, vec![Event::PointerMoved(w[0].lerp(w[1], i as f32 / 4.0))]);
        }
    }
    frame(app, ctx, vec![btn(*pts.last().unwrap(), false)]);
    settle(app, ctx);
}

#[test]
fn v3060_pasted_overlap_pairs_and_follows_drag_trim_undo_and_delete() {
    let (mut app, ctx, len) = rig("v3060edit");
    copy_paste(&mut app, &ctx, (0, 0, 0), 96_000);
    assert_eq!(app.arr.tracks[0].lanes[1].clips.len(), 1, "paste moved it to a child lane");
    assert_eq!(shared(&app), pair(96_000, len));

    // Drag right, and on the way visit the lane above: it came back, so it
    // is still the same pair.
    let from = at(&app, (0, 1), 96_000, 30.0);
    let up = at(&app, (0, 0), 96_000, 40.0);
    drag(&mut app, &ctx, &[from, up, from + vec2(20.0, 0.0)]);
    let pos = app.arr.tracks[0].lanes[1].clips[0].pos;
    assert!(pos > 96_000, "the clip moved to {pos}");
    assert_eq!(shared(&app), pair(pos, len));

    // Trim the base clip's right edge.
    let edge = at(&app, (0, 0), len, -2.0);
    drag(&mut app, &ctx, &[edge, edge - vec2(12.0, 0.0)]);
    let end = app.arr.tracks[0].lanes[0].clips[0].end(len);
    assert!(end < len && end > pos, "trimmed to {end}");
    assert_eq!(shared(&app), pair(pos, end));

    app.undo_project();
    assert_eq!(shared(&app), pair(pos, len), "undo");
    app.select_one((0, 0, 0));
    app.delete_selection();
    assert_eq!(fades(&app, 0)[1][0], NONE, "the neighbour is gone");
}

#[test]
fn v3060_chosen_lane_is_a_layer_and_so_are_its_copies() {
    let (mut app, ctx, len) = rig("v3060layer");
    copy_paste(&mut app, &ctx, (0, 0, 0), 96_000);
    app.arr.add_lane(0);
    settle(&mut app, &ctx);
    let from = at(&app, (0, 1), 96_000, 30.0);
    let down = at(&app, (0, 2), 96_000, 30.0);
    drag(&mut app, &ctx, &[from, down]);
    assert_eq!(app.arr.tracks[0].lanes[2].clips.len(), 1, "dropped on the third lane");
    assert!(fades(&app, 0).concat().iter().all(|f| *f == NONE), "a layer");

    copy_paste(&mut app, &ctx, (0, 2, 0), 48_000);
    assert_eq!(app.arr.tracks[0].lanes[1].clips.len(), 1);
    assert!(fades(&app, 0).concat().iter().all(|f| *f == NONE), "a copy of a layer");

    // A copy of the base clip still pairs, next to those layers.
    copy_paste(&mut app, &ctx, (0, 0, 0), len - 1_000);
    assert_eq!(fades(&app, 0)[0][0].fade_out, [(len - 1_000, len)]);
}

/// A short clip pasted into a long one lands on a free lane and pairs over its
/// whole length. Copied off a chosen child lane, the same clip is a layer.
#[test]
fn v3060_pasted_clip_inside_a_longer_one_pairs_unless_it_is_a_layer() {
    for (lane, tag) in [(0, "v3060inside"), (2, "v3060insidelayer")] {
        let (mut app, ctx, _) = rig(tag);
        let short = Clip { play_len: Some(10_000), ..app.arr.tracks[0].lanes[0].clips[0] };
        app.arr.insert(1, lane, short);
        copy_paste(&mut app, &ctx, (1, lane, 0), 48_000);
        let c = app.arr.tracks[0].lanes[1].clips[0];
        assert_eq!((c.pos, c.play_len), (48_000, Some(10_000)), "on the free lane");
        let want = if lane == 0 { pair(48_000, 58_000) } else { (vec![], None) };
        assert_eq!(shared(&app), want, "copied from lane {lane}");
    }
}

/// A manual fade on the base clip survives the edits, and so does the
/// automatic one beside it.
#[test]
fn v3060_manual_fade_stays_beside_the_automatic_one() {
    let (mut app, ctx, len) = rig("v3060manual");
    copy_paste(&mut app, &ctx, (0, 0, 0), 96_000);
    app.arr.tracks[0].lanes[0].clips[0].fade_out = 22;
    settle(&mut app, &ctx);
    assert_eq!(shared(&app), pair(96_000, len));
    let from = at(&app, (0, 1), 96_000, 30.0);
    drag(&mut app, &ctx, &[from, from + vec2(20.0, 0.0)]);
    let pos = app.arr.tracks[0].lanes[1].clips[0].pos;
    assert!(pos > 96_000);
    assert_eq!(shared(&app), pair(pos, len));
    assert_eq!(app.arr.tracks[0].lanes[0].clips[0].fade_out, 22);
}

#[test]
fn v3060_pairs_survive_a_reload_and_old_projects_keep_their_layers() {
    let (mut app, ctx, len) = rig("v3060load");
    copy_paste(&mut app, &ctx, (0, 0, 0), 96_000);
    let want = fades(&app, 0);
    assert_eq!(shared(&app), pair(96_000, len));
    let pr = app.build_project("v3060".into());
    let text = serde_json::to_string(&pr).unwrap();
    assert_eq!(text.matches("\"spill\"").count(), 1, "only the moved clip writes it");
    let dir = std::env::temp_dir().join("sp-uity-v3060load");
    let back: Project = serde_json::from_str(&text).unwrap();
    app.apply_load(&dir, &back, &LoadSel::all());
    assert_eq!(fades(&app, 0), want);

    let old: Project = serde_json::from_str(&text.replace("\"spill\":true,", "")).unwrap();
    app.apply_load(&dir, &old, &LoadSel::all());
    assert_eq!(app.arr.tracks[0].lanes[1].clips.len(), 1);
    assert!(fades(&app, 0).concat().iter().all(|f| *f == NONE));
}
