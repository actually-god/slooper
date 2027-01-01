// v3380 (card t_d6ce309e): a piano-roll preview sounds the same wherever the
// arrangement's bar is, stopped or running. Included at the end of
// `audio::tests`; both backends (JACK, WASAPI) run this same `process_block`.

/// Where the arrangement is while the preview plays.
#[derive(Clone, Copy, Debug, PartialEq)]
enum V3380At {
    Start,
    PastTheEnd,
    /// Looping (the default) over a project without clips.
    EmptyLoop,
    /// A loop shorter than a few blocks that ends inside one.
    ShortLoop,
    RunningPastTheEnd,
}

/// Output of a held C4 on `route`, previewed with the arrangement at `at`.
fn v3380_heard(route: &str, at: V3380At, n: usize) -> Vec<f32> {
    let e = Engine::new();
    e.set_sample_rate(48_000);
    let reg = crate::synth::Registry::open(
        std::env::temp_dir().join(format!("sp-v3380-{}", std::process::id())),
    );
    let piano = || Arc::new(SynthHandle::Script(reg.create_instance("piano", 48_000.0, &[]).expect("piano")));
    e.set_track_synth(0, Some(match route {
        "plugin" => Arc::new(SynthHandle::Vst(v1890_open(V1890::Clap))),
        _ => piano(),
    }));
    let len = if at == V3380At::EmptyLoop { 0 } else { 96_000 };
    e.set_project(Arc::new(Default::default()), Arc::new(Arrangement::new()), len);
    match at {
        V3380At::Start => {}
        V3380At::PastTheEnd => e.seek_to(480_000),
        V3380At::EmptyLoop => e.set_transport(true),
        V3380At::ShortLoop => {
            e.set_loop_region(0, 1_000);
            e.set_transport(true);
        }
        V3380At::RunningPastTheEnd => {
            e.set_loop_tl(false);
            e.seek_to(480_000);
            e.set_transport(true);
        }
    }
    let mut p = v117_proc(&e);
    v117_run_blocks(&mut p, 4 * n, n);
    let (pos, on) = (e.pos(), e.transport_on());
    match route {
        "plugin" => e.play_audition(0, v1520_hold(60), None),
        "copy" => e.play_audition(0, v1520_hold(60), Some(piano())),
        _ => e.play_audition(AUD_PV, v1520_hold(60), Some(piano())),
    };
    let out = v117_run_blocks(&mut p, 24_000, n);
    assert_eq!(e.transport_on(), on, "the preview leaves the transport alone");
    if !on {
        assert_eq!(e.pos(), pos, "the preview leaves the bar alone");
    }
    if at == V3380At::RunningPastTheEnd {
        assert_eq!(e.pos(), pos + 24_000usize.next_multiple_of(n) as u64, "the arrangement rolls on");
    }
    out
}

/// The live plugin of a track. Needs no script compiler, so it also runs where
/// there is none (the Windows build under Wine).
#[test]
fn v3380_plugin_preview_sounds_the_same_wherever_the_arrangement_is() {
    v3380_check(&["plugin"]);
}

/// A script track's private copy, and the default piano.
#[test]
fn v3380_script_preview_sounds_the_same_wherever_the_arrangement_is() {
    v3380_check(&["copy", "default"]);
}

fn v3380_check(routes: &[&str]) {
    // 480 = a 10 ms WASAPI cycle, 1024 = a common JACK period.
    for n in [480usize, 1024] {
        for &route in routes {
            let want = v3380_heard(route, V3380At::Start, n);
            assert!(v1890_peak(&want[n..]) > 0.01, "{route}: heard");
            for at in [V3380At::PastTheEnd, V3380At::EmptyLoop, V3380At::ShortLoop, V3380At::RunningPastTheEnd] {
                let got = v3380_heard(route, at, n);
                // A track that was silent fades in over the first block. A
                // plugin works in blocks of its own, so it may also answer up
                // to one of those earlier or later; the sound is the same.
                let shift = if route == "plugin" { crate::vsthost::VST_BLOCK } else { 0 };
                let mid = &want[n + shift..want.len() - shift];
                let off = (0..=2 * shift)
                    .map(|d| v1890_off(&got[n + d..], mid))
                    .fold(f32::INFINITY, f32::min);
                assert!(off < 1e-4, "{route}, {n} frames, {at:?}: off by {off}");
            }
        }
    }
}

/// Moving the bar leaves a sounding preview alone, also on a plugin that clips
/// are playing at the same time.
#[test]
fn v3380_moving_the_bar_keeps_a_held_preview() {
    for (running, clip) in [(false, false), (false, true), (true, false), (true, true)] {
        let what = format!("running {running}, clip {clip}");
        let mut r = v1313_rig();
        if clip {
            v1520_clip(&r.e, 0);
        } else {
            r.e.set_project(Arc::new(Default::default()), Arc::new(Arrangement::new()), 96_000);
        }
        r.e.set_transport(running);
        r.run(&[]);
        let ev: Arc<[MidiEv]> = vec![(0, 1, 0, 64, 127), (0, 5, 0, 0, 100), (0, 3, 0, 72, 90)].into();
        r.e.play_audition(0, ev, None);
        r.run(&[]);
        r.take();
        r.e.seek_to(60_000);
        r.run(&[]);
        let got = r.take()[0].clone();
        // Only the note the clip was playing ends.
        let want: &[[u8; 3]] = if running && clip { &[V1520_OFF] } else { &[] };
        assert_eq!(got, want, "{what}");
        assert_eq!(r.synth[0].panics.load(Ordering::Relaxed), 0, "{what}");
        r.assert_sounding(&[0], &what);
        r.e.stop_audition();
        r.run(&[]);
        assert!(r.take()[0].contains(&[0x80, 72, 0]), "{what}: released");
        r.assert_sounding(&[], &what);
    }
}

