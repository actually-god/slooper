// v1860 (card t_81b7b400): a recorded pitch wheel and a drawn pitch curve stay
// apart in a saved pattern, and only the wheel plays as wheel messages.

use crate::midipat::{st_to_bend, Bend, BendSeg, Note, NoteBend, Pattern};

fn v1860_note(start: u32, len: u32, bend: Option<u32>) -> Note {
    Note { ch: 0, note: 60, vel: 100, press: 0, start, len, bend }
}

/// A wheel ride from 0 to 5.13 st between two ticks.
fn v1860_ride(ch: u8, from: u32, to: u32) -> Vec<Bend> {
    (0..=40)
        .map(|i| Bend { ch, val: st_to_bend(5.13 * i as f32 / 40.0), at: from + (to - from) * i / 40 })
        .collect()
}

fn v1860_reload(p: &Pattern) -> Pattern {
    let f = std::env::temp_dir().join(format!("sp-v1860-{}.mid", std::process::id()));
    p.save_mid(&f).unwrap();
    let q = Pattern::load_mid(&f).unwrap();
    std::fs::remove_file(&f).ok();
    q
}

/// A file as an older slooper wrote it: text records, then timed events.
fn v1860_old_file(texts: &[&str], notes: &[Note], wheel: &[Bend]) -> Pattern {
    let mut ev: Vec<(u32, Vec<u8>)> = Vec::new();
    for n in notes {
        ev.push((n.start, vec![0x90 | n.ch, n.note, n.vel]));
        ev.push((n.start + n.len, vec![0x80 | n.ch, n.note, 0]));
    }
    ev.extend(wheel.iter().map(|b| (b.at, vec![0xE0 | b.ch, (b.val & 0x7F) as u8, (b.val >> 7) as u8])));
    ev.sort_by_key(|e| (e.0, e.1[0] >> 4));
    let vlq = |v: u32| [((v >> 21) | 0x80) as u8, ((v >> 14) | 0x80) as u8, ((v >> 7) | 0x80) as u8, (v & 0x7F) as u8];
    let mut tr = Vec::new();
    for t in texts {
        tr.extend([0, 0xFF, 1]);
        tr.extend(vlq(t.len() as u32));
        tr.extend(t.as_bytes());
    }
    let mut last = 0;
    for (at, bytes) in ev {
        tr.extend(vlq(at - last));
        tr.extend(bytes);
        last = at;
    }
    tr.extend([0, 0xFF, 0x2F, 0]);
    let mut out = b"MThd\0\0\0\x06\0\0\0\x01\x01\xE0MTrk".to_vec();
    out.extend((tr.len() as u32).to_be_bytes());
    out.extend(tr);
    let f = std::env::temp_dir().join(format!("sp-v1860old-{}.mid", std::process::id()));
    std::fs::write(&f, out).unwrap();
    let p = Pattern::load_mid(&f).unwrap();
    std::fs::remove_file(&f).ok();
    p
}

/// (sample, channel, value) of every wheel message, and the number of curve
/// events: from the export stager, then from the live one.
#[allow(clippy::type_complexity)]
fn v1860_played(p: &Pattern) -> [(Vec<(u64, u8, u16)>, usize); 2] {
    let split = |ev: Vec<(u64, u8, u8, u8, u8)>| {
        let wheel = ev.iter().filter(|e| e.1 == 5).map(|e| (e.0, e.2, (e.4 as u16) << 7 | e.3 as u16));
        (wheel.collect(), ev.iter().filter(|e| e.1 == KIND_CURVE).count())
    };
    let tc = crate::tempo::TickCtx::legacy();
    let mut offline = Vec::new();
    stage_midi_events(p, &Clip::new(0, 0), 48_000, tc, &mut offline);
    let mut arr = Arrangement::new();
    arr.insert(0, 0, Clip::new(0, 0));
    let (regions, cache) = (vec![p.curve_regions()], vec![Some(Arc::new(p.clone()))]);
    let (mut live, mut ring) = (Vec::new(), 0);
    let end = 480_000;
    stage_track_events(
        0, &arr, &cache, &regions, &[], false, true, 0, end, end as usize, 48_000, tc, &mut live, &mut ring,
    );
    [split(offline), split(live.into_iter().map(|e| (e.0 as u64, e.1, e.2, e.3, e.4)).collect())]
}

fn v1860_wheel_samples(wheel: &[Bend]) -> Vec<(u64, u8, u16)> {
    wheel.iter().map(|b| (b.at as u64 * 50, b.ch, b.val)).collect() // 120 BPM, 48 kHz
}

#[test]
fn v1860_recorded_wheel_survives_two_reloads() {
    for ch in [0, 3] {
        let mut p = Pattern::new(120);
        p.notes = vec![v1860_note(0, 960, None), v1860_note(960, 480, None)];
        p.bends = v1860_ride(ch, 100, 900);
        // Two messages on one tick: the last one holds, whatever its bytes.
        p.bends.push(Bend { ch, val: 9000, at: 1000 });
        p.bends.push(Bend { ch, val: 8192, at: 1000 });
        let q = v1860_reload(&v1860_reload(&p));
        assert_eq!(q.bends, p.bends, "every wheel message, in order");
        assert_eq!(q, p, "and nothing else appeared");
        for (wheel, curve) in v1860_played(&q) {
            assert_eq!(wheel, v1860_wheel_samples(&p.bends), "the wheel plays as recorded");
            assert_eq!(curve, 0);
        }
    }
}

