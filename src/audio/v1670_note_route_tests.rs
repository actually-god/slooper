// v1670 (card t_5f102ac3): a VST3 sequencer plays another track's instrument.
// The sequencer fixture sends a note-on every 12000 samples and its note-off
// 6000 later, and no note-off when it is stopped. The receiver is v1650's
// observer: [0] note-ons, [1] note-offs, [4] offset of the last note-on.

/// A sequencer whose pattern plays `key`; the pattern lives only in the state.
fn v1670_seq(key: i32) -> Arc<SynthHandle> {
    use crate::vsthost::{open_pid, RtStageEntry, VstKind::V3, VstPatch};
    let ext = if cfg!(windows) { "dll" } else { "so" };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests").join("fixtures").join("v1670").join(format!("v1670-seq-vst3.{ext}"));
    let fresh = open_pid(&path, V3, None, 48_000, None, None).expect("sequencer fixture").entry;
    let mut chunk = fresh.as_any().downcast_ref::<RtStageEntry>().unwrap().save_state().unwrap();
    chunk[28..32].copy_from_slice(&key.to_le_bytes());
    let patch = VstPatch { chunk, ..Default::default() };
    Arc::new(SynthHandle::Vst(open_pid(&path, V3, None, 48_000, None, Some(&patch)).unwrap().entry))
}

/// Sequencer on track 1 feeding a new observer on track 0: the destination
/// has the lower index, so it only works when the source renders first.
fn v1670_rig() -> (Arc<Engine>, Arc<dyn crate::vsthost::StageEntry>) {
    let e = Engine::new();
    e.set_sample_rate(48_000);
    let synth = v1650_open(crate::vsthost::VstKind::V3);
    e.set_track_synth(0, Some(Arc::new(SynthHandle::Vst(synth.clone()))));
    e.set_track_synth(1, Some(v1670_seq(60)));
    e.set_project(Arc::new(vec![]), Arc::new(crate::arrange::Arrangement::new()), 96_000);
    assert!(e.set_note_dest(1, Some(0)));
    (e, synth)
}

/// Note-ons and note-offs since the fixture was opened (opening plays two
/// probe notes).
fn v1670_notes(synth: &dyn crate::vsthost::StageEntry) -> [u32; 2] {
    let got = v1650_observe(synth);
    [got[0] - 2, got[1] - 2]
}

/// Run `blocks` blocks; the peak of what reaches the output.
fn v1670_run(p: &mut Proc, n: usize, blocks: usize) -> f32 {
    v117_run_blocks(p, n * blocks, n).iter().fold(0.0, |m, x| m.max(x.abs()))
}

#[test]
fn v1670_note_routes_refuse_feedback_and_unknown_tracks() {
    let e = Engine::new();
    assert!(!e.set_note_dest(3, Some(3)), "to itself");
    assert!(e.set_note_dest(0, Some(1)) && e.set_note_dest(1, Some(2)));
    assert!(!e.set_note_dest(2, Some(0)), "through another track");
    assert!(!e.set_note_dest(0, Some(MAX_LOOPS)) && !e.set_note_dest(MAX_LOOPS, Some(0)));
    assert_eq!([e.note_dest(0), e.note_dest(1), e.note_dest(2)], [Some(1), Some(2), None]);
    assert!(e.set_note_dest(1, None) && e.set_note_dest(2, Some(0)), "free once the chain is cut");
}

#[test]
#[ignore = "slow-tier: loads two cross-platform VST3 fixtures"]
fn v1670_generated_notes_sound_on_the_chosen_track() {
    for n in [crate::vsthost::VST_BLOCK, crate::vsthost::VST_BLOCK / 2] {
        let (e, synth) = v1670_rig();
        let mut p = v117_proc(&e);
        assert_eq!(v1670_run(&mut p, n, 4), 0.0, "stopped: silent");
        let before = v1650_observe(&*synth);
        e.set_transport(true);
        let mut peak = 0.0;
        // One second: notes at 0, 12000, 24000 and 36000.
        for _ in 0..48_000 / n {
            peak = v1670_run(&mut p, n, 1).max(peak);
        }
        let got = v1650_observe(&*synth);
        assert_eq!([got[0] - before[0], got[1] - before[1]], [4, 4], "block {n}: every note once");
        assert!(peak > 0.05, "block {n}: the instrument is heard, peak {peak}");
        // 36000 is 160 into a plugin block. Smaller backend blocks return the
        // sequencer late; the notes share that delay exactly.
        let late = (crate::vsthost::VST_BLOCK - n) as u32;
        assert_eq!(got[4], 160 + late, "block {n}: sample position");
        assert_eq!(synth.midi_drops(), 0);
    }
}

