// v3590 (card t_905a85f2): a read-only track shows the live waveform of what
// leaves it, across all its lanes, instead of its clips. Real audio blocks
// feed the painted app.

use super::v1093_native_synth_scroll_pins::run as v3590_paint;
use super::v2460_ninth_slot_pins::{hosted as v3590_host, Rig as V3590Rig};
use egui::epaint::{ClippedShape, Shape};

/// Track 2 is the bus: two lanes with a clip each. Track 1 plays a sine into it.
fn v3590_rig(tag: &str) -> V3590Rig {
    let bus = 1;
    let mut rig = V3590Rig::new(tag);
    let app = &mut rig.app;
    app.show_master = false;
    for (id, name) in ["tone", "parent clip", "child clip"].into_iter().enumerate() {
        let data = vec![0.5; 48_000].into();
        app.assets.push(crate::assets::Asset::audio(id as u32, name.into(), format!("{name}.wav").into(), data, false));
    }
    // Only what is drawn: the engine keeps the rig's own song.
    app.arr = crate::arrange::Arrangement::new();
    app.arr.insert(0, 0, Clip::new(0, 0));
    app.arr.insert(bus, 0, Clip::new(1, 24_000));
    app.arr.add_lane(bus);
    app.arr.insert(bus, 1, Clip::new(2, 48_000));
    app.set_track_route(0, 1 << bus, false);
    app.fx_rows[bus] = vec![v3590_host(0)];
    app.rebuild_fx(bus);
    rig.publish();
    rig.frames(3);
    rig
}

fn v3590_block(app: &App, t: usize) -> egui::Rect {
    app.lane_rects.iter().filter(|(id, _)| id.0 == t).fold(egui::Rect::NOTHING, |r, (_, l)| r.union(*l))
}

fn v3590_shapes(rig: &mut V3590Rig) -> Vec<ClippedShape> {
    v3590_paint(&mut rig.app, &rig.ctx, vec![])
}

/// Everything painted in the lanes of track `t`.
fn v3590_lanes(rig: &mut V3590Rig, t: usize) -> Vec<String> {
    let shapes = v3590_shapes(rig);
    let block = v3590_block(&rig.app, t);
    shapes.iter().filter(|s| block.contains_rect(s.clip_rect)).map(|s| format!("{s:?}")).collect()
}

/// `(x, lowest, highest)` of each waveform column of track `t`, left to right;
/// 1 is the top of the block and -1 its bottom.
fn v3590_wave(rig: &mut V3590Rig, t: usize) -> Vec<[f32; 3]> {
    let shapes = v3590_shapes(rig);
    let block = v3590_block(&rig.app, t);
    let level = |y: f32| (block.center().y - y) / (block.height() * 0.5);
    let mut cols: Vec<[f32; 3]> = shapes
        .iter()
        .filter(|s| block.contains_rect(s.clip_rect))
        .filter_map(|s| match &s.shape {
            Shape::LineSegment { points: [a, b], stroke }
                if stroke.color == crate::kit::active_palette().spec_trace =>
            {
                assert!(s.clip_rect.x_range().contains(a.x), "column at {} is cut off: {:?}", a.x, s.clip_rect);
                Some([a.x, level(a.y.max(b.y)), level(a.y.min(b.y))])
            }
            _ => None,
        })
        .collect();
    cols.sort_by(|a, b| a[0].total_cmp(&b[0]));
    cols
}

fn v3590_names(rig: &mut V3590Rig) -> [bool; 2] {
    ["parent clip", "child clip"].map(|n| !galley_centers(&mut rig.app, &rig.ctx, n, true).is_empty())
}

