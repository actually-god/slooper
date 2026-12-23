// ============================================================ slooper ==
// overdrive.rs — the drive family: analog-ish overdrive, clipper, folder.
// The overdrive / clipper / folder family in one shape-able stage.
//
// Signal: DC-block -> pre gain -> curve (4 characters) -> tone (tilt LP/HP)
// -> presence (harmonic exciter) -> mix -> output trim. All one-pole, all
// allocation-free, NaN-safe.
include!("effect_api.rs");

const NPARAMS: usize = 6;
const P_DRIVE: usize = 0; //   0..1   pre gain 1..24x
const P_CURVE: usize = 1; //   0..3   0 soft sat, 1 hard clip, 2 fold, 3 silky
const P_TONE: usize = 2; //    0..1   <=0.5 darker (LP), >=0.5 brighter (HP)
const P_PRES: usize = 3; //    0..1   presence (high-harmonic exciter)
const P_MIX: usize = 4; //     0..1   dry/wet
const P_OUT: usize = 5; //     0..2   output trim

use core::ffi::{c_void, CStr};
use level_history::{DbPlot, History, PeakCapture, Peaks, Rgba};
use level_history::palette::{AXIS, GRID, INPUT, OUTPUT};

struct Overdrive {
    dsp: St,
    capture: PeakCapture,
    history: History,
}

struct St {
    sr: f64,
    // DC blocker (one-pole HP under the shaper, keeps clipping symmetric).
    dc_x: f64,
    dc_y: f64,
    // tone state
    lp1: f64,
    // presence band
    lp3: f64,
    // cached one-pole coefficients (rebuilt only when controls move)
    tone_cache: f64,
    ct: f64,
    cp: f64,
    // v502: the ~35 Hz DC-block pole depends only on the sample rate —
    // computed once here instead of one exp() per sample.
    c_dc: f64,
}

/// One-pole lowpass coefficient for a TRUE cutoff frequency (exp(-2πfc/sr)):
/// the shared `dsp::one_pole_hz` law (v502: the local copy's clamp(-30, 0)
/// was inert — every call site keeps fc/sr <= 0.45, exponent >= -2.83).
fn one_c(fc: f64, sr: f64) -> f64 {
    dsp::one_pole_hz(fc, sr)
}

extern "C" fn create(sample_rate: f64) -> *mut c_void {
    let sr = if sample_rate <= 0.0 { 48000.0 } else { sample_rate };
    Box::into_raw(Box::new(Overdrive {
        dsp: St {
            sr,
            dc_x: 0.0,
            dc_y: 0.0,
            lp1: 0.0,
            lp3: 0.0,
            tone_cache: -1.0,
            ct: 0.5,
            cp: 0.0,
            c_dc: one_c(35.0, sr),
        },
        capture: PeakCapture::new(sr),
        history: History::new(),
    })).cast()
}

extern "C" fn destroy(state: *mut c_void) {
    if !state.is_null() {
        drop(unsafe { Box::from_raw(state.cast::<Overdrive>()) });
    }
}

/// The four curve characters, x normalized-ish in ±(1+drive).
#[inline]
fn curve(curve: i32, x: f64) -> f64 {
    match curve {
        // soft analog saturation: tanh keeps fundamentals, rounds peaks.
        0 => x.tanh(),
        // hard clipper with a 0.9 knee so edges stay sane.
        1 => {
            if x > 0.9 {
                0.9 + (x - 0.9).tanh() * 0.1
            } else if x < -0.9 {
                -0.9 + (x + 0.9).tanh() * 0.1
            } else {
                x
            }
        }
        // wavefolder: peaks reflect back through zero, metallic nulls.
        2 => {
            let mut y = x;
            let mut i = 0;
            while (y > 1.0 || y < -1.0) && i < 8 {
                y = if y > 0.0 { y - 2.0 } else { y + 2.0 };
                y = -y;
                i += 1;
            }
            y
        }
        // silky soft-clip: x/(1+|x|) — no nulls, pure compression.
        _ => x / (1.0 + x.abs()),
    }
}

#[inline]
fn shape(x: f64, drive: f64, character: i32) -> f64 {
    // Unity at drive=0 for small x in the default tanh curve; 24x at 1.
    let g = 1.0 + drive * drive * 23.0;
    curve(character, x * g) / g.ln().mul_add(0.45, 1.0)
}

#[inline]
fn mix_and_trim(dry: f64, wet: f64, mix: f64, out: f64) -> f32 {
    let o = dry * (1.0 - mix) + wet * mix;
    let o = (o * out).clamp(-4.0, 4.0);
    if o.is_finite() { o as f32 } else { 0.0 }
}

