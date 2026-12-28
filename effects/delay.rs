// ============================================================ slooper ==
// delay.rs — studio delay with shaped feedback + stereo ping-pong
// (the single-bank delay role: tape + digital classics in one box).
//
// Clean delay line with filtered + saturated feedback (the "tone/damp"
// of tape and digital classics), optional ducking of the wet by the dry
// envelope (the classic "duck"), wet trim, mix, output.
//
// ABI v3 STEREO (tier-4 rework): the feedback bus runs on the MID while
// each ear taps the ring at its own delay — right reads `time *
// (1 + ping-pong)` — so successive echoes trail from L to R: 0 keeps both
// ears on the same tap (parallel echoes, image untouched), 1 is hard
// ping-pong (R echoes lag a full repeat), the 0.5..0.9 band is the wide
// modern spot. The dry keeps its real (l, r) including the side, so the
// input image survives untouched.
//
// TIER-4 FIX (2026-11-06): the original `read_lin` indexed the ring by
// ABSOLUTE slot `buf[d]` instead of relative to the write head. The tap
// then heard input only at times t ≡ d (mod MAXD) — the feedback loop
// never got excited (an impulse produced DRY ONLY) and continuous input
// smeared into one scattered copy. The produce-sound gate measures RMS,
// which the smear passed; `tier4_feedback_loops_ring` now pins real
// impulse echoes for every feedback script. Read is head-relative here
// and in flanger.rs; chorus/space_echo/pitchshft already read correctly.
//
// V157 GUARD (card t_0c6df534): a head-relative read can still point
// BEFORE the head — first ~dt samples of a fresh instance, or while a
// large time-slider jump slews dt above widx. read_head returns silence
// there (the ring slots are untouched); unguarded, the negative floor
// saturated to slot 0 and extrapolated ~-25000x, thumping hard-R/wide
// input into the +/-4 clamp and poisoning the loop (v125 pin found it).
include!("effect_api.rs");

use core::ffi::{c_void, CStr};
use level_history::{DbPlot, History, PeakCapture, Peaks, Rgba};

const NPARAMS: usize = 11;
const P_TIME: usize = 0; //   5..2000 ms
const P_FB: usize = 1; //    0..0.95
const P_TONE: usize = 2; //  150..18000 Hz feedback LP
const P_HPCUT: usize = 3; // 20..900 Hz feedback HP
const P_SAT: usize = 4; //   0..1 feedback saturation
const P_DUCK: usize = 5; //  0..1 wet ducking by dry
const P_LEVEL: usize = 6; // 0..1.5 wet trim
const P_MIX: usize = 7; //   0..1
const P_OUT: usize = 8; //   out trim
const P_PP: usize = 9; //    0..1 ping-pong spread (tier-4, appended)
const P_EXT_SC: usize = 10; // 0..1 duck-key blend (v207, appended)

const MAXD: usize = 1 << 18; // 262144 samples ring (~5.9 s @ 44.1 k)
const D_MASK: usize = MAXD - 1;

struct St {
    sr: f64,
    buf: Vec<f32>,
    widx: usize,
    // feedback-path filter states
    lp: f64,
    hp_x: f64,
    hp_y: f64,
    // dry envelope for ducking
    dry_env: f64,
    // slewed delay time in samples (slider drags must not click)
    dt: f64,
    // v230 (OPT-R2): the time-slew pole is SAMPLE-RATE ONLY (50 Hz corner,
    // no knob) — it belongs in create(). The tone/HP poles follow knobs and
    // ride the k_* guard (effects/limiter.rs idiom, f32::NAN sentinels per
    // v226 space_echo); the old code ran three exp()s per sample.
    slew_k: f64,
    k_tone: f64,
    c_lo: f64,
    k_hpcut: f64,
    c_hi: f64,
}

struct Delay {
    dsp: St,
    history: History,
    capture: PeakCapture,
}

extern "C" fn create(sample_rate: f64) -> *mut core::ffi::c_void {
    let sr = if sample_rate <= 0.0 { 44100.0 } else { sample_rate };
    Box::into_raw(Box::new(Delay {
        dsp: St {
            sr,
            buf: vec![0.0f32; MAXD],
            widx: 0,
            lp: 0.0,
            hp_x: 0.0,
            hp_y: 0.0,
            dry_env: 0.0,
            dt: 0.32 * sr,
            slew_k: 1.0 - (-core::f64::consts::TAU * 50.0 / sr).exp(),
            k_tone: f64::NAN,
            c_lo: 0.5,
            k_hpcut: f64::NAN,
            c_hi: 0.5,
        },
        history: History::new(),
        capture: PeakCapture::new(sr),
    })).cast()
}

