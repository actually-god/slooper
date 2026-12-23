// ============================================================ slooper ==
// shifter.rs — single-sideband frequency shifter.
//
// Hilbert-transform SSB: two wideband all-pass chains give a 0/-90 degree
// quadrature pair, complex-rotated by an internal oscillator. Unlike ring
// modulation every partial moves by the SAME amount (harmonically
// inharmonic = the metallic/vinyl-vibrato character). Best tracking above
// ~100 Hz — the classic trade of a 12th-order Hilbert.
//
// ABI v3 (tier 5b): TRUE STEREO per-side shifters. L runs `shift`,
// R runs `shift × (1 + spread)` with a
// fully independent Hilbert pair, oscillator and feedback loop — one
// clock-less circuit per side, so a hard-panned input NEVER crosses to
// the other rail. spread 0 makes the sides exact copies (bit-exact) and
// the v1 fallback is `process_st(x, x)` → LEFT = the tier-1 mono circuit.
include!("effect_api.rs");

const NPARAMS: usize = 5;
const P_SHIFT: usize = 0; // -8000..8000 Hz (L side; R = ×(1+spread))
const P_FB: usize = 1; //    0..0.85 recirculation
const P_MIX: usize = 2; //   0..1
const P_OUT: usize = 3; //   0..2
const P_SPREAD: usize = 4; // 0..2 R-side shift multiplier (1 + spread)

// v352: first-order allpass moved to the shared `dsp::DspAllpass1`
// (byte-identical law: a*(x-y1)+x1 with the same NaN reset).
type Ap = dsp::DspAllpass1;

/// One independent SSB channel: Hilbert pair + rotator + feedback tap.
struct Ch {
    // 0-degree path (4 all-pass), 90-degree path (1-sample delay + 3).
    a0: [Ap; 4],
    b0: [Ap; 3],
    d_x: f64,
    theta: f64,
    fb_out: f64,
}

impl Ch {
    fn new() -> Ch {
        Ch {
            a0: [Ap::new(0.7706), Ap::new(0.3237), Ap::new(0.0517), Ap::new(0.00066)],
            b0: [Ap::new(0.6985), Ap::new(0.19), Ap::new(0.014)],
            d_x: 0.0,
            theta: 0.0,
            fb_out: 0.0,
        }
    }
    /// The tier-1 mono circuit, verbatim — the L path runs exactly this.
    /// v230: `inc` is the guard-cached rotation step (TAU*|shift|/sr);
    /// `shift` still decides the direction.
    #[inline]
    fn run(&mut self, x_in: f64, shift: f64, inc: f64, fb: f64, mix: f64, out: f64) -> f64 {
        if !x_in.is_finite() {
            self.fb_out = 0.0;
            self.d_x = 0.0;
            return 0.0;
        }
        let x = x_in + self.fb_out * fb;

        // Hilbert pair.
        let mut ha = x;
        for ap in self.a0.iter_mut() {
            ha = ap.run(ha);
        }
        let i0 = 0.5 * (x + ha);

        let d = self.d_x;
        self.d_x = x;
        let mut hb = d;
        for ap in self.b0.iter_mut() {
            hb = ap.run(hb);
        }
        let q0 = 0.5 * (d - hb);

        // Complex rotation at the shift frequency.
        self.theta += inc;
        if self.theta > core::f64::consts::TAU {
            self.theta -= core::f64::consts::TAU;
        }
        let (cs, sn) = self.theta.sin_cos();
        let dir = if shift < 0.0 { -1.0 } else { 1.0 };
        let wet = i0 * cs - q0 * sn * dir;

        self.fb_out = wet;
        let o = (x_in * (1.0 - mix) + wet * mix) * out;
        if !o.is_finite() {
            return 0.0;
        }
        o.clamp(-3.0, 3.0)
    }
}

