// ============================================================ slooper ==
// enhancer.rs — the one-knob enhancer: band-weighted saturation in
// four characters (A bass / B fat / C presence / D air) covering the
// classic presence / bass-weight one-knob roles.
//
// Approach: split into three bands, saturate each band with a character-
// weighted drive, add a parallel harmonic exciter ("air"), glue with a
// soft limiter, trim. One knob (amount) does the work, like the original.
include!("effect_api.rs");

const NPARAMS: usize = 4;
const P_CHAR: usize = 0; //  0..3    A bass / B mid-low / C presence / D air
const P_AMOUNT: usize = 1; // 0..1
const P_AIR: usize = 2; //   0..1    parallel high exciter
const P_OUT: usize = 3; //   0..1.5

struct St {
    dsp: Dsp,
    tap: SpectrumTap,
    capture: Capture,
}

struct Dsp {
    // 3-band split: one-poles at ~250 Hz and ~4 kHz.
    lo: f64,
    mid: f64,
    // air band
    air_lp: f64,
    // smoothed band drives (zipf parameter changes)
    amt: f64,
    air: f64,
    // v230 (OPT-R2): the split poles sit at FIXED frequencies — they only
    // depend on the sample rate, which is constant for the instance, so
    // all three exp()s move to create(). (sr-only coefficients belong in
    // create(); knob-only ones would ride the k_* guard, effects/limiter.rs.)
    c1: f64,
    c2: f64,
    ca: f64,
}

extern "C" fn create(sample_rate: f64) -> *mut core::ffi::c_void {
    let sr = if sample_rate <= 0.0 { 48000.0 } else { sample_rate };
    let dsp = Dsp {
        lo: 0.0,
        mid: 0.0,
        air_lp: 0.0,
        amt: 0.0,
        air: 0.0,
        c1: (-(core::f64::consts::TAU * 250.0 / sr)).exp(),
        c2: (-(core::f64::consts::TAU * 4000.0 / sr)).exp(),
        ca: (-(core::f64::consts::TAU * 6000.0 / sr)).exp(),
    };
    Box::into_raw(Box::new(St { dsp, tap: SpectrumTap::new(), capture: Capture::default() })).cast()
}

extern "C" fn destroy(state: *mut core::ffi::c_void) {
    if !state.is_null() {
        drop(unsafe { Box::from_raw(state as *mut St) });
    }
}

#[inline]
fn lp_state(p: &mut f64, x: f64, c: f64) -> f64 {
    *p += (x - *p) * (1.0 - c);
    *p
}

extern "C" fn process(state: *mut core::ffi::c_void, input: f32, params: *const f32) -> f32 {
    if state.is_null() {
        return input;
    }
    let state = state.cast::<St>();
    // Only the audio-owned fields are borrowed mutably; draw shares `tap`.
    let (dsp, tap, capture) = unsafe { (&mut (*state).dsp, &(*state).tap, &mut (*state).capture) };
    let output = enhance(dsp, input, params);
    tap.record(capture, input, output);
    output
}

