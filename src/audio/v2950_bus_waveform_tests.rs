// v2950 (card t_9362743d): the waveform of what leaves a track.
// Included in `audio::tests`; the rig is `v1306_*` (stereo out, master at
// unity). One block is one column, so where the bus is the only thing heard
// each column must equal the lowest and highest sample of the real output.

/// Track 0 plays a tone into bus 1, which has no clips and alone reaches the
/// master. Input monitoring is off.
fn v2950_engine() -> Arc<Engine> {
    assert_eq!(v1306_n(), BUS_WAVE_FRAMES);
    let e = v1306_engine();
    let mut arr = Arrangement::new();
    arr.insert(0, 0, Clip::new(0, 0));
    let tone: Vec<f32> = (0..48000).map(|i| 0.1 + 0.3 * (i as f32 * 0.05).sin()).collect();
    e.set_project(Arc::new(vec![Arc::from(tone)]), Arc::new(arr), 48000);
    e.set_monitor_on(false);
    e.set_track_route(0, 1 << 1, false);
    e.set_track_route(1, 0, true);
    e.set_transport(true);
    e
}

fn v2950_out(io: &V1306Io) -> [f32; 2] {
    let all = || io.l.iter().chain(&io.r).copied();
    [all().fold(f32::INFINITY, f32::min), all().fold(f32::NEG_INFINITY, f32::max)]
}

/// Settle the ramps, run one block, and return its column of track `t`, which
/// must be exactly what was heard.
fn v2950_heard(e: &Engine, p: &mut Proc, io: &V1306Io, t: usize, what: &str) -> [f32; 2] {
    v1306_run(p, io);
    v1306_run(p, io);
    let mut cols = Vec::new();
    let before = e.bus_waveform(t, &mut cols, 1);
    v1306_run(p, io);
    assert_eq!(e.bus_waveform(t, &mut cols, 1), before + 1, "{what}: one column a block");
    assert_eq!(cols, [v2950_out(io)], "{what}: the waveform is the output");
    cols[0]
}

/// The height of a waveform column.
fn v2950_size(c: [f32; 2]) -> f32 {
    c[1] - c[0]
}

/// Gain, pan and mute, with the chain given by `boost(e, on)` (x2 when on).
fn v2950_follows(e: &Arc<Engine>, boost: &dyn Fn(&Engine, bool)) {
    let (mut p, io) = (v1306_proc(e), v1306_io());
    e.set_bus_waveform_tracks(1 << 1);
    // The tone repeats about every half block; sizes of two blocks differ a bit.
    let near = |a: f32, b: f32, what: &str| assert!((a / b - 1.0).abs() < 0.1, "{what}: {a}, want {b}");
    boost(e, false);
    let dry = v2950_size(v2950_heard(e, &mut p, &io, 1, "routed tone"));
    assert!(dry > 0.1, "the bus carries the tone: {dry}");
    boost(e, true);
    let wet = v2950_size(v2950_heard(e, &mut p, &io, 1, "effect on"));
    near(wet, 2.0 * dry, "the bus effect doubles it");
    e.set_loop_gain(0, 0.5);
    near(v2950_size(v2950_heard(e, &mut p, &io, 1, "gain down")), dry, "the gain halves it");
    // The bus fader does not scale what it receives (MIXER-ROUTING.md § 4.2);
    // the picture must not claim otherwise.
    e.set_loop_vol(1, 0.1);
    near(v2950_size(v2950_heard(e, &mut p, &io, 1, "bus fader")), dry, "as heard");
    e.set_loop_pan(1, 0.2);
    v2950_heard(e, &mut p, &io, 1, "panned");
    e.set_track_on(1, false);
    assert_eq!(v2950_heard(e, &mut p, &io, 1, "muted"), [0.0, 0.0]);
    e.set_track_on(1, true);
    assert!(v2950_size(v2950_heard(e, &mut p, &io, 1, "unmuted")) > 0.05);
}