#[test]
fn v3590_read_only_bus_draws_its_live_output() {
    let bus = 1;
    let mut rig = v3590_rig("v3590-live");
    let engine = rig.app.backend.engine.clone();
    engine.set_transport(true);
    let mut pump = crate::audio::test_output_pump(&engine, 512);
    rig.app.arr.tracks[bus].read_only = true;
    rig.app.arr.tracks[2].read_only = true;
    v3590_shapes(&mut rig);

    // Peaks of the newest 20 columns; each must be what the engine recorded.
    let mut level = |rig: &mut V3590Rig, what: &str| -> f32 {
        for _ in 0..60 {
            pump();
        }
        let cols = v3590_wave(rig, bus);
        let mut want = Vec::new();
        engine.bus_waveform(bus, &mut want, 20);
        assert!(cols.len() >= 100 && want.len() == 20, "{what}: {} columns", cols.len());
        let newest = &cols[cols.len() - 20..];
        for (got, want) in newest.iter().zip(&want) {
            // A silent column is still one point high.
            assert!((got[1] - want[0]).abs() < 0.05 && (got[2] - want[1]).abs() < 0.05, "{what}: {got:?}, want {want:?}");
        }
        let right = v3590_block(&rig.app, bus).right().min(rig.app.grid_vis.right());
        assert!((right - newest[19][0]).abs() < 4.0, "{what}: the newest is at the right edge");
        let silent = v3590_wave(rig, 2);
        assert!(!silent.is_empty() && silent.iter().all(|c| c[2] - c[1] < 0.05), "{what}: track 3 is silent");
        newest.iter().map(|c| c[2]).fold(0.0, f32::max)
    };
    let near = |a: f32, b: f32, what: &str| assert!((a - b).abs() < 0.04, "{what}: {a}, want {b}");
    let full = level(&mut rig, "routed sine");
    assert!(full > 0.15, "the sine shows: {full}");
    let ChainRow::Vst { entry: Some(fx), .. } = &rig.app.fx_rows[bus][0] else { unreachable!() };
    let fx = fx.clone();
    fx.set_param(0, 0.5);
    near(level(&mut rig, "effect down"), 0.5 * full, "the bus effect halves it");
    fx.set_param(0, 1.0);
    let gain = rig.app.trk_gain[0];
    rig.app.set_trk_gain(0, gain - 28);
    near(level(&mut rig, "gain down"), 0.5 * full, "6 dB less gain halves it");
    engine.set_track_on(bus, false);
    near(level(&mut rig, "muted"), 0.0, "mute flattens it");
    let cols = v3590_wave(&mut rig, bus);
    let older = &cols[cols.len() - 200..cols.len() - 130];
    assert!(older.iter().any(|c| c[2] > 0.3 * full), "what was heard before has moved left");
}

#[test]
fn v3590_read_only_view_hides_the_clips_and_switching_back_shows_them() {
    let bus = 1;
    let mut rig = v3590_rig("v3590-back");
    v3590_shapes(&mut rig);
    let was = [0, bus, 2].map(|t| v3590_lanes(&mut rig, t));
    let (arr, rects) = (rig.app.arr.clone(), rig.app.lane_rects.clone());
    let whole = v3590_block(&rig.app, bus);
    assert_eq!(v3590_names(&mut rig), [true, true]);

    rig.app.arr.tracks[bus].read_only = true;
    let on = [0, bus, 2].map(|t| v3590_lanes(&mut rig, t));
    assert!(on[0] == was[0] && on[2] == was[2], "the other tracks look the same");
    assert_eq!(v3590_names(&mut rig), [false, false]);
    assert_eq!(galley_centers(&mut rig.app, &rig.ctx, "T2 live output", true).len(), 1, "one label for all lanes");
    let split = |rig: &mut V3590Rig| v3590_shapes(rig).iter().filter(|s| matches!(&s.shape, Shape::Rect(r) if r.fill == COL_LANE_DIVIDER)).count();
    assert_eq!(split(&mut rig), 0, "no lane divider across the picture");
    v3590_shapes(&mut rig);
    assert_eq!(v3590_block(&rig.app, bus), whole, "the same area");
    assert_eq!(rig.app.lane_rects, rects, "every lane keeps its place");

    rig.app.arr.tracks[bus].read_only = false;
    let back = [0, bus, 2].map(|t| v3590_lanes(&mut rig, t));
    assert!(back == was, "the clips are back");
    assert_eq!(split(&mut rig), 1, "and the divider");
    assert_eq!((&rig.app.arr, &rig.app.lane_rects), (&arr, &rects));
}

/// A click still selects a clip of a read-only track, on any lane, and its
/// outline shows over the waveform.
#[test]
fn v3590_a_selected_clip_is_outlined_over_the_waveform() {
    let bus = 1;
    let mut rig = v3590_rig("v3590-select");
    rig.app.px_per_sec = 100.0;
    // Relative to the block: selecting opens a row above the grid.
    let outlines = |rig: &mut V3590Rig| -> Vec<egui::Rect> {
        let shapes = v3590_shapes(rig);
        let block = v3590_block(&rig.app, bus);
        let of = |s: &ClippedShape| match &s.shape {
            Shape::Rect(r) if r.stroke.color == COL_CLIP_SEL && block.contains_rect(s.clip_rect) => {
                Some(r.rect.translate(egui::vec2(0.0, -block.top())))
            }
            _ => None,
        };
        shapes.iter().filter_map(of).collect()
    };
    let mut seen = Vec::new();
    for on in [false, true] {
        rig.app.arr.tracks[bus].read_only = on;
        rig.app.deselect_clips();
        rig.frames(30);
        assert!(outlines(&mut rig).is_empty());
        let lane = rig.app.lane_rects.iter().find(|(id, _)| *id == (bus, 1)).expect("child lane").1;
        let at = egui::pos2(lane.left() - rig.app.hscroll + 150.0, lane.center().y);
        for down in [true, false] {
            frame_keys(&mut rig.app, &rig.ctx, vec![moved(at), btn(at, egui::PointerButton::Primary, down)]);
        }
        assert_eq!(rig.app.sel_clips, [(bus, 1, 0)], "read-only {on}");
        rig.frames(2);
        seen.push(outlines(&mut rig));
    }
    assert_eq!(seen[0].len(), 1);
    assert_eq!(seen[0], seen[1], "the same outline either way");
}

