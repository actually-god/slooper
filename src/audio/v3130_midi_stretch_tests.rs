// v3130 (card t_6a684918): a stretched MIDI clip plays its notes, note lengths and
// bends in stretched time. Only that placement changes: not the pattern, not
// another clip of it.

use crate::arrange::Stretch;
use crate::tempo::TickCtx;

type V3130Ev = (u64, u8, u8, u8, u8);

/// 120 BPM at 48 kHz: 50 samples a tick, 4 beats = 96,000 samples. Two plain
/// notes, one with a drawn curve, and one event in every controller lane.
fn v3130_pattern() -> Pattern {
    let mut p = Pattern::new(120);
    p.len_ticks = 1920;
    p.notes = vec![v1860_note(0, 240, None), v1860_note(480, 480, Some(0)), v1860_note(1440, 240, None)];
    p.note_bends = vec![NoteBend::new([(0.0, 0.0), (1.0, 1200.0)])];
    p.bends = vec![Bend { ch: 0, val: 10_000, at: 1200 }];
    p.ccs = vec![Cc { at: 1000, ch: 0, num: 1, val: 5 }];
    p.press = vec![Press { at: 1100, ch: 0, val: 6 }];
    p.polys = vec![Poly { at: 1500, ch: 0, note: 60, val: 7 }];
    p
}

/// What `clips` of `p` play, by time: from the export stager, then from the live
/// one in blocks of `block`.
fn v3130_played(p: &Pattern, clips: &[Clip], tc: TickCtx, block: u64) -> [Vec<V3130Ev>; 2] {
    let (mut export, mut live) = (Vec::new(), Vec::new());
    let mut arr = Arrangement::new();
    for cl in clips {
        stage_midi_events(p, cl, 48_000, tc, &mut export);
        arr.insert(0, 0, *cl);
    }
    let (regions, cache) = (vec![p.curve_regions()], vec![Some(Arc::new(p.clone()))]);
    let (mut ev, mut ring) = (Vec::new(), 0);
    for at in (0..600_000).step_by(block as usize) {
        ev.clear();
        stage_track_events(
            0, &arr, &cache, &regions, &[], false, true, at, at + block, block as usize, 48_000, tc, &mut ev, &mut ring,
        );
        live.extend(ev.iter().map(|e| (at + e.0 as u64, e.1, e.2, e.3, e.4)));
    }
    export.sort_unstable();
    live.sort_unstable();
    [export, live]
}

/// (time, kind) of everything except the drawn curve.
fn v3130_times(ev: &[V3130Ev]) -> Vec<(u64, u8)> {
    ev.iter().filter(|e| e.1 != KIND_CURVE).map(|e| (e.0, e.1)).collect()
}

/// The curve's value at `s`.
fn v3130_curve_at(ev: &[V3130Ev], s: u64) -> f32 {
    ev.iter().rfind(|e| e.1 == KIND_CURVE && e.0 <= s).map_or(0.0, |e| curve_st(e.3, e.4))
}

#[test]
fn v3130_one_stretched_clip_scales_notes_lengths_and_bends() {
    let p = v3130_pattern();
    let alen = p.len_samples(48_000);
    let (first, second) = (Clip::new(0, 10_000), Clip::new(0, 300_000));
    let tc = TickCtx::legacy();
    let alone = v3130_played(&p, &[second], tc, 512);
    let plain = v3130_played(&p, &[first], tc, 512);
    for (num, den) in [(1, 2), (2, 1), (3, 2)] {
        let long = first.stretch_right_to(10_000 + alen * num / den, alen);
        let played = v3130_played(&p, &[long, second], tc, 512);
        for i in 0..2 {
            let (ours, other): (Vec<V3130Ev>, Vec<V3130Ev>) = played[i].iter().partition(|e| e.0 < 300_000);
            assert!(other == alone[i], "the other clip plays as if it were alone");
            let want: Vec<_> =
                v3130_times(&plain[i]).iter().map(|(s, k)| (10_000 + (s - 10_000) * num / den, *k)).collect();
            assert_eq!(want.len(), 10);
            assert_eq!(v3130_times(&ours), want, "{num}/{den}: every start, end and controller");
            // The curve has the same value at the same part of the note.
            for part in 0..=20 {
                let at = |n: u64, d: u64| 10_000 + 24_000 * n / d + 1_200 * part * n / d;
                let (a, b) = (v3130_curve_at(&plain[i], at(1, 1)), v3130_curve_at(&ours, at(num, den)));
                assert!((a - b).abs() < 0.01, "{num}/{den} part {part}: {a} became {b}");
            }
            let half = v3130_curve_at(&ours, 10_000 + 36_000 * num / den);
            assert!((half - 6.0).abs() < 0.01, "halfway up at half time: {half}");
        }
        assert!(played[0] == played[1], "playback and export agree");
    }
    assert_eq!(p, v3130_pattern(), "the pattern is untouched");
}

