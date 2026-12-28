// ============================================================ slooper ==
// vfilter.rs — resonant state-variable filter with envelope "auto-wah"
// (the automation-optimized VCF + wah role in one box).
//
// Chamberlin state-variable filter: one pole pair (12 dB/oct) or two in
// cascade (24). LP / BP / HP / notch picked by mode. An envelope follower
// on the input pushes cutoff upward — env=1 is the classic wah sound.
//
// v207 (MIX-SC-3): `ext sc` (0..1) blends this slot's sidechain key row
// into the follower: det = (1-amt)*|input| + amt*|key| — a KEYED wah:
// the cutoff rides another track's groove (sources picked on the slot,
// mixer SC popup, docs/SIDECHAIN.md § per-consumer). amt = 0 is
// bit-exact pre-v207. Pure v2 SC shape (process_sc without process_st)
// so the loader flags this script sidechain-capable and the picker shows.
include!("effect_api.rs");

use core::ffi::{c_void, CStr};
use level_history::{DbPlot, History, PeakCapture, Peaks, Rgba};
use level_history::palette::{rgb, AXIS, GRID, INPUT as RESPONSE};

const NPARAMS: usize = 11;
const P_MODE: usize = 0; //  0 LP, 1 BP, 2 HP, 3 notch
const P_CUT: usize = 1; //   20..18000 Hz
const P_RES: usize = 2; //   0..1 resonance
const P_ENV: usize = 3; //   0..1 envelope amount
const P_ATT: usize = 4; //   0.1..30 ms follower attack
const P_REL: usize = 5; //   5..600 ms follower release
const P_DRIVE: usize = 6; // 1..8 pre saturation
const P_SLOPE: usize = 7; // 0=12dB 1=24dB
const P_MIX: usize = 8; //   0..1
const P_OUT: usize = 9; //   0..2
const P_EXT_SC: usize = 10; // 0..1 follower key blend (v207, appended)

struct Stage {
    vl: f64,
    vb: f64,
}

struct St {
    sr: f64,
    s1: Stage,
    s2: Stage,
    env: f64,
    c_att: f64,
    c_rel: f64,
    k_att: f32,
    k_rel: f32,
}

struct Filter {
    dsp: St,
    capture: PeakCapture,
    history: History,
}

extern "C" fn create(sample_rate: f64) -> *mut core::ffi::c_void {
    let sr = if sample_rate <= 0.0 { 48000.0 } else { sample_rate };
    Box::into_raw(Box::new(Filter {
        dsp: St {
            sr,
            s1: Stage { vl: 0.0, vb: 0.0 },
            s2: Stage { vl: 0.0, vb: 0.0 },
            env: 0.0,
            c_att: dsp::one_pole_ms(1.0, sr),
            c_rel: dsp::one_pole_ms(120.0, sr),
            k_att: 1.0,
            k_rel: 120.0,
        },
        capture: PeakCapture::new(sr),
        history: History::new(),
    })).cast()
}

extern "C" fn destroy(state: *mut core::ffi::c_void) {
    if !state.is_null() {
        drop(unsafe { Box::from_raw(state.cast::<Filter>()) });
    }
}

#[inline]
fn tc(ms: f64, sr: f64) -> f64 {
    // v352: shared one-pole law; the 0.05 ms floor stays local (voice).
    dsp::one_pole_ms(ms.max(0.05), sr)
}

#[inline]
fn svf(st: &mut Stage, x: f64, f: f64, q: f64, mode: i32) -> f64 {
    // Chamberlin SVF; f < 1, q in [0,1).
    let d = 1.0 - q;
    st.vl += f * st.vb;
    let vh = x - st.vl - d * st.vb;
    st.vb += f * vh;
    let out = match mode {
        0 => st.vl,
        1 => st.vb,
        2 => vh,
        _ => st.vl + vh,
    };
    if !out.is_finite() {
        st.vl = 0.0;
        st.vb = 0.0;
        return 0.0;
    }
    out
}

extern "C" fn process(state: *mut core::ffi::c_void, input: f32, params: *const f32) -> f32 {
    run(state, input, params, 0.0)
}