extern "C" fn process(state: *mut c_void, input: f32, params: *const f32) -> f32 {
    if state.is_null() {
        return input;
    }
    let state = state.cast::<Overdrive>();
    // Draw can borrow History concurrently; only the other fields are mutable here.
    let (dsp, capture, history) = unsafe {
        (&mut (*state).dsp, &mut (*state).capture, &(*state).history)
    };
    let output = run(dsp, input, params);
    capture.record(history, || Peaks { input, output, ..Peaks::default() });
    output
}

#[inline]
fn run(s: &mut St, input: f32, params: *const f32) -> f32 {
    let drive = unsafe { *params.add(P_DRIVE) } as f64;
    let cur = (unsafe { *params.add(P_CURVE) } as f64).round() as i32;
    let tone = unsafe { *params.add(P_TONE) } as f64;
    let pres = unsafe { *params.add(P_PRES) } as f64;
    let mix = unsafe { *params.add(P_MIX) } as f64;
    let out = unsafe { *params.add(P_OUT) } as f64;

    let mut x = input as f64;
    if !x.is_finite() {
        s.dc_x = 0.0;
        s.dc_y = 0.0;
        s.lp1 = 0.0;
        s.lp3 = 0.0;
        return 0.0;
    }

    // DC block (~35 Hz) before the shaper so asymmetry cannot walk.
    let a = s.c_dc;
    let y = a * s.dc_y + (x - s.dc_x);
    s.dc_x = x;
    s.dc_y = y;
    x = y;

    // ---- shaper -------------------------------------------------------
    let mut y = shape(x, drive, cur);

    // ---- tone tilt ------------------------------------------------------
    // tone <= .5: blend the signal toward a 12 dB/oct LOWPASS (dark,
    // Blood-Overdrive "tone"); tone >= .5: blend toward the HIGHPASS
    // (thin/bright). 0.5 is pure straight-through.
    if (tone - s.tone_cache).abs() > 1e-6 {
        s.tone_cache = tone;
        let fc_t = if tone <= 0.5 {
            250.0 + (tone * 2.0) * 15750.0
        } else {
            120.0 + ((tone - 0.5) * 2.0) * 3900.0
        };
        s.ct = one_c(fc_t.min(0.45 * s.sr), s.sr);
    }
    let lp = {
        s.lp1 += (y - s.lp1) * (1.0 - s.ct);
        s.lp1
    };
    y = if tone <= 0.5 {
        lp + (y - lp) * (tone * 2.0)
    } else {
        let hp = y - lp;
        let b = (tone - 0.5) * 2.0;
        y * (1.0 - b) + hp * b
    };

    // ---- presence (harmonic exciter around the SHAPED signal) ----------
    if pres > 0.001 {
        if s.cp <= 0.0 {
            s.cp = one_c(3500.0, s.sr);
        }
        s.lp3 += (y - s.lp3) * (1.0 - s.cp);
        let hi = y - s.lp3;
        y += hi * pres * 1.6;
    }

    // ---- mix + trim ------------------------------------------------------
    mix_and_trim(x, y, mix, out)
}

static PARAMS: [EffectParamV1; NPARAMS] = [
    EffectParamV1 { label: c"drive".as_ptr(), min: 0.0, max: 1.0, default: 0.45 },
    EffectParamV1 { label: c"curve".as_ptr(), min: 0.0, max: 3.0, default: 0.0 },
    EffectParamV1 { label: c"tone".as_ptr(), min: 0.0, max: 1.0, default: 0.55 },
    EffectParamV1 { label: c"presence".as_ptr(), min: 0.0, max: 1.0, default: 0.0 },
    EffectParamV1 { label: c"mix".as_ptr(), min: 0.0, max: 1.0, default: 1.0 },
    EffectParamV1 { label: c"out".as_ptr(), min: 0.0, max: 2.0, default: 0.8 },
];

// ---- ABI v4 (tier 6): mono graceful prefix + param metadata --------------
// Drive is per-mid by nature (stereo pair buys nothing for the waveshaper),
// so process_sc/process_st are the documented graceful fallbacks and
// `set_sync` stays null — the v4 upgrade here is the metadata: the curve
// param renders as a picker in the auto window.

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

static CURVE_LABELS: Labels<4> = Labels([
    c"soft sat".as_ptr(),
    c"hard clip".as_ptr(),
    c"fold".as_ptr(),
    c"silky".as_ptr(),
]);

static META: [ParamMetaV1; NPARAMS] = [
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: CURVE_LABELS.0.as_ptr(), n_labels: 4 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
];

static DESC_TXT: &core::ffi::CStr =
    c"Analog-style drive family: soft saturation, hard clipper, wavefolder and silky soft-clip in one stage. Tone tilts dark/bright, presence adds high harmonics.";

