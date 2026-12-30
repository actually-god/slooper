// v2550 (card t_2a9d072e): the tempo and position that synced effects and hosted
// plugins get in an export are those of playback, under a tempo curve and with
// several time sections.

use crate::vsthost::HostTransport as V2550Tp;

/// 90 BPM set by hand and DC with clicks on track 1. With `curve`, a tempo ramp
/// from 100 to 200 BPM over half a second, held after it.
fn v2550_song(curve: bool) -> Arc<Engine> {
    let e = Engine::new();
    e.set_sample_rate(48_000);
    e.metro_bpm.store(90, Ordering::Relaxed);
    e.metro_bpm_set.store(90, Ordering::Relaxed);
    let audio: Arc<[f32]> = (0..60_000).map(|i| if i % 10_000 == 0 { 0.9 } else { 0.4 }).collect();
    let mut arr = Arrangement::new();
    arr.insert(0, 0, Clip::new(0, 2_000));
    e.set_project(Arc::new(vec![audio]), Arc::new(arr), 96_000);
    if curve {
        v2540_curve(&e, 0, crate::automation::TARGET_MASTER_TEMPO, 20_000, (100.0, 200.0), 24_000);
    }
    e
}

/// One bar of a single beat at 120 BPM, then 77 BPM in 6/8.
fn v2550_sections() -> Arc<crate::tempo::CompiledMap> {
    let mut m = crate::tempo::TempoMap::single(120, 1, 1);
    let b = m.insert(1).unwrap();
    m.set(b, 77, 6, 8, 1).unwrap();
    Arc::new(m.compile(48_000))
}

/// The bundled gater, locked to the song: two pulses a beat, no spread.
fn v2550_gater(reg: &crate::fx::Registry) -> TrackFx {
    let set = [2.0, 2.0, 0.5, 0.1, 0.0, 1.0, 1.0, 0.0, 1.0];
    let inst = reg.create_instance("gater", 48_000.0, &set).expect("bundled gater");
    TrackFx { slots: Arc::new(vec![FxSlot::scripted(inst, reg.desc("gater").unwrap().clone())]) }
}

