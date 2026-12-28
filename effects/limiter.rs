// ============================================================ slooper ==
// limiter.rs — one box for the classic limiter duties: single-band
// compressor, transparent brickwall limiter, and noise gate.
//
// mode 0 = compressor, 1 = limiter (hard, fast, soft-knee ceiling),
// mode 2 = noise gate. Same envelope machinery drives all three.
//
// v207 (MIX-SC-3): `ext sc` (0..1) blends this slot's sidechain key
// into the shared detector: (1-amt)*|input| + amt*|key|. Mode 1 with a
// key is the classic ducker; mode 2 with a key is a sidechain GATE
// (opens while the chosen sources are hot). Sources are picked per slot
// (mixer SC popup, docs/SIDECHAIN.md § per-consumer); amt = 0
// keeps the detector path bit-exact pre-v207. Pure v2 SC shape: this
// mono script exports process_sc WITHOUT process_st so the loader flags
// it sidechain-capable (that flag is what surfaces the slot picker).
include!("effect_api.rs");

use core::ffi::{c_void, CStr};
use level_history::{DbPlot, History, PeakCapture, Peaks, Rgba};
use level_history::palette::{AXIS, GRID, INPUT, OUTPUT, rgb};

const SOFT_KNEE: f64 = 0.98;
const NPARAMS: usize = 7;
const P_MODE: usize = 0; //  0..2
const P_THR: usize = 1; //   -48..0 dB
const P_RATIO: usize = 2; // 1..20 (compressor)
const P_ATT: usize = 3; //   0.05..100 ms
const P_REL: usize = 4; //   5..2000 ms
const P_GAIN: usize = 5; //  0..2   makeup / output
const P_EXT_SC: usize = 6; // 0..1  detector key blend (v207, appended)

struct Env {
    e: f64, // linear peak envelope
}

struct St {
    sr: f64,
    env: Env,
    gain: f64, // smoothed applied gain
    // cached control coefficients (recomputed when the knobs move)
    k_thr: f32,
    k_att: f32,
    k_rel: f32,
    c_att: f64,
    c_rel: f64,
    thr_lin: f64,
}

struct Limiter {
    dsp: St,
    capture: PeakCapture,
    history: History,
}

extern "C" fn create(sample_rate: f64) -> *mut c_void {
    let sr = if sample_rate <= 0.0 { 48000.0 } else { sample_rate };
    Box::into_raw(Box::new(Limiter {
        dsp: St {
            sr,
            env: Env { e: 0.0 },
            gain: 1.0,
            k_thr: -99.0,
            k_att: -99.0,
            k_rel: -99.0,
            c_att: 0.5,
            c_rel: 0.99,
            thr_lin: 0.7,
        },
        capture: PeakCapture::new(sr),
        history: History::new(),
    })).cast()
}

extern "C" fn destroy(state: *mut c_void) {
    if !state.is_null() {
        drop(unsafe { Box::from_raw(state.cast::<Limiter>()) });
    }
}

#[inline]
fn threshold_linear(thr: f32) -> f64 {
    // Retain the stock limiter's historical knob-to-detector law.
    (thr as f64 * 0.05).exp2().clamp(1e-4, 1.6)
}

#[inline]
fn tc(ms: f64, sr: f64) -> f64 {
    // one-pole coefficient for a time constant of `ms` milliseconds.
    ((-1.0) * (ms.max(0.01) * 0.001) * sr).recip().max(-1e9).exp().clamp(0.0, 0.999999)
}

extern "C" fn process(state: *mut core::ffi::c_void, input: f32, params: *const f32) -> f32 {
    run(state, input, params, 0.0)
}

/// v2 entry (v207): `sc` is this slot's sidechain row; `ext sc` blends
/// it into the shared envelope (duck/gate on the chosen sources).
extern "C" fn process_sc(
    state: *mut core::ffi::c_void,
    input: f32,
    params: *const f32,
    sc: f32,
) -> f32 {
    run(state, input, params, sc)
}

