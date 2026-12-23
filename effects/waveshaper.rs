// ============================================================ slooper ==
// waveshaper.rs — draw-your-own distortion curve (draggable curve),
// doubling as a generic transfer-function box.
//
// The curve is NINE control points (params 0..8, y in -1..1, x fixed on a
// grid) plus two fixed corner knots at (-1,-1) and (1,1). process() runs a
// piecewise-linear lookup over those eleven knots — cheap enough to do per
// sample with zero allocation. The scripted GUI lets you DRAG the nine
// points; presets snap the whole curve in one click.
include!("effect_api.rs");

const NKK: usize = 11; // nine interior knots + two corners
const NPARAMS: usize = 13;
const P_SH0: usize = 0; // P_SH0..P_SH0+8 = nine curve points, -1..1
const P_DRIVE: usize = 9; // 1..16 pre gain
const P_MIX: usize = 10; //  0..1
const P_OUT: usize = 11; //  0..1.5 post trim
const P_DC: usize = 12; //  0/1   remove DC from the output

use core::sync::atomic::{AtomicU64, Ordering::{Acquire, Relaxed, Release}};
use level_history::{palette, Rgba};

// A latest-value tap, not a history: preserve the polarity of the largest
// input in each 20 ms window, alongside its *same-sample* native output.
// Only the editor thread changes session (odd = open), and only the audio
// thread writes samples. A close racing a callback can finish a write for
// the old session; a reopened editor must ignore it.
#[derive(Default)]
struct SignalTap {
    session: AtomicU64,
    published_session: AtomicU64,
    samples: AtomicU64,
}

impl SignalTap {
    fn set_open(&self, open: bool) {
        let session = self.session.load(Relaxed);
        if (session & 1 != 0) != open {
            self.session.store(session.wrapping_add(1), Relaxed);
        }
    }

    fn latest(&self) -> Option<(f32, f32)> {
        let session = self.session.load(Relaxed);
        if session & 1 == 0 || self.published_session.load(Acquire) != session {
            return None;
        }
        // Acquire sees the first pair in this session or a later whole pair.
        // This reader also owns open/close, so no future session can publish
        // until we return. Both samples travel in one atomic word.
        let pair = self.samples.load(Relaxed);
        Some((f32::from_bits(pair as u32), f32::from_bits((pair >> 32) as u32)))
    }
}

struct Capture {
    window: u32,
    remaining: u32,
    session: u64,
    input: f32,
    output: f32,
}

impl Capture {
    fn new(sr: f64) -> Self {
        let sr = if sr.is_finite() && sr > 0.0 { sr } else { 48_000.0 };
        let window = ((sr * (f64::from(level_history::BUCKET_MS) / 1000.0)).round() as u32).max(1);
        Self { window, remaining: window, session: 0, input: 0.0, output: 0.0 }
    }

    #[inline]
    fn record(&mut self, tap: &SignalTap, input: f32, output: f32) {
        let session = tap.session.load(Relaxed);
        if session & 1 == 0 { return }
        if self.session != session {
            self.session = session;
            self.remaining = self.window;
        }
        if self.remaining == self.window || input.abs() > self.input.abs() {
            self.input = input;
            self.output = output;
        }
        self.remaining -= 1;
        if self.remaining == 0 {
            if tap.session.load(Relaxed) == session {
                let pair = u64::from(self.input.to_bits()) | (u64::from(self.output.to_bits()) << 32);
                tap.samples.store(pair, Relaxed);
                tap.published_session.store(session, Release);
            }
            self.remaining = self.window;
        }
    }
}

struct St {
    sr: f64,
    // DC remover (one-pole HP ~24 Hz) on the output.
    dc_x: f64,
    dc_y: f64,
    capture: Capture,
    signal: SignalTap,
}

extern "C" fn create(sample_rate: f64) -> *mut core::ffi::c_void {
    let sr = if sample_rate <= 0.0 { 48000.0 } else { sample_rate };
    Box::into_raw(Box::new(St {
        sr, dc_x: 0.0, dc_y: 0.0, capture: Capture::new(sr), signal: SignalTap::default(),
    })) as *mut core::ffi::c_void
}

extern "C" fn destroy(state: *mut core::ffi::c_void) {
    if !state.is_null() {
        drop(unsafe { Box::from_raw(state as *mut St) });
    }
}

