// v1306 (card t_a8c66680): live input through EVERY selected track.
// Included at the end of `audio::tests` (engine internals are private).

/// Slot 0 in, slot 0 = left bus, slot 1 = right bus.
struct V1306Io {
    inp: Vec<f32>,
    l: Vec<f32>,
    r: Vec<f32>,
}
impl crate::backend::BlockIo for V1306Io {
    fn in_buf(&self, slot: usize) -> *const f32 {
        if slot == 0 {
            self.inp.as_ptr()
        } else {
            std::ptr::null()
        }
    }
    fn out_buf(&self, slot: usize) -> *mut f32 {
        match slot {
            0 => self.l.as_ptr() as *mut f32,
            1 => self.r.as_ptr() as *mut f32,
            _ => std::ptr::null_mut(),
        }
    }
}

fn v1306_n() -> usize {
    256
}

fn v1306_proc(e: &Arc<Engine>) -> Proc {
    let (h, _rx) = std::sync::mpsc::sync_channel::<Evt>(64);
    new_proc(
        EvtTx(h),
        Arc::new(std::sync::atomic::AtomicU32::new(1.0f32.to_bits())),
        Arc::new(std::sync::atomic::AtomicU32::new(0)),
        Arc::new(crate::meter::MeterRing::new()),
        Arc::new(std::sync::atomic::AtomicU64::new(0)),
        Arc::new(std::sync::atomic::AtomicU64::new(1)),
        Arc::new(std::sync::atomic::AtomicU64::new(1)),
        Arc::new(std::sync::atomic::AtomicU64::new(2)),
        e.clone(),
        48000,
    )
}

fn v1306_io() -> V1306Io {
    V1306Io {
        inp: vec![1.0; v1306_n()],
        l: vec![0.0; v1306_n()],
        r: vec![0.0; v1306_n()],
    }
}

fn v1306_run(p: &mut Proc, io: &V1306Io) {
    let mut evs: Vec<(u32, Vec<u8>)> = Vec::new();
    p.process_block(v1306_n(), &mut evs, io);
}

/// Distinct gain and pan on tracks 0, 1, 2 and 100 (100 lives in the
/// selection mask's high word).
fn v1306_engine() -> Arc<Engine> {
    let e = Engine::new();
    e.set_sample_rate(48000);
    for (t, gain, pan) in [(0, 0.5, 0.0), (1, 0.9, 0.5), (2, 0.25, 1.0), (100, 0.125, 0.5)] {
        e.set_loop_vol(t, gain);
        e.set_loop_gain(t, 1.0);
        e.set_loop_pan(t, pan);
    }
    e
}

/// What a unity input must produce through plain tracks `ts`.
fn v1306_expect(e: &Engine, ts: &[usize]) -> (f32, f32) {
    let mut out = (0.0f32, 0.0f32);
    for &t in ts {
        let gain = f32::from_bits(e.vol[t].load(Ordering::Relaxed));
        let (l, r) = pan_gains(f32::from_bits(e.pan[t].load(Ordering::Relaxed)));
        out.0 += gain * l;
        out.1 += gain * r;
    }
    out
}

fn v1306_assert_level(io: &V1306Io, want: (f32, f32), what: &str) {
    for (i, (l, r)) in io.l.iter().zip(&io.r).enumerate() {
        assert!(
            (l - want.0).abs() < 1e-5 && (r - want.1).abs() < 1e-5,
            "{what}: sample {i} = ({l}, {r}), want {want:?}"
        );
    }
}

fn v1306_set(ts: &[usize]) -> u128 {
    ts.iter().fold(0, |m, &t| m | (1u128 << t))
}

#[test]
fn v1306_monitor_sums_every_selected_track_gain_and_pan() {
    let e = v1306_engine();
    let mut p = v1306_proc(&e);
    let io = v1306_io();
    e.set_selection(0, v1306_set(&[0, 2, 100]));
    v1306_run(&mut p, &io);
    v1306_run(&mut p, &io);
    v1306_assert_level(&io, v1306_expect(&e, &[0, 2, 100]), "three selected");
}

#[test]
fn v1306_monitor_single_selection_and_off_unchanged() {
    let e = v1306_engine();
    let mut p = v1306_proc(&e);
    let io = v1306_io();
    e.set_selection(1, 0);
    v1306_run(&mut p, &io);
    v1306_run(&mut p, &io);
    v1306_assert_level(&io, v1306_expect(&e, &[1]), "single selection");
    e.set_selection(0, v1306_set(&[0, 1, 2]));
    v1306_run(&mut p, &io);
    e.set_monitor_on(false);
    v1306_run(&mut p, &io);
    v1306_run(&mut p, &io);
    v1306_assert_level(&io, (0.0, 0.0), "monitoring off");
    e.set_monitor_on(true);
    v1306_run(&mut p, &io);
    v1306_run(&mut p, &io);
    v1306_assert_level(&io, v1306_expect(&e, &[0, 1, 2]), "monitoring back on");
}

/// A chain that emits a level whatever its input is: the stand-in for a
/// delay/reverb tail, which an input-side ramp cannot silence.
const V1306_TAIL_SRC: &str = r#"include!("effect_api.rs");

extern "C" fn create(_sr: f64) -> *mut core::ffi::c_void {
    Box::into_raw(Box::new(0usize)) as *mut core::ffi::c_void
}
extern "C" fn destroy(_s: *mut core::ffi::c_void) {
    if !_s.is_null() { drop(unsafe { Box::from_raw(_s as *mut usize) }); }
}
extern "C" fn process(_s: *mut core::ffi::c_void, _input: f32, _p: *const f32) -> f32 {
    0.5
}

