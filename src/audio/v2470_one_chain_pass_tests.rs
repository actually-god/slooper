// v2470 (card t_aceec7bc): a track's chain is advanced ONCE per block, also
// when the track plays and carries live input at the same time.
// Included in `audio::tests`; the rig is `v1306_*` (input = constant 1.0).

fn v2470_clip() -> f32 {
    0.25
}

/// Constant clips on `ts`, transport running, those tracks selected.
fn v2470_engine(ts: &[usize], clip: f32) -> Arc<Engine> {
    let e = v1306_engine();
    let mut arr = Arrangement::new();
    for &t in ts {
        arr.insert(t, 0, Clip::new(0, 0));
    }
    e.set_project(Arc::new(vec![Arc::from(vec![clip; 48000])]), Arc::new(arr), 48000);
    e.set_selection(ts[0], v1306_set(ts));
    e.set_transport(true);
    e
}

fn v2470_probe(e: &Engine, t: usize) -> Arc<super::w12g_tests::V261Probe> {
    let probe = Arc::new(super::w12g_tests::V261Probe::default());
    e.set_track_fx(t, TrackFx { slots: Arc::new(vec![FxSlot::vst(probe.clone())]) });
    probe
}

/// Settle the ramps, then run one block: what each plugin was handed.
fn v2470_block(p: &mut Proc, io: &V1306Io, probe: &super::w12g_tests::V261Probe) -> Vec<Vec<f32>> {
    v1306_run(p, io);
    v1306_run(p, io);
    probe.heard.lock().unwrap().clear();
    v1306_run(p, io);
    std::mem::take(&mut *probe.heard.lock().unwrap())
}

fn v2470_assert_one_call(calls: &[Vec<f32>], want: f32, what: &str) {
    assert_eq!(calls.len(), 1, "{what}: process calls in one block");
    assert_eq!(calls[0].len(), v1306_n(), "{what}: whole block");
    for (i, v) in calls[0].iter().enumerate() {
        assert!((v - want).abs() < 1e-5, "{what}: plugin input {i} = {v}, want {want}");
    }
}

fn v2470_scaled((l, r): (f32, f32), k: f32) -> (f32, f32) {
    (l * k, r * k)
}

#[test]
fn v2470_plugin_gets_clip_plus_input_in_one_call() {
    let e = v2470_engine(&[0], v2470_clip());
    let probe = v2470_probe(&e, 0);
    let mut p = v1306_proc(&e);
    let io = v1306_io();
    let unity = v1306_expect(&e, &[0]);
    // Track 0 has gain 0.5.
    let calls = v2470_block(&mut p, &io, &probe);
    v2470_assert_one_call(&calls, 0.5 * (v2470_clip() + 1.0), "monitoring on");
    v1306_assert_level(&io, v2470_scaled(unity, v2470_clip() + 1.0), "clip and input heard once");

    e.set_monitor_on(false);
    let calls = v2470_block(&mut p, &io, &probe);
    v2470_assert_one_call(&calls, 0.5 * v2470_clip(), "monitoring off");
    v1306_assert_level(&io, v2470_scaled(unity, v2470_clip()), "clip alone");

    // Another track selected: the input leaves this chain.
    e.set_monitor_on(true);
    e.set_selection(1, 0);
    let calls = v2470_block(&mut p, &io, &probe);
    v2470_assert_one_call(&calls, 0.5 * v2470_clip(), "not selected");
}

#[test]
fn v2470_input_reaches_every_selected_plugin_over_a_silent_clip() {
    let e = v2470_engine(&[0, 2, 100], 0.0);
    let probes = [0, 2, 100].map(|t| v2470_probe(&e, t));
    let mut p = v1306_proc(&e);
    let io = v1306_io();
    for (probe, gain) in probes.iter().zip([0.5, 0.25, 0.125]) {
        let calls = v2470_block(&mut p, &io, probe);
        v2470_assert_one_call(&calls, gain, "live input");
    }
    v1306_assert_level(&io, v1306_expect(&e, &[0, 2, 100]), "input heard through each plugin");
}

/// Selecting or deselecting a playing track ramps the input into its chain.
#[test]
fn v2470_select_and_deselect_ramp_the_input_while_playing() {
    let e = v2470_engine(&[0], v2470_clip());
    let probe = v2470_probe(&e, 0);
    let mut p = v1306_proc(&e);
    let io = v1306_io();
    v2470_block(&mut p, &io, &probe);
    let (dry, wet) = (0.5 * v2470_clip(), 0.5 * (v2470_clip() + 1.0));
    for (active, from, to) in [(1, wet, dry), (0, dry, wet)] {
        e.set_selection(active, 0);
        probe.heard.lock().unwrap().clear();
        v1306_run(&mut p, &io);
        let calls = std::mem::take(&mut *probe.heard.lock().unwrap());
        assert_eq!(calls.len(), 1, "one call while fading");
        let mut prev = from;
        for (i, &v) in calls[0].iter().enumerate() {
            assert!((v - prev).abs() < 0.004, "click at {i}: {prev} -> {v}");
            prev = v;
        }
        assert!((prev - to).abs() < 0.004, "ends at {prev}, want {to}");
    }
}

