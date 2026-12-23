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

use core::ffi::{c_void, CStr};
use core::sync::atomic::{fence, AtomicU32, AtomicU64, Ordering::{Acquire, Relaxed, Release}};
use level_history::{DbPlot, Rgba, BUCKET_MS, palette::{AXIS, GRID, INPUT}};

const NBANDS: usize = 18;
const METER_WORDS: usize = NBANDS + 2; // frequency controls, then linear detector levels

// Latest-value capture, not a second filter bank or 18 rolling histories.
// One audio producer; one GUI controller. Odd sessions are open.
struct Meter {
    session: AtomicU64,
    stamp: AtomicU64,
    packet_session: AtomicU64,
    words: [AtomicU32; METER_WORDS],
}

impl Meter {
    fn new() -> Self {
        Self {
            session: AtomicU64::new(0), stamp: AtomicU64::new(0),
            packet_session: AtomicU64::new(0), words: [const { AtomicU32::new(0) }; METER_WORDS],
        }
    }

    fn set_open(&self, open: bool) {
        let session = self.session.load(Relaxed);
        if (session & 1 != 0) != open {
            self.session.store(session.wrapping_add(1), Relaxed);
        }
    }

    fn snapshot(&self) -> Option<[f32; METER_WORDS]> {
        let session = self.session.load(Relaxed);
        if session & 1 == 0 { return None; }
        let stamp = self.stamp.load(Acquire);
        if stamp == 0 || self.packet_session.load(Relaxed) != session { return None; }
        let values = self.words.each_ref().map(|word| f32::from_bits(word.load(Relaxed)));
        // Same invalidation protocol as level_history: observing any new
        // word also makes the invalidation visible on this final read.
        fence(Acquire);
        (self.stamp.load(Relaxed) == stamp).then_some(values)
    }
}

struct Capture {
    period: u32,
    remaining: u32,
    session: u64,
    sequence: u64,
}

impl Capture {
    fn new(sr: f64) -> Self {
        let period = ((sr * (f64::from(BUCKET_MS) / 1000.0)).round() as u32).max(1);
        Self { period, remaining: period, session: 0, sequence: 0 }
    }

    #[inline]
    fn record(&mut self, meter: &Meter, s: &St) {
        let session = meter.session.load(Relaxed);
        if session & 1 == 0 { return; }
        if session != self.session {
            self.session = session;
            self.remaining = self.period;
        }
        self.remaining -= 1;
        if self.remaining != 0 { return; }
        self.remaining = self.period;
        // A close racing publication can finish this packet, but the next
        // GUI session cannot read it. Nothing is collected while closed.
        if meter.session.load(Relaxed) != session { return; }
        self.sequence = self.sequence.wrapping_add(1).max(1);
        meter.stamp.store(0, Relaxed);
        fence(Release);
        meter.packet_session.store(session, Relaxed);
        meter.words[0].store(s.k_flo.to_bits(), Relaxed);
        meter.words[1].store(s.k_fhi.to_bits(), Relaxed);
        for (word, band) in meter.words[2..].iter().zip(&s.bands) {
            word.store((band.env as f32).to_bits(), Relaxed);
        }
        meter.stamp.store(self.sequence, Release);
    }
}

const NPARAMS: usize = 10;
const P_ATT: usize = 0; //     0.5..50 ms envelope attack
const P_REL: usize = 1; //     5..300 ms envelope release
const P_PEAK: usize = 2; //    0.5..2.5 band reshaping
const P_FLO: usize = 3; //     100..1500 Hz lowest band
const P_FHI: usize = 4; //     3000..12000 Hz highest band
const P_BRIGHT: usize = 5; //  -12..12 tilt on the summed output
const P_MIX: usize = 6; //     0..1
const P_OUT: usize = 7; //     0..2
const P_SPREAD: usize = 8; //  0..1 band-interleave depth
const P_MODULATOR: usize = 9; // 0..1 key level (unity is the legacy default)

// v352: the DF1 biquad + NaN-reset run() + BYPASS const moved to the
// shared `dsp::DspBiquad` (byte-identical laws); bpf() below still builds
// the coefficients field-by-field.
type Biquad = dsp::DspBiquad;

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