/// v2 entry (v207): `sc` is this slot's sidechain row; `ext sc` blends
/// it into the wah follower (keyed auto-wah).
extern "C" fn process_sc(
    state: *mut core::ffi::c_void,
    input: f32,
    params: *const f32,
    sc: f32,
) -> f32 {
    run(state, input, params, sc)
}

#[inline]
fn feedback_q(res: f64, two: bool) -> f64 {
    // The cascade caps resonance lower than a single stage.
    res * if two { 0.85 } else { 0.97 }
}

#[inline]
fn effective_cutoff(cut: f64, env_amt: f64, env: f64, sr: f64) -> f64 {
    let mut fc = cut;
    if env_amt > 0.0 {
        fc = cut * (1.0 + env * env_amt * 9.0);
    }
    fc.min(0.45 * sr)
}

#[inline]
fn frequency_coeff(fc: f64, sr: f64) -> f64 {
    (core::f64::consts::PI * fc / sr).sin()
}

fn run(state: *mut core::ffi::c_void, input: f32, params: *const f32, sc: f32) -> f32 {
    if state.is_null() {
        return input;
    }
    let state = state.cast::<Filter>();
    // The editor may hold a reference to the history; borrow only the
    // disjoint audio fields mutably. DSP never reads the capture.
    let (s, capture, history) = unsafe { (&mut (*state).dsp, &mut (*state).capture, &(*state).history) };
    let mode = (unsafe { *params.add(P_MODE) } as f64).round() as i32;
    let cut = unsafe { *params.add(P_CUT) } as f64;
    let res = unsafe { *params.add(P_RES) } as f64;
    let env_amt = unsafe { *params.add(P_ENV) } as f64;
    let att = unsafe { *params.add(P_ATT) };
    let rel = unsafe { *params.add(P_REL) };
    let drive = unsafe { *params.add(P_DRIVE) } as f64;
    let two = (unsafe { *params.add(P_SLOPE) } as f64) > 0.5;
    let mix = unsafe { *params.add(P_MIX) } as f64;
    let out = unsafe { *params.add(P_OUT) } as f64;

    let xi = input as f64;
    if !xi.is_finite() {
        s.s1 = Stage { vl: 0.0, vb: 0.0 };
        s.s2 = Stage { vl: 0.0, vb: 0.0 };
        s.env = 0.0;
        capture.record(history, Peaks::default);
        return 0.0;
    }

    if att != s.k_att {
        s.k_att = att;
        s.c_att = tc(att as f64, s.sr);
    }
    if rel != s.k_rel {
        s.k_rel = rel;
        s.c_rel = tc(rel as f64, s.sr);
    }

    // Envelope follower (peak, separate a/r).
    // v207: ext sc blends the slot's key row into the follower target;
    // amt = 0 leaves the original expression untouched (bit-exact).
    let amt = unsafe { *params.add(P_EXT_SC) }.clamp(0.0, 1.0) as f64;
    let a = xi.abs();
    let a = if amt > 0.0 {
        let key = if sc.is_finite() { sc.abs() as f64 } else { 0.0 };
        a + (key - a) * amt
    } else {
        a
    };
    if a > s.env {
        s.env += (a - s.env) * (1.0 - s.c_att);
    } else {
        s.env += (a - s.env) * (1.0 - s.c_rel);
    }

    // Drive into a soft saturator so resonance peaks stay bounded.
    let mut x = (xi * drive).tanh();
    let q = feedback_q(res, two);
    let f = frequency_coeff(effective_cutoff(cut, env_amt, s.env, s.sr), s.sr);

    x = svf(&mut s.s1, x, f, q, mode);
    if two {
        x = svf(&mut s.s2, x, f, q, mode);
    }
    // mode's LP/BP/HP gains differ a lot in level; keep it musical.
    let o = (xi * (1.0 - mix) + x * mix) * out;
    // This is the actual detector envelope, not the input or raw key.
    // Use the helper's first linear-amplitude lane for the follower peak.
    capture.record(history, || Peaks { input: s.env as f32, ..Peaks::default() });
    if !o.is_finite() {
        return 0.0;
    }
    o.clamp(-2.0, 2.0) as f32
}

