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
// blend. With sources picked on the slot (chain window, "listen") the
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

struct Compressor {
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
    Box::into_raw(Box::new(Compressor {
        sr: sample_rate.max(1.0),
        env: 0.0,
        k_att: f32::NAN,
        k_rel: f32::NAN,
        k_ratio: f32::NAN,
        c_att: 0.9,
        c_rel: 0.99,
        slope: -0.75,
    })) as *mut core::ffi::c_void
}

extern "C" fn destroy(state: *mut core::ffi::c_void) {
    if !state.is_null() {
        drop(unsafe { Box::from_raw(state as *mut Compressor) });
    }
}

/// Amplitude -> dBFS (20*log10) with a hard floor so silence can never
/// produce -inf/NaN.
#[inline]
fn db(x: f32) -> f32 {
    (if x < 1.0e-7 { 1.0e-7 } else { x }).ln() * 8.685889638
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

fn run(state: *mut core::ffi::c_void, input: f32, params: *const f32, sc: f32) -> f32 {
    if state.is_null() {
        return input;
    }
    let st = unsafe { &mut *(state as *mut Compressor) };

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
    if threshold >= -0.01 && (makeup - 1.0).abs() < 0.01 && amt <= 0.0 {
        st.env = 0.0;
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
        st.c_att = (-(1.0 / (attack as f64 * 0.001 * sr))).exp() as f32;
    }
    if release != st.k_rel {
        st.k_rel = release;
        st.c_rel = (-(1.0 / (release as f64 * 0.001 * sr))).exp() as f32;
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

    // --- soft-knee gain computer (W3C dynamic-compressor formulas, dB):
    //   over <= 0        -> 0 dB
    //   0 < over < knee  -> (1/R-1) * over^2 / (2*knee)   (quadratic knee)
    //   over >= knee     -> (1/R-1) * (over - knee/2)     (hard slope)
    let over = db(st.env) - threshold;
    let gr = if over <= 0.0 {
        0.0
    } else if knee > 0.0 && over < knee {
        st.slope * over * over / (2.0 * knee)
    } else {
        st.slope * (over - 0.5 * knee)
    };
    let gr = gr * duck; // v349: duck = 1 leaves gr bit-identical
    let gain = (gr as f64 * 0.16610).exp2() as f32; // 10^(gr/20) = 2^(gr*log2(10)/20)

    let wet = x * gain * makeup as f32;
    let out = x * (1.0 - mix) + wet * mix;
    if out.is_finite() {
        out
    } else {
        st.env = 0.0;
        0.0
    }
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
        c"Leveler: peak detector, soft-knee ratio, makeup and parallel mix. Threshold at 0 dB passes through. ext sc blends this slot's sidechain key into the detector (chain window: listen; 100% = key-only). duck scales the reduction (the old Sidechain Compressor's duck amount).".as_ptr(),
    n_params: 9,
    params: PARAMS.as_ptr(),
    create,
    destroy,
    process,
};

pub static DESC2: EffectInfoV2 = EffectInfoV2 {
    abi: SLOOPER_EFFECT_ABI_V2,
    name: c"Compressor".as_ptr(),
    author: c"slooper".as_ptr(),
    description:
        c"Leveler: peak detector, soft-knee ratio, makeup and parallel mix. Threshold at 0 dB passes through. ext sc blends this slot's sidechain key into the detector (chain window: listen; 100% = key-only). duck scales the reduction (the old Sidechain Compressor's duck amount).".as_ptr(),
    n_params: 9,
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
        c"Leveler: peak detector, soft-knee ratio, makeup and parallel mix. Threshold at 0 dB passes through. ext sc blends this slot's sidechain key into the detector (chain window: listen; 100% = key-only). duck scales the reduction (the old Sidechain Compressor's duck amount).".as_ptr(),
    n_params: 9,
    params: PARAMS.as_ptr(),
    create,
    destroy,
    process,
    process_sc: Some(process_sc),
    // Pure v2 SC shape (v207): no process_st — the loader flags this
    // script sidechain-capable, which is what surfaces the per-slot
    // "listen" picker (docs/SIDECHAIN.md § per-consumer).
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
