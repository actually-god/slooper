// ============================================================ slooper ==
// phaser.rs — classic sweeping phaser.
//
// N first-order all-pass sections cascaded, their corner frequencies
// swept by one LFO; feedback from the output re-enters the chain, which
// turns the notches into resonant peaks (the "6-stage" sound).
//
// TIER-5 (ABI v3): dual-path stereo phaser (the wide-sweep job). The
// cascade runs TWICE over a shared-mid input; the R path's LFO is phase-
// offset by `spread` (0..1 of a sweep cycle) so the two sides' notches
// travel in opposite directions — a centre source decorrelates across
// the sweep while the LEFT path stays the exact mono circuit (the v1
// fallback returns it, so every pre-tier-5 mono behaviour is unchanged).
// spread = 0 → both paths run identical phase → bit-exact mono output.
// Params 0..6 are sticky (tier 1); `spread` (7) was APPENDED — chain
// slots pad appended params with the descriptor default.
include!("effect_api.rs");

use core::ffi::{c_void, CStr};
use core::sync::atomic::{fence, AtomicU64, Ordering::{Acquire, Relaxed, Release}};
use level_history::{DbPlot, Rgba, BUCKET_MS};
use level_history::palette::{AXIS, GRID, INPUT as LEFT, rgb};

const NSTAGES: usize = 12;

const NPARAMS: usize = 8;
const P_RATE: usize = 0; //   0.02..12 Hz sweep
const P_DEPTH: usize = 1; //  0..1
const P_BASE: usize = 2; //   50..1500 Hz lowest corner
const P_FB: usize = 3; //    -0.9..0.9 feedback
const P_STAGES: usize = 4; // 2..12 sections (even/odd both fine)
const P_MIX: usize = 5; //   0..1
const P_OUT: usize = 6;
const P_SPREAD: usize = 7; // 0..1 LFO phase offset of the R path (tier 5)

struct St {
    sr: f64,
    phase: f64,
    // per-side, per-stage allpass state: input-delayed and output-delayed
    x1: [[f64; NSTAGES]; 2],
    y1: [[f64; NSTAGES]; 2],
    fb_prev: [f64; 2],
    // v230 (OPT-R2): the 1.9^k stage multipliers are CONSTANT — the
    // cascade ran a (1.9f64).powi(k) call per stage per sample (up to 24
    // per frame). Table built in create() with the SAME powi call, so the
    // values are bit-identical on every build.
    mults: [f64; NSTAGES],
    // v230 k_* guards (effects/limiter.rs idiom, NAN sentinel): the LFO
    // phase-step (a division per frame) rides rate; (sin, cos) of
    // spread x TAU rides spread, feeding the angle-sum below.
    k_rate: f64,
    rate_inc: f64,
    k_spread: f64,
    sp_c: f64,
    sp_s: f64,
}

// Audio and GUI borrow disjoint fields for the instance's entire lifetime.
struct Instance {
    dsp: St,
    capture: Capture,
    response: Response,
}

extern "C" fn create(sample_rate: f64) -> *mut core::ffi::c_void {
    let sr = if sample_rate <= 0.0 { 48000.0 } else { sample_rate };
    let mut mults = [1.0; NSTAGES];
    for k in 0..NSTAGES {
        mults[k] = (1.9f64).powi(k as i32);
    }
    let dsp = St {
        sr,
        phase: 0.0,
        x1: [[0.0; NSTAGES]; 2],
        y1: [[0.0; NSTAGES]; 2],
        fb_prev: [0.0; 2],
        mults,
        k_rate: f64::NAN,
        rate_inc: 0.0,
        k_spread: f64::NAN,
        sp_c: 1.0,
        sp_s: 0.0,
    };
    Box::into_raw(Box::new(Instance { dsp, capture: Capture::new(sr), response: Response::new() })).cast()
}

extern "C" fn destroy(state: *mut core::ffi::c_void) {
    if !state.is_null() {
        drop(unsafe { Box::from_raw(state.cast::<Instance>()) });
    }
}

#[inline]
fn stage_coeff(sr: f64, base: f64, mult: f64, lfo: f64) -> f64 {
    let fc = (base * mult * lfo).min(0.45 * sr);
    let t = (core::f64::consts::PI * fc / sr).tan();
    (t - 1.0) / (t + 1.0)
}

