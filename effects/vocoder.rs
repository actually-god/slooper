// ============================================================ slooper ==
// vocoder.rs — 18-band vocoder (the voice / robot-vocal classic).
//
// ABI v2 showcase: the audio THIS plugin sits on is the CARRIER (the
// sound you hear), the track's sidechain feed is the MODULATOR (the
// articulation — put the voice on another track and route it via the
// mixer "sidechain in"). Each band's modulator envelope rides the same
// band on the carrier; the band-sum is reshaped by `peakiness` — the
// the classic "peak" knob.
//
// ABI v3 (tier 5b): carrier decorrelation, the stereo role. ONE
// shared modulator envelope per band (so the articulation can never
// wobble the image); the CARRIER runs a per-side biquad per band and
// the two rails interleave the bands with opposite signs — L weights
// bands 0,2,4… by (1+spread), R by (1−spread), odd bands mirrored. The
// side component is antisymmetric, so the mono downmix (L+R)/2 is the
// historical mono circuit for ANY spread (pinned). spread 0 folds the
// rails bit-exactly. The key keeps flowing as the `sc` argument of
// process_st (tier-3b flag semantics).
//
// v236 (OPT-R2 sweep #4): the per-band env^peak ln/exp pair is now
// recomputed once per 16-sample gain window with a linear ramp between
// targets (identical phase in both process paths — the fold laws are
// untouched); peak~1 stays sample-exact, and a peakiness-knob guard
// resyncs the ramp instantly.
include!("effect_api.rs");

const NBANDS: usize = 18;

const NPARAMS: usize = 9;
const P_ATT: usize = 0; //     0.5..50 ms envelope attack
const P_REL: usize = 1; //     5..300 ms envelope release
const P_PEAK: usize = 2; //    0.5..2.5 band reshaping
const P_FLO: usize = 3; //     100..1500 Hz lowest band
const P_FHI: usize = 4; //     3000..12000 Hz highest band
const P_BRIGHT: usize = 5; //  -12..12 tilt on the summed output
const P_MIX: usize = 6; //     0..1
const P_OUT: usize = 7; //     0..2
const P_SPREAD: usize = 8; //  0..1 band-interleave depth

#[derive(Clone, Copy)]
struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    x1: f64,
    x2: f64,
    y1: f64,
    y2: f64,
}

impl Biquad {
    const BYPASS: Biquad = Biquad {
        b0: 1.0,
        b1: 0.0,
        b2: 0.0,
        a1: 0.0,
        a2: 0.0,
        x1: 0.0,
        x2: 0.0,
        y1: 0.0,
        y2: 0.0,
    };
    #[inline]
    fn run(&mut self, x: f64) -> f64 {
        let y = self.b0 * x + self.b1 * self.x1 + self.b2 * self.x2
            - self.a1 * self.y1
            - self.a2 * self.y2;
        self.x2 = self.x1;
        self.x1 = x;
        self.y2 = self.y1;
        self.y1 = y;
        if !y.is_finite() {
            self.x1 = 0.0;
            self.x2 = 0.0;
            self.y1 = 0.0;
            self.y2 = 0.0;
            return 0.0;
        }
        y
    }
}

#[derive(Clone, Copy)]
struct Band {
    m: Biquad,
    c: Biquad,
    cr: Biquad,
    env: f64,
    // v236 (OPT-R2): windowed band gain — w is the ramped env^peak value,
    // w_inc the per-sample ramp step (target recomputed once per GWIN).
    w: f64,
    w_inc: f64,
}

// v236 (OPT-R2): the `env^peak` ln/exp pair used to run 18x2 PER SAMPLE
// (sweep finding #4: 36 transcendentals per sample at default peakiness).
// Band envelopes are kHz-rate, so the gain target is recomputed once per
// GWIN samples and linearly ramped between targets (0.33 ms at 48 kHz —
// far under the fastest 0.5 ms attack). The peak~1 bypass stays
// sample-exact, and BOTH process paths share the identical window phase,
// so the tier-5b mono-fold laws (spread-0 bit-exact, (L+R)/2 == mono SC
// path) hold unchanged.
const GWIN: usize = 16;