#[test]
fn v2950_bus_waveform_follows_script_effects_gain_and_mute() {
    if !crate::fx::rustc_available() {
        return;
    }
    let (reg, dir) = v48_reg("v2950", "v253x2", V253_X2_SRC);
    let e = v2950_engine();
    v253_gain_track(&e, &reg, 1, 1);
    v2950_follows(&e, &|e, on| e.set_chain_enabled(1, on));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn v2950_bus_waveform_follows_plugin_effects_gain_and_mute() {
    let e = v2950_engine();
    let probe = v2470_probe(&e, 1);
    v2950_follows(&e, &|_, on| {
        probe.boost.store((on as u8 as f32).to_bits(), Ordering::Relaxed);
    });
}

/// The live input of a selected track reaches the master through that track,
/// whichever pass carries it.
#[test]
fn v2950_bus_waveform_includes_the_live_input() {
    for plugin in [false, true] {
        for clip in [false, true] {
            let e = if clip { v2470_engine(&[0], v2470_clip()) } else { v1306_engine() };
            let _probe = plugin.then(|| v2470_probe(&e, 0));
            e.set_selection(0, 0);
            e.set_transport(true);
            e.set_bus_waveform_tracks(1);
            let (mut p, io) = (v1306_proc(&e), v1306_io());
            let what = format!("plugin {plugin}, clip {clip}");
            let c = v2950_heard(&e, &mut p, &io, 0, &what);
            assert!(c[1] > 0.1, "{what}: input heard, {c:?}");
            if clip {
                // A preview take keeps the input out of the chain.
                e.set_rec_preview(0, true);
                e.start_rec(0);
                let d = v2950_heard(&e, &mut p, &io, 0, &format!("{what}, preview take"));
                assert!((d[1] - c[1]).abs() < 1e-5, "{what}: {d:?}, want {c:?}");
            }
        }
    }
}

/// A track that only feeds other tracks shows what it sends them, plus its live
/// input, which is always heard. Here both reach the output unchanged.
#[test]
fn v2950_bus_waveform_of_a_track_that_skips_the_master_is_its_send() {
    for plugin in [false, true] {
        let e = v2950_engine();
        let _probe = plugin.then(|| v2470_probe(&e, 0));
        e.set_selection(0, 0);
        e.set_bus_waveform_tracks(0b11);
        let (mut p, io) = (v1306_proc(&e), v1306_io());
        let mut cols = Vec::new();
        let mut sent = Vec::new();
        for monitor in [false, true] {
            e.set_monitor_on(monitor);
            for _ in 0..3 {
                v1306_run(&mut p, &io);
            }
            e.bus_waveform(0, &mut cols, 1);
            for (got, out) in cols[0].iter().zip(v2950_out(&io)) {
                assert!((got - out).abs() < 1e-6, "plugin {plugin}, monitor {monitor}: {cols:?}, heard {out}");
            }
            sent.push(cols[0]);
            e.bus_waveform(1, &mut cols, 1);
            assert!(v2950_size(cols[0]) > 0.1, "the bus keeps its own");
        }
        assert!(sent[1][1] > sent[0][1] + 0.1, "the input came on top: {sent:?}");
        e.set_monitor_on(false);
        e.set_track_route(0, 0, false);
        for _ in 0..3 {
            v1306_run(&mut p, &io);
        }
        e.bus_waveform(0, &mut cols, 1);
        assert_eq!(cols, [[0.0, 0.0]], "routed nowhere, nothing leaves");
    }
}

/// Drawing a bus changes no output sample and costs the audio thread no
/// allocation, from the first block on.
#[test]
fn v2950_bus_waveform_leaves_the_audio_thread_alone() {
    for plugin in [false, true] {
        let run = |tracks: u128| {
            let e = v2950_engine();
            let probe = plugin.then(|| v2470_probe(&e, 1));
            let (mut p, io) = (v1306_proc(&e), v1306_io());
            let mut evs = Vec::new();
            let mut block = || {
                if let Some(q) = &probe {
                    q.got.lock().unwrap().clear();
                    q.heard.lock().unwrap().clear();
                }
                let a = crate::testing_alloc::allocs_during(|| p.process_block(v1306_n(), &mut evs, &io));
                (a, v186_bits(&io.l), v186_bits(&io.r))
            };
            for _ in 0..3 {
                block();
            }
            e.set_bus_waveform_tracks(tracks);
            let seen: Vec<_> = (0..4).map(|_| block()).collect();
            let mut cols = Vec::new();
            assert_eq!(e.bus_waveform(1, &mut cols, 8), if tracks == 0 { 0 } else { 4 });
            seen
        };
        let closed = run(0);
        assert!(closed[0].1.iter().any(|&b| b != 0), "the bus sounds");
        if !plugin {
            // The test plugin logs its input, which allocates.
            assert_eq!(closed[0].0, 0);
        }
        for tracks in [1 << 1, u128::MAX] {
            assert_eq!(run(tracks), closed, "plugin {plugin}, tracks {tracks:x}: same samples and allocations");
        }
    }
}

/// With nothing connected and nothing playing the waveform runs out to silence.
#[test]
fn v2950_bus_waveform_scrolls_while_idle() {
    let e = v1306_engine();
    e.set_bus_waveform_tracks(1 << 1);
    let (h, _rx) = std::sync::mpsc::sync_channel::<Evt>(64);
    let none = || Arc::new(AtomicU64::new(0));
    let unity = || Arc::new(AtomicU32::new(1.0f32.to_bits()));
    let meter = Arc::new(crate::meter::MeterRing::new());
    let mut p = v1306_proc(&e);
    (p.mask_in, p.mask_out_l, p.mask_out_r) = (none(), none(), none());
    (p.tx, p.gain, p.meter) = (EvtTx(h), unity(), meter);
    let io = v1306_io();
    for _ in 0..3 {
        v1306_run(&mut p, &io);
    }
    let mut cols = Vec::new();
    assert_eq!(e.bus_waveform(1, &mut cols, 8), 3);
    assert_eq!(cols, [[0.0, 0.0]; 3]);
    assert_eq!(e.bus_waveform(0, &mut cols, 8), 0, "nobody draws track 0");
}