/// One all-pass cascade + bipolar feedback, `side`-indexed state. `lfo`
/// is the side's own sweep value (0..1, already phase-offset).
#[inline]
fn path(s: &mut St, side: usize, x: f64, lfo: f64, base: f64, fb: f64, stages: usize) -> f64 {
    let mut y = x + s.fb_prev[side] * fb;
    for k in 0..stages {
        // corner for this stage: base * 1.9^k * (1 + depth*lfo*2.5)
        // (v230: the 1.9^k is the create-time table, same powi value)
        let a = stage_coeff(s.sr, base, s.mults[k], lfo);
        // y = a*x + x1 - a*y1  (first-order allpass)
        // v352: dsp::DspAllpass1 (effect_api.rs) is the shared first-order
        // allpass, but it runs the a*(x-y1)+x1 association — this inline
        // form keeps its own op order (goldened by the v230 fleet pins),
        // so it stays put. New scripts should start from the helper.
        let ny = a * y + s.x1[side][k] - a * s.y1[side][k];
        s.x1[side][k] = y;
        s.y1[side][k] = ny;
        y = ny;
        if !y.is_finite() {
            s.x1[side] = [0.0; NSTAGES];
            s.y1[side] = [0.0; NSTAGES];
            s.fb_prev[side] = 0.0;
            return 0.0;
        }
    }
    s.fb_prev[side] = y;
    y
}

/// The v3 stereo step: real pair in, real pair out. Each side runs the
/// identical cascade on its own input with its own LFO phase; the dry
/// path stays per-side so the input image survives.
extern "C" fn process_st(
    state: *mut core::ffi::c_void,
    l: f32,
    r: f32,
    params: *const f32,
    _sc: f32,
    out_r: *mut f32,
) -> f32 {
    if state.is_null() {
        unsafe { *out_r = r };
        return l;
    }
    let instance = state.cast::<Instance>();
    let s = unsafe { &mut (*instance).dsp };
    let rate = unsafe { *params.add(P_RATE) } as f64;
    let depth = unsafe { *params.add(P_DEPTH) } as f64;
    let base = unsafe { *params.add(P_BASE) } as f64;
    let fb = unsafe { *params.add(P_FB) } as f64;
    let stages = (unsafe { *params.add(P_STAGES) } as i32).clamp(1, NSTAGES as i32) as usize;
    let mix = unsafe { *params.add(P_MIX) } as f64;
    let out = unsafe { *params.add(P_OUT) } as f64;
    let spread = (unsafe { *params.add(P_SPREAD) } as f64).clamp(0.0, 1.0);

    let xl = l as f64;
    let xr = r as f64;
    if !(xl.is_finite() && xr.is_finite()) {
        s.x1 = [[0.0; NSTAGES]; 2];
        s.y1 = [[0.0; NSTAGES]; 2];
        s.fb_prev = [0.0; 2];
        unsafe { *out_r = 0.0 };
        return 0.0;
    }

    // One LFO clock; the R path reads it `spread` further along. Both
    // paths share `phase` so the sweep stays locked even across long
    // rate changes (two free-running clocks would drift apart).
    // v230: guarded phase-step (division hoisted) + ONE shared sin_cos;
    // the R-path sine arrives via angle sum (v226 pattern; LSB
    // reassociation, goldened by v230 pins — the wrap-before-sin the old
    // code did is periodic and absorbed by libm's own reduction).
    if rate != s.k_rate {
        s.k_rate = rate;
        s.rate_inc = rate / s.sr;
    }
    s.phase += s.rate_inc;
    if s.phase > 1.0 {
        s.phase -= 1.0;
    }
    if spread != s.k_spread {
        s.k_spread = spread;
        let (sn, cs) = (spread * core::f64::consts::TAU).sin_cos();
        s.sp_s = sn;
        s.sp_c = cs;
    }
    let (sn_l, cs_l) = (s.phase * core::f64::consts::TAU).sin_cos();
    let sn_r = sn_l * s.sp_c + cs_l * s.sp_s;
    let lfo_l = 1.0 + depth * (0.5 + 0.5 * sn_l) * 2.5;
    let lfo_r = 1.0 + depth * (0.5 + 0.5 * sn_r) * 2.5;

    let yl = path(s, 0, xl, lfo_l, base, fb, stages);
    let yr = path(s, 1, xr, lfo_r, base, fb, stages);

    let ol = (xl * (1.0 - mix) + yl * mix) * out;
    let or = (xr * (1.0 - mix) + yr * mix) * out;
    let response = unsafe { &(*instance).response };
    let session = response.session.load(Relaxed);
    if session & 1 != 0 {
        unsafe { &mut (*instance).capture }.record(response, session, || Sweep {
            left: lfo_l, right: lfo_r, base, feedback: fb, stages, mix, gain: out,
        });
    }
    if !ol.is_finite() {
        unsafe { *out_r = 0.0 };
        return 0.0;
    }
    if !or.is_finite() {
        unsafe { *out_r = 0.0 };
        return ol.clamp(-2.0, 2.0) as f32;
    }
    unsafe { *out_r = or.clamp(-2.0, 2.0) as f32 };
    ol.clamp(-2.0, 2.0) as f32
}