struct DspState {
    sr: f64,
    l: Ch,
    r: Ch,
    // v230 (OPT-R2, k_* guard idiom — effects/limiter.rs): the carrier
    // rotation STEP depends only on the shift knob (per side — the R side
    // rides shift*(1+spread)); it used to cost a mul+div per side per
    // sample. The rotation sin_cos ITSELF stays per-sample: the carrier
    // advances every sample (an SSB rotation, not a coefficient).
    k_sh_l: f64,
    k_sh_r: f64,
    inc_l: f64,
    inc_r: f64,
}

struct St {
    dsp: DspState,
    capture: Capture,
    tap: SpectrumTap,
}

fn effective_rate(sample_rate: f64) -> f64 {
    if sample_rate <= 0.0 { 48000.0 } else { sample_rate }
}

extern "C" fn create(sample_rate: f64) -> *mut core::ffi::c_void {
    Box::into_raw(Box::new(St {
        dsp: DspState {
            sr: effective_rate(sample_rate),
            l: Ch::new(),
            r: Ch::new(),
            k_sh_l: f64::NAN,
            k_sh_r: f64::NAN,
            inc_l: 0.0,
            inc_r: 0.0,
        },
        capture: Capture::default(),
        tap: SpectrumTap::new(),
    })).cast()
}

extern "C" fn destroy(state: *mut core::ffi::c_void) {
    if !state.is_null() {
        drop(unsafe { Box::from_raw(state as *mut St) });
    }
}

/// v1 entry: mono pair of one signal — LEFT is the historical circuit.
extern "C" fn process(state: *mut core::ffi::c_void, input: f32, params: *const f32) -> f32 {
    let mut or = input;
    process_st(state, input, input, params, 0.0, &mut or)
}

/// v2 entry: no pair on a mono bus — emit the mid of the two shifters.
extern "C" fn process_sc(
    state: *mut core::ffi::c_void,
    input: f32,
    params: *const f32,
    _sc: f32,
) -> f32 {
    if state.is_null() {
        return input;
    }
    let mut or = input;
    let ol = process_st(state, input, input, params, 0.0, &mut or);
    (ol + or) * 0.5
}

/// The v3 stereo step: two independent shifters, no cross-feed.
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
    let st = state.cast::<St>();
    // The editor can borrow the atomic tap concurrently, so never take a
    // mutable reference to the whole instance in the audio callback.
    let s = unsafe { &mut (*st).dsp };
    let shift = unsafe { *params.add(P_SHIFT) } as f64;
    let fb = unsafe { *params.add(P_FB) } as f64;
    let mix = unsafe { *params.add(P_MIX) } as f64;
    let out = unsafe { *params.add(P_OUT) } as f64;
    let spread = unsafe { *params.add(P_SPREAD) }.clamp(0.0, 2.0) as f64;
    let shift_r = shift * (1.0 + spread);

    // v230: k_* guards on the two per-side rotation steps.
    if shift != s.k_sh_l {
        s.k_sh_l = shift;
        s.inc_l = core::f64::consts::TAU * shift.abs() / s.sr;
    }
    if shift_r != s.k_sh_r {
        s.k_sh_r = shift_r;
        s.inc_r = core::f64::consts::TAU * shift_r.abs() / s.sr;
    }

    let yl = s.l.run(l as f64, shift, s.inc_l, fb, mix, out) as f32;
    let yr = s.r.run(r as f64, shift_r, s.inc_r, fb, mix, out) as f32;
    unsafe {
        *out_r = yr;
        (*st).tap.record(&mut (*st).capture, [l, r], [yl, yr]);
    }
    yl
}

static PARAMS: [EffectParamV1; NPARAMS] = [
    EffectParamV1 { label: c"shift Hz".as_ptr(), min: -8000.0, max: 8000.0, default: 240.0 },
    EffectParamV1 { label: c"feedback".as_ptr(), min: 0.0, max: 0.85, default: 0.0 },
    EffectParamV1 { label: c"mix".as_ptr(), min: 0.0, max: 1.0, default: 1.0 },
    EffectParamV1 { label: c"out".as_ptr(), min: 0.0, max: 2.0, default: 1.0 },
    EffectParamV1 { label: c"spread".as_ptr(), min: 0.0, max: 2.0, default: 0.5 },
];