/// Knot y-values (params 0..8) expanded with the two corner knots.
/// Knot x positions are fixed: corners at +/-1, interior every 0.2.
#[inline]
fn shape(params: *const f32, x: f64) -> f64 {
    let mut ys = [0.0f64; NKK];
    ys[0] = -1.0;
    for i in 0..9 {
        ys[1 + i] = unsafe { *params.add(P_SH0 + i) } as f64;
    }
    ys[NKK - 1] = 1.0;
    // segment by fixed grid: seg = floor((x+1)/0.2), clamped 0..9
    let u = ((x + 1.0) * 5.0).clamp(0.0, 9.999999);
    let seg = u as usize; // 0..9
    let f = u - seg as f64;
    ys[seg] + (ys[seg + 1] - ys[seg]) * f
}

#[inline]
fn drive_gain(drive: f64) -> f64 {
    if drive <= 1.0 { 1.0 } else { drive }
}

extern "C" fn process(state: *mut core::ffi::c_void, input: f32, params: *const f32) -> f32 {
    if state.is_null() {
        return input;
    }
    // The editor borrows `signal` concurrently. Never borrow all of St
    // mutably; only the sample callback owns the DC state and capture cursor.
    let s = state.cast::<St>();
    let (sr, dc_x, dc_y, capture, signal) = unsafe {
        ((*s).sr, &mut (*s).dc_x, &mut (*s).dc_y, &mut (*s).capture, &(*s).signal)
    };
    let drive = unsafe { *params.add(P_DRIVE) } as f64;
    let mix = unsafe { *params.add(P_MIX) } as f64;
    let out = unsafe { *params.add(P_OUT) } as f64;
    let dc = unsafe { *params.add(P_DC) } as f64;

    let x = input as f64;
    if !x.is_finite() {
        *dc_x = 0.0;
        *dc_y = 0.0;
        capture.record(signal, 0.0, 0.0);
        return 0.0;
    }

    // Drive into normalized curve space; mix back at a compensating trim
    // so heavy drive does not slam the output.
    let g = drive_gain(drive);
    let y = shape(params, (x * g).clamp(-1.0, 1.0));
    let mut o = (x * (1.0 - mix) + y * mix) * out * g.sqrt().recip().min(1.0);

    // DC removal: one-pole ~24 Hz highpass ON THE OUTPUT (asymmetric
    // curves bias DC; this drains it). States follow the output signal.
    if dc > 0.5 {
        let a = (core::f64::consts::TAU * 24.0 / sr).min(1.0);
        let hp = a * *dc_y + (o - *dc_x);
        *dc_x = o;
        *dc_y = hp;
        o = hp;
    } else {
        *dc_x = 0.0;
        *dc_y = 0.0;
    }

    let output = if o.is_finite() { o.clamp(-4.0, 4.0) as f32 } else { 0.0 };
    capture.record(signal, input, output);
    output
}

static PARAMS: [EffectParamV1; NPARAMS] = [
    EffectParamV1 { label: c"curve p1".as_ptr(), min: -1.0, max: 1.0, default: -0.8 },
    EffectParamV1 { label: c"curve p2".as_ptr(), min: -1.0, max: 1.0, default: -0.6 },
    EffectParamV1 { label: c"curve p3".as_ptr(), min: -1.0, max: 1.0, default: -0.4 },
    EffectParamV1 { label: c"curve p4".as_ptr(), min: -1.0, max: 1.0, default: -0.2 },
    EffectParamV1 { label: c"curve p5".as_ptr(), min: -1.0, max: 1.0, default: 0.0 },
    EffectParamV1 { label: c"curve p6".as_ptr(), min: -1.0, max: 1.0, default: 0.2 },
    EffectParamV1 { label: c"curve p7".as_ptr(), min: -1.0, max: 1.0, default: 0.4 },
    EffectParamV1 { label: c"curve p8".as_ptr(), min: -1.0, max: 1.0, default: 0.6 },
    EffectParamV1 { label: c"curve p9".as_ptr(), min: -1.0, max: 1.0, default: 0.8 },
    EffectParamV1 { label: c"drive".as_ptr(), min: 1.0, max: 16.0, default: 4.0 },
    EffectParamV1 { label: c"mix".as_ptr(), min: 0.0, max: 1.0, default: 1.0 },
    EffectParamV1 { label: c"out".as_ptr(), min: 0.0, max: 1.5, default: 0.5 },
    EffectParamV1 { label: c"dc remove".as_ptr(), min: 0.0, max: 1.0, default: 1.0 },
];

