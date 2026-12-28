// ============================================================ slooper ==
// compressor.rs — a real compressor/leveler for the mixer chain.
//
// Classic feedback-free feedforward compressor, processed sample by
// sample: a peak envelope follower (separate attack/release time
// constants) drives a soft-knee gain computer in the dB domain, then
// makeup gain restores level and a dry/wet crossfader folds in the
// untouched signal (parallel compression at mix < 1).
//
//   signal --+--> gain cell (x g) --> * makeup --+
//            |                                   |--> out
//            +--> detector --> gain computer -->-+
//                 (dry leg = input * (1 - mix))
//
// With threshold at 0 dB the unit is an exact pass-through, so it can
// sit on any chain while you set it up.
//
// v207 (MIX-SC-3): the detector follows (1-amt)*|input| + amt*|key|,
// where `key` is this slot's sidechain row and `ext sc` (0..1) is the
// blend. With sources picked in the mixer SC popup (per-effect scope) the
// key is EXCLUSIVELY those tracks (docs/SIDECHAIN.md § per-consumer);
// amt = 0 keeps the detector path untouched — bit-exact pre-v207.
//
// v349: `duck` (0..1, default 1) scales the computed gain reduction —
// the old Sidechain Compressor's "duck amount". With `ext sc` = 1 the
// detector is KEY-ONLY, so ext sc 1 + duck < 1 is the classic pump of a
// pad under a kick; duck = 1 is bit-identical to pre-v349 (x * 1.0 is
// exact), so existing chains and presets are untouched. The stock
// Sidechain Compressor script (sidechain_comp.rs) is DEPRECATED in
// favour of this: it stays seeded + loadable so saved chains keep
// working, but is no longer offered in the +effect picker (factory
// preset "Sidechain duck" is its drop-in replacement, set at a HARD
// knee: the two scripts' soft-knee laws differ (this one is W3C
// slope*(over-knee/2), the old one over*slope), exactly equal at knee 0).
//
// ---------------------------------------------------------------------------
// The five pieces of a slooper effect: include!("effect_api.rs"), a state
// struct, create/process/destroy, a DESC descriptor, the entry point.
// process() runs on the AUDIO THREAD: no allocation, no locks, no I/O,
// no panics — and NaN must never escape (a NaN poisons the loop buffer
// forever, so every state update is guarded).
// ---------------------------------------------------------------------------

include!("effect_api.rs");

use core::ffi::{c_void, CStr};
use level_history::{DbPlot, History, PeakCapture, Peaks, Rgba};
use level_history::palette::{AXIS, GRID, INPUT, OUTPUT, rgb};

struct Compressor {
    dsp: Dynamics,
    capture: PeakCapture,
    history: History,
}

// Audio-only: the editor borrows only the separate atomic history field.
struct Dynamics {
    sr: f64,
    /// Detector envelope (linear), smoothed toward |input|.
    env: f32,
    // v230 (OPT-R2, k_* guard idiom — effects/limiter.rs): the follower
    // one-poles and the ratio slope depend ONLY on knobs, never on the
    // signal, yet the old code ran two exp()s and a division on EVERY
    // sample. Cache them and recompute only while a knob moves. f32::NAN
    // sentinels (v226 space_echo idiom) guarantee the first frame fires.
    k_att: f32,
    k_rel: f32,
    k_ratio: f32,
    c_att: f32,
    c_rel: f32,
    slope: f32,
}

/// Slider indices — keep in sync with PARAMS / n_params below.
const P_THRESHOLD: usize = 0; // -60..0 dB
const P_RATIO: usize = 1;     // 1..24
const P_ATTACK: usize = 2;    // 0.1..50 ms
const P_RELEASE: usize = 3;   // 10..800 ms
const P_KNEE: usize = 4;      // 0..24 dB
const P_MAKEUP: usize = 5;   // 0..4 linear
const P_MIX: usize = 6;      // 0..1 dry/wet
const P_EXT_SC: usize = 7;   // 0..1 detector key blend (v207, appended)
const P_DUCK: usize = 8;     // 0..1 reduction scale (v349, appended)