struct Vocoder {
    dsp: St,
    capture: Capture,
    meter: Meter,
}

#[inline]
fn filter_center(f0: f64, sr: f64) -> f64 {
    f0.clamp(20.0, 0.45 * sr)
}

#[inline]
fn bpf(f0: f64, q: f64, sr: f64) -> Biquad {
    let f0 = filter_center(f0, sr);
    let q = q.max(0.5);
    let w0 = core::f64::consts::TAU * f0 / sr;
    let (sw, cw) = w0.sin_cos();
    let alpha = dsp::rbj_alpha(sw, q);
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

fn band_spacing(low: f32, high: f32) -> (f64, f64) {
    let lo = low.max(20.0) as f64;
    let hi = (high as f64).max(lo * 3.0);
    (lo, (hi / lo).powf(1.0 / (NBANDS - 1) as f64))
}

fn rebuild(s: &mut St) {
    let (lo, ratio) = band_spacing(s.k_flo, s.k_fhi);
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
        c_att: dsp::one_pole_ms(5.0, sr),
        c_rel: dsp::one_pole_ms(60.0, sr),
        k_att: 5.0,
        k_rel: 60.0,
        k_peak: 1.3, // PARAMS default peakiness; a host starting elsewhere trips the guard
        peak1: false,
        wp: 0,
        lp: 0.0,
        lp_l: 0.0,
        lp_r: 0.0,
        c_lp3k: dsp::one_pole_hz(3000.0, sr),
    };
    rebuild(&mut st);
    Box::into_raw(Box::new(Vocoder { dsp: st, capture: Capture::new(sr), meter: Meter::new() })).cast()
}

