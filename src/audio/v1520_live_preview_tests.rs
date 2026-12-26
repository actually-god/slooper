// v1520 (card t_d929e7b0): piano-roll previews of hosted plugins play the
// LIVE instance. Included at the end of `audio::tests` (engine internals are
// private); the v1313 rig supplies the instruments.

/// The held-key event stream the roll stages.
fn v1520_hold(note: u8) -> Arc<[MidiEv]> {
    vec![(0, 3, 0, note, 100)].into()
}

const V1520_OFF: [u8; 3] = [0x80, 60, 0];

/// A clip on `track` holding C4 for the whole loop.
fn v1520_clip(e: &Arc<Engine>, track: usize) {
    let mut pat = crate::midipat::Pattern::new(120);
    pat.notes.push(crate::midipat::Note {
        ch: 0,
        note: 60,
        vel: 100,
        press: 0,
        start: 0,
        len: crate::midipat::PPQ as u32 * 4,
        bend: None,
    });
    let len = pat.len_samples(48_000).max(48_000);
    let mut arr = Arrangement::new();
    arr.place_auto(track, Clip::new(0, 0), len, &|_| len);
    e.set_midi_assets(Arc::new(vec![Some(Arc::new(pat))]));
    e.set_project(Arc::new(Default::default()), Arc::new(arr), len);
}

#[test]
fn v1520_preview_plays_the_live_instance_and_rings_out() {
    let mut r = v1313_rig();
    r.e.set_track_on(2, false);
    r.e.play_audition(2, v1520_hold(60), None);
    r.run(&[]);
    assert_eq!(r.take()[2], vec![V1313_ON]);
    r.assert_sounding(&[2], "held preview, play flag off, transport stopped");
    r.e.stop_audition();
    r.run(&[]);
    // Exactly one note-off: no all-off panic (CC 120/123) on a shared instance.
    assert_eq!(r.take()[2], vec![V1520_OFF]);
    r.assert_sounding(&[], "released");
    for _ in 0..MIDI_QUIET_BLOCKS {
        r.run(&[]);
    }
    assert_eq!(r.p.aud_tail, 0, "the tail ends with the sound");
}

#[test]
fn v1520_release_keeps_the_note_a_clip_holds() {
    let mut r = v1313_rig();
    v1520_clip(&r.e, 0);
    r.e.set_transport(true);
    r.run(&[]);
    assert_eq!(r.take()[0], vec![V1313_ON]);
    r.e.play_audition(0, v1520_hold(60), None);
    r.run(&[]);
    r.e.stop_audition();
    r.run(&[]);
    r.run(&[]);
    let got = r.take()[0].clone();
    assert!(!got.iter().any(|m| m[0] == 0x80 || m[1] == 123 || m[1] == 120), "{got:?}");
    r.assert_sounding(&[0], "the clip note keeps ringing");
}

#[test]
fn v1520_release_of_another_pitch_leaves_the_clip_note() {
    let mut r = v1313_rig();
    v1520_clip(&r.e, 0);
    r.e.set_transport(true);
    r.run(&[]);
    r.e.play_audition(0, v1520_hold(64), None);
    r.run(&[]);
    r.take();
    r.e.stop_audition();
    r.run(&[]);
    assert_eq!(r.take()[0], vec![[0x80, 64, 0]]);
    r.assert_sounding(&[0], "the clip note keeps ringing");
}

#[test]
fn v1520_release_keeps_the_key_the_keyboard_holds() {
    let mut r = v1313_rig();
    r.select(&[0]);
    r.run(&[V1313_ON]);
    r.e.play_audition(0, v1520_hold(60), None);
    r.run(&[]);
    r.take();
    r.e.stop_audition();
    r.run(&[]);
    assert_eq!(r.take()[0], Vec::<[u8; 3]>::new());
    r.assert_sounding(&[0], "the played key keeps ringing");
}