#[test]
#[ignore = "slow-tier: loads two cross-platform VST3 fixtures"]
fn v1670_nothing_hangs_when_the_source_stops_sending() {
    let n = crate::vsthost::VST_BLOCK;
    type Act = fn(&Engine, &mut Proc);
    let cases: [(&str, Act); 9] = [
        ("stop", |e, _| e.set_transport(false)),
        // Held keys keep both instruments out of the stop sweep, so only the
        // ledger can end the sequencer's note.
        ("stop, keys held", |e, p| {
            (p.live_notes[0], p.live_notes[1]) = (1, 1);
            e.set_transport(false);
        }),
        ("seek", |e, _| { e.seek_to(6_500); }),
        ("mute source", |e, _| e.set_track_on(1, false)),
        ("route off", |e, _| assert!(e.set_note_dest(1, None))),
        ("reroute", |e, _| assert!(e.set_note_dest(1, Some(2)))),
        ("unbind source", |e, _| e.set_track_synth(1, None)),
        ("source to poly", |e, _| e.set_track_poly(1, true, vec![Some(v1670_seq(60))])),
        ("mute both", |e, _| { e.set_track_on(0, false); e.set_track_on(1, false); }),
    ];
    for (what, act) in cases {
        let (e, synth) = v1670_rig();
        let mut p = v117_proc(&e);
        e.set_transport(true);
        v1670_run(&mut p, n, 4);
        let held = v1650_observe(&*synth);
        assert_eq!(held[0], held[1] + 1, "{what}: a note is down");
        act(&e, &mut p);
        v1670_run(&mut p, n, 3);
        if what == "mute both" {
            // A muted instrument is not rendered; it rests when it returns.
            e.set_track_on(0, true);
        }
        assert_eq!(v1670_run(&mut p, n, 2), 0.0, "{what}: silent");
        assert!(v1650_observe(&*synth)[1] > held[1], "{what}: note-off arrived");
        assert_eq!(p.note_routes.down, 0, "{what}: nothing is still counted as held");
    }
}

#[test]
#[ignore = "slow-tier: loads two cross-platform VST3 fixtures"]
fn v1670_loop_wrap_releases_the_note_that_was_down() {
    let n = crate::vsthost::VST_BLOCK;
    let (e, synth) = v1670_rig();
    let mut p = v117_proc(&e);
    e.set_loop_region(0, 14_000); // wraps 2000 samples into the second note
    e.set_loop_tl(true);
    e.set_transport(true);
    // Three passes of 28 blocks (the last one short), two notes each; then
    // 8192 samples, in which the fourth pass's first note ends.
    v1670_run(&mut p, n, 3 * 28 + 16);
    assert_eq!(v1670_notes(&*synth), [7, 7]);
}

#[test]
#[ignore = "slow-tier: loads two cross-platform VST3 fixtures"]
fn v1670_routing_does_not_allocate_on_the_audio_thread() {
    let n = crate::vsthost::VST_BLOCK / 2;
    let (e, synth) = v1670_rig();
    let mut p = v117_proc(&e);
    let io = V117Io { out: vec![0.0; n] };
    let mut input = Vec::new();
    e.set_transport(true);
    (0..60).for_each(|_| p.process_block(n, &mut input, &io)); // warm: one note
    let before = v1650_observe(&*synth)[0];
    let allocs = crate::testing_alloc::allocs_during(|| {
        (0..100).for_each(|_| p.process_block(n, &mut input, &io));
        e.set_note_dest(1, None);
        p.process_block(n, &mut input, &io);
        e.set_note_dest(1, Some(0));
        (0..60).for_each(|_| p.process_block(n, &mut input, &io));
        e.set_transport(false);
        p.process_block(n, &mut input, &io);
    });
    assert!(v1650_observe(&*synth)[0] >= before + 3, "notes flowed while counting");
    assert_eq!(allocs, 0);
}

