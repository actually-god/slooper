// v1630 (card t_d1e38ba1): a clicked key sounds for at least AUD_MIN_MS, so a
// click shorter than one audio block still reaches the instrument. Included at
// the end of `audio::tests`; the v1313 rig supplies the instruments.

/// The v1313 rig at a chosen block size.
fn v1630_rig(n: usize) -> V1313Rig {
    let mut r = v1313_rig();
    r.io = V1306Io { inp: vec![0.0; n], l: vec![0.0; n], r: vec![0.0; n] };
    r
}

fn v1630_run(r: &mut V1313Rig) {
    let n = r.io.inp.len();
    r.p.process_block(n, &mut Vec::new(), &r.io);
}

const V1630_OFF: [u8; 3] = [0x80, 60, 0];

/// Every click length of the report, at 16 offsets across one block.
#[test]
fn v1630_short_click_sounds_at_every_block_size() {
    for n in [256usize, 1024, 2048] {
        let mut r = v1630_rig(n);
        for ms in [8usize, 16, 24, 40] {
            for k in 0..16 {
                // The press lands `at` samples into a block; the audio thread
                // runs at each boundary the key is still down across.
                let at = k * n / 16;
                r.e.play_audition(0, v1520_hold(60), None);
                for _ in 0..(at + ms * 48) / n {
                    v1630_run(&mut r);
                }
                r.e.release_audition();
                assert!(!r.e.audition_active(), "a released key reads idle");
                for _ in 0..4800usize.div_ceil(n) + 2 {
                    v1630_run(&mut r);
                }
                assert_eq!(
                    r.take()[0],
                    vec![V1313_ON, V1630_OFF],
                    "{ms} ms click, {n} frames, offset {k}/16"
                );
                assert_eq!(r.p.aud_held[0], 0, "no stuck note");
                r.e.stop_audition();
                v1630_run(&mut r);
                r.take();
            }
        }
    }
}

const V1630_ROUTES: [&str; 3] = ["plugin", "copy", "default"];

/// Stage a held key on one preview route; returns the instrument behind it.
fn v1630_press(r: &mut V1313Rig, route: &str, note: u8, own: &Arc<V1313Synth>) -> Arc<V1313Synth> {
    let inst = Some(Arc::new(SynthHandle::Vst(own.clone())));
    match route {
        "plugin" => r.e.play_audition(0, v1520_hold(note), None),
        "copy" => r.e.play_audition(0, v1520_hold(note), inst),
        _ => r.e.play_audition(AUD_PV, v1520_hold(note), inst),
    };
    if route == "plugin" {
        r.synth[0].clone()
    } else {
        own.clone()
    }
}

/// Exactly one note-off and no all-off, in the block holding the 100 ms mark.
#[test]
fn v1630_click_gets_one_note_off_at_the_minimum_on_every_route() {
    for n in [256usize, 1024, 2048] {
        for route in V1630_ROUTES {
            let mut r = v1630_rig(n);
            let synth = v1630_press(&mut r, route, 60, &Default::default());
            r.e.release_audition();
            let due = 4800 / n + 1;
            for b in 1..=due + 20 {
                v1630_run(&mut r);
                let want: &[[u8; 3]] = match b {
                    1 => &[V1313_ON],
                    _ if b == due => &[V1630_OFF],
                    _ => &[],
                };
                assert_eq!(synth.take(), want, "{route}, {n} frames, block {b}");
            }
            assert_eq!(synth.panics.load(Ordering::Relaxed), 0, "{route}: no all-off");
            assert!(synth.held.lock().unwrap().is_empty(), "{route}");
        }
    }
}

/// A key held past the minimum sustains, then ends in the very next block as
/// it did before this card: a note-off on the live plugin, a cut on a copy.
#[test]
fn v1630_long_hold_sustains_and_releases_at_once_on_every_route() {
    for route in V1630_ROUTES {
        let mut r = v1630_rig(1024);
        let synth = v1630_press(&mut r, route, 60, &Default::default());
        for _ in 0..200 {
            v1630_run(&mut r);
        }
        assert_eq!(synth.take(), vec![V1313_ON], "{route}: still held");
        r.e.release_audition();
        v1630_run(&mut r);
        assert!(synth.held.lock().unwrap().is_empty(), "{route}: ended at once");
        let cut = synth.panics.load(Ordering::Relaxed) > 0;
        assert_eq!(cut, route != "plugin", "{route}: all-off only on a private copy");
        if route == "plugin" {
            assert_eq!(synth.take(), vec![V1630_OFF]);
        }
    }
}

/// Drag to another pitch, or Stop, ends the old note in the next block, even
/// inside the 100 ms.
#[test]
fn v1630_next_pitch_and_stop_end_the_old_note_at_once_on_every_route() {
    for route in V1630_ROUTES {
        for released in [false, true] {
            let mut r = v1630_rig(1024);
            let own: Arc<V1313Synth> = Default::default();
            let synth = v1630_press(&mut r, route, 60, &own);
            v1630_run(&mut r);
            if released {
                r.e.release_audition();
            } else {
                r.e.stop_audition();
            }
            v1630_press(&mut r, route, 64, &own);
            v1630_run(&mut r);
            assert!(!synth.held.lock().unwrap().contains(&60), "{route} drag {released}");
            assert!(synth.held.lock().unwrap().contains(&64), "{route} drag {released}");
            r.e.stop_audition();
            v1630_run(&mut r);
            assert!(synth.held.lock().unwrap().is_empty(), "{route} stop {released}");
        }
    }
}

/// On the real piano a click rings out (and Stop cuts that tail), while
/// key-up after a long hold cuts at once, on both private-copy routes.
#[test]
fn v1630_piano_click_rings_out_and_long_hold_cuts() {
    let reg = crate::synth::Registry::open(
        std::env::temp_dir().join(format!("sp-v1630-{}", std::process::id())),
    );
    let peak = |r: &mut V1313Rig| {
        v1630_run(r);
        r.io.l.iter().fold(0.0f32, |m, x| m.max(x.abs()))
    };
    for track in [0, AUD_PV] {
        let press = |r: &mut V1313Rig| {
            let piano = reg.create_instance("piano", 48000.0, &[]).expect("bundled piano");
            r.e.play_audition(track, v1520_hold(60), Some(Arc::new(SynthHandle::Script(piano))));
        };
        let mut r = v1630_rig(1024);
        press(&mut r);
        r.e.release_audition();
        for _ in 0..5 {
            assert!(peak(&mut r) > 0.0, "sounding through the 100 ms");
        }
        assert!(peak(&mut r) > 0.0, "release tail");
        r.e.stop_audition();
        peak(&mut r);
        assert_eq!(peak(&mut r), 0.0, "Stop cuts the tail");

        // The shortest hold that counts as long, and a much longer one.
        for blocks in [5, 20] {
            let mut r = v1630_rig(1024);
            press(&mut r);
            for _ in 0..blocks {
                assert!(peak(&mut r) > 0.0, "held");
            }
            r.e.release_audition();
            v1630_run(&mut r);
            // v2040: the cut is a 5 ms fade, not a step.
            let after = r.io.l[240..].iter().fold(0.0f32, |m, x| m.max(x.abs()));
            assert_eq!(after, 0.0, "cut, no tail after {blocks} blocks");
        }
    }
}