// ---------------------------------------------------------------------------
// Custom child GUI: curve canvas with nine draggable handles + knobs.
// ---------------------------------------------------------------------------
struct Gs {
    sel: i32, // interior knot index 0..8 while dragging, -1 idle
    signal: *const SignalTap, // valid until gui_destroy; the host holds the instance
}

extern "C" fn gui_create(_sample_rate: f64) -> *mut core::ffi::c_void {
    Box::into_raw(Box::new(Gs { sel: -1, signal: core::ptr::null() })) as *mut core::ffi::c_void
}

extern "C" fn gui_destroy(gs: *mut core::ffi::c_void) {
    if !gs.is_null() {
        let gs = unsafe { Box::from_raw(gs.cast::<Gs>()) };
        if let Some(signal) = unsafe { gs.signal.as_ref() } { signal.set_open(false); }
    }
}

// Presets: nine interior knot heights (x fixed -0.8..0.8 step 0.2).
static PRESETS: [(&str, [f32; 9]); 6] = [
    ("Linear", [-0.8, -0.6, -0.4, -0.2, 0.0, 0.2, 0.4, 0.6, 0.8]),
    ("Tube", [-0.74, -0.52, -0.3, -0.12, 0.0, 0.12, 0.3, 0.52, 0.74]),
    ("Fuzz", [-0.99, -0.99, -0.99, -0.1, 0.0, 0.1, 0.99, 0.99, 0.99]),
    ("Hard", [-1.0, -1.0, -0.05, -0.05, 0.0, 0.05, 0.05, 1.0, 1.0]),
    ("3-Step", [-1.0, -1.0, -1.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0]),
    ("Fold", [-0.6, -0.2, 0.9, 0.2, -0.6, 0.2, 0.9, 0.2, 0.6]),
];