static PARAMS: [EffectParamV1; NPARAMS] = [
    EffectParamV1 { label: c"mode".as_ptr(), min: 0.0, max: 3.0, default: 0.0 },
    EffectParamV1 { label: c"cutoff".as_ptr(), min: 20.0, max: 18000.0, default: 4000.0 },
    EffectParamV1 { label: c"resonance".as_ptr(), min: 0.0, max: 1.0, default: 0.35 },
    EffectParamV1 { label: c"env (auto-wah)".as_ptr(), min: 0.0, max: 1.0, default: 0.0 },
    EffectParamV1 { label: c"attack ms".as_ptr(), min: 0.1, max: 30.0, default: 1.0 },
    EffectParamV1 { label: c"release ms".as_ptr(), min: 5.0, max: 600.0, default: 120.0 },
    EffectParamV1 { label: c"drive".as_ptr(), min: 1.0, max: 8.0, default: 1.0 },
    EffectParamV1 { label: c"slope".as_ptr(), min: 0.0, max: 1.0, default: 1.0 },
    EffectParamV1 { label: c"mix".as_ptr(), min: 0.0, max: 1.0, default: 1.0 },
    EffectParamV1 { label: c"out".as_ptr(), min: 0.0, max: 2.0, default: 0.9 },
    EffectParamV1 { label: c"ext sc".as_ptr(), min: 0.0, max: 1.0, default: 0.0 },
];

// ---- ABI v4 (tier 6) + v207 SC upgrade ----------------------------------
// The SVF is per-mid by nature; v4 made mode/slope pickers. v207: the
// pure-v2 SC shape (process_sc without process_st) — the graceful mono
// st fallback is gone because the loader's sidechain flag (and with it
// the v204 per-slot "listen" picker) is the EXACT-v2 shape. Mono slots
// are fed the mid by the engine either way.

#[repr(C)]
struct Labels<const N: usize>([*const core::ffi::c_char; N]);
// SAFETY: read-only statics of pointers to literals, shared one way.
unsafe impl<const N: usize> Sync for Labels<N> {}

static MODE_LABELS: Labels<4> = Labels([
    c"low pass".as_ptr(),
    c"band pass".as_ptr(),
    c"high pass".as_ptr(),
    c"notch".as_ptr(),
]);
static SLOPE_LABELS: Labels<2> = Labels([c"12 dB/oct".as_ptr(), c"24 dB/oct".as_ptr()]);

static META: [ParamMetaV1; NPARAMS] = [
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: MODE_LABELS.0.as_ptr(), n_labels: 4 },
    ParamMetaV1 { unit: SLOOPER_UNIT_HZ, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_MS, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_MS, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: SLOPE_LABELS.0.as_ptr(), n_labels: 2 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_PERCENT, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
];

static DESC_TXT: &core::ffi::CStr =
    c"State-variable resonant filter: LP/BP/HP/notch, 12 or 24 dB/oct, drive, and an envelope follower for auto-wah. ext sc keys the follower from this slot's sidechain sources (keyed wah; mixer SC popup).";

