// ============================================================ slooper ==
// crush.rs — bit depth + sample-rate destruction (lo-fi digital
// distortion).
//
// Signal: optional pre drive -> downsample (sample & hold) -> bit
// quantize -> smoothing (recon filter approx) -> mix -> trim.
include!("effect_api.rs");

use core::ffi::{c_void, CStr};
use core::sync::atomic::{fence, AtomicU64, Ordering::{Acquire, Relaxed, Release}};
use level_history::{DbPlot, Rgba, palette::{AXIS, GRID, INPUT, OUTPUT}};

const NPARAMS: usize = 6;
const P_BITS: usize = 0; //   1..16   quantization bits
const P_DOWN: usize = 1; //  0..40    hold time in ms (0 = off)
const P_SMOOTH: usize = 2; // 0..1    output smoothing amount
const P_MIX: usize = 3; //   0..1
const P_DRIVE: usize = 4; // 1..4    pre gain (crush INTO the quantizer)
const P_OUT: usize = 5; //   0..2

struct St {
    sr: f64,
    held: f64,
    hold_left: i32,
    lp: f64,
}

struct Crusher {
    dsp: St,
    capture: Capture,
    scope: Scope,
}

extern "C" fn create(sample_rate: f64) -> *mut core::ffi::c_void {
    let sr = if sample_rate <= 0.0 { 48000.0 } else { sample_rate };
    Box::into_raw(Box::new(Crusher {
        dsp: St { sr, held: 0.0, hold_left: 0, lp: 0.0 },
        capture: Capture::new(sr),
        scope: Scope::new(),
    })).cast()
}

extern "C" fn destroy(state: *mut core::ffi::c_void) {
    if !state.is_null() {
        drop(unsafe { Box::from_raw(state.cast::<Crusher>()) });
    }
}

extern "C" fn process(state: *mut core::ffi::c_void, input: f32, params: *const f32) -> f32 {
    if state.is_null() {
        return input;
    }
    let state = state.cast::<Crusher>();
    // The GUI may be borrowing scope while the audio thread mutates DSP and
    // capture. Never take a mutable reference to the whole instance.
    let (s, capture, scope) = unsafe { (&mut (*state).dsp, &mut (*state).capture, &(*state).scope) };
    let output = run(s, input, params);
    capture.record(scope, input, output);
    output
}

#[inline]
fn run(s: &mut St, input: f32, params: *const f32) -> f32 {
    let bits = unsafe { *params.add(P_BITS) } as f64;
    let down = unsafe { *params.add(P_DOWN) } as f64;
    let smooth = unsafe { *params.add(P_SMOOTH) } as f64;
    let mix = unsafe { *params.add(P_MIX) } as f64;
    let drive = unsafe { *params.add(P_DRIVE) } as f64;
    let out = unsafe { *params.add(P_OUT) } as f64;

    let mut x = input as f64;
    if !x.is_finite() {
        s.held = 0.0;
        s.hold_left = 0;
        s.lp = 0.0;
        return 0.0;
    }
    x *= drive;

    // Downsample: hold each sample for `down` ms (sample & hold = the
    // aliasing fizz that makes lo-fi sparkle).
    if down > 0.05 {
        if s.hold_left <= 0 {
            s.held = x;
            let n = (down * 0.001 * s.sr) as i32;
            s.hold_left = if n < 1 { 1 } else { n };
        }
        s.hold_left -= 1;
        x = s.held;
    } else {
        s.held = x;
        s.hold_left = 0;
    }

    // Bit quantize (uniform, no dither — the grit IS the point).
    let q = (1i64 << bits.clamp(1.0, 15.0) as u32) as f64 * 0.5;
    let mut y = (x * q).round() / q;

    // Optional smoothing: one-pole LP, 20 kHz..1.5 kHz across the dial.
    if smooth > 0.001 {
        let fc = 20000.0 - smooth * smooth * 18500.0;
        // true one-pole coefficient: exp(-2π fc/sr)
        let c = (-(core::f64::consts::TAU * fc / s.sr)).exp();
        s.lp += (y - s.lp) * (1.0 - c);
        y = s.lp;
    }

    let o = (input as f64) * (1.0 - mix) + y * mix * out;
    if !o.is_finite() {
        return 0.0;
    }
    o.clamp(-4.0, 4.0) as f32
}

static PARAMS: [EffectParamV1; NPARAMS] = [
    EffectParamV1 { label: c"bits".as_ptr(), min: 1.0, max: 16.0, default: 4.0 },
    EffectParamV1 { label: c"downsample ms".as_ptr(), min: 0.0, max: 40.0, default: 0.0 },
    EffectParamV1 { label: c"smooth".as_ptr(), min: 0.0, max: 1.0, default: 0.15 },
    EffectParamV1 { label: c"mix".as_ptr(), min: 0.0, max: 1.0, default: 1.0 },
    EffectParamV1 { label: c"drive".as_ptr(), min: 1.0, max: 4.0, default: 1.6 },
    EffectParamV1 { label: c"out".as_ptr(), min: 0.0, max: 2.0, default: 0.9 },
];

