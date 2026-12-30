// v2660 (card t_eec0ebf4): ending one preview voice leaves the others alone.
// Included at the end of `audio::tests`; the v1313 rig supplies the instruments.

#[test]
fn v2660_one_voice_ends_and_the_others_ring_on() {
    for copies in [true, false] {
        let mut r = v1630_rig(1024);
        let own: [Arc<V1313Synth>; 2] = Default::default();
        let inst = |i: usize| copies.then(|| Arc::new(SynthHandle::Vst(own[i].clone())));
        let a = r.e.play_audition(0, v1520_hold(60), inst(0));
        let b = r.e.play_audition(1, v1520_hold(60), inst(1));
        assert_ne!(a, b);
        let synths: Vec<_> =
            (0..2).map(|i| if copies { own[i].clone() } else { r.synth[i].clone() }).collect();
        let held = |i: usize| synths[i].held.lock().unwrap().len();
        for _ in 0..20 {
            v1630_run(&mut r);
        }
        assert_eq!((held(0), held(1)), (1, 1), "copies {copies}");
        r.e.stop_voices(&[a]);
        for _ in 0..20 {
            v1630_run(&mut r);
        }
        assert_eq!((held(0), held(1)), (0, 1), "copies {copies}: only the first ends");
        assert!(r.e.audition_active(), "copies {copies}: the other still plays");
        assert_eq!(synths[1].take(), [V1313_ON], "copies {copies}: it is not struck again");
        r.e.stop_voices(&[a]); // gone already
        assert!(r.e.audition_active());
        r.e.stop_voices(&[b]);
        assert!(!r.e.audition_active() && r.e.aud_pool_empty(), "copies {copies}");
        v1630_run(&mut r);
        assert_eq!(held(1), 0, "copies {copies}");
        assert_eq!((r.p.aud_held[1], r.p.aud_copies[1].held), (0, 0), "copies {copies}: no stuck note");
    }
}

/// The pool lists a voice until the UI retires it, so a change to another
/// voice must not start one that has played out.
#[test]
fn v2660_a_finished_voice_does_not_start_again() {
    let mut r = v1630_rig(1024);
    let ev: Arc<[MidiEv]> = vec![(0, 3, 0, 60, 100), (2000, 0, 0, 60, 0)].into();
    r.e.play_audition(0, ev, None);
    let key = r.e.play_audition(1, v1520_hold(60), None);
    for _ in 0..10 {
        v1630_run(&mut r);
    }
    assert_eq!(r.take()[0], [V1313_ON, V1630_OFF]);
    r.e.stop_voices(&[key]);
    for _ in 0..10 {
        v1630_run(&mut r);
    }
    assert!(r.take()[0].is_empty(), "the finished phrase plays again");
}

/// Two lanes on one track: starting or ending one leaves the other's note
/// sounding, on private copies and on a hosted plugin's live instance.
#[test]
fn v2660_two_lanes_share_a_track() {
    for copies in [true, false] {
        for (first, second) in [(60, 64), (60, 60)] {
            for end_first in [true, false] {
                let what = format!("copies {copies}, {first}+{second}, end_first {end_first}");
                let mut r = v1630_rig(1024);
                let own: [Arc<V1313Synth>; 2] = Default::default();
                let inst = |i: usize| copies.then(|| Arc::new(SynthHandle::Vst(own[i].clone())));
                let synth = |r: &V1313Rig, i: usize| if copies { own[i].clone() } else { r.synth[0].clone() };
                // The rig's synth is level 1 while a key is down.
                let level = |r: &V1313Rig| r.io.l.last().copied().unwrap().abs();
                let a = r.e.play_audition_in(1, 0, v1520_hold(first), inst(0));
                for _ in 0..8 {
                    v1630_run(&mut r);
                }
                let one = level(&r);
                assert!(one > 0.01, "{what}: {one}");
                let b = r.e.play_audition_in(2, 0, v1520_hold(second), inst(1));
                for _ in 0..8 {
                    v1630_run(&mut r);
                }
                if copies {
                    let two = level(&r);
                    assert!((two / one - 2.0).abs() < 0.05, "{what}: both are heard, {one} then {two}");
                }
                let sa = synth(&r, 0);
                let ons: Vec<_> = sa.take();
                assert!(ons.iter().all(|m| m[0] == 0x90), "{what}: the first was cut: {ons:?}");
                assert!(!sa.held.lock().unwrap().is_empty(), "{what}");
                assert_eq!(sa.panics.load(Ordering::Relaxed), 0, "{what}");
                r.e.stop_voices(&[if end_first { a } else { b }]);
                for _ in 0..8 {
                    v1630_run(&mut r);
                }
                assert!((level(&r) / one - 1.0).abs() < 0.05, "{what}: the other is still heard");
                let left = synth(&r, usize::from(end_first));
                assert_eq!(left.held.lock().unwrap().len(), 1, "{what}: one note is left");
                let off: Vec<_> = left.take().into_iter().filter(|m| m[0] == 0x80).collect();
                let gone = if end_first { first } else { second };
                let want = if copies || first == second { vec![] } else { vec![[0x80, gone, 0]] };
                assert_eq!(off, want, "{what}");
                r.e.stop_voices(&[a, b]);
                for _ in 0..2 {
                    v1630_run(&mut r);
                }
                assert!((0..2).all(|i| synth(&r, i).held.lock().unwrap().is_empty()), "{what}: stuck note");
                assert!(r.p.aud_held[0] == 0 && r.p.aud_copies.iter().all(|c| c.held == 0), "{what}");
            }
        }
    }
}

/// A row that has gone idle serves the next lane.
#[test]
fn v2660_idle_copy_rows_are_used_again() {
    let mut r = v1630_rig(1024);
    for lane in 1..=40 {
        let own: Arc<V1313Synth> = Default::default();
        let v = r.e.play_audition_in(lane, 0, v1520_hold(60), Some(Arc::new(SynthHandle::Vst(own.clone()))));
        for _ in 0..3 {
            v1630_run(&mut r);
        }
        assert_eq!(own.take(), [V1313_ON]);
        r.e.stop_voices(&[v]);
        for _ in 0..3 {
            v1630_run(&mut r);
        }
    }
    assert!(r.p.aud_copies.len() <= MAX_LOOPS + 2, "{} rows", r.p.aud_copies.len());
}