extern "C" fn destroy(state: *mut core::ffi::c_void) {
    if !state.is_null() {
        drop(unsafe { Box::from_raw(state.cast::<Delay>()) });
    }
}

#[inline]
fn read_head(buf: &[f32], widx: usize, frac: f64) -> f32 {
    // Linear-interpolated read `frac` samples BEHIND the write head.
    // (The tier-1 bug was reading buf[frac] absolutely — keep this
    // relative or the delay stops being a delay.)
    let frac = frac.clamp(1.0, (MAXD - 4) as f64);
    let f = widx as f64 - frac;
    if f < 0.0 {
        // The tap points BEFORE the write head: a fresh instance (first
        // ~dt samples) or a time-slew that lifted dt above widx. Those
        // ring slots were never written — silence. Unguarded, the cast
        // below saturates d to 0 while fr (~-25000 at the default tap)
        // turns the interp into an extrapolation that rode wet_r into
        // the +/-4 output clamp and poisoned the feedback ring (v157).
        return 0.0;
    }
    let d = f.floor() as usize;
    let fr = f - d as f64;
    let i0 = d & D_MASK;
    let i1 = d.wrapping_add(1) & D_MASK;
    let a = buf[i0] as f64;
    let b = buf[i1] as f64;
    (a + (b - a) * fr) as f32
}

/// v1 entry: classic mono delay (the fixed tier-1 behaviour).
extern "C" fn process(state: *mut core::ffi::c_void, input: f32, params: *const f32) -> f32 {
    if state.is_null() {
        return input;
    }
    let mut or = input;
    let ol = process_st(state, input, input, params, 0.0, &mut or);
    (ol + or) * 0.5
}

/// v2 entry (v207): `sc` is this slot's sidechain row; `ext sc` blends
/// it into the wet-duck envelope — echoes duck on the CHOSEN sources.
extern "C" fn process_sc(
    state: *mut core::ffi::c_void,
    input: f32,
    params: *const f32,
    sc: f32,
) -> f32 {
    if state.is_null() {
        return input;
    }
    let mut or = input;
    let ol = process_st(state, input, input, params, sc, &mut or);
    (ol + or) * 0.5
}