struct St {
    sr: f64,
    bands: Vec<Band>,
    k_flo: f32,
    k_fhi: f32,
    c_att: f64,
    c_rel: f64,
    k_att: f32,
    k_rel: f32,
    // v236: peakiness guard + shared window phase for the band-gain ramp.
    k_peak: f64,
    peak1: bool,
    wp: usize,
    lp: f64,
    // Per-side tilt lowpasses for the ST path (the v2 mono path keeps `lp`).
    lp_l: f64,
    lp_r: f64,
    // v230 (OPT-R2): the 3 kHz brightness-tilt pole is SAMPLE-RATE ONLY —
    // its exp() used to run every sample (twice over in the st path).
    c_lp3k: f64,
}

#[inline]
fn bpf(f0: f64, q: f64, sr: f64) -> Biquad {
    let f0 = f0.clamp(20.0, 0.45 * sr);
    let q = q.max(0.5);
    let w0 = core::f64::consts::TAU * f0 / sr;
    let (sw, cw) = w0.sin_cos();
    let alpha = sw / (2.0 * q);
    let a0 = 1.0 + alpha;
    Biquad {
        b0: alpha / a0,
        b1: 0.0,
        b2: -alpha / a0,
        a1: -2.0 * cw / a0,
        a2: (1.0 - alpha) / a0,
        x1: 0.0,
        x2: 0.0,
        y1: 0.0,
        y2: 0.0,
    }
}

fn rebuild(s: &mut St) {
    let lo = s.k_flo.max(20.0) as f64;
    let hi = (s.k_fhi as f64).max(lo * 3.0);
    let ratio = (hi / lo).powf(1.0 / (NBANDS - 1) as f64);
    let q = (1.0 / (ratio - 1.0)).clamp(1.0, 12.0);
    if s.bands.len() != NBANDS {
        s.bands = vec![
            Band { m: Biquad::BYPASS, c: Biquad::BYPASS, cr: Biquad::BYPASS, env: 0.0,
                   w: 0.0, w_inc: 0.0 };
            NBANDS
        ];
    }
    for i in 0..NBANDS {
        let f = lo * ratio.powi(i as i32);
        let mk = |b: &mut Biquad| {
            let n = bpf(f, q, s.sr);
            b.b0 = n.b0;
            b.b1 = n.b1;
            b.b2 = n.b2;
            b.a1 = n.a1;
            b.a2 = n.a2;
        };
        mk(&mut s.bands[i].m);
        mk(&mut s.bands[i].c);
        mk(&mut s.bands[i].cr);
    }
}

extern "C" fn create(sample_rate: f64) -> *mut core::ffi::c_void {
    let sr = if sample_rate <= 0.0 { 48000.0 } else { sample_rate };
    let mut st = St {
        sr,
        bands: Vec::new(),
        k_flo: 220.0,
        k_fhi: 7500.0,
        c_att: (-(1.0 / (5.0 * 0.001 * sr))).exp(),
        c_rel: (-(1.0 / (60.0 * 0.001 * sr))).exp(),
        k_att: 5.0,
        k_rel: 60.0,
        k_peak: 1.3, // PARAMS default peakiness; a host starting elsewhere trips the guard
        peak1: false,
        wp: 0,
        lp: 0.0,
        lp_l: 0.0,
        lp_r: 0.0,
        c_lp3k: (-(core::f64::consts::TAU * 3000.0 / sr)).exp(),
    };
    rebuild(&mut st);
    Box::into_raw(Box::new(st)) as *mut core::ffi::c_void
}

extern "C" fn destroy(state: *mut core::ffi::c_void) {
    if !state.is_null() {
        drop(unsafe { Box::from_raw(state as *mut St) });
    }
}

/// v1 fallback: no sidechain exists in v1 hosts, so pass audio through.
extern "C" fn process(_state: *mut core::ffi::c_void, input: f32, _params: *const f32) -> f32 {
    input
}

