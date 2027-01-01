// v3290 (card t_79199012): overlapping audio clips crossfade by the global
// setting, once, and playback, export and selection export agree.

const V3290_LEN: u64 = 12_000;

/// Track 0 with flat clips: clip n sits on `lane` and plays at level n + 1, so
/// a sum tells which clip contributed what.
fn v3290_engine(clips: &[(usize, Clip)]) -> Arc<Engine> {
    let e = Engine::new();
    e.set_sample_rate(48_000);
    let mut arr = Arrangement::new();
    for (n, (lane, c)) in clips.iter().enumerate() {
        arr.insert(0, *lane, Clip { asset: n as u32, ..*c });
    }
    let assets = (0..clips.len()).map(|n| vec![(n + 1) as f32; 4_000].into()).collect();
    e.set_project(Arc::new(assets), Arc::new(arr), V3290_LEN);
    e
}

fn v3290_at(pos: u64, len: u64) -> Clip {
    Clip { play_len: Some(len), ..Clip::new(0, pos) }
}

/// The project through every mixer, checked to be the same samples: real
/// callback blocks, the project, the track and the selection of all clips.
fn v3290_heard(e: &Arc<Engine>) -> Vec<f32> {
    let export = e.render_project().expect("clips exist");
    assert_eq!(export, e.render_track(0).unwrap(), "track export");
    let arr = e.arrangement();
    let ids: Vec<_> = (0..arr.tracks[0].lanes.len())
        .flat_map(|k| (0..arr.tracks[0].lanes[k].clips.len()).map(move |c| (0, k, c)))
        .collect();
    let (from, sel) = e.render_selection(&ids).unwrap();
    let same = |a: &[f32], b: &[f32]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-5);
    assert!(same(&sel, &export[from as usize..]), "selection export");

    let mut p = v117_proc(e);
    e.set_transport(true);
    let io = V117Io { out: vec![0.0; 512] };
    let mut midi = Vec::new();
    for _ in 0..2 {
        p.process_block(512, &mut midi, &io); // sizes the callback's buffers
    }
    e.seek_to(0);
    let mut live = Vec::new();
    while live.len() + 512 <= V3290_LEN as usize {
        let allocs = crate::testing_alloc::allocs_during(|| p.process_block(512, &mut midi, &io));
        assert_eq!(allocs, 0, "the callback allocates at {}", live.len());
        live.extend_from_slice(&io.out);
    }
    e.set_transport(false);
    assert!(same(&live, &export), "playback");
    export
}

/// How far into `[start, end)` sample `s` is, 0..1.
fn v3290_t(s: u64, start: u64, end: u64) -> f32 {
    (s - start) as f32 / (end - start) as f32
}

/// The centre pan costs a rounding step, so full level is not exactly 1.
#[track_caller]
fn v3290_near(got: f32, want: f32, what: &str) {
    assert!((got - want).abs() < 1e-5, "{what}: {got} for {want}");
}

#[test]
fn v3290_overlaps_follow_root_or_the_chosen_curve_exactly_once() {
    use crate::xfcurve::{weights, XfCurve};
    let spill = Clip { spill: true, ..v3290_at(3_000, 4_000) };
    for (lane, second) in [(0, v3290_at(3_000, 4_000)), (1, spill)] {
        let e = v3290_engine(&[(0, v3290_at(1_000, 4_000)), (lane, second)]);
        // Untouched engine: Root, spelled out.
        let out = v3290_heard(&e);
        for s in [3_000, 3_001, 3_500, 4_000, 4_999] {
            let t = v3290_t(s, 3_000, 5_000);
            let want = (1.0 - t).sqrt() + 2.0 * t.sqrt();
            assert!((out[s as usize] - want).abs() < 1e-4, "root, lane {lane} at {s}: {}", out[s as usize]);
        }
        v3290_near(out[2_999], 1.0, "full level before");
        v3290_near(out[5_000], 2.0, "full level after");
        for curve in XfCurve::BUILTINS {
            e.set_auto_xf(true, curve);
            let out = v3290_heard(&e);
            for s in [3_000, 3_500, 4_200, 4_999] {
                let (a, b) = weights(curve, &[], v3290_t(s, 3_000, 5_000));
                assert!((out[s as usize] - (a + 2.0 * b)).abs() < 1e-4, "{curve:?}, lane {lane} at {s}");
            }
        }
        // A curve the track has of its own beats the global one.
        e.set_clip_xf(0, XfCurve::Linear.id(), Arc::new([]));
        assert!((v3290_heard(&e)[4_000] - 1.5).abs() < 1e-4, "the track's own curve");
    }
}

#[test]
fn v3290_off_adds_plainly_and_manual_fades_stay() {
    use crate::xfcurve::XfCurve;
    let faded = Clip { fade_out: 1_000, ..v3290_at(1_000, 4_000) };
    let e = v3290_engine(&[(0, faded), (0, v3290_at(3_000, 4_000))]);
    let manual = |s: u64| if s < 4_000 { 1.0 } else { (5_000 - s) as f32 / 1_000.0 };
    // On: the automatic fade once and the manual one once, in playback and
    // every export.
    let out = v3290_heard(&e);
    for s in [3_200, 4_000, 4_500] {
        let t = v3290_t(s, 3_000, 5_000);
        let want = manual(s) * (1.0 - t).sqrt() + 2.0 * t.sqrt();
        assert!((out[s as usize] - want).abs() < 1e-4, "on, at {s}: {} for {want}", out[s as usize]);
    }
    // Off wins over a track's own curve too: no automatic fade anywhere.
    e.set_clip_xf(0, XfCurve::Sine.id(), Arc::new([]));
    e.set_auto_xf(false, XfCurve::Root);
    let out = v3290_heard(&e);
    for s in [2_000, 3_000, 3_200, 4_500, 6_000] {
        let a = if s < 5_000 { manual(s) } else { 0.0 };
        let b = if s >= 3_000 { 2.0 } else { 0.0 };
        assert!((out[s as usize] - (a + b)).abs() < 1e-5, "off, at {s}: {}", out[s as usize]);
    }
}

#[test]
fn v3290_layers_add_and_every_short_clip_inside_a_long_one_fades() {
    // Seven clips inside one: the callback used to stop after four.
    let mut clips = vec![(0, v3290_at(0, 4_000))];
    clips.extend((0..7).map(|n| (1, Clip { spill: true, ..v3290_at(200 + n * 500, 300) })));
    let out = v3290_heard(&v3290_engine(&clips));
    for n in 0..7u64 {
        let (start, s) = (200 + n * 500, 275 + n * 500);
        let t = v3290_t(s, start, start + 300);
        let want = (1.0 - t).sqrt() + (n + 2) as f32 * t.sqrt();
        assert!((out[s as usize] - want).abs() < 1e-4, "clip {n}: {} for {want}", out[s as usize]);
        v3290_near(out[start as usize + 310], 1.0, "back at full level");
    }
    // The same clips on a lane somebody chose only add.
    clips.iter_mut().for_each(|c| c.1.spill = false);
    v3290_near(v3290_heard(&v3290_engine(&clips))[275], 3.0, "layers");
}

/// A selection is exported without the clips left out of it.
#[test]
fn v3290_unselected_clip_fades_nothing() {
    let e = v3290_engine(&[(0, v3290_at(1_000, 4_000)), (0, v3290_at(3_000, 4_000))]);
    let (from, out) = e.render_selection(&[(0, 0, 1)]).unwrap();
    assert_eq!(from, 3_000);
    out.iter().for_each(|x| v3290_near(*x, 2.0, "alone"));
}