extern "C" fn destroy(state: *mut core::ffi::c_void) {
    if !state.is_null() {
        drop(unsafe { Box::from_raw(state.cast::<Vocoder>()) });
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
    let state = state.cast::<Vocoder>();
    // Audio owns the DSP and capture cursor; GUI only borrows the meter.
    let (s, capture, meter) = unsafe { (&mut (*state).dsp, &mut (*state).capture, &(*state).meter) };
    let att = unsafe { *params.add(P_ATT) };
    let rel = unsafe { *params.add(P_REL) };
    let peak = unsafe { *params.add(P_PEAK) } as f64;
    let flo = unsafe { *params.add(P_FLO) };
    let fhi = unsafe { *params.add(P_FHI) };
    let bright = unsafe { *params.add(P_BRIGHT) } as f64;
    let mix = unsafe { *params.add(P_MIX) } as f64;
    let out = unsafe { *params.add(P_OUT) } as f64;

    let car = input as f64;
    let mut modu = sc as f64 * unsafe { *params.add(P_MODULATOR) } as f64;
    if !car.is_finite() {
        for b in s.bands.iter_mut() {
            b.env = 0.0;
            b.w = 0.0;
            b.w_inc = 0.0;
        }
        capture.record(meter, s);
        return 0.0;
    }
    if !modu.is_finite() {
        modu = 0.0;
    }

    if att != s.k_att {
        s.k_att = att;
        s.c_att = dsp::one_pole_ms(att.max(0.1) as f64, s.sr);
    }
    if rel != s.k_rel {
        s.k_rel = rel;
        s.c_rel = dsp::one_pole_ms(rel.max(1.0) as f64, s.sr);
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

    capture.record(meter, s);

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
    let state = state.cast::<Vocoder>();
    // Audio owns the DSP and capture cursor; GUI only borrows the meter.
    let (s, capture, meter) = unsafe { (&mut (*state).dsp, &mut (*state).capture, &(*state).meter) };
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
    let mut modu = sc as f64 * unsafe { *params.add(P_MODULATOR) } as f64;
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
        capture.record(meter, s);
        unsafe { *out_r = 0.0 };
        return 0.0;
    }

    if att != s.k_att {
        s.k_att = att;
        s.c_att = dsp::one_pole_ms(att.max(0.1) as f64, s.sr);
    }
    if rel != s.k_rel {
        s.k_rel = rel;
        s.c_rel = dsp::one_pole_ms(rel.max(1.0) as f64, s.sr);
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

    capture.record(meter, s);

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
    EffectParamV1 { label: c"modulator level".as_ptr(), min: 0.0, max: 1.0, default: 1.0 },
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
pub extern "C" fn slooper_effect_info_v4() -> *const EffectInfoV4 {
    &DESC4
}

struct Viz {
    meter: *const Meter,
    latest: Option<[f32; METER_WORDS]>,
}

extern "C" fn viz_create(_sr: f64) -> *mut c_void {
    Box::into_raw(Box::new(Viz { meter: core::ptr::null(), latest: None })).cast()
}

extern "C" fn viz_destroy(gui: *mut c_void) {
    // The host drops this editor before dropping its audio instance.
    let viz = unsafe { Box::from_raw(gui.cast::<Viz>()) };
    if let Some(meter) = unsafe { viz.meter.as_ref() } { meter.set_open(false); }
}

fn caption(api: &GuiApiV1, x: f32, y: f32, align: u32, [r, g, b, a]: Rgba, text: &CStr) {
    (api.text)(api.ctx, x, y, 12.0, align, r, g, b, a, text.as_ptr());
}

extern "C" fn viz_draw(gui: *mut c_void, state: *mut c_void, frame: *const GuiFrameV1, api: *const GuiApiV1) {
    if state.is_null() { return; }
    let (viz, meter, frame, api) = unsafe {
        (&mut *gui.cast::<Viz>(), &(*state.cast::<Vocoder>()).meter, &*frame, &*api)
    };
    if viz.meter.is_null() {
        viz.meter = meter;
        meter.set_open(true);
    }
    if let Some(values) = meter.snapshot() { viz.latest = Some(values); }

    const FLOOR: f32 = -60.0;
    let (left, top) = (38.0, 28.0);
    let (width, height) = (frame.width - left - 16.0, frame.height - top - 24.0);
    let Some(plot) = DbPlot::new([left, top, width, height], [FLOOR, 0.0]) else { return; };
    let bottom = top + height;
    let x_at = |hz: f32| left + width * (hz / 20.0).log10().clamp(0.0, 3.0) / 3.0;
    caption(api, left, 12.0, 0, INPUT, c"Key envelopes (dBFS)");
    plot.draw_grid(api, [0, 3], GRID);
    for (i, label) in [c"0", c"-20", c"-40", c"-60"].into_iter().enumerate() {
        caption(api, left - 7.0, top + height * i as f32 / 3.0, 2, AXIS, label);
    }
    for (hz, align, label) in [(20.0, 0, c"20 Hz"), (100.0, 1, c"100"), (1000.0, 1, c"1k"),
        (10000.0, 1, c"10k"), (20000.0, 2, c"20k")]
    {
        caption(api, x_at(hz), bottom + 12.0, align, AXIS, label);
    }

    let Some([low, high, envelopes @ ..]) = viz.latest else { return; };
    // A knob edit may arrive ahead of the next audio tick. Never paint
    // old detector levels under new band centers.
    if low != (api.get_param)(api.ctx, P_FLO as u32) || high != (api.get_param)(api.ctx, P_FHI as u32) {
        return;
    }
    let (lo, ratio) = band_spacing(low, high);
    let sr = if frame.sample_rate <= 0.0 { 48000.0 } else { frame.sample_rate };
    let [r, g, b, a] = INPUT;
    for (i, level) in envelopes.into_iter().enumerate() {
        if !level.is_finite() { continue; }
        let db = dsp::db(level);
        if db <= FLOOR { continue; }
        let x = x_at(filter_center(lo * ratio.powi(i as i32), sr) as f32);
        let y = plot.transfer_point(FLOOR, db)[1];
        (api.line)(api.ctx, x, bottom, x, y, 2.0, r, g, b, a);
    }
}

static VIZ: EffectGuiV1 = EffectGuiV1 {
    abi: SLOOPER_EFFECT_GUI_ABI,
    want_width: 420.0,
    want_height: 146.0,
    create: viz_create,
    draw: viz_draw,
    destroy: viz_destroy,
};

#[no_mangle]
pub extern "C" fn slooper_effect_viz() -> *const EffectGuiV1 {
    &VIZ
}