/// The v3 stereo step: real pair in, real pair out.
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
    let state = state.cast::<Delay>();
    // Only the atomic history is shared with the GUI. Never borrow the
    // entire instance mutably while the GUI can hold that field.
    let s = unsafe { &mut (*state).dsp };
    let history = unsafe { &(*state).history };
    let capture = unsafe { &mut (*state).capture };
    let time = unsafe { *params.add(P_TIME) } as f64;
    let fb = unsafe { *params.add(P_FB) } as f64;
    let tone = unsafe { *params.add(P_TONE) } as f64;
    let hpcut = unsafe { *params.add(P_HPCUT) } as f64;
    let sat = unsafe { *params.add(P_SAT) } as f64;
    let duck = unsafe { *params.add(P_DUCK) } as f64;
    let level = unsafe { *params.add(P_LEVEL) } as f64;
    let mix = unsafe { *params.add(P_MIX) } as f64;
    let out = unsafe { *params.add(P_OUT) } as f64;
    let pp = (unsafe { *params.add(P_PP) } as f64).clamp(0.0, 1.0);

    let li = if l.is_finite() { l as f64 } else { 0.0 };
    let ri = if r.is_finite() { r as f64 } else { 0.0 };
    if !(l.is_finite() && r.is_finite()) {
        // Reset the LOOP FILTERS only — never clear the 262144-slot ring
        // on the audio thread (that is ~2.7 ms of work per NaN sample).
        // With clean filters the ring self-heals within one delay time.
        s.lp = 0.0;
        s.hp_x = 0.0;
        s.hp_y = 0.0;
        s.dry_env = 0.0;
        capture.record(history, Peaks::default);
        unsafe { *out_r = 0.0 };
        return 0.0;
    }
    let mid = (li + ri) * 0.5;
    let side = (li - ri) * 0.5;

    // Slew the delay time (~3 ms constant): raw slider steps move the
    // tap by whole samples per frame and click.
    let target = (time.max(5.0).min(2000.0) * 0.001 * s.sr).clamp(1.0, (MAXD - 4) as f64);
    let k = s.slew_k;
    s.dt += (target - s.dt) * k;

    // Read delayed, shaped feedback FIRST (same-sample writes self-feed).
    let mut echo = read_head(&s.buf, s.widx, s.dt) as f64;

    // k_* guards: the feedback tone/HP one-poles only move with their knobs.
    if tone != s.k_tone {
        s.k_tone = tone;
        s.c_lo = (-(core::f64::consts::TAU * tone.min(0.45 * s.sr) / s.sr)).exp();
    }
    if hpcut != s.k_hpcut {
        s.k_hpcut = hpcut;
        s.c_hi = (-(core::f64::consts::TAU * hpcut / s.sr)).exp();
    }

    // Feedback tone: LP then HP (one-poles, true-Hz via exp(-2πfc/sr)).
    let cl = s.c_lo;
    s.lp += (echo - s.lp) * (1.0 - cl);
    echo = s.lp;
    let ch = s.c_hi;
    let hp = ch * s.hp_y + (echo - s.hp_x);
    s.hp_x = echo;
    s.hp_y = hp;
    echo = hp;

    // Feedback saturation: gentle tape compression in the loop.
    if sat > 0.001 {
        let kk = 1.0 + sat * 3.0;
        echo = ((echo * kk).tanh()) / kk.max(1.0) * kk;
    }

    s.buf[s.widx & D_MASK] = (mid + echo * fb.min(0.995)) as f32;
    s.widx = s.widx.wrapping_add(1);

    // Duck the wet with the dry envelope (the classic duck).
    // v207: `ext sc` blends this slot's sidechain row into the duck
    // follower target; amt = 0 leaves the original expression untouched
    // (bit-exact pre-v207 — echoes still duck on their own dry).
    let amt = unsafe { *params.add(P_EXT_SC) }.clamp(0.0, 1.0) as f64;
    let a = mid.abs();
    let a = if amt > 0.0 {
        let key = if sc.is_finite() { sc.abs() as f64 } else { 0.0 };
        a + (key - a) * amt
    } else {
        a
    };
    if a > s.dry_env {
        s.dry_env += (a - s.dry_env) * 0.01;
    } else {
        s.dry_env += (a - s.dry_env) * 0.0005;
    }
    let duckg = 1.0 - duck * (s.dry_env * 6.0).min(1.0);

    // Ping-pong: the right ear reads a LATER tap — echo n lands at n*T
    // in L and n*T + pp*T in R, so successive repeats trail L→R.
    let wet_l = echo * level * duckg;
    let wet_r = read_head(&s.buf, s.widx, s.dt * (1.0 + pp)) as f64 * level * duckg;

    // v125 FIX (card t_d201dfe7): rebuild the pair as L=mid+side,
    // R=mid-side, both scaled by (1-mix). The old form dropped `side`
    // from L and added it UNSCALED to R — a hard-R source vanished from
    // the right channel at mix=0, and dry content still leaked into R
    // even at mix=1.0 (the opposite of the header's promise above).
    let dm = 1.0 - mix;
    let wet_out_l = wet_l * mix * out;
    let wet_out_r = wet_r * mix * out;
    let ol = (mid + side) * dm + wet_out_l;
    let orv = (mid - side) * dm + wet_out_r;
    if !(ol.is_finite() && orv.is_finite()) {
        s.lp = 0.0;
        s.hp_y = 0.0;
        capture.record(history, Peaks::default);
        unsafe { *out_r = 0.0 };
        return 0.0;
    }
    capture.record(history, || Peaks {
        output: wet_out_l.abs().max(wet_out_r.abs()) as f32,
        gain_reduction_db: if duckg < 1.0 { -dsp::db(duckg as f32) } else { 0.0 },
        ..Peaks::default()
    });
    unsafe { *out_r = orv.clamp(-4.0, 4.0) as f32 };
    ol.clamp(-4.0, 4.0) as f32
}