#[inline]
fn enhance(s: &mut Dsp, input: f32, params: *const f32) -> f32 {
    let ch = (unsafe { *params.add(P_CHAR) } as f64).round() as i32;
    let amount = unsafe { *params.add(P_AMOUNT) } as f64;
    let air = unsafe { *params.add(P_AIR) } as f64;
    let out = unsafe { *params.add(P_OUT) } as f64;

    let x = input as f64;
    if !x.is_finite() {
        s.lo = 0.0;
        s.mid = 0.0;
        return 0.0;
    }

    // Slew the controls so knob rides never click.
    s.amt += (amount - s.amt) * 0.002;
    s.air += (air - s.air) * 0.002;
    let amt = s.amt;

    // ---- band split ------------------------------------------------------
    let c1 = s.c1;
    let c2 = s.c2;
    let lo = lp_state(&mut s.lo, x, c1);
    let rest = x - lo;
    let mid = lp_state(&mut s.mid, rest, c2);
    let hi = rest - mid;

    // ---- character-weighted saturation -----------------------------------
    // weights per band [lo, mid, hi] per character A..D
    let (wl, wm, wh) = match ch {
        0 => (3.6, 1.2, 0.6), // A: bottom weight
        1 => (1.6, 3.4, 1.0), // B: low-mid fat
        2 => (0.8, 1.8, 3.4), // C: presence
        _ => (0.6, 1.0, 4.2), // D: air / edge
    };
    let k = amt * 6.0;
    let sl = lo * (1.0 + k * wl * 0.5);
    let sm = mid * (1.0 + k * wm * 0.5);
    let sh = hi * (1.0 + k * wh * 0.5);
    // tanh each band, but keep some clean parallel to preserve transients
    let par = 1.0 - amt * 0.35;
    let mut y = (sl.tanh() + sm.tanh() + sh.tanh()) * (1.0 - par * 0.5)
        + x * par * 0.5;

    // makeup: saturation lost level — restore with amount.
    y *= 1.0 + amt * 1.4;

    // ---- parallel air exciter --------------------------------------------
    if s.air > 0.001 {
        let ca = s.ca;
        let lp = lp_state(&mut s.air_lp, y, ca);
        let d = y - lp;
        y += d.tanh() * s.air * 1.8;
    }

    // ---- soft glue limiter -------------------------------------------------
    y = y.tanh();

    let o = y * out;
    if !o.is_finite() {
        return 0.0;
    }
    o.clamp(-2.0, 2.0) as f32
}

static PARAMS: [EffectParamV1; NPARAMS] = [
    EffectParamV1 { label: c"char".as_ptr(), min: 0.0, max: 3.0, default: 2.0 },
    EffectParamV1 { label: c"amount".as_ptr(), min: 0.0, max: 1.0, default: 0.6 },
    EffectParamV1 { label: c"air".as_ptr(), min: 0.0, max: 1.0, default: 0.0 },
    EffectParamV1 { label: c"out".as_ptr(), min: 0.0, max: 1.5, default: 1.0 },
];

// ---- ABI v4 (tier 6): mono graceful prefix + param metadata --------------
// Metadata-only trip: the four characters render as a picker in the auto
// window; process_sc/process_st are the documented mid-channel fallbacks.

extern "C" fn process_sc(
    state: *mut core::ffi::c_void,
    input: f32,
    params: *const f32,
    _sc: f32,
) -> f32 {
    process(state, input, params)
}

extern "C" fn process_st(
    state: *mut core::ffi::c_void,
    l: f32,
    r: f32,
    params: *const f32,
    _sc: f32,
    out_r: *mut f32,
) -> f32 {
    let y = process(state, ((l + r) * 0.5) as f32, params);
    unsafe { *out_r = y };
    y
}

#[repr(C)]
struct Labels<const N: usize>([*const core::ffi::c_char; N]);
// SAFETY: read-only statics of pointers to literals, shared one way.
unsafe impl<const N: usize> Sync for Labels<N> {}

static CHAR_LABELS: Labels<4> = Labels([
    c"A bass".as_ptr(),
    c"B fat".as_ptr(),
    c"C presence".as_ptr(),
    c"D air".as_ptr(),
]);

static META: [ParamMetaV1; NPARAMS] = [
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: CHAR_LABELS.0.as_ptr(), n_labels: 4 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
];

static DESC_TXT: &core::ffi::CStr =
    c"One-knob enhancer: band-weighted saturation with four characters (A-D), parallel air exciter and soft glue. Turn it up, job done.";