/// A preview take holds the track's playback only; the input stays audible.
#[test]
fn v2470_preview_take_keeps_live_input_out() {
    let e = v2470_engine(&[0], v2470_clip());
    let probe = v2470_probe(&e, 0);
    let mut p = v1306_proc(&e);
    let io = v1306_io();
    v2470_block(&mut p, &io, &probe);
    e.set_rec_preview(0, true);
    e.start_rec(0);
    let calls = v2470_block(&mut p, &io, &probe);
    v2470_assert_one_call(&calls, 0.5 * v2470_clip(), "preview take");
    let unity = v1306_expect(&e, &[0]);
    v1306_assert_level(&io, v2470_scaled(unity, v2470_clip() + 1.0), "input heard during the take");
    let (_, take, _) = e.copy_take(0);
    assert!(take.len() >= v1306_n(), "take captured {} samples", take.len());
    let want = (unity.0 + unity.1) * v2470_clip() * std::f32::consts::FRAC_1_SQRT_2;
    for (i, v) in take.iter().enumerate() {
        assert!((v - want).abs() < 1e-4, "take {i} = {v}, want {want}");
    }
}

/// A track that is not routed to MASTER plays nowhere, but its live input is
/// heard: the input alone drives the chain.
#[test]
fn v2470_unrouted_track_runs_its_chain_on_the_input_only() {
    let e = v2470_engine(&[0], v2470_clip());
    e.set_track_route(0, 0, false);
    let probe = v2470_probe(&e, 0);
    let mut p = v1306_proc(&e);
    let io = v1306_io();
    let calls = v2470_block(&mut p, &io, &probe);
    v2470_assert_one_call(&calls, 0.5, "unrouted");
    v1306_assert_level(&io, v1306_expect(&e, &[0]), "input only");
}

/// Emits how often it was called, so a second pass shows as a double step.
const V2470_COUNT_SRC: &str = r#"include!("effect_api.rs");

extern "C" fn create(_sr: f64) -> *mut core::ffi::c_void {
    Box::into_raw(Box::new(0.0f32)) as *mut core::ffi::c_void
}
extern "C" fn destroy(s: *mut core::ffi::c_void) {
    if !s.is_null() { drop(unsafe { Box::from_raw(s as *mut f32) }); }
}
extern "C" fn process(s: *mut core::ffi::c_void, _input: f32, _p: *const f32) -> f32 {
    let n = unsafe { &mut *(s as *mut f32) };
    *n += 1.0;
    *n
}

static PARAMS: [EffectParamV1; 0] = [];
pub static DESC: EffectInfoV1 = EffectInfoV1 {
abi: SLOOPER_EFFECT_ABI,
name: c"Count".as_ptr(),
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

/// Script effects are advanced once per sample too, also across the end of
/// the timeline loop, where the playback pass covers only part of a block.
#[test]
fn v2470_script_chain_advances_once_per_sample() {
    if !crate::fx::rustc_available() {
        return;
    }
    let (reg, dir) = v48_reg("v2470c", "v2470count", V2470_COUNT_SRC);
    for wrap in [false, true] {
        let e = v2470_engine(&[0], v2470_clip());
        // Loop end inside block 4.
        if wrap {
            e.set_loop_tl(true);
            e.set_loop_region(0, 900);
        }
        v1306_script_chain(&e, 0, &reg, "v2470count");
        let mut p = v1306_proc(&e);
        let io = v1306_io();
        let (pan, _) = pan_gains(0.0);
        let mut last = 0.0f32;
        for block in 0..8 {
            v1306_run(&mut p, &io);
            for (i, v) in io.l.iter().enumerate() {
                let n = v / pan;
                // Block 0 carries the engine's start-up ramp.
                assert!(
                    block == 0 || (n - last - 1.0).abs() < 0.01,
                    "wrap={wrap} block {block} sample {i}: count {last} -> {n}"
                );
                last = n;
            }
        }
        assert!((last - 8.0 * v1306_n() as f32).abs() < 0.01, "wrap={wrap}: {last} calls");
    }
    let _ = std::fs::remove_dir_all(dir);
}
