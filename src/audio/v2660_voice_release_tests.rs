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
        assert_eq!((r.p.aud_held[1], r.p.aud_iheld[1]), (0, 0), "copies {copies}: no stuck note");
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