pub static DESC: EffectInfoV1 = EffectInfoV1 {
    abi: SLOOPER_EFFECT_ABI,
    name: c"Shifter".as_ptr(),
    author: c"slooper".as_ptr(),
    description: c"SSB frequency shifter (Hilbert): moves every partial by the same Hz. Negative/positive shifts, feedback for resonant metal. ABI v3: independent R-side shifter at shift*(1+spread).".as_ptr(),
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
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_TIMES, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
];

pub static DESC4: EffectInfoV4 = EffectInfoV4 {
    abi: SLOOPER_EFFECT_ABI_V4,
    name: c"Shifter".as_ptr(),
    author: c"slooper".as_ptr(),
    description: c"SSB frequency shifter (Hilbert): moves every partial by the same Hz. Negative/positive shifts, feedback for resonant metal. ABI v3: independent R-side shifter at shift*(1+spread).".as_ptr(),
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

// ---------------------------------------------------------------------------
// INPUT / OUTPUT SPECTRUM — inline, above the unchanged auto controls.
// ---------------------------------------------------------------------------

use core::ffi::{CStr, c_void};
use core::sync::atomic::{AtomicU64, Ordering::{Acquire, Relaxed, Release}, fence};
use level_history::{DbPlot, Rgba, palette};

const FFT_N: usize = 4096;
const BINS: usize = FFT_N / 2 + 1;

// Stereo pairs keep L/R from the same time in one word. The stamp also
// protects the correspondence between the input and output pairs.
fn pack_stereo(pair: [f32; 2]) -> u64 {
    u64::from(pair[0].to_bits()) | (u64::from(pair[1].to_bits()) << 32)
}

struct PcmWindow {
    stamp: AtomicU64,
    session: AtomicU64,
    frames: Box<[[AtomicU64; 2]]>,
}

impl PcmWindow {
    fn new() -> Self {
        Self {
            stamp: AtomicU64::new(0), session: AtomicU64::new(0),
            frames: (0..FFT_N).map(|_| [AtomicU64::new(0), AtomicU64::new(0)]).collect(),
        }
    }
}

#[derive(Default)]
struct Capture { session: u64, pos: usize, stamp: u64 }

struct SpectrumTap {
    // Odd = editor open. Count both transitions so even close/reopen
    // between two process calls starts a fresh capture window.
    session: AtomicU64,
    latest: AtomicU64,
    windows: [PcmWindow; 2],
}

impl SpectrumTap {
    fn new() -> Self {
        Self { session: AtomicU64::new(0), latest: AtomicU64::new(0), windows: [PcmWindow::new(), PcmWindow::new()] }
    }

    fn set_open(&self, open: bool) {
        let session = self.session.load(Relaxed);
        if (session & 1 != 0) != open {
            self.session.store(session.wrapping_add(1), Relaxed);
        }
    }

    #[inline]
    fn record(&self, capture: &mut Capture, input: [f32; 2], output: [f32; 2]) {
        let session = self.session.load(Relaxed);
        if session & 1 == 0 { return; }
        if capture.session != session {
            capture.session = session;
            capture.pos = 0;
        }
        let stamp = capture.stamp.wrapping_add(1);
        let window = &self.windows[stamp as usize & 1];
        if capture.pos == 0 {
            // Same invalidation/fence protocol as level_history::History:
            // seeing any replacement data makes the old stamp unreadable.
            window.stamp.store(0, Relaxed);
            fence(Release);
            window.session.store(session, Relaxed);
        }
        let frame = &window.frames[capture.pos];
        frame[0].store(pack_stereo(input), Relaxed);
        frame[1].store(pack_stereo(output), Relaxed);
        capture.pos += 1;
        if capture.pos == FFT_N {
            // A write racing close belongs to the old session and cannot
            // surface in the new editor, even if completed after reopening.
            window.stamp.store(stamp, Release);
            self.latest.store(stamp, Release);
            capture.stamp = stamp;
            capture.pos = 0;
        }
    }

    fn copy_latest(&self, after: u64, dst: &mut [[u64; 2]]) -> Option<u64> {
        let session = self.session.load(Relaxed);
        let stamp = self.latest.load(Acquire);
        if session & 1 == 0 || stamp == 0 || stamp == after { return None; }
        let window = &self.windows[stamp as usize & 1];
        if window.stamp.load(Acquire) != stamp || window.session.load(Relaxed) != session { return None; }
        for (dst, src) in dst.iter_mut().zip(&window.frames) {
            *dst = [src[0].load(Relaxed), src[1].load(Relaxed)];
        }
        fence(Acquire);
        (window.stamp.load(Relaxed) == stamp).then_some(stamp)
    }
}

struct SpectrumView {
    tap: *const SpectrumTap,
    stamp: u64,
    pcm: Vec<[u64; 2]>,
    hann: Vec<f32>,
    twiddles: Vec<(f32, f32)>,
    fft: Vec<(f32, f32)>,
    levels: [Vec<f32>; 2],
}

impl SpectrumView {
    fn new() -> Self {
        let phase = |n: usize| core::f32::consts::TAU * n as f32 / FFT_N as f32;
        Self {
            tap: core::ptr::null(), stamp: 0, pcm: vec![[0; 2]; FFT_N],
            hann: (0..FFT_N).map(|n| 0.5 - 0.5 * phase(n).cos()).collect(),
            twiddles: (0..FFT_N / 2).map(|n| (-phase(n)).sin_cos()).collect(),
            fft: vec![(0.0, 0.0); FFT_N], levels: [vec![0.0; BINS], vec![0.0; BINS]],
        }
    }

    fn refresh(&mut self, tap: &SpectrumTap) {
        let Some(stamp) = tap.copy_latest(self.stamp, &mut self.pcm) else { return; };
        self.stamp = stamp;
        for (trace, levels) in self.levels.iter_mut().enumerate() {
            levels.fill(0.0);
            // Analyze L and R independently, then keep the larger magnitude
            // at each bin. Summing PCM hides opposite-polarity input and can
            // also disguise the two shifts set by the Spread control.
            for bits in [0, 32] {
                for (i, (frame, &win)) in self.pcm.iter().zip(&self.hann).enumerate() {
                    let x = f32::from_bits((frame[trace] >> bits) as u32);
                    let k = i.reverse_bits() >> (usize::BITS - FFT_N.trailing_zeros());
                    self.fft[k] = (if x.is_finite() { x * win } else { 0.0 }, 0.0);
                }
                for stage in 1..=FFT_N.trailing_zeros() {
                    let size = 1 << stage;
                    for chunk in self.fft.chunks_exact_mut(size) {
                        let (even, odd) = chunk.split_at_mut(size / 2);
                        for (k, (a, b)) in even.iter_mut().zip(odd).enumerate() {
                            let (sin, cos) = self.twiddles[k * (FFT_N / size)];
                            let re = b.0 * cos - b.1 * sin;
                            let im = b.0 * sin + b.1 * cos;
                            *b = (a.0 - re, a.1 - im);
                            *a = (a.0 + re, a.1 + im);
                        }
                    }
                }
                // Periodic Hann gain is 1/2; a real tone splits its energy
                // between the two signed-frequency bins except at Nyquist.
                for (k, level) in levels.iter_mut().enumerate().skip(1) {
                    let (re, im) = self.fft[k];
                    let gain = if k == FFT_N / 2 { 2.0 } else { 4.0 } / FFT_N as f32;
                    *level = level.max(re.hypot(im) * gain);
                }
            }
        }
    }
}

extern "C" fn viz_create(_sample_rate: f64) -> *mut c_void {
    Box::into_raw(Box::new(SpectrumView::new())).cast()
}

extern "C" fn viz_destroy(gui: *mut c_void) {
    let view = unsafe { Box::from_raw(gui.cast::<SpectrumView>()) };
    // The host retains the instance until this callback returns.
    if let Some(tap) = unsafe { view.tap.as_ref() } { tap.set_open(false); }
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
    // Mirror master/EQ nominal pitch (meter::SPEC_BAR_PITCH_PX).
    const PITCH: f32 = 3.0;
    const MAX_PAIRS: usize = 512;
    if w < 2.0 * PITCH { return; }
    let Some(plot) = DbPlot::new([left, top, w, h], [-90.0, 0.0]) else { return; };
    caption(api, 11.0, 14.0, 0, palette::INPUT, c"Input");
    let output_x = 27.0 + (api.text_width)(api.ctx, 12.0, c"Input".as_ptr());
    caption(api, output_x, 14.0, 0, palette::OUTPUT, c"Output");
    caption(api, right, 14.0, 2, palette::AXIS, c"Max L/R (dBFS)");

    plot.draw_grid(api, [0, 3], palette::GRID);
    for (i, text) in [c"0", c"-30", c"-60", c"-90"].into_iter().enumerate() {
        caption(api, left - 7.0, top + h * i as f32 / 3.0, 2, palette::AXIS, text);
    }
    let log_pos = |hz: f32| (hz / 20.0).log10() / 3.0;
    for (hz, label, align) in [(20.0, c"20 Hz", 0), (100.0, c"100", 1), (1000.0, c"1k", 1),
        (5000.0, c"5k", 1), (20_000.0, c"20 kHz", 2)] {
        let x = left + w * log_pos(hz);
        let [r, g, b, a] = palette::GRID;
        (api.line)(api.ctx, x, bottom, x, bottom + 4.0, 1.0, r, g, b, a);
        caption(api, x, bottom + 14.0, align, palette::AXIS, label);
    }

    view.refresh(tap);
    let count = ((w / (2.0 * PITCH)).floor() as usize).min(MAX_PAIRS);
    let pitch = w / (2 * count) as f32;
    // Match create's effective rate when the host hasn't set a rate yet.
    let sr = effective_rate(frame.sample_rate) as f32;
    let mut maxima = [[0.0_f32; MAX_PAIRS]; 2];
    for (maxima, levels) in maxima.iter_mut().zip(&view.levels) {
        for (k, &level) in levels.iter().enumerate().skip(1) {
            let hz = (k as f32 / FFT_N as f32) * sr;
            if !(20.0..=20_000.0).contains(&hz) { continue; }
            let band = ((log_pos(hz) * count as f32) as usize).min(count - 1);
            maxima[band] = maxima[band].max(level);
        }
    }
    // Interleave equal-width bars in each band. Strokes preserve the 1 pt
    // gap; the bridge's filled rectangles impose a 4 pt minimum width.
    for (trace, (peaks, [r, g, b, a])) in maxima.iter().zip([palette::INPUT, palette::OUTPUT]).enumerate() {
        for (band, &peak) in peaks[..count].iter().enumerate() {
            let db = dsp::db(peak);
            if db <= -90.0 { continue; }
            let x = left + ((2 * band + trace) as f32 + 0.5) * pitch;
            let y = plot.transfer_point(0.0, db)[1];
            (api.line)(api.ctx, x, y, x, bottom, pitch - 1.0, r, g, b, a);
        }
    }
}

static VIZ: EffectGuiV1 = EffectGuiV1 {
    abi: SLOOPER_EFFECT_GUI_ABI, want_width: 420.0, want_height: 164.0,
    create: viz_create, draw: viz_draw, destroy: viz_destroy,
};

#[no_mangle]
pub extern "C" fn slooper_effect_viz() -> *const EffectGuiV1 { &VIZ }