pub static DESC: EffectInfoV1 = EffectInfoV1 {
    abi: SLOOPER_EFFECT_ABI,
    name: c"Overdrive".as_ptr(),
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
    name: c"Overdrive".as_ptr(),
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

// The inline canvas leaves all editable controls to the host.
extern "C" fn viz_create(_sr: f64) -> *mut c_void {
    Box::into_raw(Box::new(core::ptr::null::<History>())).cast()
}

extern "C" fn viz_destroy(gui: *mut c_void) {
    // FxEditor keeps the instance alive until after destroying the canvas.
    let history = *unsafe { Box::from_raw(gui.cast::<*const History>()) };
    if let Some(history) = unsafe { history.as_ref() } {
        history.set_open(false);
    }
}

fn caption(api: &GuiApiV1, [x, y]: [f32; 2], align: u32, [r, g, b, a]: Rgba, text: &CStr) {
    (api.text)(api.ctx, x, y, 12.0, align, r, g, b, a, text.as_ptr());
}

extern "C" fn viz_draw(gui: *mut c_void, state: *mut c_void, frame: *const GuiFrameV1, api: *const GuiApiV1) {
    if state.is_null() { return; }
    let (history, frame, api) = unsafe { (&(*state.cast::<Overdrive>()).history, &*frame, &*api) };
    unsafe { *gui.cast::<*const History>() = history; }
    history.set_open(true);
    if frame.width < 210.0 { return; }

    const MIN_DB: f32 = -60.0;
    const MAX_DB: f32 = 12.0;
    let [left, top, right, bottom] = [42.0, 86.0, frame.width - 17.0, frame.height - 24.0];
    let center = (left + right) * 0.5;
    let Some(plot) = DbPlot::new([left, top, right - left, bottom - top], [MIN_DB, MAX_DB]) else { return; };
    let mut legend_x = 10.0;
    let narrow = frame.width < 280.0;
    for (text, color, row) in [(c"Nominal transfer", AXIS, 0), (c"Input peak", INPUT, 1), (c"Output peak", OUTPUT, 1)] {
        let y = if narrow && row == 1 { 30.0 } else { 14.0 };
        if narrow && text == c"Input peak" { legend_x = 10.0; }
        caption(api, [legend_x, y], 0, color, text);
        legend_x += (api.text_width)(api.ctx, 12.0, text.as_ptr()) + 12.0;
    }
    caption(api, [10.0, if narrow { 46.0 } else { 32.0 }], 0, AXIS, c"Tone and presence not modeled");
    caption(api, [10.0, 69.0], 0, AXIS, c"Output dBFS");
    caption(api, [center, bottom + 12.0], 1, AXIS, c"Input dBFS");
    plot.draw_grid(api, [3, 3], GRID);
    for (db, text) in [(MAX_DB, c"+12"), (-12.0, c"-12"), (-36.0, c"-36"), (MIN_DB, c"-60")] {
        let [x, y] = plot.transfer_point(db, db);
        caption(api, [left - 7.0, y], 2, AXIS, text);
        caption(api, [x, bottom + 12.0], 1, AXIS, text);
    }

    let param = |index: usize| f64::from((api.get_param)(api.ctx, index as u32));
    let (drive, character, mix, out) = (param(P_DRIVE), param(P_CURVE).round() as i32, param(P_MIX), param(P_OUT));
    // An amplitude curve, not a frequency response. Use the audible shaper,
    // blend and trim; omit the DC blocker, tone and presence filter states.
    let nominal = |db: f32| {
        let x = 10.0_f64.powf(f64::from(db) / 20.0);
        dsp::db(mix_and_trim(x, shape(x, drive, character), mix, out).abs())
    };
    plot.draw_transfer(api, AXIS, nominal);

    if let Some(peaks) = history.snapshot().last() {
        let input_db = dsp::db(peaks.input);
        let output_db = dsp::db(peaks.output);
        let [x, y] = plot.transfer_point(input_db, output_db);
        let [r, g, b, a] = OUTPUT;
        (api.rect_stroke)(api.ctx, x - 5.0, y - 5.0, 10.0, 10.0, 1.5, r, g, b, a);
        let [x, y] = plot.transfer_point(input_db, nominal(input_db.clamp(MIN_DB, MAX_DB)));
        let [r, g, b, a] = INPUT;
        (api.rect_filled)(api.ctx, x - 2.5, y - 2.5, 5.0, 5.0, r, g, b, a);

        // Keep the numeric peaks even when a marker reaches an axis edge.
        if let Ok(text) = std::ffi::CString::new(format!("In {input_db:.1} / Out {output_db:.1}")) {
            caption(api, [right, 69.0], 2, AXIS, &text);
        }
    }
}

static VIZ: EffectGuiV1 = EffectGuiV1 {
    abi: SLOOPER_EFFECT_GUI_ABI,
    want_width: 360.0,
    want_height: 214.0,
    create: viz_create,
    draw: viz_draw,
    destroy: viz_destroy,
};

#[no_mangle]
pub extern "C" fn slooper_effect_viz() -> *const EffectGuiV1 {
    &VIZ
}