extern "C" fn gui_draw(
    gs: *mut core::ffi::c_void,
    state: *mut core::ffi::c_void,
    frame: *const GuiFrameV1,
    api: *const GuiApiV1,
) {
    if gs.is_null() || frame.is_null() || api.is_null() {
        return;
    }
    let gs = unsafe { &mut *(gs as *mut Gs) };
    let signal = if state.is_null() { core::ptr::null() } else {
        // `addr_of!` does not create a reference covering the audio fields.
        unsafe { core::ptr::addr_of!((*state.cast::<St>()).signal) }
    };
    if signal != gs.signal {
        if let Some(old) = unsafe { gs.signal.as_ref() } { old.set_open(false); }
        if let Some(new) = unsafe { signal.as_ref() } { new.set_open(true); }
        gs.signal = signal;
    }
    let fr = unsafe { &*frame };
    let api = unsafe { &*api };
    let c = api.ctx;
    let gp = |k: u32| (api.get_param)(c, k);
    let sp = |k: u32, v: f32| (api.set_param)(c, k, v);

    let w = fr.width;
    let h = fr.height;
    let strip = 118.0f32;
    let pad = 26.0f32;
    let plot_w = (w - pad * 2.0).max(40.0);
    let plot_h = (h - strip - pad).max(60.0);
    let mid_y = pad * 0.5 + plot_h * 0.5;
    let px = |x: f32| pad + (x + 1.0) * 0.5 * plot_w;
    let py = |y: f32| mid_y - y * plot_h * 0.5;
    let iy = |p: f32| ((mid_y - p) / (plot_h * 0.5)).clamp(-1.0, 1.0);

    {
        // canvas + grid
        (api.rect_filled)(c, 8.0, 8.0, w - 16.0, h - 16.0, 0.09, 0.10, 0.13, 1.0);
        for gi in 0..=8 {
            let gx = pad + gi as f32 / 8.0 * plot_w;
            (api.line)(c, gx, mid_y - plot_h * 0.5, gx, mid_y + plot_h * 0.5, 1.0, 0.22, 0.24, 0.30, 0.6);
        }
        for gi in 0..=8 {
            let gy = mid_y - plot_h * 0.5 + gi as f32 / 8.0 * plot_h;
            (api.line)(c, pad, gy, pad + plot_w, gy, 1.0, 0.22, 0.24, 0.30, 0.6);
        }
        (api.line)(c, pad, mid_y, pad + plot_w, mid_y, 1.4, 0.45, 0.5, 0.6, 0.9);

        // Draw the exact piecewise-linear segments. Sampling across a sharp
        // knot can cut its corner and leave the live marker off the curve.
        let mut pts = [0.0; NKK * 2];
        for (i, xy) in pts.chunks_exact_mut(2).enumerate() {
            xy[0] = px(-1.0 + i as f32 * 0.2);
            xy[1] = py(knot_y(gp, i));
        }
        (api.polyline)(c, pts.as_ptr(), NKK as u32, 0, 2.0, 0.35, 0.85, 1.0, 0.95);

        // handles
        for i in 0..9 {
            let x = -0.8 + i as f32 * 0.2;
            let y = gp(i as u32);
            let (r, gg, b) = if gs.sel as usize == i { (1.0, 0.85, 0.4) } else { (0.35, 0.85, 1.0) };
            (api.rect_filled)(c, px(x) - 5.0, py(y) - 5.0, 10.0, 10.0, r, gg, b, 1.0);
        }

        // drag interaction: press near a handle grabs it; drag moves y only.
        if fr.mouse_pressed == 1 {
            let mut best = -1i32;
            let mut bd = 14.0f32;
            for i in 0..9 {
                let x = -0.8 + i as f32 * 0.2;
                let y = gp(i as u32);
                let d = ((fr.mouse_x - px(x)).powi(2) + (fr.mouse_y - py(y)).powi(2)).sqrt();
                if d < bd {
                    bd = d;
                    best = i as i32;
                }
            }
            gs.sel = best;
        }
        if gs.sel >= 0 {
            if fr.mouse_down == 1 {
                sp(gs.sel as u32, iy(fr.mouse_y));
            } else if fr.mouse_released == 1 {
                gs.sel = -1;
            }
        }

        // knob row + dc switch
        let ky = h - strip + 14.0;
        let mut v = gp(P_DRIVE as u32);
        let s = std::ffi::CString::new(format!("drive {v:.1}")).unwrap();
        if (api.knob)(c, 20.0, ky, 44.0, s.as_ptr(), &mut v, 1.0, 16.0, 0.0) != 0 {
            sp(P_DRIVE as u32, v);
        }
        let mut v = gp(P_MIX as u32);
        let s = std::ffi::CString::new(format!("mix {:.0}%", v * 100.0)).unwrap();
        if (api.knob)(c, 96.0, ky, 44.0, s.as_ptr(), &mut v, 0.0, 1.0, 1.0) != 0 {
            sp(P_MIX as u32, v);
        }
        let mut v = gp(P_OUT as u32);
        let s = std::ffi::CString::new(format!("out {:.2}", v)).unwrap();
        if (api.knob)(c, 172.0, ky, 44.0, s.as_ptr(), &mut v, 0.0, 1.5, 1.0) != 0 {
            sp(P_OUT as u32, v);
        }
        let mut on = gp(P_DC as u32);
        let s = std::ffi::CString::new("dc-removal").unwrap();
        if (api.checkbox)(c, 250.0, ky + 12.0, s.as_ptr(), &mut on) != 0 {
            sp(P_DC as u32, on);
        }

        // preset buttons
        let py0 = h - 34.0;
        for (pi, (name, vals)) in PRESETS.iter().enumerate() {
            let s = std::ffi::CString::new(*name).unwrap();
            if (api.button)(c, 20.0 + pi as f32 * 86.0, py0, 82.0, s.as_ptr()) != 0 {
                for (k, v) in vals.iter().enumerate() {
                    sp(k as u32, *v);
                }
            }
        }
        // Paint only: these markers don't participate in hit testing. The
        // diamond uses the current Drive and curve, while the square stays a
        // measurement until another audio window completes. Both axes clip
        // to the existing normalized canvas (including output above unity).
        let [ir, ig, ib, ia] = INPUT_INK;
        let [or, og, ob, oa] = OUTPUT_INK;
        if let Some((input, output)) = unsafe { gs.signal.as_ref() }.and_then(SignalTap::latest) {
            let raw_drive = gp(P_DRIVE as u32);
            if raw_drive.is_finite() {
                let x = (f64::from(input) * drive_gain(f64::from(raw_drive))).clamp(-1.0, 1.0);
                let params: [f32; 9] = core::array::from_fn(|i| gp(i as u32));
                let cx = px(x as f32);
                diamond(api, cx, py(shape(params.as_ptr(), x) as f32), 10.0);
                let oy = py(output.clamp(-1.0, 1.0));
                (api.rect_stroke)(c, cx - 4.0, oy - 4.0, 8.0, 8.0, 2.0, or, og, ob, oa);
            }
        }
        let y = mid_y + plot_h * 0.5 + 13.5;
        let text = c"Input peak on curve";
        diamond(api, pad + 5.0, y, 4.0);
        (api.text)(c, pad + 16.0, y, 11.0, 0, ir, ig, ib, ia, text.as_ptr());
        let right = pad + 32.0 + (api.text_width)(c, 11.0, text.as_ptr());
        (api.rect_stroke)(c, right, y - 4.0, 8.0, 8.0, 2.0, or, og, ob, oa);
        (api.text)(c, right + 14.0, y, 11.0, 0, or, og, ob, oa,
            c"Output at input peak (after mix, trim, DC)".as_ptr());
    }
}

