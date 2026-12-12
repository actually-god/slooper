// ============================================================ slooper ==
// sidechain_comp.rs — the stock SIDECHAIN compressor (ABI v2).
//
// DEPRECATED (v349): the stock Compressor now does everything this
// script does — `ext sc` = 1 (key-only detector) + `duck` (this script's
// duck amount) + the factory preset "Sidechain duck". This script stays
// seeded and loadable ONLY so saved chains/projects that reference the
// stem keep working; it is no longer offered in the +effect picker.
// New work: use the Compressor.
//
// A compressor whose detector listens to ANOTHER track: route one or
// more source tracks into this strip's "Sidechain in" row (mixer CHAIN
// window), and every hit on the source makes this track duck — the
// classic pump of a pad under a kick, or a bed under a voice.
//
// This is slooper's reference sidechain effect: it exports BOTH entry
// points, so it also loads in older hosts (there it simply passes
// audio through — a sidechain compressor with no key does exactly
// that). The engine delivers `sc`, one sample per sample, as THIS
// SLOT'S key row (v189/MIX-SC-1, docs/SIDECHAIN.md § per-consumer):
// pick sources on the slot in the chain window ("listen") and `sc` is
// EXCLUSIVELY the chosen tracks' mix (post sender gain/pan, immune to
// their fader/mute); with no pick on the slot it falls back to the
// track-level sidechain bus (bit-exact default law). No routing at all
// → sc is 0.0 → no ducking. The same per-instance row feeds every
// SC-capable stock effect (compressor/limiter/multiband `ext sc`,
// vfilter's keyed wah, delay's echo duck, the vocoder modulator).
//
//   sc  --|det|--> gain computer --> g ── x input ──> out
//                                     \--- (1-depth) dry leg
//
// ---------------------------------------------------------------------------
// The five pieces + the v2 extra: include!("effect_api.rs"), state,
// create/process/destroy, DESC, `slooper_effect_info`, and the ONE v2
// addition: DESC2 + `slooper_effect_info_v2` with `process_sc`.
// process runs on the AUDIO THREAD: no allocation, no locks, no I/O,
// no panics — and NaN must never escape.
// ---------------------------------------------------------------------------

include!("effect_api.rs");

struct ScComp {
    sr: f64,
    /// Detector envelope (linear, follows |sc|).
    env: f32,
    // v230 (OPT-R2, k_* guard idiom — effects/limiter.rs): attack/release
    // one-poles and the gain-computer's knob-only pieces (knee half, the
    // quadratic knee coefficient's denominator, the hard-slope factor)
    // used to cost two exp()s plus divisions EVERY sample. f32::NAN
    // sentinels (v226 space_echo idiom) force the first-frame recompute.
    k_att: f32,
    k_rel: f32,
    c_att: f32,
    c_rel: f32,
    k_ratio: f32,
    k_knee: f32,
    half: f32,
    knum: f32,
    kden: f32,
    slope: f32,
}

/// Slider indices — keep in sync with PARAMS / n_params below.
const P_THRESHOLD: usize = 0; // -60..0 dBFS on the KEY signal
const P_RATIO: usize = 1;     // 1..24
const P_ATTACK: usize = 2;    // 0.1..50 ms
const P_RELEASE: usize = 3;   // 10..800 ms (the "pump" knob)
const P_KNEE: usize = 4;      // 0..24 dB
const P_DEPTH: usize = 5;     // 0..1 duck amount

static NAME: &core::ffi::CStr = c"Sidechain Compressor";
static AUTHOR: &core::ffi::CStr = c"slooper";
static DESC_TEXT: &core::ffi::CStr =
    c"DEPRECATED - use Compressor (ext sc 100% + duck; preset Sidechain duck). Kept so saved chains still load. Detector listens to other tracks (chain window: listen) or the mixer Sidechain in bus; keys duck this track.";

static PARAMS: [EffectParamV1; 6] = [
    EffectParamV1 { label: c"Threshold (key dB)".as_ptr(), min: -60.0, max: 0.0, default: -24.0 },
    EffectParamV1 { label: c"Ratio".as_ptr(), min: 1.0, max: 24.0, default: 4.0 },
    EffectParamV1 { label: c"Attack ms".as_ptr(), min: 0.1, max: 50.0, default: 5.0 },
    EffectParamV1 { label: c"Release ms".as_ptr(), min: 10.0, max: 800.0, default: 180.0 },
    EffectParamV1 { label: c"Knee dB".as_ptr(), min: 0.0, max: 24.0, default: 6.0 },
    EffectParamV1 { label: c"Duck amount".as_ptr(), min: 0.0, max: 1.0, default: 0.8 },
];

extern "C" fn create(sample_rate: f64) -> *mut core::ffi::c_void {
    Box::into_raw(Box::new(ScComp {
        sr: sample_rate.max(1.0),
        env: 0.0,
        k_att: f32::NAN,
        k_rel: f32::NAN,
        c_att: 0.9,
        c_rel: 0.99,
        k_ratio: f32::NAN,
        k_knee: f32::NAN,
        half: 0.001,
        knum: 0.0,
        kden: 0.002,
        slope: 0.0,
    })) as *mut core::ffi::c_void
}

extern "C" fn destroy(state: *mut core::ffi::c_void) {
    if !state.is_null() {
        drop(unsafe { Box::from_raw(state as *mut ScComp) });
    }
}