static PARAMS: [EffectParamV1; NPARAMS] = [
    EffectParamV1 { label: c"time ms".as_ptr(), min: 5.0, max: 2000.0, default: 320.0 },
    EffectParamV1 { label: c"feedback".as_ptr(), min: 0.0, max: 0.95, default: 0.55 },
    EffectParamV1 { label: c"tone Hz".as_ptr(), min: 150.0, max: 18000.0, default: 6000.0 },
    EffectParamV1 { label: c"low cut Hz".as_ptr(), min: 20.0, max: 900.0, default: 110.0 },
    EffectParamV1 { label: c"saturation".as_ptr(), min: 0.0, max: 1.0, default: 0.15 },
    EffectParamV1 { label: c"duck".as_ptr(), min: 0.0, max: 1.0, default: 0.0 },
    EffectParamV1 { label: c"level".as_ptr(), min: 0.0, max: 1.5, default: 1.0 },
    EffectParamV1 { label: c"mix".as_ptr(), min: 0.0, max: 1.0, default: 0.35 },
    EffectParamV1 { label: c"out".as_ptr(), min: 0.0, max: 2.0, default: 1.0 },
    EffectParamV1 { label: c"ping-pong".as_ptr(), min: 0.0, max: 1.0, default: 0.7 },
    EffectParamV1 { label: c"ext sc".as_ptr(), min: 0.0, max: 1.0, default: 0.0 },
];

pub static DESC: EffectInfoV1 = EffectInfoV1 {
    abi: SLOOPER_EFFECT_ABI,
    name: c"Delay".as_ptr(),
    author: c"slooper".as_ptr(),
    description:
        c"Studio delay: filtered + saturated feedback, ducking, wet trim, stereo ping-pong (ABI v3).".as_ptr(),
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
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_HZ, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_HZ, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_TIMES, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_TIMES, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_PERCENT, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
];