pub static DESC: EffectInfoV1 = EffectInfoV1 {
    abi: SLOOPER_EFFECT_ABI,
    name: c"Enhancer".as_ptr(),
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
    name: c"Enhancer".as_ptr(),
    author: c"slooper".as_ptr(),
    description: DESC_TXT.as_ptr(),
    n_params: NPARAMS as u32,
    params: PARAMS.as_ptr(),
    create,
    destroy,
    process,
    process_sc: Some(process_sc),
    process_st: Some(process_st),
    // Mono by design: process_st above is the documented graceful fallback.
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

// Read-only inline visualizer. Raw samples cross to the GUI; windowing,
// FFT and display aggregation never run on the audio thread.
use core::ffi::{CStr, c_void};
use core::sync::atomic::{AtomicU64, Ordering::{Acquire, Relaxed, Release}, fence};
use level_history::{DbPlot, Rgba};

const FFT_N: usize = 4096;
const BIN_COUNT: usize = FFT_N / 2 + 1;

struct PcmBlock {
    stamp: AtomicU64,
    session: AtomicU64,
    // The two f32 rails share one word: pre and post are from the same sample.
    pairs: [AtomicU64; FFT_N],
}

impl PcmBlock {
    const fn new() -> Self {
        Self {
            stamp: AtomicU64::new(0), session: AtomicU64::new(0),
            pairs: [const { AtomicU64::new(0) }; FFT_N],
        }
    }
}

#[derive(Default)]
struct Capture {
    session: u64,
    pos: usize,
    completed: u64,
}

struct SpectrumTap {
    // Odd = open. A close/reopen invalidates old blocks and partial writes
    // even if the audio thread did not run between the two GUI events.
    session: AtomicU64,
    latest: AtomicU64,
    blocks: [PcmBlock; 2],
}

impl SpectrumTap {
    fn new() -> Self {
        Self { session: AtomicU64::new(0), latest: AtomicU64::new(0), blocks: [PcmBlock::new(), PcmBlock::new()] }
    }

    fn set_open(&self, open: bool) {
        let session = self.session.load(Relaxed);
        if (session & 1 != 0) != open {
            self.session.store(session.wrapping_add(1), Relaxed);
        }
    }

    #[inline]
    fn record(&self, capture: &mut Capture, input: f32, output: f32) {
        let session = self.session.load(Relaxed);
        if session & 1 == 0 { return; }
        if capture.session != session {
            capture.session = session;
            capture.pos = 0;
        }
        let stamp = capture.completed.wrapping_add(1);
        let block = &self.blocks[stamp as usize & 1];
        if capture.pos == 0 {
            // Like level_history: if a reader sees any overwritten word,
            // its acquire fence must make the invalidated stamp visible.
            block.stamp.store(0, Relaxed);
            fence(Release);
            block.session.store(session, Relaxed);
        }
        let pair = (u64::from(output.to_bits()) << 32) | u64::from(input.to_bits());
        block.pairs[capture.pos].store(pair, Relaxed);
        capture.pos += 1;
        if capture.pos == FFT_N {
            block.stamp.store(stamp, Release);
            self.latest.store(stamp, Release);
            capture.completed = stamp;
            capture.pos = 0;
        }
    }

    // GUI only. If a fast producer reuses the slot mid-copy, keep the last
    // good spectrum and retry on the next paint; never show a torn window.
    fn read(&self, after: u64, dst: &mut [u64; FFT_N]) -> Option<u64> {
        let session = self.session.load(Relaxed);
        let stamp = self.latest.load(Acquire);
        if session & 1 == 0 || stamp == 0 || stamp == after { return None; }
        let block = &self.blocks[stamp as usize & 1];
        if block.stamp.load(Acquire) != stamp || block.session.load(Relaxed) != session { return None; }
        for (word, sample) in dst.iter_mut().zip(&block.pairs) {
            *word = sample.load(Relaxed);
        }
        fence(Acquire);
        (block.stamp.load(Relaxed) == stamp).then_some(stamp)
    }
}

struct SpectrumView {
    tap: *const SpectrumTap,
    stamp: u64,
    pairs: [u64; FFT_N],
    hann: [f64; FFT_N],
    twiddles: [(f64, f64); FFT_N / 2],
    re: [f64; FFT_N],
    im: [f64; FFT_N],
    levels: [[f32; BIN_COUNT]; 2],
}

impl SpectrumView {
    fn new() -> Self {
        let phase = |i: usize| core::f64::consts::TAU * i as f64 / FFT_N as f64;
        Self {
            tap: core::ptr::null(), stamp: 0, pairs: [0; FFT_N],
            hann: core::array::from_fn(|i| 0.5 - 0.5 * phase(i).cos()),
            twiddles: core::array::from_fn(|i| (-phase(i)).sin_cos()),
            re: [0.0; FFT_N], im: [0.0; FFT_N], levels: [[0.0; BIN_COUNT]; 2],
        }
    }

    fn refresh(&mut self, tap: &SpectrumTap) {
        let Some(stamp) = tap.read(self.stamp, &mut self.pairs) else { return; };
        self.stamp = stamp;
        for (channel, levels) in self.levels.iter_mut().enumerate() {
            // Load the window directly in bit-reversed order for radix-2 FFT.
            for (i, (&pair, &win)) in self.pairs.iter().zip(&self.hann).enumerate() {
                let x = f32::from_bits((pair >> (channel * 32)) as u32);
                let k = i.reverse_bits() >> (usize::BITS - FFT_N.trailing_zeros());
                self.re[k] = if x.is_finite() { f64::from(x) * win } else { 0.0 };
            }
            self.im.fill(0.0);
            for stage in 1..=FFT_N.trailing_zeros() {
                let size = 1_usize << stage;
                for start in (0..FFT_N).step_by(size) {
                    for k in 0..size / 2 {
                        let (sin, cos) = self.twiddles[k * (FFT_N / size)];
                        let a = start + k;
                        let b = a + size / 2;
                        let u = self.re[b] * cos - self.im[b] * sin;
                        let v = self.re[b] * sin + self.im[b] * cos;
                        self.re[b] = self.re[a] - u;
                        self.im[b] = self.im[a] - v;
                        self.re[a] += u;
                        self.im[a] += v;
                    }
                }
            }
            // Periodic Hann coherent gain = 1/2; the positive and negative
            // bins of a sine each hold half the amplitude (except Nyquist).
            for (k, level) in levels.iter_mut().enumerate().skip(1) {
                let gain = if k == FFT_N / 2 { 2.0 } else { 4.0 } / FFT_N as f64;
                *level = (self.re[k].hypot(self.im[k]) * gain) as f32;
            }
        }
    }
}

extern "C" fn viz_create(_sr: f64) -> *mut c_void {
    Box::into_raw(Box::new(SpectrumView::new())).cast()
}

extern "C" fn viz_destroy(gui: *mut c_void) {
    let view = unsafe { Box::from_raw(gui.cast::<SpectrumView>()) };
    // The host retains the original instance until after viz_destroy.
    if let Some(tap) = unsafe { view.tap.as_ref() } { tap.set_open(false); }
}

// Standalone script RGB mirrors the kit (no egui types in the script ABI).
// Opaque WCAG ratios vs KIT_BG / stock dark panel / stock light panel:
const INPUT: Rgba = rgba(46, 130, 120);  // kit::SPEC_RAMP_LO: 3.91 / 3.76 / 4.32
const OUTPUT: Rgba = rgba(232, 84, 60);  // kit::METER_HOT:    4.92 / 4.73 / 3.43
const AXIS: Rgba = rgba(120, 120, 128);  // kit::SPEC_TXT:     4.10 / 3.93 / 4.12
// Subordinate grid uses the same measured axis tone.
const GRID: Rgba = AXIS;

const fn rgba(r: u8, g: u8, b: u8) -> Rgba {
    [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0]
}

fn caption(api: &GuiApiV1, x: f32, y: f32, align: u32, [r, g, b, a]: Rgba, text: &CStr) {
    (api.text)(api.ctx, x, y, 12.0, align, r, g, b, a, text.as_ptr());
}

extern "C" fn viz_draw(gui: *mut c_void, state: *mut c_void, frame: *const GuiFrameV1, api: *const GuiApiV1) {
    if state.is_null() { return; }
    let (view, tap, frame, api) = unsafe {
        (&mut *gui.cast::<SpectrumView>(), &(*state.cast::<St>()).tap, &*frame, &*api)
    };
    view.tap = tap;
    tap.set_open(true);

    let [left, right, top, bottom] = [37.0, frame.width - 12.0, 39.0, frame.height - 24.0];
    let (w, h) = (right - left, bottom - top);
    let Some(plot) = DbPlot::new([left, top, w, h], [-90.0, 0.0]) else { return; };
    caption(api, 11.0, 14.0, 0, INPUT, c"Input");
    caption(api, 11.0 + (api.text_width)(api.ctx, 12.0, c"Input".as_ptr()) + 16.0, 14.0, 0, OUTPUT, c"Output");
    caption(api, right, 14.0, 2, AXIS, c"dBFS");

    plot.draw_grid(api, [0, 3], GRID);
    for (i, text) in [c"0", c"-30", c"-60", c"-90"].into_iter().enumerate() {
        caption(api, left - 7.0, top + h * i as f32 / 3.0, 2, AXIS, text);
    }
    let log_pos = |hz: f32| (hz / 20.0).ln() / 1000.0_f32.ln();
    for (freq, text, align) in [(20.0, c"20 Hz", 0), (100.0, c"100", 1), (1000.0, c"1k", 1),
        (5_000.0, c"5k", 1), (20_000.0, c"20 kHz", 2)] {
        let x = left + w * log_pos(freq);
        let [r, g, b, a] = GRID;
        (api.line)(api.ctx, x, bottom, x, bottom + 4.0, 1.0, r, g, b, a);
        caption(api, x, bottom + 14.0, align, AXIS, text);
    }

    view.refresh(tap);
    // Nominal 3-point pitch (v274 master/EQ law). Interleave two equally
    // wide bars per band so coincident magnitudes never hide either signal.
    // Draw with strokes: the bridge's filled rectangles have a 4 pt minimum.
    const PITCH: f32 = 3.0;
    const MAX_PAIRS: usize = 512; // master spectrum's 1024 bars, in pairs
    let pairs = ((w / (2.0 * PITCH)).floor() as usize).clamp(1, MAX_PAIRS);
    let pitch = w / (2 * pairs) as f32;
    let bar_w = (pitch - 1.0).max(1.0);
    let mut maxima = [[0.0_f32; MAX_PAIRS]; 2];
    let bin_hz = frame.sample_rate as f32 / FFT_N as f32;
    for (k, (&input, &output)) in view.levels[0].iter().zip(&view.levels[1]).enumerate().skip(1) {
        let hz = k as f32 * bin_hz;
        if !(20.0..=20_000.0).contains(&hz) { continue; }
        let i = ((log_pos(hz) * pairs as f32) as usize).min(pairs - 1);
        maxima[0][i] = maxima[0][i].max(input);
        maxima[1][i] = maxima[1][i].max(output);
    }
    for (channel, (peaks, [r, g, b, a])) in maxima.iter().zip([INPUT, OUTPUT]).enumerate() {
        for (i, &peak) in peaks[..pairs].iter().enumerate() {
            let up = ((dsp::db(peak) + 90.0) / 90.0).clamp(0.0, 1.0);
            if up <= 0.0 { continue; }
            let x = left + (2 * i + channel) as f32 * pitch + pitch * 0.5;
            (api.line)(api.ctx, x, bottom - up * h, x, bottom, bar_w, r, g, b, a);
        }
    }
}

static VIZ: EffectGuiV1 = EffectGuiV1 {
    abi: SLOOPER_EFFECT_GUI_ABI,
    want_width: 420.0,
    want_height: 164.0,
    create: viz_create,
    draw: viz_draw,
    destroy: viz_destroy,
};

#[no_mangle]
pub extern "C" fn slooper_effect_viz() -> *const EffectGuiV1 {
    &VIZ
}