extern "C" fn process_sc(
    state: *mut core::ffi::c_void,
    input: f32,
    params: *const f32,
    sc: f32,
) -> f32 {
    if state.is_null() {
        return input;
    }
    let s = unsafe { &mut *(state as *mut St) };
    let att = unsafe { *params.add(P_ATT) };
    let rel = unsafe { *params.add(P_REL) };
    let peak = unsafe { *params.add(P_PEAK) } as f64;
    let flo = unsafe { *params.add(P_FLO) };
    let fhi = unsafe { *params.add(P_FHI) };
    let bright = unsafe { *params.add(P_BRIGHT) } as f64;
    let mix = unsafe { *params.add(P_MIX) } as f64;
    let out = unsafe { *params.add(P_OUT) } as f64;

    let car = input as f64;
    let mut modu = sc as f64;
    if !car.is_finite() {
        for b in s.bands.iter_mut() {
            b.env = 0.0;
            b.w = 0.0;
            b.w_inc = 0.0;
        }
        return 0.0;
    }
    if !modu.is_finite() {
        modu = 0.0;
    }

    if att != s.k_att {
        s.k_att = att;
        s.c_att = (-(1.0 / ((att.max(0.1) as f64) * 0.001 * s.sr))).exp();
    }
    if rel != s.k_rel {
        s.k_rel = rel;
        s.c_rel = (-(1.0 / ((rel.max(1.0) as f64) * 0.001 * s.sr))).exp();
    }
    if peak != s.k_peak {
        s.k_peak = peak;
        s.peak1 = (peak - 1.0).abs() < 0.02;
        s.wp = 0; // resync the windowed band-gain ramp to the new curve
    }
    if flo != s.k_flo || fhi != s.k_fhi {
        s.k_flo = flo;
        s.k_fhi = fhi;
        rebuild(s);
    }

    // Per band: modulator envelope rides the carrier band.
    let mut sum = 0.0f64;
    for b in s.bands.iter_mut() {
        let m = b.m.run(modu);
        let ma = m.abs();
        if ma > b.env {
            b.env += (ma - b.env) * (1.0 - s.c_att);
        } else {
            b.env += (ma - b.env) * (1.0 - s.c_rel);
        }
        let c = b.c.run(car);
        // band weight: env^peakiness (peak<1 smears, >1 tightens).
        // v236 (OPT-R2): the ln/exp pair runs once per GWIN window below;
        // between targets the gain is linearly ramped (see GWIN comment).
        // The peak~1 bypass stays sample-exact.
        let w = if s.peak1 {
            if b.env <= 1e-9 { 0.0 } else { b.env }
        } else {
            if s.wp == 0 {
                let t = if b.env <= 1e-9 { 0.0 } else { (peak * b.env.ln()).exp() };
                b.w_inc = (t - b.w) * (1.0 / GWIN as f64);
            }
            b.w += b.w_inc;
            b.w
        };
        sum += c * w;
    }
    s.wp += 1;
    if s.wp >= GWIN {
        s.wp = 0;
    }

    // Brightness tilt on the summed vocoded sound.
    let cl = s.c_lp3k;
    s.lp += (sum - s.lp) * (1.0 - cl);
    let tilt = if bright >= 0.0 {
        sum + (sum - s.lp) * (bright / 6.0)
    } else {
        sum - (sum - s.lp) * (bright.abs() / 6.0) * 0.9
    };

    let o = car * (1.0 - mix) + tilt * mix * out;
    if !o.is_finite() {
        return 0.0;
    }
    o.clamp(-3.0, 3.0) as f32
}