pub static DESC4: EffectInfoV4 = EffectInfoV4 {
    abi: SLOOPER_EFFECT_ABI_V4,
    name: c"Delay".as_ptr(),
    author: c"slooper".as_ptr(),
    description:
        c"Studio delay: filtered + saturated feedback, ducking, wet trim, stereo ping-pong (ABI v3).".as_ptr(),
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

// Same opaque trace colors as the compressor canvas. WCAG contrast vs the
// canvas bed, stock dark panel, and stock light panel, in that order.
const AXIS: Rgba = rgb(126, 133, 151); // 4.86 / 4.67 / 3.48 : 1
const LEFT: Rgba = rgb(93, 142, 192);  // 5.20 / 5.00 / 3.24 : 1
const RIGHT: Rgba = rgb(157, 117, 190); // 4.89 / 4.69 / 3.46 : 1
const WET: Rgba = rgb(126, 149, 120);  // 5.51 / 5.30 / 3.06 : 1
const DUCK: Rgba = rgb(199, 117, 80);  // 5.20 / 4.99 / 3.25 : 1
const GRID: Rgba = rgb(104, 112, 129); // 3.61 / 3.46 / 4.68 : 1

const fn rgb(r: u8, g: u8, b: u8) -> Rgba {
    [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0]
}

extern "C" fn viz_create(_sr: f64) -> *mut c_void {
    Box::into_raw(Box::new(core::ptr::null::<History>())).cast()
}

extern "C" fn viz_destroy(gui: *mut c_void) {
    // The bridge keeps the instance alive through destroy.
    let history = *unsafe { Box::from_raw(gui.cast::<*const History>()) };
    if let Some(history) = unsafe { history.as_ref() } {
        history.set_open(false);
    }
}

fn caption(api: &GuiApiV1, x: f32, y: f32, align: u32, [r, g, b, a]: Rgba, text: &CStr) {
    (api.text)(api.ctx, x, y, 12.0, align, r, g, b, a, text.as_ptr());
}

fn tap_preview(api: &GuiApiV1, frame: &GuiFrameV1, [left, right, top, bottom]: [f32; 4]) {
    const TAPS: usize = 6;
    let Some(plot) = DbPlot::new([left, top, right - left, bottom - top], [-60.0, 0.0]) else { return; };
    let param = |i| (api.get_param)(api.ctx, i as u32);
    let cap_ms = ((MAXD - 4) as f64 * 1000.0 / frame.sample_rate.max(1.0)) as f32;
    let period = param(P_TIME).max(5.0).min(2000.0).min(cap_ms);
    let right_delay = (period * (1.0 + param(P_PP).clamp(0.0, 1.0))).min(cap_ms);
    let fb = param(P_FB).clamp(0.0, 0.95);

    // The graph is the requested steady-state geometry, not a captured IR.
    // The ring repeats every left-tap period; the right read is offset
    // within that repeat. Tone, saturation and duck can change actual level.
    let last = (TAPS - 1) as f32 * period + right_delay;
    let rough_tick = (last / 4.0).max(5.0);
    let decade = 10.0f32.powf(rough_tick.log10().floor());
    let tick = [1.0, 2.0, 5.0, 10.0].into_iter().map(|v| v * decade)
        .find(|&v| v >= rough_tick).unwrap_or(rough_tick);
    let x_at = |ms: f32| left + (right - left) * ms / (4.0 * tick);
    plot.draw_grid(api, [4, 2], GRID);
    caption(api, 10.0, top - 16.0, 0, AXIS, c"Nominal echo taps");
    caption(api, right - 58.0, top - 16.0, 2, LEFT, c"Left");
    caption(api, right, top - 16.0, 2, RIGHT, c"Right");
    caption(api, left - 6.0, top, 2, AXIS, c"dB rel");
    caption(api, left - 6.0, bottom, 2, AXIS, c"-60");
    for i in 0..=4 {
        let ms = i as f32 * tick;
        let (align, x) = if i == 0 { (0, left) } else if i == 4 { (2, right) } else { (1, x_at(ms)) };
        if let Ok(text) = std::ffi::CString::new(format!("{ms:.0} ms")) {
            caption(api, x, bottom + 11.0, align, AXIS, &text);
        }
    }
    let decay = dsp::db(fb);
    // Paint right wider first so coincident stereo taps are both visible.
    for (first, width, [r, g, b, a]) in [(right_delay, 4.0, RIGHT), (period, 1.7, LEFT)] {
        for i in 0..TAPS {
            let db = i as f32 * decay;
            if db <= -60.0 { break; }
            let x = x_at(first + i as f32 * period);
            let y = top + (bottom - top) * (-db / 60.0);
            (api.line)(api.ctx, x, bottom, x, y, width, r, g, b, a);
        }
    }
}

extern "C" fn viz_draw(gui: *mut c_void, state: *mut c_void, frame: *const GuiFrameV1, api: *const GuiApiV1) {
    if state.is_null() { return; }
    let (history, frame, api) = unsafe { (&(*state.cast::<Delay>()).history, &*frame, &*api) };
    unsafe { *gui.cast::<*const History>() = history; }
    history.set_open(true);

    let [left, right] = [51.0, frame.width - 12.0];
    // Separate axes: the preview is elapsed time after an impulse, while
    // the live trace is recorded time ending at the last processed bucket.
    tap_preview(api, frame, [left, right, 33.0, 84.0]);
    let [top, bottom] = [135.0, frame.height - 21.0];
    let Some(plot) = DbPlot::new([left, top, right - left, bottom - top], [-60.0, 0.0]) else { return; };
    caption(api, 10.0, top - 16.0, 0, AXIS, c"dBFS / dB");
    caption(api, left + 28.0, top - 16.0, 0, WET, c"Wet level");
    caption(api, right, top - 16.0, 2, DUCK, c"Duck");
    for (frac, text) in [(0.0, c"0"), (0.5, c"-30"), (1.0, c"-60")] {
        caption(api, left - 6.0, top + frac * (bottom - top), 2, AXIS, text);
    }
    caption(api, left, bottom + 11.0, 0, AXIS, c"3 s ago");
    caption(api, right, bottom + 11.0, 2, AXIS, c"Now");
    plot.draw_grid(api, [3, 2], GRID);
    plot.draw_history(api, &history.snapshot(), [None, Some(WET), None, Some(DUCK)]);
}

static VIZ: EffectGuiV1 = EffectGuiV1 {
    abi: SLOOPER_EFFECT_GUI_ABI,
    want_width: 420.0,
    want_height: 226.0,
    create: viz_create,
    draw: viz_draw,
    destroy: viz_destroy,
};

#[no_mangle]
pub extern "C" fn slooper_effect_viz() -> *const EffectGuiV1 {
    &VIZ
}