static PARAMS: [EffectParamV1; 0] = [];
pub static DESC: EffectInfoV1 = EffectInfoV1 {
abi: SLOOPER_EFFECT_ABI,
name: c"Tail".as_ptr(),
author: core::ptr::null(),
description: core::ptr::null(),
n_params: 0,
params: PARAMS.as_ptr(),
create,
destroy,
process,
};
#[no_mangle]
pub extern "C" fn slooper_effect_info() -> *const EffectInfoV1 { &DESC }
"#;

fn v1306_script_chain(e: &Engine, t: usize, reg: &crate::fx::Registry, name: &str) {
    let desc = reg.desc(name).unwrap().clone();
    let inst = reg.create_instance(name, 48000.0, &[]).unwrap();
    e.set_track_fx(
        t,
        TrackFx {
            slots: Arc::new(vec![FxSlot::scripted(inst, desc)]),
        },
    );
}

/// Each member runs its OWN chain: quarter gain on track 2 only.
#[test]
fn v1306_monitor_runs_each_selected_tracks_script_chain() {
    if !crate::fx::rustc_available() {
        return;
    }
    let (reg, dir) = v48_reg("v1306q", "v1306quarter", QUARTER_SRC);
    let e = v1306_engine();
    v1306_script_chain(&e, 2, &reg, "v1306quarter");
    let mut p = v1306_proc(&e);
    let io = v1306_io();
    e.set_selection(0, v1306_set(&[0, 2]));
    v1306_run(&mut p, &io);
    v1306_run(&mut p, &io);
    let dry = v1306_expect(&e, &[0]);
    let wet = v1306_expect(&e, &[2]);
    v1306_assert_level(
        &io,
        (dry.0 + wet.0 * 0.25, dry.1 + wet.1 * 0.25),
        "own chain per track",
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// Joining and leaving ramp the track's whole OUTPUT across one block,
/// tail included: no sample-to-sample step bigger than the ramp's own.
#[test]
fn v1306_monitor_deselect_fades_out_without_click() {
    if !crate::fx::rustc_available() {
        return;
    }
    let (reg, dir) = v48_reg("v1306t", "v1306tail", V1306_TAIL_SRC);
    let e = v1306_engine();
    v1306_script_chain(&e, 1, &reg, "v1306tail");
    let mut p = v1306_proc(&e);
    let io = v1306_io();
    // Two blocks: the first carries the engine's own start-up gain ramp.
    v1306_run(&mut p, &io);
    v1306_run(&mut p, &io);
    let single = v1306_expect(&e, &[0]);
    let (pl, pr) = pan_gains(0.5);
    let both = (single.0 + 0.5 * pl, single.1 + 0.5 * pr);
    for (mask, from, to, what) in [
        (v1306_set(&[0, 1]), single, both, "join"),
        (v1306_set(&[0]), both, single, "leave"),
    ] {
        let mut prev = io.l[v1306_n() - 1];
        e.set_selection(0, mask);
        v1306_run(&mut p, &io);
        assert!(
            (io.l[0] - from.0).abs() < 0.01,
            "{what}: starts at the old level, got {} want {}",
            io.l[0],
            from.0
        );
        let step = (to.0 - from.0).abs() / v1306_n() as f32 * 1.5;
        for (i, &v) in io.l.iter().enumerate() {
            assert!((v - prev).abs() <= step, "{what}: click at {i}: {prev} -> {v}");
            prev = v;
        }
        v1306_run(&mut p, &io);
        v1306_assert_level(&io, to, what);
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// Plugin chains on two selected tracks each process the live input.
#[test]
fn v1306_monitor_runs_each_selected_tracks_plugin_chain() {
    let e = v1306_engine();
    let probes = [
        Arc::new(super::w12g_tests::V261Probe::default()),
        Arc::new(super::w12g_tests::V261Probe::default()),
    ];
    for (probe, t) in probes.iter().zip([0, 2]) {
        e.set_track_fx(
            t,
            TrackFx {
                slots: Arc::new(vec![FxSlot::vst(probe.clone())]),
            },
        );
    }
    e.set_transport(true);
    let mut p = v1306_proc(&e);
    let io = v1306_io();
    e.set_selection(0, v1306_set(&[0, 2]));
    v1306_run(&mut p, &io);
    for probe in &probes {
        probe.got.lock().unwrap().clear();
    }
    v1306_run(&mut p, &io);
    for (i, probe) in probes.iter().enumerate() {
        assert_eq!(
            probe.got.lock().unwrap().len(),
            1,
            "plugin {i}: one pass carries playback and live input"
        );
    }
    v1306_assert_level(&io, v1306_expect(&e, &[0, 2]), "both plugin chains heard");
}

#[test]
fn v1306_monitor_multi_selection_alloc_free() {
    let e = v1306_engine();
    let mut p = v1306_proc(&e);
    let io = v1306_io();
    let mut evs: Vec<(u32, Vec<u8>)> = Vec::new();
    for _ in 0..4 {
        p.process_block(v1306_n(), &mut evs, &io);
    }
    let n = crate::testing_alloc::allocs_during(|| {
        for k in 0..64 {
            e.set_selection(0, if k % 2 == 0 { u128::MAX } else { 0 });
            p.process_block(v1306_n(), &mut evs, &io);
        }
    });
    assert_eq!(n, 0, "monitoring the selection allocated {n} time(s)");
}