fn run(state: *mut core::ffi::c_void, input: f32, params: *const f32, sc: f32) -> f32 {
    if state.is_null() {
        return input;
    }
    let state = state.cast::<Limiter>();
    // The GUI may borrow history concurrently; never borrow the whole instance mutably.
    let (s, capture, history) = unsafe { (&mut (*state).dsp, &mut (*state).capture, &(*state).history) };
    let mode = (unsafe { *params.add(P_MODE) } as f64).round() as i32;
    let thr = unsafe { *params.add(P_THR) };
    let ratio = unsafe { *params.add(P_RATIO) } as f64;
    let att = unsafe { *params.add(P_ATT) };
    let rel = unsafe { *params.add(P_REL) };
    let gain = unsafe { *params.add(P_GAIN) } as f64;
    let amt = unsafe { *params.add(P_EXT_SC) }.clamp(0.0, 1.0) as f64;

    let x = input as f64;
    if !x.is_finite() {
        s.env.e = 0.0;
        s.gain = 1.0;
        capture.record(history, || Peaks { key: if amt > 0.0 { sc } else { 0.0 }, ..Peaks::default() });
        return 0.0;
    }

    // Recompute coefficients only when the knobs actually move.
    if thr != s.k_thr {
        s.k_thr = thr;
        s.thr_lin = threshold_linear(thr);
    }
    if att != s.k_att {
        s.k_att = att;
        s.c_att = tc(att as f64, s.sr);
    }
    if rel != s.k_rel {
        s.k_rel = rel;
        s.c_rel = tc(rel as f64, s.sr);
    }

    // Peak envelope with separate attack/release one-poles.
    // v207: ext sc blends the slot's key row into the follower target;
    // amt = 0 leaves the original expression untouched (bit-exact).
    let a = x.abs();
    let a = if amt > 0.0 {
        let key = if sc.is_finite() { sc.abs() as f64 } else { 0.0 };
        a + (key - a) * amt
    } else {
        a
    };
    if a > s.env.e {
        s.env.e += (a - s.env.e) * (1.0 - s.c_att);
    } else {
        s.env.e += (a - s.env.e) * (1.0 - s.c_rel);
    }
    let e = s.env.e;

    let target = match mode {
        // --- compressor: y = thr + (env-thr)/ratio, in linear terms ------
        0 => {
            if e > s.thr_lin && s.thr_lin > 1e-6 && ratio > 1.0 {
                ((s.thr_lin / e).powf(1.0 - 1.0 / ratio) as f64).max(0.01)
            } else {
                1.0
            }
        }
        // --- limiter: never above the threshold, near-instant -------------
        1 => {
            if e > s.thr_lin && s.thr_lin > 1e-6 {
                (s.thr_lin / e).max(0.01)
            } else {
                1.0
            }
        }
        // --- noise gate: open above threshold, hard-but-smooth close -------
        _ => {
            if e > s.thr_lin {
                1.0
            } else {
                0.0
            }
        }
    };

    // Smooth the gain move. Dynamics (mode<2): duck at attack speed,
    // recover at release speed. Gate: OPENS at attack speed, CLOSES at
    // release speed — opposite direction, same two time constants.
    let gc = if mode == 2 {
        if target < s.gain {
            s.c_rel
        } else {
            s.c_att
        }
    } else if target < s.gain {
        s.c_att
    } else {
        s.c_rel
    };
    s.gain += (target - s.gain) * (1.0 - gc.clamp(0.0, 0.999999));
    let mut y = x * s.gain * gain;

    // The stock soft ceiling applies after makeup, in every mode.
    let ay = y.abs();
    if ay > SOFT_KNEE {
        y = (SOFT_KNEE + (ay - SOFT_KNEE).tanh() * 0.02) * y.signum();
    }
    let output = if y.is_finite() { y.clamp(-1.0, 1.0) as f32 } else { 0.0 };
    capture.record(history, || {
        // Makeup is not reduction. Include the extra attenuation of the
        // final soft knee only when the pre-ceiling signal actually hits it.
        let ceiling_gain = if ay.is_finite() && ay > SOFT_KNEE { y.abs() / ay } else { 1.0 };
        Peaks {
            input,
            output,
            key: if amt > 0.0 { sc } else { 0.0 },
            gain_reduction_db: -dsp::db((s.gain * ceiling_gain) as f32),
        }
    });
    output
}