/// The pedal and wheel a stopped preview moved go back to rest.
#[test]
fn v1520_stopped_preview_rests_pedal_and_wheel() {
    let mut r = v1313_rig();
    let ev: Arc<[MidiEv]> = vec![(0, 1, 0, 64, 127), (0, 5, 0, 0, 100), (0, 3, 0, 60, 100)].into();
    r.e.play_audition(0, ev, None);
    r.run(&[]);
    r.take();
    r.e.stop_audition();
    r.run(&[]);
    let got = r.take()[0].clone();
    for want in [V1520_OFF, [0xB0, 64, 0], [0xE0, 0, 64]] {
        assert!(got.contains(&want), "{want:?} missing: {got:?}");
    }
}

/// A sidechain pair previews on both live instances at once.
#[test]
fn v1520_multi_track_preview_sounds_every_live_instance() {
    let mut r = v1313_rig();
    r.e.play_audition(0, v1520_hold(60), None);
    r.e.play_audition(100, v1520_hold(60), None);
    r.run(&[]);
    let on = vec![V1313_ON];
    assert_eq!(r.take(), [on.clone(), vec![], vec![], on]);
    r.assert_sounding(&[0, 100], "both held");
    r.e.stop_audition();
    r.run(&[]);
    r.assert_sounding(&[], "both released");
}

/// Poly tracks preview the live instance too, not a lane copy.
#[test]
fn v1520_poly_track_previews_the_live_instance() {
    let mut r = v1313_rig();
    let copy = Arc::new(V1313Synth::default());
    r.e.set_track_poly(1, true, vec![Some(Arc::new(SynthHandle::Vst(copy.clone())))]);
    r.e.play_audition(1, v1520_hold(60), None);
    r.run(&[]);
    assert_eq!(r.take()[1], vec![V1313_ON]);
    assert!(copy.take().is_empty(), "the lane copy is not the preview's instrument");
    r.assert_sounding(&[1], "held");
    r.e.stop_audition();
    r.run(&[]);
    assert_eq!(r.take()[1], vec![V1520_OFF]);
    r.assert_sounding(&[], "released");
}

/// Previewing a switched-off track while the transport runs plays the
/// preview note only, never that track's clips.
#[test]
fn v1520_preview_on_a_switched_off_track_skips_its_clips() {
    let mut r = v1313_rig();
    v1520_clip(&r.e, 0);
    r.e.set_track_on(0, false);
    r.e.set_transport(true);
    r.e.play_audition(0, v1520_hold(64), None);
    r.run(&[]);
    assert_eq!(r.take()[0], vec![[0x90, 64, 100]]);
}

/// A poly track sharing its instance with another strip: one stream, and
/// the preview reaches it once.
#[test]
fn v1520_shared_poly_preview_processes_the_instance_once() {
    let mut r = v1313_rig();
    r.e.set_track_synth(1, r.e.synths()[0].clone());
    let copy = Arc::new(V1313Synth::default());
    r.e.set_track_poly(1, true, vec![Some(Arc::new(SynthHandle::Vst(copy)))]);
    r.e.play_audition(1, v1520_hold(60), None);
    r.run(&[]);
    assert_eq!(r.take()[0], vec![V1313_ON]);
    r.assert_sounding(&[0], "sounds on the owning strip");
    r.e.stop_audition();
    r.run(&[]);
    assert_eq!(r.take()[0], vec![V1520_OFF]);
    r.assert_sounding(&[], "released");
}

/// With the transport stopped, a released preview keeps its plugin's release
/// tail: the stopped-transport sweep must not panic the instance.
#[test]
fn v1520_released_preview_is_not_swept_on_a_stopped_transport() {
    let mut r = v1313_rig();
    r.e.set_midi_assets(Arc::new(Vec::new()));
    r.e.play_audition(0, v1520_hold(60), None);
    r.run(&[]);
    r.e.stop_audition();
    for _ in 0..3 {
        r.run(&[]);
    }
    assert_eq!(r.synth[0].panics.load(Ordering::Relaxed), 0);
}