/// The note of a stretched clip ends too, at its place in stretched time.
#[test]
fn v3380_moving_the_bar_ends_a_stretched_clip_note() {
    let mut r = v1313_rig();
    let mut p = Pattern::new(120);
    p.notes = vec![v1860_note(0, 10, None)]; // 500 samples, stretched to 50,000
    let cl = Clip { stretch: crate::arrange::Stretch::from((100, 1)), ..Clip::new(0, 0) };
    let mut arr = Arrangement::new();
    arr.insert(0, 0, cl);
    r.e.set_midi_assets(Arc::new(vec![Some(Arc::new(p))]));
    r.e.set_project(Arc::new(Default::default()), Arc::new(arr), 96_000);
    r.e.set_transport(true);
    (0..3).for_each(|_| r.run(&[])); // 768 samples: past the unstretched end
    r.e.play_audition(0, v1520_hold(72), None);
    r.run(&[]);
    r.take();
    r.e.seek_to(90_000);
    r.run(&[]);
    assert_eq!(r.take()[0], vec![V1520_OFF]);
    r.assert_sounding(&[0], "the preview plays on");
}

/// A preview stopped in the block that moves the bar stays stopped.
#[test]
fn v3380_stop_and_move_in_one_block_leaves_no_note() {
    let mut r = v1313_rig();
    v1520_clip(&r.e, 0);
    r.e.set_transport(true);
    r.run(&[]);
    r.e.play_audition(0, v1520_hold(72), None);
    r.run(&[]);
    r.e.stop_audition();
    r.e.seek_to(60_000);
    r.run(&[]);
    r.assert_sounding(&[], "stopped");
}

/// A key let go while the bar moves must not hang on the spared plugin.
#[test]
fn v3380_key_up_in_the_moving_block_is_delivered() {
    let mut r = v1313_rig();
    r.select(&[0]);
    r.run(&[V1313_ON]);
    r.e.play_audition(0, v1520_hold(72), None);
    r.run(&[]);
    r.take();
    r.e.seek_to(60_000);
    r.run(&[V1313_OFF]);
    assert_eq!(r.take()[0], vec![V1313_OFF]);
    r.e.stop_audition();
    r.run(&[]);
    r.assert_sounding(&[], "both let go");
}

/// What a curve left on the strip is the arrangement's, not the preview's.
#[test]
fn v3380_curve_behind_the_bar_does_not_silence_a_preview() {
    use crate::automation::{Automation, TARGET_TRACK_MUTE, TARGET_TRACK_PAN, TARGET_TRACK_VOL};
    for (target, v) in [(TARGET_TRACK_MUTE, 1.0), (TARGET_TRACK_VOL, 0.0), (TARGET_TRACK_PAN, 1.0)] {
        for running in [false, true] {
            let mut r = v1313_rig();
            let want = v1306_expect(&r.e, &[0]);
            let mut arr = Arrangement::new();
            arr.insert(0, 0, Clip::new(0, 0));
            r.e.set_auto_assets(Arc::new(vec![Some(Arc::new(Automation::flat(target, v, 4_800)))]));
            r.e.set_project(Arc::new(vec![Arc::from([])]), Arc::new(arr), 96_000);
            r.e.set_loop_tl(false);
            r.e.seek_to(60_000);
            r.e.set_transport(running);
            r.run(&[]);
            r.e.play_audition(0, v1520_hold(60), None);
            for _ in 0..3 {
                r.run(&[]);
            }
            v1306_assert_level(&r.io, want, &format!("{target}, running {running}"));
        }
    }
}

/// While a clip plays on the previewed track, the strip stays the clip's.
#[test]
fn v3380_curve_still_rules_a_track_that_is_playing() {
    use crate::automation::{Automation, TARGET_TRACK_MUTE};
    let mut r = v1313_rig();
    v1520_clip(&r.e, 0);
    let mut arr = (*r.e.arrangement()).clone();
    arr.insert(0, 1, Clip::new(1, 0));
    let len = r.e.proj_len();
    r.e.set_auto_assets(Arc::new(vec![None, Some(Arc::new(Automation::flat(TARGET_TRACK_MUTE, 1.0, 96_000)))]));
    r.e.set_project(Arc::new(vec![Arc::from([]), Arc::from([])]), Arc::new(arr), len);
    r.e.set_transport(true);
    r.e.play_audition(0, v1520_hold(64), None);
    for _ in 0..3 {
        r.run(&[]);
    }
    v1306_assert_level(&r.io, (0.0, 0.0), "muted by its curve");
}

/// Playback that starts inside a long note never struck it, so that note must
/// not hold the preview of the same pitch.
#[test]
fn v3380_unheard_clip_note_does_not_hold_the_preview() {
    let mut r = v1313_rig();
    v1520_clip(&r.e, 0);
    r.e.seek_to(10_000);
    r.e.set_transport(true);
    r.run(&[]);
    r.e.play_audition(0, v1520_hold(60), None);
    r.run(&[]);
    r.take();
    r.e.stop_audition();
    r.run(&[]);
    assert_eq!(r.take()[0], vec![V1520_OFF]);
    r.assert_sounding(&[], "released");
}