static PARAMS: [EffectParamV1; NPARAMS] = [
    EffectParamV1 { label: c"mode".as_ptr(), min: 0.0, max: 2.0, default: 1.0 },
    EffectParamV1 { label: c"threshold dB".as_ptr(), min: -48.0, max: 0.0, default: -3.0 },
    EffectParamV1 { label: c"ratio".as_ptr(), min: 1.0, max: 20.0, default: 4.0 },
    EffectParamV1 { label: c"attack ms".as_ptr(), min: 0.05, max: 100.0, default: 0.7 },
    EffectParamV1 { label: c"release ms".as_ptr(), min: 5.0, max: 2000.0, default: 160.0 },
    EffectParamV1 { label: c"gain".as_ptr(), min: 0.0, max: 2.0, default: 1.0 },
    EffectParamV1 { label: c"ext sc".as_ptr(), min: 0.0, max: 1.0, default: 0.0 },
];

// ---- ABI v4 (tier 6) + v207 SC upgrade ----------------------------------
// Metadata: mode picker + dB/ms engineering units in the auto window.
// v207: the pure-v2 SC shape (process_sc without process_st) — the
// graceful mono st fallback is gone because the loader's sidechain
// flag (and with it the v204 per-slot "listen" picker) is the EXACT-v2
// shape. Mono slots are fed the mid by the engine either way.

#[repr(C)]
struct Labels<const N: usize>([*const core::ffi::c_char; N]);
// SAFETY: read-only statics of pointers to literals, shared one way.
unsafe impl<const N: usize> Sync for Labels<N> {}

static MODE_LABELS: Labels<3> =
    Labels([c"compress".as_ptr(), c"limit".as_ptr(), c"gate".as_ptr()]);

static META: [ParamMetaV1; NPARAMS] = [
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: MODE_LABELS.0.as_ptr(), n_labels: 3 },
    ParamMetaV1 { unit: SLOOPER_UNIT_DB, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_TIMES, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_MS, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_MS, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_PERCENT, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
];

static DESC_TXT: &core::ffi::CStr =
    c"Single-band dynamics three ways: compressor, transparent brickwall limiter (soft 0.98 ceiling) and noise gate. ext sc keys the detector from this slot's sidechain sources (ducker / SC gate; mixer SC popup).";

pub static DESC: EffectInfoV1 = EffectInfoV1 {
    abi: SLOOPER_EFFECT_ABI,
    name: c"Limiter".as_ptr(),
    author: c"slooper".as_ptr(),
    description: DESC_TXT.as_ptr(),
    n_params: NPARAMS as u32,
    params: PARAMS.as_ptr(),
    create,
    destroy,
    process,
};