/// v1 entry / graceful fallback: with no key there is nothing to duck.
extern "C" fn process(_state: *mut core::ffi::c_void, input: f32, _params: *const f32) -> f32 {
    input
}

#[inline]
fn db(x: f32) -> f32 {
    (if x < 1.0e-7 { 1.0e-7 } else { x }).ln() * 8.685889638
}

extern "C" fn process_sc(state: *mut core::ffi::c_void, input: f32, params: *const f32, sc: f32) -> f32 {
    if state.is_null() {
        return input;
    }
    let st = unsafe { &mut *(state as *mut ScComp) };

    let threshold = unsafe { *params.add(P_THRESHOLD) }.clamp(-60.0, 0.0);
    let ratio = unsafe { *params.add(P_RATIO) }.clamp(1.0, 24.0);
    let attack = unsafe { *params.add(P_ATTACK) }.clamp(0.1, 50.0);
    let release = unsafe { *params.add(P_RELEASE) }.clamp(10.0, 800.0);
    let knee = unsafe { *params.add(P_KNEE) }.clamp(0.0, 24.0);
    let depth = unsafe { *params.add(P_DEPTH) }.clamp(0.0, 1.0);

    let x = if input.is_finite() { input } else { 0.0 };
    let key = if sc.is_finite() { sc.abs() } else { 0.0 };

    // --- detector: one-pole peak follower on the KEY signal -------------
    let sr = st.sr;
    if attack != st.k_att {
        st.k_att = attack;
        st.c_att = (-(1.0 / (attack as f64 * 0.001 * sr))).exp() as f32;
    }
    if release != st.k_rel {
        st.k_rel = release;
        st.c_rel = (-(1.0 / (release as f64 * 0.001 * sr))).exp() as f32;
    }
    if ratio != st.k_ratio || knee != st.k_knee {
        st.k_ratio = ratio;
        st.k_knee = knee;
        st.half = (knee * 0.5).max(0.001);
        // Keep the ORIGINAL evaluation order/rounding, just pre-evaluated:
        // reduction = knum * over * over / kden with knum = (ratio - 1.0)
        // and kden = 2.0 * half * ratio.max(1.0001) — same f32 values the
        // per-sample form produced, so the ducking stays bit-exact.
        st.knum = ratio - 1.0;
        st.kden = 2.0 * st.half * ratio.max(1.0001);
        st.slope = 1.0 - 1.0 / ratio;
    }
    let a = st.c_att;
    let r = st.c_rel;
    let k = if key > st.env { a } else { r };
    st.env = key + (st.env - key) * k;
    if !st.env.is_finite() {
        st.env = 0.0;
    }

    // --- soft-knee gain computer on the envelope level (dB domain) ------
    let lvl = db(st.env);
    let over = lvl - threshold;
    let half = st.half;
    let reduction_db = if over <= 0.0 {
        0.0
    } else if over < half && knee > 0.0 {
        (st.knum * over * over) / st.kden
    } else {
        over * st.slope
    };
    // Duck amount scales the computed reduction; silence on the key can
    // never request gain (reduction >= 0), so this can only attenuate.
    let gain = (-(reduction_db * depth) * 0.11512925465f32).exp(); // e^(ln10/20 * -x)
    let out = x * gain;
    if out.is_finite() {
        out
    } else {
        st.env = 0.0;
        0.0
    }
}

pub static DESC: EffectInfoV1 = EffectInfoV1 {
    abi: SLOOPER_EFFECT_ABI,
    name: NAME.as_ptr(),
    author: AUTHOR.as_ptr(),
    description: DESC_TEXT.as_ptr(),
    n_params: PARAMS.len() as u32,
    params: PARAMS.as_ptr(),
    create,
    destroy,
    process,
};

pub static DESC2: EffectInfoV2 = EffectInfoV2 {
    abi: SLOOPER_EFFECT_ABI_V2,
    name: NAME.as_ptr(),
    author: AUTHOR.as_ptr(),
    description: DESC_TEXT.as_ptr(),
    n_params: PARAMS.len() as u32,
    params: PARAMS.as_ptr(),
    create,
    destroy,
    process,
    process_sc,
};

// ---------------------------------------------------------------------------
// PARAM DISPLAY METADATA (ABI v4). Units drive the auto window + v53 kit
// tooltips; steps/pickers mirror the quantization `process` already applies.
// ---------------------------------------------------------------------------
static META: [ParamMetaV1; 6] = [
    ParamMetaV1 { unit: SLOOPER_UNIT_DB, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_TIMES, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_MS, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_MS, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_DB, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
];

pub static DESC4: EffectInfoV4 = EffectInfoV4 {
    abi: SLOOPER_EFFECT_ABI_V4,
    name: NAME.as_ptr(),
    author: AUTHOR.as_ptr(),
    description: DESC_TEXT.as_ptr(),
    n_params: PARAMS.len() as u32,
    params: PARAMS.as_ptr(),
    create,
    destroy,
    process,
    process_sc: Some(process_sc),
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
pub extern "C" fn slooper_effect_info_v2() -> *const EffectInfoV2 {
    &DESC2
}

#[no_mangle]
pub extern "C" fn slooper_effect_info_v4() -> *const EffectInfoV4 {
    &DESC4
}