extern "C" fn create(sample_rate: f64) -> *mut core::ffi::c_void {
    let sr = sample_rate.max(1.0);
    Box::into_raw(Box::new(Compressor {
        dsp: Dynamics {
            sr,
            env: 0.0,
            k_att: f32::NAN,
            k_rel: f32::NAN,
            k_ratio: f32::NAN,
            c_att: 0.9,
            c_rel: 0.99,
            slope: -0.75,
        },
        capture: PeakCapture::new(sr),
        history: History::new(),
    })).cast()
}

extern "C" fn destroy(state: *mut core::ffi::c_void) {
    if !state.is_null() {
        drop(unsafe { Box::from_raw(state as *mut Compressor) });
    }
}

extern "C" fn process(state: *mut core::ffi::c_void, input: f32, params: *const f32) -> f32 {
    run(state, input, params, 0.0)
}

/// v2 entry (v207): `sc` is this slot's sidechain row — the per-instance
/// source feed (docs/SIDECHAIN.md § per-consumer). `ext sc` blends it
/// into the detector; at 0 this is bit-identical to the v1 path.
extern "C" fn process_sc(
    state: *mut core::ffi::c_void,
    input: f32,
    params: *const f32,
    sc: f32,
) -> f32 {
    run(state, input, params, sc)
}

fn passthrough(threshold: f32, makeup: f64, amt: f32) -> bool {
    threshold >= -0.01 && (makeup - 1.0).abs() < 0.01 && amt <= 0.0
}

#[inline]
fn reduction(over: f32, knee: f32, slope: f32, duck: f32) -> f32 {
    // dB above threshold: unity, quadratic knee, then the ratio slope.
    let gr = if over <= 0.0 {
        0.0
    } else if knee > 0.0 && over < knee {
        slope * over * over / (2.0 * knee)
    } else {
        slope * (over - 0.5 * knee)
    };
    gr * duck // v349: duck = 1 leaves gr bit-identical
}

#[inline]
fn apply_gain(x: f32, gr: f32, makeup: f64, mix: f32) -> f32 {
    let gain = (gr as f64 * 0.16610).exp2() as f32; // 10^(gr/20) = 2^(gr*log2(10)/20)
    let wet = x * gain * makeup as f32;
    x * (1.0 - mix) + wet * mix
}

fn run(state: *mut core::ffi::c_void, input: f32, params: *const f32, sc: f32) -> f32 {
    if state.is_null() {
        return input;
    }
    let state = state.cast::<Compressor>();
    // Do not take &mut Compressor: draw can borrow history concurrently.
    let (st, capture, history) = unsafe { (&mut (*state).dsp, &mut (*state).capture, &(*state).history) };

    let threshold = unsafe { *params.add(P_THRESHOLD) }.clamp(-60.0, 0.0);
    let ratio = unsafe { *params.add(P_RATIO) }.clamp(1.0, 24.0);
    let attack = unsafe { *params.add(P_ATTACK) }.clamp(0.1, 50.0);
    let release = unsafe { *params.add(P_RELEASE) }.clamp(10.0, 800.0);
    let knee = unsafe { *params.add(P_KNEE) }.clamp(0.0, 24.0);
    let makeup = unsafe { *params.add(P_MAKEUP) }.clamp(0.0, 4.0) as f64;
    let mix = unsafe { *params.add(P_MIX) }.clamp(0.0, 1.0);
    let amt = unsafe { *params.add(P_EXT_SC) }.clamp(0.0, 1.0);
    let duck = unsafe { *params.add(P_DUCK) }.clamp(0.0, 1.0);

    // Threshold 0 dB with makeup at unity = pass-through (skip the maths).
    // With an external key blended (amt > 0) the KEY can drive reduction
    // even at 0 dB threshold, so the skip must stay amt-only.
    if passthrough(threshold, makeup, amt) {
        st.env = 0.0;
        // Nothing is being detected in this fast path: meter, but no dot.
        capture.record(history, || Peaks { input, output: input, ..Peaks::default() });
        return input;
    }

    let x = if input.is_finite() { input } else { 0.0 };
    let sr = st.sr;

    // --- detector: one-pole peak follower, attack on rising, release on
    // falling. Coefficients are time constants at the current sample rate.
    // v207: `ext sc` blends the follower target toward the slot's key row;
    // amt = 0 leaves the original target expression untouched (bit-exact).
    if attack != st.k_att {
        st.k_att = attack;
        st.c_att = dsp::one_pole_ms(attack as f64, sr) as f32;
    }
    if release != st.k_rel {
        st.k_rel = release;
        st.c_rel = dsp::one_pole_ms(release as f64, sr) as f32;
    }
    if ratio != st.k_ratio {
        st.k_ratio = ratio;
        st.slope = 1.0 / ratio - 1.0;
    }
    let a = st.c_att;
    let r = st.c_rel;
    let target = x.abs();
    let target = if amt > 0.0 {
        let key = if sc.is_finite() { sc.abs() } else { 0.0 };
        target + (key - target) * amt
    } else {
        target
    };
    let k = if target > st.env { a } else { r };
    st.env = target + (st.env - target) * k;
    if !st.env.is_finite() {
        st.env = 0.0;
    }

    let gr = reduction(dsp::db(st.env) - threshold, knee, st.slope, duck);
    let out = apply_gain(x, gr, makeup, mix);
    let output = if out.is_finite() {
        out
    } else {
        st.env = 0.0;
        0.0
    };
    capture.record_with_detector(history, || (Peaks {
        input: x,
        output,
        key: if amt > 0.0 { sc } else { 0.0 },
        gain_reduction_db: -gr,
    }, st.env));
    output
}