/// The v3 stereo step: ONE shared modulator envelope per band rides a
/// per-side carrier bank. The rails interleave band signs — L weights
/// band i by (1 + spread·(−1)^i), R by (1 − spread·(−1)^i) — so the
/// antisymmetric side component cancels in the mono downmix: (L+R)/2 is
/// the historical mono circuit for ANY spread, while identical inputs at
/// spread 0 fold BIT-exactly.
extern "C" fn process_st(
    state: *mut core::ffi::c_void,
    l: f32,
    r: f32,
    params: *const f32,
    sc: f32,
    out_r: *mut f32,
) -> f32 {
    if state.is_null() {
        unsafe { *out_r = r };
        return l;
    }
    let s = unsafe { &mut *(state as *mut St) };
    let att = unsafe { *params.add(P_ATT) };
    let rel = unsafe { *params.add(P_REL) };
    let peak = unsafe { *params.add(P_PEAK) } as f64;
    let flo = unsafe { *params.add(P_FLO) };
    let fhi = unsafe { *params.add(P_FHI) };
    let bright = unsafe { *params.add(P_BRIGHT) } as f64;
    let mix = unsafe { *params.add(P_MIX) } as f64;
    let out = unsafe { *params.add(P_OUT) } as f64;
    let spread = unsafe { *params.add(P_SPREAD) }.clamp(0.0, 1.0) as f64;

    let car_l = if l.is_finite() { l as f64 } else { 0.0 };
    let car_r = if r.is_finite() { r as f64 } else { 0.0 };
    let mut modu = sc as f64;
    if !modu.is_finite() {
        modu = 0.0;
    }
    if !l.is_finite() {
        // v1 semantics on the primary rail: a dead carrier zeroes envs.
        for b in s.bands.iter_mut() {
            b.env = 0.0;
            b.w = 0.0;
            b.w_inc = 0.0;
        }
        unsafe { *out_r = 0.0 };
        return 0.0;
    }

    if att != s.k_att {
        s.k_att = att;
        s.c_att = (-(1.0 / ((att.max(0.1) as f64) * 0.001 * s.sr))).exp();
    }
    if rel != s.k_rel {
        s.k_rel = rel;
        s.c_rel = (-(1.0 / ((rel.max(1.0) as f64) * 0.001 * s.sr))).exp();
    }
    if peak != s.k_peak {
        s.k_peak = peak;
        s.peak1 = (peak - 1.0).abs() < 0.02;
        s.wp = 0; // resync the windowed band-gain ramp to the new curve
    }
    if flo != s.k_flo || fhi != s.k_fhi {
        s.k_flo = flo;
        s.k_fhi = fhi;
        rebuild(s);
    }

    // Per band: modulator envelope rides BOTH carrier banks from one
    // shared envelope (an image must never wobble the articulation).
    let mut sum_l = 0.0f64;
    let mut sum_r = 0.0f64;
    for (i, b) in s.bands.iter_mut().enumerate() {
        let m = b.m.run(modu);
        let ma = m.abs();
        if ma > b.env {
            b.env += (ma - b.env) * (1.0 - s.c_att);
        } else {
            b.env += (ma - b.env) * (1.0 - s.c_rel);
        }
        let w = if s.peak1 {
            if b.env <= 1e-9 { 0.0 } else { b.env }
        } else {
            if s.wp == 0 {
                let t = if b.env <= 1e-9 { 0.0 } else { (peak * b.env.ln()).exp() };
                b.w_inc = (t - b.w) * (1.0 / GWIN as f64);
            }
            b.w += b.w_inc;
            b.w
        };
        let sgn = if i % 2 == 0 { 1.0 } else { -1.0 };
        sum_l += b.c.run(car_l) * w * (1.0 + spread * sgn);
        sum_r += b.cr.run(car_r) * w * (1.0 - spread * sgn);
    }
    // Window phase advances identically to process_sc (fold law: both
    // paths must present the SAME ramped-gain sequence).
    s.wp += 1;
    if s.wp >= GWIN {
        s.wp = 0;
    }

    // Brightness tilt on each rail (linear one-poles => the downmix of
    // the tilted rails equals the tilt of the downmix).
    let clp = s.c_lp3k;
    s.lp_l += (sum_l - s.lp_l) * (1.0 - clp);
    s.lp_r += (sum_r - s.lp_r) * (1.0 - clp);
    let tilt_l = if bright >= 0.0 {
        sum_l + (sum_l - s.lp_l) * (bright / 6.0)
    } else {
        sum_l - (sum_l - s.lp_l) * (bright.abs() / 6.0) * 0.9
    };
    let tilt_r = if bright >= 0.0 {
        sum_r + (sum_r - s.lp_r) * (bright / 6.0)
    } else {
        sum_r - (sum_r - s.lp_r) * (bright.abs() / 6.0) * 0.9
    };

    let ol = car_l * (1.0 - mix) + tilt_l * mix * out;
    let orv = car_r * (1.0 - mix) + tilt_r * mix * out;
    if !ol.is_finite() || !orv.is_finite() {
        unsafe { *out_r = 0.0 };
        return 0.0;
    }
    unsafe { *out_r = orv.clamp(-3.0, 3.0) as f32 };
    ol.clamp(-3.0, 3.0) as f32
}