#[test]
fn v1860_saved_curve_loads_without_wheel_messages() {
    let mut p = Pattern::new(120);
    p.notes = vec![v1860_note(0, 480, Some(0)), v1860_note(480, 480, None)];
    p.note_bends = vec![NoteBend::new([(0.0, 0.0), (1.0, 300.0)])];
    assert!(p.bake_bends_for_export().iter().any(|b| b.at == 480), "the file does hold one at the note end");
    let q = v1860_reload(&v1860_reload(&p));
    assert_eq!(q, p);
    let before = v1860_played(&p);
    assert!(before[0].1 > 100, "the curve plays");
    for ((wheel, curve), was) in v1860_played(&q).into_iter().zip(before) {
        assert_eq!(wheel, [], "no wheel message, at the note end or anywhere");
        assert_eq!(curve, was.1, "the curve still plays");
    }
}

#[test]
fn v1860_wheel_curve_and_glide_reload_side_by_side() {
    let mut p = Pattern::new(120);
    p.notes = vec![v1860_note(0, 480, Some(0)), v1860_note(480, 480, None)];
    p.note_bends = vec![NoteBend::new([(0.0, 0.0), (1.0, 300.0)])];
    p.bends = v1860_ride(0, 400, 900); // starts inside the curved note
    p.bend_segs = vec![BendSeg { t0: 1200, v0: 0.0, t1: 1440, v1: 2.0, curve: 0.0 }];
    p.bake_bends();
    let q = v1860_reload(&v1860_reload(&p));
    assert_eq!(q, p);
    // Editing a note re-bakes the glides. The wheel is not theirs to rebuild.
    let mut edited = q;
    edited.notes.pop();
    edited.bake_bends();
    assert_eq!(edited.bends, p.bends);
}

#[test]
fn v1860_wheel_edited_as_glides_keeps_its_channel_and_stays_glides() {
    let mut p = Pattern::new(120);
    p.notes = vec![v1860_note(0, 960, None)];
    p.bends = v1860_ride(3, 100, 900);
    let shown = p.strip_segs().into_owned();
    assert_eq!((shown.len(), p.bend_segs.len()), (40, 0), "shown, not converted");
    p.wheel_to_glides();
    assert_eq!((&p.bend_segs, p.bends.len()), (&shown, 0));
    let q = v1860_reload(&v1860_reload(&p));
    assert_eq!((q.bend_segs.len(), q.bends.len(), q.notes[0].bend), (40, 0, None));
    assert!(q.glide_bends.iter().all(|b| b.ch == 3), "still on the recorded channel");
    let top = q.glide_bends.last().unwrap();
    assert!((crate::midipat::bend_to_st(top.val) - 5.13).abs() < 0.01, "the whole ride: {top:?}");
    // MPE: one line cannot show several channels, so the strip shows none.
    p.bends = [v1860_ride(1, 0, 400), v1860_ride(2, 0, 400)].concat();
    p.bend_segs.clear();
    assert!(p.strip_segs().is_empty());
    p.wheel_to_glides();
    assert_eq!(p.bends.len(), 82);
}

#[test]
fn v1860_files_from_older_versions_load_clean() {
    // v0.25 loaded a recorded wheel, made glides of it and saved both.
    let notes = [v1860_note(0, 960, None)];
    let wheel = v1860_ride(0, 100, 900);
    let glides = |bends: &[Bend]| {
        let mut s = String::from("slooper-bnd");
        for g in Pattern::glides_through(bends) {
            s += &format!(" {}:{}:{}:{}:0", g.t0, (g.v0 * 100.0).round(), g.t1, (g.v1 * 100.0).round());
        }
        s
    };
    let p = v1860_old_file(&[&glides(&wheel)], &notes, &wheel);
    assert_eq!((&p.bends, p.bend_segs.len(), p.notes[0].bend), (&wheel, 0, None), "the recording is back");

    // The same after an edit there: only the glides are left. They stay a
    // chain of glides instead of one cut-off curve.
    let sparse = [wheel[0], wheel[20], wheel[40]];
    let mut baked = Pattern::new(120);
    baked.bend_segs = Pattern::glides_through(&sparse);
    baked.bake_bends();
    let p = v1860_old_file(&[&glides(&sparse)], &notes, &baked.glide_bends);
    assert_eq!((p.bends.len(), p.bend_segs.len(), p.notes[0].bend), (0, 2, None));

    // One drawn glide on a note becomes its curve, as before.
    let drawn = BendSeg { t0: 0, v0: 0.0, t1: 480, v1: 2.0, curve: 0.0 };
    let mut baked = Pattern::new(120);
    baked.bend_segs = vec![drawn];
    baked.bake_bends();
    let p = v1860_old_file(&["slooper-bnd 0:0:480:200:0"], &notes, &baked.glide_bends);
    assert_eq!((p.lane_bends().count(), p.bend_segs.len(), p.notes[0].bend), (0, 0, Some(0)));

    // A curve file: the baked curve goes, a real wheel around it stays. The
    // message on the note end was center, or the curve's end before v214.
    let notes = [v1860_note(0, 480, None), v1860_note(480, 480, None)];
    for end in [0.0, 3.0] {
        let mut lane = vec![
            Bend { ch: 0, val: st_to_bend(0.0), at: 0 },
            Bend { ch: 0, val: st_to_bend(1.5), at: 240 },
            Bend { ch: 0, val: st_to_bend(end), at: 480 },
        ];
        let after = v1860_ride(0, 600, 900);
        lane.extend(&after);
        let p = v1860_old_file(&["slooper-npb 0:60:0:0:0@1000:30000"], &notes, &lane);
        assert_eq!(p.notes[0].bend, Some(0));
        assert_eq!(p.bends, after, "end value {end}");
    }
}
