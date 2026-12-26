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
                assert!(r.e.take_aud_drained(), "the UI gets to retire the pool");
                r.e.stop_audition();
                v1630_run(&mut r);
                r.take();
            }
        }
    }
}

/// The note-off leaves in the first block at or past 100 ms, on every route:
/// live plugin, private script copy, default piano.
#[test]
fn v1630_released_key_ends_at_the_minimum_on_every_route() {
    let n = 1024;
    let blocks = 4800usize.div_ceil(n);
    for route in ["plugin", "copy", "default"] {
        let mut r = v1630_rig(n);
        let own = Arc::new(V1313Synth::default());
        let inst = Some(Arc::new(SynthHandle::Vst(own.clone())));
        match route {
            "plugin" => r.e.play_audition(0, v1520_hold(60), None),
            "copy" => r.e.play_audition(0, v1520_hold(60), inst),
            _ => r.e.play_audition(AUD_PV, v1520_hold(60), inst),
        }
        r.e.release_audition();
        let synth = if route == "plugin" { r.synth[0].clone() } else { own };
        for _ in 0..blocks {
            v1630_run(&mut r);
        }
        assert_eq!(synth.take(), vec![V1313_ON], "{route}: still sounding");
        assert!(synth.held.lock().unwrap().contains(&60), "{route}");
        v1630_run(&mut r);
        v1630_run(&mut r);
        assert!(synth.held.lock().unwrap().is_empty(), "{route}: released");
    }
}

/// A key held past the minimum ends in the very next block, as before.
#[test]
fn v1630_long_hold_releases_at_once() {
    let mut r = v1630_rig(1024);
    r.e.play_audition(0, v1520_hold(60), None);
    for _ in 0..20 {
        v1630_run(&mut r);
    }
    r.take();
    r.e.release_audition();
    v1630_run(&mut r);
    assert_eq!(r.take()[0], vec![V1630_OFF]);
}

/// Another key, or Stop, cuts a released note without waiting.
#[test]
fn v1630_next_key_and_stop_cut_a_released_note() {
    let mut r = v1630_rig(1024);
    r.e.play_audition(0, v1520_hold(60), None);
    v1630_run(&mut r);
    r.e.release_audition();
    r.take();
    r.e.play_audition(0, v1520_hold(64), None);
    v1630_run(&mut r);
    assert_eq!(r.take()[0], vec![V1630_OFF, [0x90, 64, 100]]);
    // The new key is held: releasing the old one never touches it.
    for _ in 0..10 {
        v1630_run(&mut r);
    }
    assert_eq!(r.take()[0], Vec::<[u8; 3]>::new());
    r.e.release_audition();
    r.e.stop_audition();
    v1630_run(&mut r);
    assert_eq!(r.take()[0], vec![[0x80, 64, 0]]);
}