/// A track's own gain scales its own clips and not what other tracks send it
/// (MIXER-ROUTING.md § 4.2). The picture says the same as the speakers.
#[test]
fn v3590_own_gain_shows_exactly_as_far_as_it_is_heard() {
    let bus = 1;
    let mut rig = v3590_rig("v3590-own-gain");
    let engine = rig.app.backend.engine.clone();
    let unity = rig.app.trk_gain[bus];
    rig.app.arr.tracks[bus].read_only = true;
    rig.frames(1);
    // The sine on the bus itself, then on track 1, which feeds the bus.
    for (player, factor) in [(bus, 0.5), (0, 1.0)] {
        let sine: Vec<f32> = (0..480_000).map(|i| (i as f32 * 0.05).sin() * 0.3).collect();
        let mut arr = crate::arrange::Arrangement::new();
        arr.insert(player, 0, Clip::new(0, 0));
        engine.set_project(Arc::new(vec![Arc::from(sine)]), Arc::new(arr), 480_000);
        engine.set_transport(true);
        let mut pump = crate::audio::test_output_pump(&engine, 512);
        // The peak heard, and the highest point drawn for the same blocks.
        let mut level = |rig: &mut V3590Rig, gain: u8| -> [f32; 2] {
            rig.app.set_trk_gain(bus, gain);
            for _ in 0..60 {
                pump();
            }
            let heard = (0..10).map(|_| pump()).fold(0.0, f32::max);
            let cols = v3590_wave(rig, bus);
            [heard, cols[cols.len() - 20..].iter().map(|c| c[2]).fold(0.0, f32::max)]
        };
        let (full, down) = (level(&mut rig, unity), level(&mut rig, unity - 28));
        for (what, full, down) in [("heard", full[0], down[0]), ("drawn", full[1], down[1])] {
            assert!(full > 0.15, "player {player}, {what}: {full}");
            assert!((down - factor * full).abs() < 0.03, "player {player}, {what}: {down}, want {factor} x {full}");
        }
    }
}

/// Every read-only track records, seen or not, and no other track does.
#[test]
fn v3590_only_read_only_tracks_record_their_output() {
    let bus = 1;
    let mut rig = v3590_rig("v3590-record");
    let engine = rig.app.backend.engine.clone();
    let mut pump = crate::audio::test_output_pump(&engine, 512);
    let mut recorded = |rig: &mut V3590Rig| -> Vec<usize> {
        rig.frames(1);
        pump();
        let mut cols = Vec::new();
        (0..MAX_LOOPS).filter(|&t| engine.bus_waveform(t, &mut cols, 8) > 0).collect()
    };
    rig.app.n_tracks = 12;
    assert_eq!(recorded(&mut rig), Vec::<usize>::new());
    rig.app.arr.tracks[bus].read_only = true;
    rig.app.arr.tracks[11].read_only = true;
    assert_eq!(recorded(&mut rig), [bus, 11]);
    let last = v3590_block(&rig.app, 11);
    assert!(last.top() > rig.app.grid_vis.bottom(), "track 12 is scrolled out (premise): {last:?}");
    rig.app.arr.tracks[bus].read_only = false;
    assert_eq!(recorded(&mut rig), [11]);
}

/// At every height a track can have, the view keeps the block's size and
/// stays inside it.
#[test]
fn v3590_view_fits_the_smallest_track() {
    let bus = 1;
    let mut rig = v3590_rig("v3590-small");
    rig.app.arr.tracks[bus].read_only = true;
    rig.frames(1);
    let engine = rig.app.backend.engine.clone();
    engine.set_transport(true);
    let mut pump = crate::audio::test_output_pump(&engine, 512);
    for _ in 0..20 {
        pump();
    }
    for h in [1.0, 2.0, 5.0, 300.0] {
        rig.app.set_track_h(bus, h);
        rig.frames(1);
        let cols = v3590_wave(&mut rig, bus);
        assert!(cols.len() >= 40, "{h}: {} columns", cols.len());
        assert!((v3590_block(&rig.app, bus).height() - h).abs() < 0.01, "{h}");
        assert!(h < 5.0 || cols.iter().all(|c| c[1] >= -1.0 && c[2] <= 1.0), "{h}");
    }
}