static PARAMS: [EffectParamV1; 9] = [
    EffectParamV1 { label: c"threshold".as_ptr(), min: -60.0, max: 0.0, default: -18.0 },
    EffectParamV1 { label: c"ratio".as_ptr(), min: 1.0, max: 24.0, default: 4.0 },
    EffectParamV1 { label: c"attack ms".as_ptr(), min: 0.1, max: 50.0, default: 5.0 },
    EffectParamV1 { label: c"release ms".as_ptr(), min: 10.0, max: 800.0, default: 140.0 },
    EffectParamV1 { label: c"knee dB".as_ptr(), min: 0.0, max: 24.0, default: 6.0 },
    EffectParamV1 { label: c"makeup".as_ptr(), min: 0.0, max: 4.0, default: 1.3 },
    EffectParamV1 { label: c"mix".as_ptr(), min: 0.0, max: 1.0, default: 1.0 },
    EffectParamV1 { label: c"ext sc".as_ptr(), min: 0.0, max: 1.0, default: 0.0 },
    EffectParamV1 { label: c"duck".as_ptr(), min: 0.0, max: 1.0, default: 1.0 },
];

pub static DESC: EffectInfoV1 = EffectInfoV1 {
    abi: SLOOPER_EFFECT_ABI,
    name: c"Compressor".as_ptr(),
    author: c"slooper".as_ptr(),
    description:
        c"Leveler: peak detector, soft-knee ratio, makeup and parallel mix. Threshold at 0 dB passes through. ext sc blends this slot's sidechain key into the detector (mixer SC popup; 100% = key-only). duck scales the reduction (the old Sidechain Compressor's duck amount).".as_ptr(),
    n_params: 9,
    params: PARAMS.as_ptr(),
    create,
    destroy,
    process,
};