pub static DESC: EffectInfoV1 = EffectInfoV1 {
    abi: SLOOPER_EFFECT_ABI,
    name: c"Crusher".as_ptr(),
    author: c"slooper".as_ptr(),
    description: c"Bit depth + downsample destruction: lo-fi quantize, sample & hold fizz, optional smoothing and drive.".as_ptr(),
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
    ParamMetaV1 { unit: 0, flags: 0, step: 1.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_MS, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_TIMES, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_TIMES, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
];

pub static DESC4: EffectInfoV4 = EffectInfoV4 {
    abi: SLOOPER_EFFECT_ABI_V4,
    name: c"Crusher".as_ptr(),
    author: c"slooper".as_ptr(),
    description: c"Bit depth + downsample destruction: lo-fi quantize, sample & hold fizz, optional smoothing and drive.".as_ptr(),
    n_params: NPARAMS as u32,
    params: PARAMS.as_ptr(),
    create,
    destroy,
    process,
    process_sc: None,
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

// Capture 80 ms of signed, paired samples on the audio clock. Unlike the
// shared peak history, this must preserve polarity and the shape of holds.
const WINDOW_MS: f64 = 80.0;
const POINTS: usize = 320;

struct ScopeWindow {
    stamp: AtomicU64,
    session: AtomicU64,
    pairs: [AtomicU64; POINTS],
}

impl ScopeWindow {
    const fn new() -> Self {
        Self { stamp: AtomicU64::new(0), session: AtomicU64::new(0), pairs: [const { AtomicU64::new(0) }; POINTS] }
    }
}

struct Scope {
    // Odd = open. Every transition changes the session, even without audio.
    session: AtomicU64,
    head: AtomicU64,
    windows: [ScopeWindow; 2],
}

impl Scope {
    fn new() -> Self {
        Self { session: AtomicU64::new(0), head: AtomicU64::new(0), windows: [const { ScopeWindow::new() }; 2] }
    }

    fn set_open(&self, open: bool) {
        let session = self.session.load(Relaxed);
        if (session & 1 != 0) != open {
            self.session.store(session.wrapping_add(1), Relaxed);
        }
    }

    fn slot(&self, stamp: u64) -> &ScopeWindow { &self.windows[(stamp & 1) as usize] }

    fn snapshot(&self, session: u64) -> Option<[[f32; 2]; POINTS]> {
        let stamp = self.head.load(Acquire);
        let slot = self.slot(stamp);
        if stamp == 0 || slot.stamp.load(Acquire) != stamp || slot.session.load(Relaxed) != session {
            return None;
        }
        let pairs = slot.pairs.each_ref().map(|pair| {
            let bits = pair.load(Relaxed);
            [f32::from_bits(bits as u32), f32::from_bits((bits >> 32) as u32)]
        });
        // As with level_history buckets, seeing any replacement data makes
        // the invalidating store visible on this second stamp load.
        fence(Acquire);
        (slot.stamp.load(Relaxed) == stamp).then_some(pairs)
    }
}

// Only the audio thread accesses this state. Each capture writes directly
// into the inactive slot, not a second copy at the end of the block.
struct Capture {
    session: u64,
    window_samples: u32,
    phase: u32,
    pos: usize,
}

impl Capture {
    fn new(sr: f64) -> Self {
        let sr = if sr.is_finite() { sr } else { 48_000.0 };
        let window_samples = (sr * (WINDOW_MS / 1000.0)).round() as u32;
        Self { session: 0, window_samples: window_samples.clamp(POINTS as u32, u32::MAX - POINTS as u32), phase: 0, pos: 0 }
    }

    #[inline]
    fn record(&mut self, scope: &Scope, input: f32, output: f32) {
        let session = scope.session.load(Relaxed);
        if session & 1 == 0 { return; }
        if session != self.session {
            self.session = session;
            self.phase = 0;
            self.pos = 0;
        }
        // Pick uniformly spaced real sample pairs, not averaged buckets:
        // averaging rounds off the very staircase this view is for.
        self.phase += POINTS as u32;
        if self.phase < self.window_samples { return; }
        self.phase -= self.window_samples;
        let stamp = scope.head.load(Relaxed).wrapping_add(1);
        let slot = scope.slot(stamp);
        if self.pos == 0 {
            slot.stamp.store(0, Relaxed);
            fence(Release);
            slot.session.store(session, Relaxed);
        }
        let x = if input.is_finite() { input } else { 0.0 };
        let bits = u64::from(x.to_bits()) | (u64::from(output.to_bits()) << 32);
        slot.pairs[self.pos].store(bits, Relaxed);
        self.pos += 1;
        if self.pos == POINTS {
            if scope.session.load(Relaxed) == session {
                slot.stamp.store(stamp, Release);
                scope.head.store(stamp, Release);
            }
            self.pos = 0;
        }
    }
}

#[derive(Default)]
struct ScopeGui {
    scope: *const Scope,
    session: u64,
    last: Option<[[f32; 2]; POINTS]>,
}

extern "C" fn viz_create(_sr: f64) -> *mut c_void {
    Box::into_raw(Box::new(ScopeGui::default())).cast()
}

extern "C" fn viz_destroy(gui: *mut c_void) {
    let gui = unsafe { Box::from_raw(gui.cast::<ScopeGui>()) };
    // The bridge retains the audio instance through GUI destruction.
    if let Some(scope) = unsafe { gui.scope.as_ref() } { scope.set_open(false); }
}

fn caption(api: &GuiApiV1, x: f32, y: f32, align: u32, [r, g, b, a]: Rgba, text: &CStr) {
    (api.text)(api.ctx, x, y, 12.0, align, r, g, b, a, text.as_ptr());
}

extern "C" fn viz_draw(gui: *mut c_void, state: *mut c_void, frame: *const GuiFrameV1, api: *const GuiApiV1) {
    if state.is_null() { return; }
    let (gui, scope, frame) = unsafe { (&mut *gui.cast::<ScopeGui>(), &(*state.cast::<Crusher>()).scope, &*frame) };
    gui.scope = scope;
    scope.set_open(true);
    if frame.width < 190.0 { return; }
    let api = unsafe { &*api };
    let session = scope.session.load(Relaxed);
    if gui.session != session {
        gui.last = None;
        gui.session = session;
    }
    // If a snapshot races slot reuse, keep only the last good frame from
    // this editor session. A GUI-only repaint cannot move either trace.
    if let Some(pairs) = scope.snapshot(session) { gui.last = Some(pairs); }

    let [left, top, right, bottom] = [34.0, 36.0, frame.width - 13.0, frame.height - 23.0];
    let peak = gui.last.iter().flatten().flatten().fold(0.0_f32, |m, x| m.max(x.abs()));
    let (limit, hi, lo) = if peak <= 1.0 { (1.0, c"+1", c"-1") }
        else if peak <= 2.0 { (2.0, c"+2", c"-2") }
        else { (4.0, c"+4", c"-4") };
    // Reuse the history plot's unit-independent grid geometry and colors,
    // with a linear signed axis instead of converting samples to dBFS.
    let Some(grid) = DbPlot::new([left, top, right - left, bottom - top], [-limit, limit]) else { return; };
    grid.draw_grid(api, [4, 2], GRID);
    caption(api, 10.0, 14.0, 0, INPUT, c"Input");
    caption(api, 22.0 + (api.text_width)(api.ctx, 12.0, c"Input".as_ptr()), 14.0, 0, OUTPUT, c"Output");
    caption(api, right, 14.0, 2, AXIS, c"Amplitude");
    for (y, text) in [(top, hi), ((top + bottom) * 0.5, c"0"), (bottom, lo)] {
        caption(api, left - 7.0, y, 2, AXIS, text);
    }
    caption(api, left, bottom + 12.0, 0, AXIS, c"80 ms ago");
    caption(api, right, bottom + 12.0, 2, AXIS, c"Now");

    if let Some(pairs) = &gui.last {
        let mut xy = [0.0; POINTS * 2];
        // The wider input trace remains visible when the output coincides
        // with it (e.g. at zero mix), without changing either axis.
        for (channel, (width, [r, g, b, a])) in [(3.6, INPUT), (1.6, OUTPUT)].into_iter().enumerate() {
            for (i, pair) in pairs.iter().enumerate() {
                xy[i * 2] = left + (right - left) * ((i + 1) as f32 / POINTS as f32);
                let sample = (pair[channel] / limit).clamp(-1.0, 1.0);
                xy[i * 2 + 1] = top + (bottom - top) * (1.0 - sample) * 0.5;
            }
            (api.polyline)(api.ctx, xy.as_ptr(), POINTS as u32, 0, width, r, g, b, a);
        }
    }
}

static VIZ: EffectGuiV1 = EffectGuiV1 {
    abi: SLOOPER_EFFECT_GUI_ABI,
    want_width: 454.0,
    want_height: 151.0,
    create: viz_create, draw: viz_draw, destroy: viz_destroy,
};

#[no_mangle]
pub extern "C" fn slooper_effect_viz() -> *const EffectGuiV1 { &VIZ }