static PARAMS: [EffectParamV1; NPARAMS] = [
    EffectParamV1 { label: c"attack ms".as_ptr(), min: 0.5, max: 50.0, default: 5.0 },
    EffectParamV1 { label: c"release ms".as_ptr(), min: 5.0, max: 300.0, default: 60.0 },
    EffectParamV1 { label: c"peakiness".as_ptr(), min: 0.5, max: 2.5, default: 1.3 },
    EffectParamV1 { label: c"freq low".as_ptr(), min: 100.0, max: 1500.0, default: 220.0 },
    EffectParamV1 { label: c"freq high".as_ptr(), min: 3000.0, max: 12000.0, default: 7500.0 },
    EffectParamV1 { label: c"brightness".as_ptr(), min: -12.0, max: 12.0, default: 0.0 },
    EffectParamV1 { label: c"mix".as_ptr(), min: 0.0, max: 1.0, default: 1.0 },
    EffectParamV1 { label: c"out".as_ptr(), min: 0.0, max: 2.0, default: 1.1 },
    EffectParamV1 { label: c"spread".as_ptr(), min: 0.0, max: 1.0, default: 0.5 },
];

pub static DESC: EffectInfoV1 = EffectInfoV1 {
    abi: SLOOPER_EFFECT_ABI,
    name: c"Vocoder".as_ptr(),
    author: c"slooper".as_ptr(),
    description: c"18-band vocoder: this track's audio is the CARRIER, route a voice/synth via the mixer sidechain-in as MODULATOR. ABI v3: per-band carrier decorrelation (mono downmix unchanged).".as_ptr(),
    n_params: NPARAMS as u32,
    params: PARAMS.as_ptr(),
    create,
    destroy,
    process,
};

pub static DESC2: EffectInfoV2 = EffectInfoV2 {
    abi: SLOOPER_EFFECT_ABI_V2,
    name: c"Vocoder".as_ptr(),
    author: c"slooper".as_ptr(),
    description: c"18-band vocoder: this track's audio is the CARRIER, route a voice/synth via the mixer sidechain-in as MODULATOR. ABI v3: per-band carrier decorrelation (mono downmix unchanged).".as_ptr(),
    n_params: NPARAMS as u32,
    params: PARAMS.as_ptr(),
    create,
    destroy,
    process,
    process_sc,
};

pub static DESC3: EffectInfoV3 = EffectInfoV3 {
    abi: SLOOPER_EFFECT_ABI_V3,
    name: c"Vocoder".as_ptr(),
    author: c"slooper".as_ptr(),
    description: c"18-band vocoder: this track's audio is the CARRIER, route a voice/synth via the mixer sidechain-in as MODULATOR. ABI v3: per-band carrier decorrelation (mono downmix unchanged).".as_ptr(),
    n_params: NPARAMS as u32,
    params: PARAMS.as_ptr(),
    create,
    destroy,
    process,
    process_sc,
    process_st,
};

// ---------------------------------------------------------------------------
// PARAM DISPLAY METADATA (ABI v4). Units drive the auto window + v53 kit
// tooltips; steps/pickers mirror the quantization `process` already applies.
// ---------------------------------------------------------------------------
static META: [ParamMetaV1; NPARAMS] = [
    ParamMetaV1 { unit: SLOOPER_UNIT_MS, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_MS, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_HZ, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_HZ, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_DB, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_TIMES, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
];

pub static DESC4: EffectInfoV4 = EffectInfoV4 {
    abi: SLOOPER_EFFECT_ABI_V4,
    name: c"Vocoder".as_ptr(),
    author: c"slooper".as_ptr(),
    description: c"18-band vocoder: this track's audio is the CARRIER, route a voice/synth via the mixer sidechain-in as MODULATOR. ABI v3: per-band carrier decorrelation (mono downmix unchanged).".as_ptr(),
    n_params: NPARAMS as u32,
    params: PARAMS.as_ptr(),
    create,
    destroy,
    process,
    process_sc: Some(process_sc),
    process_st: Some(process_st),
    stereo: 1,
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
pub extern "C" fn slooper_effect_info_v3() -> *const EffectInfoV3 {
    &DESC3
}

#[no_mangle]
pub extern "C" fn slooper_effect_info_v4() -> *const EffectInfoV4 {
    &DESC4
}