// ---------------------------------------------------------------------------
// PARAM DISPLAY METADATA (ABI v4). Units drive the auto window + v53 kit
// tooltips; steps/pickers mirror the quantization `process` already applies.
// ---------------------------------------------------------------------------
static META: [ParamMetaV1; 9] = [
    ParamMetaV1 { unit: SLOOPER_UNIT_DB, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_TIMES, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_MS, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_MS, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_DB, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_TIMES, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_PERCENT, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_PERCENT, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
];

pub static DESC4: EffectInfoV4 = EffectInfoV4 {
    abi: SLOOPER_EFFECT_ABI_V4,
    name: c"Compressor".as_ptr(),
    author: c"slooper".as_ptr(),
    description:
        c"Leveler: peak detector, soft-knee ratio, makeup and parallel mix. Threshold at 0 dB passes through. ext sc blends this slot's sidechain key into the detector (mixer SC popup; 100% = key-only). duck scales the reduction (the old Sidechain Compressor's duck amount).".as_ptr(),
    n_params: 9,
    params: PARAMS.as_ptr(),
    create,
    destroy,
    process,
    process_sc: Some(process_sc),
    // Pure v2 SC shape (v207): no process_st — the loader flags this
    // script sidechain-capable, which is what surfaces the per-slot
    // SC-popup scope group (docs/SIDECHAIN.md § per-consumer).
    process_st: None,
    stereo: 0,
    set_sync: None,
    param_meta: META.as_ptr(),
};

#[no_mangle]
pub extern "C" fn slooper_effect_info() -> *const EffectInfoV1 {
    &DESC
}

#[no_mangle]
pub extern "C" fn slooper_effect_info_v4() -> *const EffectInfoV4 {
    &DESC4
}

// Read-only inline canvas. The host still owns the preset strip, actual
// sliders and sidechain routing. The script ABI always supplies a dark bed.
// Opaque WCAG contrast vs KIT_BG, stock dark and stock light panels:
const KEY: Rgba = rgb(157, 117, 190);        // 4.89 / 4.69 / 3.46 : 1
const REDUCTION: Rgba = rgb(199, 117, 80);   // 5.20 / 4.99 / 3.25 : 1
const THRESHOLD: Rgba = rgb(169, 126, 49);   // 4.88 / 4.69 / 3.46 : 1

extern "C" fn viz_create(_sr: f64) -> *mut c_void {
    Box::into_raw(Box::new(core::ptr::null::<History>())).cast()
}

extern "C" fn viz_destroy(gui: *mut c_void) {
    // The bridge keeps the audio instance alive through this callback.
    let history = *unsafe { Box::from_raw(gui.cast::<*const History>()) };
    if let Some(history) = unsafe { history.as_ref() } {
        history.set_open(false);
    }
}

fn caption(api: &GuiApiV1, x: f32, y: f32, align: u32, [r, g, b, a]: Rgba, text: &CStr) {
    (api.text)(api.ctx, x, y, 12.0, align, r, g, b, a, text.as_ptr());
}

fn draw_history(api: &GuiApiV1, right: f32, height: f32, threshold: f32, show_key: bool, frames: &[Peaks]) {
    let [left, top, bottom] = [44.0, 48.0, height - 23.0];
    let Some(plot) = DbPlot::new([left, top, right - left, bottom - top], [-60.0, 0.0]) else { return; };
    let mut x = 10.0;
    let legends = [(c"Input", INPUT), (c"Output", OUTPUT), (c"Reduction", REDUCTION), (c"SC key", KEY)];
    for (text, color) in legends.iter().take(if show_key { 4 } else { 3 }) {
        caption(api, x, 14.0, 0, *color, text);
        x += (api.text_width)(api.ctx, 12.0, text.as_ptr()) + 12.0;
    }
    caption(api, 10.0, 32.0, 0, AXIS, c"dBFS");
    if let Ok(text) = std::ffi::CString::new(format!("Threshold {threshold:.1} dB")) {
        caption(api, right, 32.0, 2, THRESHOLD, &text);
    }
    caption(api, left, bottom + 12.0, 0, AXIS, c"3 s ago");
    caption(api, right, bottom + 12.0, 2, AXIS, c"Now");

    plot.draw_grid(api, [3, 3], GRID);
    let y_at = |db: f32| top + (bottom - top) * (-db / 60.0);
    for (db, text) in [(0.0, c"0"), (-20.0, c"-20"), (-40.0, c"-40"), (-60.0, c"-60")] {
        caption(api, left - 7.0, y_at(db), 2, AXIS, text);
    }
    // Draw a dashed reference so the current threshold reads differently
    // from the measured envelopes, including when it meets a grid line.
    let y = y_at(threshold);
    let [r, g, b, a] = THRESHOLD;
    let mut x = left;
    while x < right {
        (api.line)(api.ctx, x, y, (x + 6.0).min(right), y, 1.25, r, g, b, a);
        x += 10.0;
    }
    plot.draw_history(api, frames, [
        Some(INPUT), Some(OUTPUT), show_key.then_some(KEY),
        frames.iter().any(|p| p.gain_reduction_db > 0.0).then_some(REDUCTION),
    ]);
}

fn draw_transfer(
    api: &GuiApiV1, [left, top, right, bottom]: [f32; 4],
    detector: Option<f32>, output_db: impl Fn(f32) -> f32,
) {
    const MIN_DB: f32 = -60.0;
    const MAX_DB: f32 = 12.0;
    let Some(plot) = DbPlot::new([left, top, right - left, bottom - top], [MIN_DB, MAX_DB]) else { return; };
    let center = (left + right) * 0.5;
    caption(api, center, top - 34.0, 1, THRESHOLD, c"Transfer");
    caption(api, left - 7.0, top - 16.0, 0, AXIS, c"Output dBFS");
    caption(api, left - 7.0, top, 2, AXIS, c"+12 dB");
    caption(api, left - 7.0, bottom, 2, AXIS, c"-60 dB");
    caption(api, left, bottom + 12.0, 0, AXIS, c"-60");
    caption(api, right, bottom + 12.0, 2, AXIS, c"+12");
    caption(api, center, bottom + 12.0, 1, AXIS, c"Detector dBFS");
    plot.draw_grid(api, [3, 3], GRID);
    plot.draw_transfer(api, THRESHOLD, &output_db);
    if let Some(level) = detector {
        let db = dsp::db(level).clamp(MIN_DB, MAX_DB);
        let [x, y] = plot.transfer_point(db, output_db(db));
        let [r, g, b, a] = INPUT;
        (api.rect_filled)(api.ctx, x - 3.5, y - 3.5, 7.0, 7.0, r, g, b, a);
    }
}

extern "C" fn viz_draw(gui: *mut c_void, state: *mut c_void, frame: *const GuiFrameV1, api: *const GuiApiV1) {
    if state.is_null() { return; }
    let (history, frame, api) = unsafe { (&(*state.cast::<Compressor>()).history, &*frame, &*api) };
    unsafe { *gui.cast::<*const History>() = history; }
    history.set_open(true);
    if frame.width < 210.0 { return; }

    let param = |index: usize| {
        let p = &PARAMS[index];
        (api.get_param)(api.ctx, index as u32).clamp(p.min, p.max)
    };
    let threshold = param(P_THRESHOLD);
    let amt = param(P_EXT_SC);
    let makeup = f64::from(param(P_MAKEUP));
    let slope = 1.0 / param(P_RATIO) - 1.0;
    let knee = param(P_KNEE);
    let duck = param(P_DUCK);
    let mix = param(P_MIX);
    let unity = passthrough(threshold, makeup, amt);
    // Steady-state response with the program at the detector's level.
    // Under external keying the dot shows where the detector sits on this
    // law, not the actual output (which is separately drawn in history).
    let output_db = |db: f32| {
        if unity { return db; }
        let x = 10.0_f32.powf(db / 20.0);
        dsp::db(apply_gain(x, reduction(dsp::db(x) - threshold, knee, slope, duck), makeup, mix))
    };
    let (frames, detector) = history.snapshot_with_detector();
    let right = frame.width - 12.0;
    let (history_right, history_height, transfer_left, transfer_top) = if frame.width >= 480.0 {
        let split = frame.width * 0.57;
        (split, frame.height, split + 60.0, 48.0)
    } else {
        let split = frame.height * 0.5;
        (right, split, 54.0, split + 48.0)
    };
    draw_history(api, history_right, history_height, threshold, amt > 0.0, &frames);
    draw_transfer(api, [transfer_left, transfer_top, right, frame.height - 23.0],
        detector.filter(|_| !unity), output_db);
}

static VIZ: EffectGuiV1 = EffectGuiV1 {
    abi: SLOOPER_EFFECT_GUI_ABI,
    want_width: 560.0,
    want_height: 224.0,
    create: viz_create,
    draw: viz_draw,
    destroy: viz_destroy,
};

#[no_mangle]
pub extern "C" fn slooper_effect_viz() -> *const EffectGuiV1 {
    &VIZ
}