// Against the actual legacy Wave Shaper canvas / stock dark / stock light
// panels: input 5.10 / 5.00 / 3.24; output 5.40 / 5.30 / 3.06 (WCAG).
const INPUT_INK: Rgba = palette::INPUT;
const OUTPUT_INK: Rgba = palette::OUTPUT;

fn diamond(api: &GuiApiV1, x: f32, y: f32, radius: f32) {
    let [r, g, b, a] = INPUT_INK;
    let xy = [x, y - radius, x + radius, y, x, y + radius, x - radius, y];
    (api.polyline)(api.ctx, xy.as_ptr(), 4, 1, 2.0, r, g, b, a);
}

/// Knot y at expanded index 0..10 (corner knots fixed at -1/+1).
#[inline]
fn knot_y(gp: impl Fn(u32) -> f32, k: usize) -> f32 {
    match k {
        0 => -1.0,
        10 => 1.0,
        _ => gp((k - 1) as u32),
    }
}

pub static GUI: EffectGuiV1 = EffectGuiV1 {
    abi: SLOOPER_EFFECT_GUI_ABI,
    want_width: 620.0,
    want_height: 380.0,
    create: gui_create,
    draw: gui_draw,
    destroy: gui_destroy,
};

pub static DESC: EffectInfoV1 = EffectInfoV1 {
    abi: SLOOPER_EFFECT_ABI,
    name: c"Wave Shaper".as_ptr(),
    author: c"slooper".as_ptr(),
    description: c"Draw your own distortion curve: nine draggable points + drive/mix/out. Tube, fuzz, hard-clip, step and fold presets included.".as_ptr(),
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
// Labels for the `dc remove` toggle (ABI v4 meta): process gates at
// > 0.5, so the two equally-spaced picker slots {0, 1} are exact.
struct Labels<const N: usize>([*const core::ffi::c_char; N]);
unsafe impl<const N: usize> Sync for Labels<N> {}
static DC_LABELS: Labels<2> = Labels([c"off".as_ptr(), c"on".as_ptr()]);

static META: [ParamMetaV1; NPARAMS] = [
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_TIMES, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_TIMES, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: DC_LABELS.0.as_ptr(), n_labels: 2 },
];

pub static DESC4: EffectInfoV4 = EffectInfoV4 {
    abi: SLOOPER_EFFECT_ABI_V4,
    name: c"Wave Shaper".as_ptr(),
    author: c"slooper".as_ptr(),
    description: c"Draw your own distortion curve: nine draggable points + drive/mix/out. Tube, fuzz, hard-clip, step and fold presets included.".as_ptr(),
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
pub extern "C" fn slooper_effect_gui() -> *const EffectGuiV1 {
    &GUI
}

#[no_mangle]
pub extern "C" fn slooper_effect_info_v4() -> *const EffectInfoV4 {
    &DESC4
}