/// v1 entry / graceful fallback: mono bus — the LEFT path IS the classic
/// mono phaser (identical state, identical phase), return it.
extern "C" fn process(state: *mut core::ffi::c_void, input: f32, params: *const f32) -> f32 {
    if state.is_null() {
        return input;
    }
    let mut or = 0.0f32;
    process_st(state, input, input, params, 0.0, &mut or)
}

/// v2 entry: no pair on a mono bus — same mid path as v1.
extern "C" fn process_sc(
    state: *mut core::ffi::c_void,
    input: f32,
    params: *const f32,
    _sc: f32,
) -> f32 {
    process(state, input, params)
}

static PARAMS: [EffectParamV1; NPARAMS] = [
    EffectParamV1 { label: c"rate".as_ptr(), min: 0.02, max: 12.0, default: 0.45 },
    EffectParamV1 { label: c"depth".as_ptr(), min: 0.0, max: 1.0, default: 0.7 },
    EffectParamV1 { label: c"base Hz".as_ptr(), min: 50.0, max: 1500.0, default: 280.0 },
    EffectParamV1 { label: c"feedback".as_ptr(), min: -0.9, max: 0.9, default: 0.55 },
    EffectParamV1 { label: c"stages".as_ptr(), min: 1.0, max: 12.0, default: 8.0 },
    EffectParamV1 { label: c"mix".as_ptr(), min: 0.0, max: 1.0, default: 0.7 },
    EffectParamV1 { label: c"out".as_ptr(), min: 0.0, max: 2.0, default: 1.0 },
    EffectParamV1 { label: c"spread".as_ptr(), min: 0.0, max: 1.0, default: 0.5 },
];

const DESC_TEXT: &core::ffi::CStr =
    c"All-pass sweep phaser, 1-12 stages, bipolar feedback for resonant peaks. ABI v3: dual-path stereo sweep (spread offsets the R path's LFO).";