/// A synced effect sounds as in playback, sample by sample, wherever its chain is.
/// The clicks also show that no clip has moved.
#[test]
fn v2550_synced_effect_matches_playback() {
    if !crate::fx::rustc_available() {
        return;
    }
    let gater = crate::fx::EXAMPLES.iter().find(|x| x.0 == "gater.rs").unwrap().1;
    let (reg, dir) = v48_reg("v2550", "gater", gater);
    let playback = |e: &Arc<Engine>| {
        let mut p = v117_proc(e);
        e.set_transport(true);
        let heard = v117_run_blocks(&mut p, 90_112, CURVE_STEP);
        e.set_transport(false);
        heard
    };
    for (what, curve, sections) in [("curve", true, false), ("sections", false, true), ("both", true, true)] {
        for place in ["track", "master", "routed"] {
            let e = v2550_song(curve);
            e.set_tempo_map(sections.then(v2550_sections));
            match place {
                "track" => e.set_track_fx(0, v2550_gater(&reg)),
                "master" => e.set_master_fx(v2550_gater(&reg)),
                _ => {
                    e.set_track_route(0, 1 << 1, false);
                    e.set_track_fx(1, v2550_gater(&reg));
                }
            }
            let file = e.render_project().expect("content");
            let stem = e.render_track(0);
            let all = [(0, 0, 0), (0, 1, 0)];
            let part = e.render_selection(&all[..1 + usize::from(curve)]);
            let heard = playback(&e);
            // Playback fades a starting track in over its first block.
            let off = v1890_off(&file[2_304..90_112], &heard[2_304..]);
            assert!(off < 2e-3, "{what}, {place}: off by {off}");
            let shut = (3_000..60_000).filter(|i| heard[*i].abs() < 0.01).count();
            assert!((10_000..50_000).contains(&shut), "{what}, {place}: gated, {shut} silent samples");
            if place == "track" {
                assert!(v1890_off(&stem.expect("content"), &file) < 1e-6, "{what}: the track alone");
                let (from, part) = part.expect("content");
                assert_eq!(from, 2_000);
                // A selection reads the tempo at other samples than the callback, so
                // the gate's edges can lie a few samples apart.
                let differ = part.iter().zip(&heard[2_000..]).skip(304).filter(|(a, b)| (**a - **b).abs() > 0.02).count();
                assert!(differ < part.len() / 25, "{what}: {differ} samples of the selection differ");
            }
        }
    }
    // Not the tempo set by hand.
    let gated = |curve: bool| {
        let e = v2550_song(curve);
        e.set_track_fx(0, v2550_gater(&reg));
        e.render_project().expect("content")
    };
    let (by_hand, curved) = (gated(false), gated(true));
    let from = 20_224; // the first reading after the clip's start
    assert!(v1890_off(&by_hand[..from - 256], &curved[..from - 256]) < 1e-6, "by hand before the clip");
    assert!(v1890_off(&by_hand[from..], &curved[from..]) > 0.3, "the curve after it");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Run `export` and return the transports each private plugin copy was given.
fn v2550_exported(emits: bool, export: impl FnOnce()) -> Vec<Vec<V2550Tp>> {
    let copies = Arc::new(std::sync::Mutex::new(Vec::new()));
    let kept = copies.clone();
    V2380_COPY.set(Some(Box::new(move || {
        let copy = Arc::new(V1930Synth { emits, ..V1930Synth::new(0, 480) });
        kept.lock().unwrap().push(copy.clone());
        copy
    })));
    export();
    V2380_COPY.set(None);
    let copies = copies.lock().unwrap();
    copies.iter().map(|c| c.tps.lock().unwrap().clone()).collect()
}

/// `got` and `want` tell a plugin the same.
fn v2550_same(got: &V2550Tp, want: &V2550Tp) -> bool {
    let near = |a: f64, b: f64| (a - b).abs() < 1e-6;
    (got.playing, got.num, got.den, got.pos_samples, got.bar_number)
        == (want.playing, want.num, want.den, want.pos_samples, want.bar_number)
        && near(got.bpm, want.bpm)
        && near(got.pos_q, want.pos_q)
        && near(got.bar_start_q, want.bar_start_q)
}

/// A hosted effect and a hosted instrument are told what playback tells them, and
/// the instrument's notes start where playback starts them.
#[test]
fn v2550_hosted_plugins_get_playbacks_transport() {
    const N: usize = crate::vsthost::VST_BLOCK;
    for (what, curve, sections) in [("curve", true, false), ("sections", false, true), ("both", true, true)] {
        let song = || {
            let e = v2550_song(curve);
            e.set_tempo_map(sections.then(v2550_sections));
            e
        };
        // The effect: every block of playback against that block of the export.
        let (e, live) = (song(), Arc::new(V1930Synth::new(0, 480)));
        e.set_track_fx(0, TrackFx { slots: Arc::new(vec![FxSlot::vst(live.clone())]) });
        let mut p = v117_proc(&e);
        e.set_transport(true);
        v117_run_blocks(&mut p, 96_000, N);
        let heard: Vec<V2550Tp> = live.tps.lock().unwrap().iter().copied().filter(|t| t.playing).collect();
        assert!(heard.iter().any(|t| t.pos_samples > 60_000) && heard.iter().any(|t| t.bpm != heard[0].bpm), "{what}");
        for (scope, copies) in [
            ("project", v2550_exported(false, || drop(e.render_project()))),
            ("track", v2550_exported(false, || drop(e.render_track(0)))),
        ] {
            assert_eq!(copies.len(), 1, "{what}, {scope}");
            for want in &heard {
                let got = copies[0].iter().find(|t| t.pos_samples == want.pos_samples).expect("every block");
                assert!(v2550_same(got, want), "effect, {what}, {scope}: {got:?}, playback {want:?}");
            }
        }

        // The instrument, which renders before the block's other curves are read.
        let (e, live) = (song(), Arc::new(V1930Synth::new(0, 480)));
        let (mut assets, mut arr) = ((*e.assets()).clone(), (*e.arrangement()).clone());
        let mut midi = vec![None; assets.len()];
        assets.push(Arc::from([]));
        midi.push(Some(Arc::new(v2380_pattern(&[(69, 0, 900, &[]), (64, 960, 900, &[])]))));
        arr.insert(0, 0, Clip::new(midi.len() as u32 - 1, 2_000));
        e.set_project(Arc::new(assets), Arc::new(arr), 96_000);
        e.set_midi_assets(Arc::new(midi));
        e.set_track_synth(0, Some(Arc::new(SynthHandle::Vst(live.clone()))));
        let mut file = Vec::new();
        let copies = v2550_exported(false, || file = e.render_project().expect("content"));
        let mut p = v117_proc(&e);
        e.set_transport(true);
        let sound = v117_run_blocks(&mut p, 96_000, N);
        // Sample by sample: the second note starts at 50 000, after the tempo change.
        let off = v1890_off(&file[2_304..96_000], &sound[2_304..]);
        assert!(off < 1e-3 && v1890_peak(&sound[50_000..60_000]) > 0.5, "{what}: notes off by {off}");
        let heard = live.tps.lock().unwrap().clone();
        let mut seen = 0;
        for want in heard.iter().filter(|t| t.playing) {
            let got = copies[0].iter().find(|t| t.pos_samples == want.pos_samples).expect("every block");
            assert!(v2550_same(got, want), "instrument, {what}: {got:?}, playback {want:?}");
            seen += 1;
        }
        assert!(seen > 100, "{what}: {seen} blocks");
    }
}

/// The block in which a curve starts already has its tempo, for an instrument in
/// playback as in the export: when it starts, and when the playhead is moved into it
/// while stopped.
#[test]
fn v2550_instrument_gets_a_new_tempo_on_the_same_block() {
    const N: usize = crate::vsthost::VST_BLOCK;
    const AT: u64 = 40 * N as u64;
    let e = v2550_song(false);
    v2540_curve(&e, 0, crate::automation::TARGET_MASTER_TEMPO, AT, (150.0, 150.0), 24_000);
    let live = Arc::new(V1930Synth::new(0, 480));
    let (mut assets, mut arr) = ((*e.assets()).clone(), (*e.arrangement()).clone());
    let (mut midi, mut autos) = (vec![None; assets.len()], (*e.auto_assets()).clone());
    assets.push(Arc::from([]));
    autos.push(None);
    midi.push(Some(Arc::new(v2380_pattern(&[(69, 0, 1_900, &[])]))));
    arr.insert(0, 0, Clip::new(midi.len() as u32 - 1, 2_000));
    e.set_project(Arc::new(assets), Arc::new(arr), 96_000);
    e.set_midi_assets(Arc::new(midi));
    e.set_auto_assets(Arc::new(autos));
    e.set_track_synth(0, Some(Arc::new(SynthHandle::Vst(live.clone()))));
    let copies = v2550_exported(false, || drop(e.render_project()));
    let mut p = v117_proc(&e);
    e.set_transport(true);
    v117_run_blocks(&mut p, 50 * N, N);
    let heard = live.tps.lock().unwrap().clone();
    let at = |all: &[V2550Tp], pos: u64| all.iter().find(|t| t.pos_samples == pos as i64).expect("a block").bpm;
    for (what, tps) in [("playback", &heard), ("export", &copies[0])] {
        assert_eq!((at(tps, AT - N as u64), at(tps, AT)), (90.0, 150.0), "{what}");
    }

    // Stopped, with the tempo set by hand again, then moved into the curve.
    e.set_transport(false);
    v117_run_blocks(&mut p, 2 * N, N);
    e.metro_bpm.store(90, Ordering::Relaxed);
    live.tps.lock().unwrap().clear();
    e.seek_to(AT + 4 * N as u64);
    v117_run_blocks(&mut p, N, N);
    let moved = live.tps.lock().unwrap().clone();
    assert!(!moved.is_empty() && moved.iter().all(|t| t.bpm == 150.0), "{moved:?}");
}

/// One constant tempo: a long pass goes to the plugin in slices, and every slice
/// says where it is. The position used to start again with each.
#[test]
fn v2550_a_long_pass_keeps_its_position() {
    let e = v2550_song(false);
    e.set_track_fx(0, TrackFx { slots: Arc::new(vec![FxSlot::vst(Arc::new(V1930Synth::new(0, 480)))]) });
    for (from, copies) in [
        (0, v2550_exported(false, || drop(e.render_project()))),
        (2_000, v2550_exported(false, || drop(e.render_selection(&[(0, 0, 0)])))),
    ] {
        assert!(copies[0].len() > 5);
        for (k, t) in copies[0].iter().enumerate() {
            let at = from + (k * crate::vsthost::VST_BLOCK * 16) as i64;
            assert_eq!((t.pos_samples, t.bpm), (at, 90.0));
            assert!((t.pos_q - at as f64 * 90.0 / 2_880_000.0).abs() < 1e-9);
        }
    }
}

/// A sequencer that plays another track's instrument hears the curve too.
#[test]
fn v2550_note_source_gets_the_curves_tempo() {
    let e = v2550_song(true);
    let source = Arc::new(V1930Synth { emits: true, ..V1930Synth::new(0, 480) });
    e.set_track_synth(1, Some(Arc::new(SynthHandle::Vst(source))));
    e.set_track_synth(0, Some(Arc::new(SynthHandle::Vst(Arc::new(V1930Synth::new(0, 480))))));
    assert!(e.set_note_dest(1, Some(0)));
    let copies = v2550_exported(true, || drop(e.render_project()));
    let bpm = |at: i64| copies[0].iter().rev().find(|t| t.pos_samples <= at).expect("a block").bpm;
    assert_eq!((bpm(10_000), bpm(50_000)), (90.0, 200.0));
}

/// A note bent an octave up is read back at double speed: each block's tempo is
/// that of the moment it is heard, and the position runs on without a jump.
#[test]
fn v2550_bent_notes_get_the_curves_tempo() {
    const N: usize = crate::vsthost::VST_BLOCK;
    let synth: Arc<dyn crate::vsthost::StageEntry> = Arc::new(V1930Synth::new(0, 480));
    let bend: &[(f32, f32)] = &[(0.0, 1200.0), (1.0, 1200.0)];
    let e = v2380_song(synth.clone(), v2380_pattern(&[(69, 0, 1_200, bend)]), 10_000);
    v2540_curve(&e, 0, crate::automation::TARGET_MASTER_TEMPO, 20_000, (100.0, 200.0), 24_000);
    let r = e.offline_render(e.published_offline_project());
    r.shifters.borrow_mut().insert(Arc::as_ptr(&synth).cast::<()>() as usize, Shifter::Tape);
    let copies = v2550_exported(false, || drop(r.render_tracks(None)));
    let note: Vec<&V2550Tp> = copies[0].iter().filter(|t| t.playing).collect();
    assert!(note.len() > 100_000 / N, "{} blocks", note.len());
    for (k, t) in note.iter().enumerate() {
        assert_eq!(t.pos_samples, 10_000 + (k * N) as i64);
        let heard = 10_000.0 + (k * N) as f64 / 2.0;
        let want = if heard < 20_000.0 { 120.0 } else { 100.0 + ((heard - 20_000.0) / 240.0).min(100.0) };
        assert!((t.bpm - want).abs() <= 1.0, "block {k}, heard at {heard}: {} BPM, expected {want}", t.bpm);
    }
}