/// The exported pitch line of a glide, and the note it bends, move together.
#[test]
fn v3130_exported_bends_scale_with_the_clip() {
    let mut p = v3130_pattern();
    p.bends.clear();
    p.notes = vec![v1860_note(480, 960, None)];
    p.bend_segs = vec![BendSeg { t0: 480, t1: 1440, v0: 0.0, v1: 12.0, curve: 0.0 }];
    p.bake_bends();
    let note = |cl: &Clip| BentNote::new(&p, cl, 0, 48_000, TickCtx::legacy()).unwrap();
    let (a, b) = (note(&Clip::new(0, 0)), note(&Clip::new(0, 0).stretch_right_to(192_000, 96_000)));
    assert_eq!((a.on, a.bend.len(), b.on, b.bend.len()), (24_000, 48_001, 48_000, 96_001));
    for i in (0..48_000).step_by(1_000) {
        assert!((a.bend[i] - b.bend[2 * i]).abs() < 0.01, "sample {i}: {} became {}", a.bend[i], b.bend[2 * i]);
    }
    assert!((b.bend[48_000] - 6.0).abs() < 0.1);
}

/// A clip that follows the tempo map scales what the map gives it.
#[test]
fn v3130_a_clip_on_the_tempo_map_scales_too() {
    let map = {
        let mut m = crate::tempo::TempoMap::single(120, 4, 3);
        let b = m.insert(1).unwrap();
        m.set(b, 60, 4, 4, 3).unwrap();
        m.compile(48_000)
    };
    let tc = TickCtx::new(Some(&map), 48_000);
    let mut p = v3130_pattern();
    p.len_ticks = 3840;
    p.notes.push(v1860_note(1800, 960, None)); // across the tempo change
    let cl = Clip { follow: crate::tempo::Follow::Rhythm, cut: 12_000, ..Clip::new(0, 0) };
    let plain = v3130_times(&v3130_played(&p, &[cl], tc, 512)[0]);
    assert!(plain.iter().any(|e| e.0 > 96_000), "the map is in use");
    let wide = v3130_played(&p, &[Clip { stretch: Stretch::from((2, 1)), ..cl }], tc, 512);
    assert_eq!(v3130_times(&wide[0]), plain.iter().map(|e| (2 * e.0, e.1)).collect::<Vec<_>>());
    assert!(wide[0] == wide[1]);
}

/// A stretched clip split on a note, or just after it, plays every note once.
#[test]
fn v3130_splitting_a_stretched_clip_keeps_every_note() {
    let mut p = Pattern::new(97); // ticks fall between samples
    p.len_ticks = 1920;
    p.notes = (0..64).map(|i| v1860_note(i * 30, 30, None)).collect();
    let alen = p.len_samples(48_000);
    let ons = |clips: &[Clip]| -> Vec<u64> {
        let [export, live] = v3130_played(&p, clips, TickCtx::legacy(), 8_192);
        assert_eq!(export, live);
        export.iter().filter(|e| e.1 == 3).map(|e| e.0).collect()
    };
    for span in [alen / 3, 61_111, alen - 1, alen, alen + 1, 2 * alen + 7] {
        let cl = Clip::new(0, 5_000).stretch_right_to(5_000 + span, alen);
        let whole = ons(&[cl]);
        assert_eq!(whole.len(), 64);
        for (k, after) in (1..62).flat_map(|k| [(k, 0), (k, 1)]) {
            // Twice, so the second split starts from a trimmed clip.
            let (a, rest) = cl.split_at(whole[k] + after, alen).unwrap();
            let (b, c) = rest.split_at(whole[k + 1] + after, alen).unwrap();
            let split = ons(&[a, b, c]);
            assert_eq!(split.len(), 64, "span {span}, split {after} after note {k}");
            let off = split.iter().zip(&whole).map(|(x, y)| x.abs_diff(*y)).max().unwrap();
            assert!(off <= 1 + 2 * span / alen, "span {span}, split at note {k}: a note moved {off} samples");
        }
    }
}

/// A clip trimmed by more than its start position used to play late.
#[test]
fn v3130_a_trimmed_clip_near_the_song_start_plays_on_time() {
    let p = v3130_pattern();
    for stretch in [Stretch::default(), Stretch::from((2, 1))] {
        let cl = Clip { cut: 24_000, stretch, ..Clip::new(0, 1_000) };
        for ev in v3130_played(&p, &[cl], TickCtx::legacy(), 512) {
            let want = [1_000, 1_000 + stretch.to_timeline(48_000)];
            assert_eq!(ev.iter().filter(|e| e.1 == 3).map(|e| e.0).collect::<Vec<_>>(), want);
        }
    }
}