pub static DESC4: EffectInfoV4 = EffectInfoV4 {
    abi: SLOOPER_EFFECT_ABI_V4,
    name: c"Limiter".as_ptr(),
    author: c"slooper".as_ptr(),
    description: DESC_TXT.as_ptr(),
    n_params: NPARAMS as u32,
    params: PARAMS.as_ptr(),
    create,
    destroy,
    process,
    process_sc: Some(process_sc),
    // Pure v2 SC shape (v207) — see the note above the META table.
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

// Limiter-specific trace/reference accents. Opaque contrast vs the canvas,
// stock dark panel and stock light panel, respectively:
const REDUCTION: Rgba = rgb(199, 117, 80);  // 5.20 / 4.99 / 3.25 : 1
const KEY: Rgba = rgb(157, 117, 190);       // 4.89 / 4.69 / 3.46 : 1
const KNEE: Rgba = rgb(169, 126, 49);       // 4.88 / 4.69 / 3.46 : 1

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

extern "C" fn viz_draw(gui: *mut c_void, state: *mut c_void, frame: *const GuiFrameV1, api: *const GuiApiV1) {
    if state.is_null() { return; }
    let (history, frame, api) = unsafe { (&(*state.cast::<Limiter>()).history, &*frame, &*api) };
    unsafe { *gui.cast::<*const History>() = history; }
    history.set_open(true);

    let [left, right, top, bottom] = [44.0, frame.width - 12.0, 50.0, frame.height - 23.0];
    // Positive headroom lets the input visibly cross the soft ceiling.
    let Some(plot) = DbPlot::new([left, top, right - left, bottom - top], [-60.0, 20.0]) else { return; };
    let show_key = (api.get_param)(api.ctx, P_EXT_SC as u32) > 0.0;
    let mut x = 10.0;
    let legends = [(c"Input", INPUT), (c"Output", OUTPUT), (c"Reduction", REDUCTION), (c"SC key", KEY)];
    for (text, color) in legends.iter().take(if show_key { 4 } else { 3 }) {
        caption(api, x, 14.0, 0, *color, text);
        x += (api.text_width)(api.ctx, 12.0, text.as_ptr()) + 12.0;
    }
    caption(api, 10.0, 32.0, 0, AXIS, c"dBFS");
    caption(api, left, bottom + 12.0, 0, AXIS, c"3 s ago");
    caption(api, right, bottom + 12.0, 2, AXIS, c"Now");

    plot.draw_grid(api, [3, 4], GRID);
    let y_at = |db: f32| top + (bottom - top) * ((20.0 - db) / 80.0).clamp(0.0, 1.0);
    for (db, text) in [(20.0, c"+20"), (0.0, c"0"), (-20.0, c"-20"), (-40.0, c"-40"), (-60.0, c"-60")] {
        caption(api, left - 7.0, y_at(db), 2, AXIS, text);
    }

    let knob = (api.get_param)(api.ctx, P_THR as u32);
    let detector_db = dsp::db(threshold_linear(knob) as f32);
    let knee_db = dsp::db(SOFT_KNEE as f32);
    if let Ok(text) = std::ffi::CString::new(format!("Detector {detector_db:.1} dBFS")) {
        caption(api, left, 32.0, 0, AXIS, &text);
    }
    if let Ok(text) = std::ffi::CString::new(format!("Soft knee {knee_db:.2} dBFS")) {
        caption(api, right, 32.0, 2, KNEE, &text);
    }
    let [r, g, b, a] = AXIS;
    let y = y_at(detector_db);
    (api.line)(api.ctx, left, y, right, y, 1.0, r, g, b, a);
    let [r, g, b, a] = KNEE;
    let y = y_at(knee_db);
    let mut x = left;
    while x < right {
        (api.line)(api.ctx, x, y, (x + 6.0).min(right), y, 1.5, r, g, b, a);
        x += 10.0;
    }

    let frames = history.snapshot();
    plot.draw_history(api, &frames, [
        Some(INPUT), Some(OUTPUT), show_key.then_some(KEY),
        frames.iter().any(|p| p.gain_reduction_db > 0.0).then_some(REDUCTION),
    ]);
}

static VIZ: EffectGuiV1 = EffectGuiV1 {
    abi: SLOOPER_EFFECT_GUI_ABI,
    want_width: 420.0,
    want_height: 178.0,
    create: viz_create,
    draw: viz_draw,
    destroy: viz_destroy,
};

#[no_mangle]
pub extern "C" fn slooper_effect_viz() -> *const EffectGuiV1 {
    &VIZ
}