pub static DESC: EffectInfoV1 = EffectInfoV1 {
    abi: SLOOPER_EFFECT_ABI,
    name: c"Filter".as_ptr(),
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
    name: c"Filter".as_ptr(),
    author: c"slooper".as_ptr(),
    description: DESC_TXT.as_ptr(),
    n_params: NPARAMS as u32,
    params: PARAMS.as_ptr(),
    create,
    destroy,
    process,
    process_sc: Some(process_sc),
    // Pure v2 SC shape (v207) — see the note above the Labels wrapper.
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

// Violet distinguishes the detector from the response. WCAG ratios against
// the canvas / stock dark window / stock light window: 4.89/4.69/3.46.
const FOLLOWER: Rgba = rgb(157, 117, 190);

extern "C" fn viz_create(_sr: f64) -> *mut c_void {
    Box::into_raw(Box::new(core::ptr::null::<History>())).cast()
}

extern "C" fn viz_destroy(gui: *mut c_void) {
    // The bridge holds the audio instance alive until destroy returns.
    let history = *unsafe { Box::from_raw(gui.cast::<*const History>()) };
    if let Some(history) = unsafe { history.as_ref() } {
        history.set_open(false);
    }
}

fn caption(api: &GuiApiV1, x: f32, y: f32, align: u32, [r, g, b, a]: Rgba, text: &CStr) {
    (api.text)(api.ctx, x, y, 12.0, align, r, g, b, a, text.as_ptr());
}

struct Response {
    f: f64,
    damping: f64,
    mode: i32,
    two: bool,
    wet: f64,
    dry: f64,
}

impl Response {
    fn db_at(&self, omega: f64) -> f32 {
        // Z-transform of svf's update order, z = exp(i*omega). After
        // multiplying numerator and denominator by z, the shared
        // denominator is z + (1-d*f)/z + f*f + d*f - 2. Keep phase
        // through the cascade and dry sum; adding magnitudes would hide
        // cancellation in the parallel mix. The tanh slope at zero is 1.
        let (sin, cos) = omega.sin_cos();
        let dc = cos - 1.0;
        let f2 = self.f * self.f;
        let df = self.damping * self.f;
        let dr = f2 + (2.0 - df) * dc;
        let di = df * sin;
        let (nr, ni) = match self.mode {
            0 => (f2, 0.0),                        // LP: f*f
            1 => (self.f * dc, self.f * sin),       // BP: f*(z-1)
            2 => (2.0 * dc, 0.0),                  // HP: (z-1)^2/z
            _ => (f2 + 2.0 * dc, 0.0),             // notch: LP + HP
        };
        let den = dr * dr + di * di;
        let mut re = (nr * dr + ni * di) / den;
        let mut im = (ni * dr - nr * di) / den;
        if self.two {
            (re, im) = (re * re - im * im, 2.0 * re * im);
        }
        dsp::db((self.dry + self.wet * re).hypot(self.wet * im) as f32)
    }
}

extern "C" fn viz_draw(gui: *mut c_void, state: *mut c_void, frame: *const GuiFrameV1, api: *const GuiApiV1) {
    if state.is_null() { return; }
    let (history, frame, api) = unsafe { (&(*state.cast::<Filter>()).history, &*frame, &*api) };
    unsafe { *gui.cast::<*const History>() = history; }
    history.set_open(true);

    let (left, right) = (42.0, frame.width - 12.0);
    let (top, bottom) = (48.0, 132.0);
    let (meter_top, meter_bottom) = (183.0, frame.height - 22.0);
    if right - left < 150.0 || meter_bottom <= meter_top { return; }
    let sr = if frame.sample_rate > 0.0 { frame.sample_rate } else { 48_000.0 };
    let max_hz = (sr * 0.5).min(20_000.0);
    if max_hz < 200.0 { return; }
    let span = (max_hz / 20.0).ln();
    let x_at = |hz: f64| left + (right - left) * ((hz / 20.0).ln() / span) as f32;
    let y_at = |db: f32| top + (bottom - top) * ((24.0 - db) / 72.0).clamp(0.0, 1.0);
    let p = |k| f64::from((api.get_param)(api.ctx, k as u32));
    let frames = history.snapshot();
    // Visualize a frozen small-signal response at the most recent 20 ms
    // follower peak. Live control values still take effect between blocks.
    let env = frames.last().map_or(0.0, |p| f64::from(p.input));
    let fc = effective_cutoff(p(P_CUT), p(P_ENV), env, sr);
    let two = p(P_SLOPE) > 0.5;
    let mix = p(P_MIX);
    let out = p(P_OUT);
    let response = Response {
        f: frequency_coeff(fc, sr),
        damping: 1.0 - feedback_q(p(P_RES), two),
        mode: p(P_MODE).round() as i32,
        two,
        wet: p(P_DRIVE) * mix * out,
        dry: (1.0 - mix) * out,
    };

    caption(api, 10.0, 14.0, 0, RESPONSE, c"Filter response");
    caption(api, 10.0, 32.0, 0, AXIS, c"dB (small signal)");
    if let Ok(text) = std::ffi::CString::new(format!("Cutoff {fc:.0} Hz")) {
        caption(api, right, 14.0, 2, RESPONSE, &text);
    }
    if let Some(grid) = DbPlot::new([left, top, right - left, bottom - top], [-48.0, 24.0]) {
        grid.draw_grid(api, [0, 3], GRID);
    }
    for (db, text) in [(24.0, c"+24"), (0.0, c"0 dB"), (-24.0, c"-24"), (-48.0, c"-48")] {
        caption(api, left - 7.0, y_at(db), 2, AXIS, text);
    }
    let [r, g, b, a] = GRID;
    for (hz, text, align) in [(20.0, c"20", 0), (200.0, c"200", 1), (2000.0, c"2k", 1)] {
        if hz > 20.0 && x_at(hz) > right - 48.0 { continue; }
        let x = x_at(hz);
        (api.line)(api.ctx, x, top, x, bottom, 1.0, r, g, b, a);
        caption(api, x, bottom + 12.0, align, AXIS, text);
    }
    (api.line)(api.ctx, right, top, right, bottom, 1.0, r, g, b, a);
    if max_hz == 20_000.0 {
        caption(api, right, bottom + 12.0, 2, AXIS, c"20k Hz");
    } else if let Ok(text) = std::ffi::CString::new(format!("{max_hz:.0} Hz")) {
        caption(api, right, bottom + 12.0, 2, AXIS, &text);
    }
    let [r, g, b, a] = RESPONSE;
    if (20.0..=max_hz).contains(&fc) {
        let x = x_at(fc);
        let mut y = top;
        while y < bottom {
            (api.line)(api.ctx, x, y, x, (y + 4.0).min(bottom), 1.0, r, g, b, a);
            y += 8.0;
        }
    }
    const POINTS: usize = 161;
    let mut xy = [0.0; POINTS * 2];
    for (i, point) in xy.chunks_exact_mut(2).enumerate() {
        let frac = i as f64 / (POINTS - 1) as f64;
        let hz = 20.0 * (span * frac).exp();
        point[0] = left + (right - left) * frac as f32;
        point[1] = y_at(response.db_at(core::f64::consts::TAU * hz / sr));
    }
    (api.polyline)(api.ctx, xy.as_ptr(), POINTS as u32, 0, 1.4, r, g, b, a);

    let key = p(P_EXT_SC);
    let source = if key >= 1.0 { c"Follower (SC key)" }
        else if key > 0.0 { c"Follower (SC blend)" } else { c"Follower (input)" };
    caption(api, 10.0, 169.0, 0, FOLLOWER, source);
    if frames.is_empty() {
        caption(api, right, 169.0, 2, AXIS, c"No audio yet");
    } else if let Ok(text) = std::ffi::CString::new(format!("{:.1} dBFS", dsp::db(env as f32))) {
        caption(api, right, 169.0, 2, FOLLOWER, &text);
    }
    if let Some(meter) = DbPlot::new([left, meter_top, right - left, meter_bottom - meter_top], [-60.0, 0.0]) {
        meter.draw_grid(api, [3, 2], GRID);
        meter.draw_history(api, &frames, [Some(FOLLOWER), None, None, None]);
    }
    caption(api, left - 7.0, meter_top, 2, AXIS, c"0");
    caption(api, left - 7.0, meter_bottom, 2, AXIS, c"-60");
    caption(api, left, meter_bottom + 12.0, 0, AXIS, c"3 s ago");
    caption(api, right, meter_bottom + 12.0, 2, AXIS, c"Now");
}

static VIZ: EffectGuiV1 = EffectGuiV1 {
    abi: SLOOPER_EFFECT_GUI_ABI,
    want_width: 420.0,
    want_height: 244.0,
    create: viz_create,
    draw: viz_draw,
    destroy: viz_destroy,
};

#[no_mangle]
pub extern "C" fn slooper_effect_viz() -> *const EffectGuiV1 {
    &VIZ
}