#[test]
#[ignore = "slow-tier: loads three cross-platform VST3 fixtures"]
fn v1670_chains_poly_strips_and_shared_instances() {
    let n = crate::vsthost::VST_BLOCK;
    // 1 -> 2 -> 0: the middle fixture repeats what it gets an octave up.
    let (e, synth) = v1670_rig();
    e.set_track_synth(2, Some(v1670_seq(0)));
    assert!(e.set_note_dest(1, Some(2)) && e.set_note_dest(2, Some(0)));
    let mut p = v117_proc(&e);
    e.set_transport(true);
    v1670_run(&mut p, n, 20);
    assert_eq!((v1670_notes(&*synth), v1650_observe(&*synth)[5]), ([1, 1], 72), "one octave up");

    // A poly strip plays routed notes on its first voice.
    let (e, _) = v1670_rig();
    let voice = v1650_open(crate::vsthost::VstKind::V3);
    e.set_track_poly(0, true, vec![Some(Arc::new(SynthHandle::Vst(voice.clone())))]);
    let mut p = v117_proc(&e);
    e.set_transport(true);
    assert!(v1670_run(&mut p, n, 4) > 0.05);
    e.set_track_on(1, false);
    v1670_run(&mut p, n, 3);
    assert_eq!(v1670_notes(&*voice), [1, 1], "poly voice played and released");

    // Tracks 1 and 2 share a sequencer, track 2 sends back to its own
    // instance: that is a loop the setter cannot see. It must not feed back.
    let (e, _) = v1670_rig();
    let seq = v1670_seq(60);
    e.set_track_synth(1, Some(seq.clone()));
    e.set_track_synth(2, Some(seq));
    assert!(e.set_note_dest(1, Some(2)));
    let mut p = v117_proc(&e);
    e.set_transport(true);
    assert_eq!(v1670_run(&mut p, n, 40), 0.0);
}

#[test]
#[ignore = "slow-tier: loads two cross-platform VST3 fixtures"]
fn v1670_a_script_instrument_plays_and_stops() {
    let (e, _) = v1670_rig();
    let piano = crate::synth::Registry::open(crate::synth::default_dir())
        .create_instance("piano", 48_000.0, &[]).expect("bundled piano");
    e.set_track_synth(0, Some(Arc::new(SynthHandle::Script(piano))));
    let mut p = v117_proc(&e);
    e.set_transport(true);
    assert!(v1670_run(&mut p, 512, 8) > 0.001, "heard");
    e.set_track_on(1, false);
    v1670_run(&mut p, 512, 400);
    assert_eq!(p.note_routes.tail, 0, "the tail ends");
    assert!(v1670_run(&mut p, 512, 4) < 1e-3, "released");
}

#[test]
#[ignore = "slow-tier: loads two cross-platform VST3 fixtures"]
fn v1670_export_matches_live_playback() {
    let (e, _) = v1670_rig();
    let mut p = v117_proc(&e);
    e.set_transport(true);
    let live = v117_run_blocks(&mut p, 48_128, crate::vsthost::VST_BLOCK);
    for (what, file) in [("mix", e.render_project()), ("stem", e.render_track(0))] {
        let file = file.expect("routed notes are content");
        let worst = (0..48_000).map(|i| (live[i] - file[i]).abs()).fold(0.0, f32::max);
        assert!(live.iter().any(|x| x.abs() > 0.05) && worst < 1e-3, "{what}: off by {worst}");
    }
    assert!(e.render_track(1).is_none(), "the sequencer itself is silent");
    e.set_track_on(1, false);
    assert!(e.render_project().is_none_or(|b| b.iter().all(|x| *x == 0.0)), "muted source");
}