pub static DESC: EffectInfoV1 = EffectInfoV1 {
    abi: SLOOPER_EFFECT_ABI,
    name: c"Phaser".as_ptr(),
    author: c"slooper".as_ptr(),
    description: DESC_TEXT.as_ptr(),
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
    ParamMetaV1 { unit: SLOOPER_UNIT_HZ, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_HZ, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 1.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_TIMES, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
];

pub static DESC4: EffectInfoV4 = EffectInfoV4 {
    abi: SLOOPER_EFFECT_ABI_V4,
    name: c"Phaser".as_ptr(),
    author: c"slooper".as_ptr(),
    description: DESC_TEXT.as_ptr(),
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

// One latest-value snapshot, not an audio history. Only the GUI writes
// session (odd = open); only the audio thread writes the stamped payload.
struct Response {
    session: AtomicU64,
    stamp: AtomicU64,
    source_session: AtomicU64,
    words: [AtomicU64; 7],
}

impl Response {
    fn new() -> Self {
        Self {
            session: AtomicU64::new(0), stamp: AtomicU64::new(0), source_session: AtomicU64::new(0),
            words: [const { AtomicU64::new(0) }; 7],
        }
    }

    fn set_open(&self, open: bool) {
        let old = self.session.load(Relaxed);
        if (old & 1 != 0) != open {
            self.session.store(old.wrapping_add(1), Relaxed);
        }
    }

    fn publish(&self, session: u64, s: Sweep) {
        // Same stamp protocol as level_history::History: a reader that
        // sees any replacement word must also see the invalidation on recheck.
        let next = self.stamp.load(Relaxed).wrapping_add(1).max(1);
        self.stamp.store(0, Relaxed);
        fence(Release);
        self.source_session.store(session, Relaxed);
        let values = [s.left.to_bits(), s.right.to_bits(), s.base.to_bits(), s.feedback.to_bits(),
            s.stages as u64, s.mix.to_bits(), s.gain.to_bits()];
        for (word, value) in self.words.iter().zip(values) { word.store(value, Relaxed); }
        self.stamp.store(next, Release);
    }

    fn snapshot(&self) -> Option<Sweep> {
        let stamp = self.stamp.load(Acquire);
        if stamp == 0 || self.source_session.load(Relaxed) != self.session.load(Relaxed) { return None; }
        let [left, right, base, feedback, stages, mix, gain] = self.words.each_ref().map(|w| w.load(Relaxed));
        fence(Acquire);
        if self.stamp.load(Relaxed) != stamp { return None; }
        Some(Sweep {
            left: f64::from_bits(left), right: f64::from_bits(right), base: f64::from_bits(base),
            feedback: f64::from_bits(feedback), stages: stages as usize,
            mix: f64::from_bits(mix), gain: f64::from_bits(gain),
        })
    }
}

struct Capture {
    session: u64,
    interval: u32,
    remaining: u32,
}

impl Capture {
    fn new(sr: f64) -> Self {
        let interval = ((sr * (f64::from(BUCKET_MS) / 1000.0)).round() as u32).max(1);
        Self { session: 0, interval, remaining: 0 }
    }

    #[inline]
    fn record(&mut self, response: &Response, session: u64, sweep: impl FnOnce() -> Sweep) {
        if self.session != session {
            self.session = session;
            self.remaining = 0;
        }
        // Publish on the first processed frame after opening, then every
        // 20 ms of audio. The GUI never advances or restarts the DSP clock.
        if self.remaining == 0 {
            response.publish(session, sweep());
            self.remaining = self.interval;
        }
        self.remaining -= 1;
    }
}

#[derive(Clone, Copy)]
struct Sweep {
    left: f64,
    right: f64,
    base: f64,
    feedback: f64,
    stages: usize,
    mix: f64,
    gain: f64,
}

impl Sweep {
    fn coincident(self) -> bool { self.left == self.right || self.mix == 0.0 || self.gain == 0.0 }

    fn coefficients(self, sr: f64, lfo: f64, mults: &[f64; NSTAGES]) -> [f64; NSTAGES] {
        mults.map(|m| stage_coeff(sr, self.base, m, lfo))
    }

    fn response_db(self, sr: f64, hz: f64, coefficients: &[f64; NSTAGES]) -> f32 {
        let (sin, cos) = (core::f64::consts::TAU * hz / sr).sin_cos();
        let mut cascade = (1.0, 0.0);
        // z^-1 = cos - i*sin; each stage is (a + z^-1)/(1 + a*z^-1).
        for &a in &coefficients[..self.stages] {
            let (re, im) = quotient((a + cos, -sin), (1.0 + a * cos, -a * sin));
            cascade = (cascade.0 * re - cascade.1 * im, cascade.0 * im + cascade.1 * re);
        }
        // Feedback is from the PREVIOUS sample of the all-pass output:
        // A/(1 - feedback*z^-1*A), before the mix and output controls.
        let (re, im) = cascade;
        let (wet_re, wet_im) = quotient(cascade, (
            1.0 - self.feedback * (cos * re + sin * im),
            -self.feedback * (cos * im - sin * re),
        ));
        let magnitude = ((1.0 - self.mix + self.mix * wet_re).hypot(self.mix * wet_im) * self.gain).abs();
        dsp::db(magnitude as f32)
    }
}

fn quotient((re, im): (f64, f64), (den_re, den_im): (f64, f64)) -> (f64, f64) {
    let power = den_re * den_re + den_im * den_im;
    ((re * den_re + im * den_im) / power, (im * den_re - re * den_im) / power)
}

// The existing compressor reduction tone also separates the right rail
// from the shared blue trace on dark and light panels.
const RIGHT: Rgba = rgb(199, 117, 80);  // 5.20 / 4.99 / 3.25 : 1
const LOW_HZ: f64 = 20.0;
const RANGE_DB: [f32; 2] = [-36.0, 12.0];

struct Viz {
    response: *const Response,
    mults: [f64; NSTAGES],
    last: Option<Sweep>,
}

extern "C" fn viz_create(_sr: f64) -> *mut c_void {
    let mults = core::array::from_fn(|k| (1.9f64).powi(k as i32));
    Box::into_raw(Box::new(Viz { response: core::ptr::null(), mults, last: None })).cast()
}

extern "C" fn viz_destroy(gui: *mut c_void) {
    let viz = unsafe { Box::from_raw(gui.cast::<Viz>()) };
    // The bridge retains the audio instance through GUI destroy.
    if let Some(response) = unsafe { viz.response.as_ref() } { response.set_open(false); }
}

fn caption(api: &GuiApiV1, x: f32, y: f32, align: u32, [r, g, b, a]: Rgba, text: &CStr) {
    (api.text)(api.ctx, x, y, 12.0, align, r, g, b, a, text.as_ptr());
}

extern "C" fn viz_draw(gui: *mut c_void, state: *mut c_void, frame: *const GuiFrameV1, api: *const GuiApiV1) {
    if state.is_null() { return; }
    let (viz, response, frame, api) = unsafe { (&mut *gui.cast::<Viz>(), &(*state.cast::<Instance>()).response, &*frame, &*api) };
    if viz.response.is_null() {
        viz.response = response;
        response.set_open(true);
    }
    // A paint racing a publish may keep the last complete snapshot. A new
    // GUI owns no cached response, and its new session excludes old data.
    if let Some(sweep) = response.snapshot() { viz.last = Some(sweep); }

    let [left, right, top, bottom] = [44.0, frame.width - 12.0, 48.0, frame.height - 23.0];
    let Some(plot) = DbPlot::new([left, top, right - left, bottom - top], RANGE_DB) else { return; };
    // The frame reports the instance rate; the editor's create-time rate
    // can be zero or differ from the already-instantiated effect.
    let sr = if frame.sample_rate.is_finite() && frame.sample_rate > 0.0 { frame.sample_rate } else { 48_000.0 };
    let high_hz = (sr * 0.5).min(20_000.0);
    if high_hz <= LOW_HZ { return; }
    let log_span = (high_hz / LOW_HZ).ln();
    let coincident = viz.last.is_some_and(Sweep::coincident);
    caption(api, 10.0, 14.0, 0, LEFT, if coincident { c"L + R" } else { c"Left" });
    if !coincident {
        let right_label_x = 22.0 + (api.text_width)(api.ctx, 12.0, c"Left".as_ptr());
        caption(api, right_label_x, 14.0, 0, RIGHT, c"Right");
    }
    caption(api, 10.0, 32.0, 0, AXIS, c"Gain (dB)");
    plot.draw_grid(api, [0, 4], GRID);
    for (i, text) in [c"+12", c"0", c"-12", c"-24", c"-36"].into_iter().enumerate() {
        let y = top + (bottom - top) * i as f32 / 4.0;
        caption(api, left - 7.0, y, 2, AXIS, text);
    }
    let [r, g, b, a] = GRID;
    for (hz, label) in [(20.0, c"20"), (200.0, c"200"), (2000.0, c"2k")] {
        let frac = ((hz / LOW_HZ).ln() / log_span) as f32;
        if frac > 0.85 { continue; } // leave room for the upper-bound label
        let x = left + (right - left) * frac;
        (api.line)(api.ctx, x, top, x, bottom, 1.0, r, g, b, a);
        caption(api, x, bottom + 12.0, 1, AXIS, label);
    }
    (api.line)(api.ctx, right, top, right, bottom, 1.0, r, g, b, a);
    if high_hz >= 20_000.0 {
        caption(api, right, bottom + 12.0, 2, AXIS, c"20k Hz");
    } else if let Ok(text) = std::ffi::CString::new(format!("{high_hz:.0} Hz")) {
        caption(api, right, bottom + 12.0, 2, AXIS, &text);
    }

    if let Some(sweep) = viz.last {
        for (lfo, color) in [(sweep.left, LEFT), (sweep.right, RIGHT)].into_iter().take(if coincident { 1 } else { 2 }) {
            let coeffs = sweep.coefficients(sr, lfo, &viz.mults);
            plot.draw_curve::<321>(api, color, |x| {
                let hz = LOW_HZ * (f64::from(x) * log_span).exp();
                sweep.response_db(sr, hz, &coeffs)
            });
        }
    }
}

static VIZ: EffectGuiV1 = EffectGuiV1 {
    abi: SLOOPER_EFFECT_GUI_ABI,
    want_width: 420.0,
    want_height: 170.0,
    create: viz_create,
    draw: viz_draw,
    destroy: viz_destroy,
};

#[no_mangle]
pub extern "C" fn slooper_effect_viz() -> *const EffectGuiV1 {
    &VIZ
}