/// A note still sounding where its clip ends is released in playback, as it is in
/// the export. It used to hang when its end fell in a later block.
#[test]
fn v3130_a_note_outlasting_its_clip_is_released() {
    let mut p = Pattern::new(120);
    p.len_ticks = 1920;
    p.notes = vec![v1860_note(0, 960, None), v1860_note(1440, 480, None)];
    for stretch in [Stretch::default(), Stretch::from((2, 1))] {
        let cut_short = Clip { play_len: Some(10_000), stretch, ..Clip::new(0, 0) };
        let [export, live] = v3130_played(&p, &[cut_short], TickCtx::legacy(), 512);
        assert_eq!(live, [(0, 3, 0, 60, 100), (stretch.to_timeline(48_000), 0, 0, 60, 0)]);
        assert_eq!(live, export);
        // The last note ends with the clip, on the first sample of a block.
        let whole = Clip { stretch, ..Clip::new(0, 0) };
        let [export, live] = v3130_played(&p, &[whole], TickCtx::legacy(), 500);
        assert_eq!(live.last(), Some(&(stretch.to_timeline(96_000), 0, 0, 60, 0)));
        assert_eq!(live, export);
    }
    // Its drawn curve stops with the clip, in playback as in the export.
    p.notes = vec![v1860_note(0, 960, Some(0))];
    p.note_bends = vec![NoteBend::new([(0.0, 0.0), (1.0, 1200.0)])];
    for stretch in [Stretch::default(), Stretch::from((2, 1))] {
        let cut_short = Clip { play_len: Some(10_000), stretch, ..Clip::new(0, 0) };
        let [export, live] = v3130_played(&p, &[cut_short], TickCtx::legacy(), 500);
        assert!(live.iter().any(|e| e.1 == KIND_CURVE));
        assert!(live.iter().all(|e| e.1 != KIND_CURVE || e.0 < 10_000), "no curve after the clip");
        assert!(live == export);
    }
    // A note that starts inside a block and ends exactly where the block does.
    p.notes = vec![v1860_note(2, 8, None)];
    let [export, live] = v3130_played(&p, &[Clip::new(0, 0)], TickCtx::legacy(), 500);
    assert_eq!(live, [(100, 3, 0, 60, 100), (500, 0, 0, 60, 0)]);
    assert_eq!(live, export);
}

/// Stopping a roll preview leaves the same note alone while a stretched clip
/// holds it, even after that clip's end.
#[test]
fn v3130_preview_release_spares_a_stretched_clip_note() {
    let mut r = v1313_rig();
    let mut p = Pattern::new(120);
    p.notes = vec![v1860_note(0, 10, None)]; // 500 samples, stretched to 50,000
    let cl = Clip { play_len: Some(100), stretch: Stretch::from((100, 1)), ..Clip::new(0, 0) };
    let mut arr = Arrangement::new();
    arr.insert(0, 0, cl);
    r.e.set_midi_assets(Arc::new(vec![Some(Arc::new(p))]));
    r.e.set_project(Arc::new(Default::default()), Arc::new(arr), 96_000);
    r.e.set_transport(true);
    (0..3).for_each(|_| r.run(&[]));
    assert_eq!(r.take()[0], vec![V1313_ON]);
    r.e.play_audition(0, v1520_hold(60), None);
    r.run(&[]);
    r.e.stop_audition();
    (0..2).for_each(|_| r.run(&[]));
    let got = r.take()[0].clone();
    assert!(!got.iter().any(|m| m[0] == 0x80), "{got:?}");
}

/// Through the audio callback, into a plugin: the note starts and ends at the
/// stretched time, and nothing allocates.
#[test]
fn v3130_the_audio_callback_plays_the_stretched_clip() {
    let heard = |span: u64| {
        let synth = Arc::new(V1930Synth::new(0, 0));
        let e = v1650_song(synth.clone(), &[(960, 65)], false);
        let mut arr = Arrangement::new();
        arr.insert(0, 0, Clip::new(0, 0).stretch_right_to(span, 240_000));
        e.set_project(Arc::new(vec![]), Arc::new(arr), span);
        // No note edge falls on a block edge, where this fake plugin is deaf.
        let mut pump = test_synth_pump(&e, 700);
        let mut none = Vec::new();
        (0..4).for_each(|_| pump(&mut none));
        // The fake plugin logs what it hears: make room before counting.
        synth.state.lock().unwrap().msgs = Vec::with_capacity(1_000);
        synth.tps.lock().unwrap().reserve(10_000);
        e.set_transport(true);
        let allocs = crate::testing_alloc::allocs_during(|| (0..span / 700).for_each(|_| pump(&mut none)));
        assert_eq!(allocs, 0);
        let msgs = synth.state.lock().unwrap().msgs.clone();
        let at = |status: u8| msgs.iter().find(|m| m.1[0] & 0xF0 == status && m.1[1] == 65).expect("played").0;
        (at(0x90), at(0x80) - at(0x90))
    };
    let (a, b) = (heard(240_000), heard(480_000));
    assert_eq!((a.1, b.1), (48_000, 96_000), "the note lasts twice as long");
    assert_eq!(b.0 - a.0, 48_000, "and starts twice as late");
}
