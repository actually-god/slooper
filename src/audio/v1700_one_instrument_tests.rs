// v1700: every lane of a track plays and exports through its one instrument.

/// `notes` on track 0, all at the start: one lane each, or one shared clip.
fn v1700_song(e: &Engine, notes: &[u8], lanes: bool) {
    let mut arr = crate::arrange::Arrangement::new();
    let mut pats: Vec<crate::midipat::Pattern> = Vec::new();
    for (i, &note) in notes.iter().enumerate() {
        if lanes || i == 0 {
            let mut p = crate::midipat::Pattern::new(120);
            p.len_ticks = 480;
            arr.insert(0, pats.len(), crate::arrange::Clip::new(pats.len() as u32, 0));
            pats.push(p);
        }
        pats.last_mut().unwrap().notes.push(crate::midipat::Note {
            ch: 0, note, vel: 100, press: 0, start: 0, len: 240, bend: None,
        });
    }
    e.set_project(Arc::new(vec![]), Arc::new(arr), 22_050);
    e.set_midi_assets(Arc::new(pats.into_iter().map(|p| Some(Arc::new(p))).collect()));
}

#[test]
fn v1700_every_lane_plays_the_track_instrument() {
    let mut r = v1313_rig();
    v1700_song(&r.e, &[60, 67], true);
    r.e.set_transport(true);
    r.run(&[]);
    assert_eq!(r.take(), [vec![[0x90, 60, 100], [0x90, 67, 100]], vec![], vec![], vec![]]);
}

#[test]
fn v1700_lanes_export_through_the_one_instrument() {
    let render = |notes: &[u8], lanes| {
        let e = Engine::new();
        let piano = crate::synth::Registry::open(crate::synth::default_dir())
            .create_instance("piano", 44_100.0, &[]).expect("bundled piano");
        e.set_track_synth(0, Some(Arc::new(SynthHandle::Script(piano))));
        v1700_song(&e, notes, lanes);
        e.render_tracks(Some(0), 22_050).expect("renders")
    };
    let two_lanes = render(&[48, 55], true);
    assert!(two_lanes == render(&[48, 55], false), "two lanes = the same notes in one clip");
    assert!(two_lanes != render(&[48], false), "the second lane is in the export");
    assert!(two_lanes.iter().any(|x| x.abs() > 0.01), "audible");
}
