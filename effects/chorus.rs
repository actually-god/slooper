// ============================================================ slooper ==
// chorus.rs — modulated-delay chorus / doubler / ensemble for the chain.
//
// The classic: the input is written into a ring buffer and read back
// through sine-LFO-modulated taps; the delayed copy is fed back through
// a one-pole tone filter and mixed with the dry signal. Modulating the
// read position varies the delay length, which detunes the delayed copy
// against the dry one — the chorus effect.
//
// ABI v3 STEREO (tier-4 rework): `voices` taps per side read the same
// ring with evenly spread LFO phases; the R bank runs `spread` half
// turns away from the L bank. At the default spread 1.0 (180 degrees)
// the two ears breathe in opposite directions — the Hyper-Chorus-wide
// sound — while spread 0 collapses both banks onto one phase (classic
// mono chorus). The dry keeps its real (l, r); the side passes through.
//
// Quick recipes (defaults are a relaxed vocal-style chorus):
//   chorus     base 12..25 ms, depth 2..5 ms, feedback <= 0.4
//   doubler    base 20..35 ms, depth 0.3..1 ms, mix ~0.5, voices 1
//   ensemble   voices 3..4, spread 1, depth 4..8 ms
//   flanger    base 0..5 ms,  depth 1..3 ms, feedback 0.5..0.9
//
// TIER-4 FIX (2026-11-06): the tier-1 feedback path was DEAD code —
// `lp += k*(fb - lp)` chased by `fb = lp` froze both at zero, so the
// feedback slider did nothing at any value. The loop now recirculates
// the tone-filtered write (true-Hz one-pole, exp(-2πfc/sr)). The
// nominal delay is slew-limited (slider drags moved the tap by whole
// samples and clicked), and the ring grew to 16384 slots so base+depth
// (45 ms) still fits at 192 kHz.
// ---------------------------------------------------------------------------

include!("effect_api.rs");

const RING_BITS: usize = 14;
const RING: usize = 1 << RING_BITS; // 16384 slots (85 ms @ 192 kHz)
const RING_MASK: usize = RING - 1;

const NPARAMS: usize = 9;
/// Slider indices — keep in sync with PARAMS / n_params. Indices 0..6
/// are the shipped tier-1 set (saved chains keep their values); 7..8
/// were appended by the tier-4 stereo rework.
const P_RATE: usize = 0; //    0.05..8 Hz LFO speed
const P_DEPTH: usize = 1; //   0..15 ms modulation depth
const P_BASE: usize = 2; //    0..30 ms nominal delay time
const P_FEED: usize = 3; //    0..0.9 feedback
const P_TONE: usize = 4; //    400..12000 Hz feedback lowpass
const P_MIX: usize = 5; //     0..1 dry/wet
const P_OUT: usize = 6; //     0..2 output trim
const P_VOICES: usize = 7; //  1..4 modulated taps PER SIDE (tier-4)
const P_SPREAD: usize = 8; //  0..1 L/R bank phase offset (tier-4)

use core::f64::consts::{PI, TAU};
use core::ffi::{c_void, CStr};
use level_history::{LinearPlot, PointCapture, Rgba, SampleHistory};
use level_history::palette::{rgb, AXIS, GRID, INPUT, OUTPUT};

const MAX_VOICES: usize = 4;
type TapHistory = SampleHistory<{ 2 * MAX_VOICES }>;

struct Chorus {
    dsp: ChorusDsp,
    capture: PointCapture,
    history: TapHistory,
}

// Audio-owned. The visualizer only borrows the separate atomic history.
struct ChorusDsp {
    sr: f64,
    buf: [f32; RING],
    wptr: usize,
    /// LFO phase in radians (the L bank; the R bank adds spread*PI).
    phase: f64,
    /// Feedback-path one-pole lowpass state (tier-4: actually used now).
    lp: f32,
    /// Previous frame's tap average — the DELAYED feedback source (the
    /// recirculation period is the tap delay, like the BBD classics).
    pwet: f32,
    /// Slew-limited nominal delay in ms.
    dt: f64,
    // v230 (OPT-R2): the time-slew pole is SAMPLE-RATE ONLY — create().
    slew_c: f64,
    // v230 k_* guards (effects/limiter.rs idiom, f64 NAN sentinels):
    // LFO phase-step (a mul+div per frame) and the feedback tone pole
    // (an exp per frame) ride knobs only.
    k_rate: f64,
    rate_inc: f64,
    k_tone: f64,
    tone_c: f64,
    // v230 shared-clock trig: ONE sin_cos per bank angle per frame
    // replaces up to 8 per-voice cos()s. `sp_c/sp_s` hold (sin, cos) of
    // spread*PI (k_* guard); `step_tab[n-1][vi]` holds (sin, cos) of the
    // even bank step vi*PI/n for every n=1..4 — pure constants, built in
    // create(). Per-voice modulation is then the angle-sum identity
    // cos(p+s) = cos p·cos s − sin p·sin s (v226 space_echo comb pattern;
    // LSB-level reassociation, goldened by v230 pins).
    k_spread: f64,
    sp_c: f64,
    sp_s: f64,
    step_tab: [[(f64, f64); 4]; 4],
}

extern "C" fn create(sample_rate: f64) -> *mut core::ffi::c_void {
    let sr = if sample_rate <= 0.0 { 44100.0 } else { sample_rate };
    // (sin, cos) of every possible bank step, indexed [voices-1][voice].
    let mut step_tab = [[(0.0, 1.0); 4]; 4];
    for n in 1..=4usize {
        for vi in 0..n {
            let step = if n > 1 { (vi as f64) * PI / (n as f64) } else { 0.0 };
            step_tab[n - 1][vi] = step.sin_cos();
        }
    }
    Box::into_raw(Box::new(Chorus {
        dsp: ChorusDsp {
            sr,
            buf: [0.0; RING],
            wptr: 0,
            phase: 0.0,
            lp: 0.0,
            pwet: 0.0,
            dt: 12.0,
            slew_c: 1.0 - (-TAU * 35.0 / sr).exp(),
            k_rate: f64::NAN,
            rate_inc: 0.0,
            k_tone: f64::NAN,
            tone_c: 0.0,
            k_spread: f64::NAN,
            sp_c: 0.0,
            sp_s: 1.0,
            step_tab,
        },
        capture: PointCapture::new(sr),
        history: TapHistory::new(),
    })).cast()
}

extern "C" fn destroy(state: *mut core::ffi::c_void) {
    if !state.is_null() {
        drop(unsafe { Box::from_raw(state as *mut Chorus) });
    }
}

/// Read the ring `frac` samples behind the write head (linear).
#[inline]
fn read_head(buf: &[f32; RING], wptr: usize, frac: f64) -> f32 {
    let frac = frac.clamp(0.0, (RING - 2) as f64);
    let f = wptr as f64 - 1.0 - frac;
    if f < 0.0 {
        return buf[0];
    }
    let d = f.floor() as usize;
    let fr = (f - d as f64) as f32;
    let i0 = d & RING_MASK;
    let i1 = d.wrapping_add(1) & RING_MASK;
    buf[i0] * (1.0 - fr) + buf[i1] * fr
}

/// v1 entry: mono chorus (the fixed tier-1 behaviour, L bank).
extern "C" fn process(state: *mut core::ffi::c_void, input: f32, params: *const f32) -> f32 {
    if state.is_null() {
        return input;
    }
    let mut or = input;
    let ol = process_st(state, input, input, params, 0.0, &mut or);
    (ol + or) * 0.5
}

/// v2 entry (no sidechain key is used).
extern "C" fn process_sc(
    state: *mut core::ffi::c_void,
    input: f32,
    params: *const f32,
    _sc: f32,
) -> f32 {
    process(state, input, params)
}

#[inline]
fn tap_ms(dt: f64, depth: f64, sin: f64, cos: f64, (ss, sc): (f64, f64)) -> f64 {
    let lfo = 0.5 - 0.5 * (cos * sc - sin * ss);
    dt + depth * lfo
}

/// The v3 stereo step: real pair in, real pair out.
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
    let state = state.cast::<Chorus>();
    // Never take &mut Chorus while the GUI can be reading history.
    let (st, capture, history) = unsafe { (&mut (*state).dsp, &mut (*state).capture, &(*state).history) };

    let rate = unsafe { *params.add(P_RATE) }.clamp(0.05, 8.0) as f64;
    let depth = unsafe { *params.add(P_DEPTH) }.clamp(0.0, 15.0) as f64;
    let base = unsafe { *params.add(P_BASE) }.clamp(0.0, 30.0) as f64;
    let feed = unsafe { *params.add(P_FEED) }.clamp(0.0, 0.9) as f64;
    let tone = unsafe { *params.add(P_TONE) }.clamp(400.0, 12000.0) as f64;
    let mix = unsafe { *params.add(P_MIX) }.clamp(0.0, 1.0) as f64;
    let out = unsafe { *params.add(P_OUT) }.clamp(0.0, 2.0) as f64;
    let voices = (unsafe { *params.add(P_VOICES) } as i32).clamp(1, MAX_VOICES as i32) as usize;
    let spread = unsafe { *params.add(P_SPREAD) }.clamp(0.0, 1.0) as f64;

    let li = if l.is_finite() { l as f64 } else { 0.0 };
    let ri = if r.is_finite() { r as f64 } else { 0.0 };
    let mid = (li + ri) * 0.5;
    let side = (li - ri) * 0.5;
    let sr = st.sr;

    // Slew the nominal delay (~5 ms) so base-slider drags glide. Depth
    // modulation moves the tap musically fast and is NOT slewed.
    let ks = st.slew_c;
    st.dt += (base - st.dt) * ks;

    // v230 k_* guards: LFO phase-step and tone pole ride knobs only.
    if rate != st.k_rate {
        st.k_rate = rate;
        st.rate_inc = TAU * rate / sr;
    }
    if tone != st.k_tone {
        st.k_tone = tone;
        st.tone_c = 1.0 - (-TAU * tone / sr).exp();
    }
    if spread != st.k_spread {
        st.k_spread = spread;
        let (sn, cs) = (spread * PI).sin_cos();
        st.sp_s = sn;
        st.sp_c = cs;
    }

    // LFO tap banks: `voices` taps per side, evenly spread over a half
    // turn inside each bank; the R bank offset by spread * PI. Reads
    // happen BEFORE the write (the head write must not self-feed).
    // v230 shared clock: one sin_cos per bank angle, per-voice steps via
    // the angle-sum identity on the create-time step table.
    st.phase = (st.phase + st.rate_inc) % TAU;
    let (sl, cl) = st.phase.sin_cos();
    let slr = sl * st.sp_c + cl * st.sp_s;
    let clr = cl * st.sp_c - sl * st.sp_s;
    let n = voices;
    let mut wetl = 0.0f64;
    let mut wetr = 0.0f64;
    let steps = &st.step_tab[n - 1][..n];
    for &step in steps {
        wetl += read_head(&st.buf, st.wptr, tap_ms(st.dt, depth, sl, cl, step) * 0.001 * sr) as f64;
        wetr += read_head(&st.buf, st.wptr, tap_ms(st.dt, depth, slr, clr, step) * 0.001 * sr) as f64;
    }
    wetl /= n as f64;
    wetr /= n as f64;

    // Sample the same tap law and live phase once per publication tick,
    // including the ring cap at unusually high sample rates. No scratch
    // writes or duplicate tap calculations on the closed-editor path.
    capture.record(history, || {
        let max_ms = ((RING - 2) as f64 * 1000.0 / sr).max(0.0);
        let mut taps = [f32::NAN; 2 * MAX_VOICES];
        for (i, &step) in steps.iter().enumerate() {
            taps[i] = tap_ms(st.dt, depth, sl, cl, step).clamp(0.0, max_ms) as f32;
            taps[i + MAX_VOICES] = tap_ms(st.dt, depth, slr, clr, step).clamp(0.0, max_ms) as f32;
        }
        taps
    });

    // Write the dry mid summed with the tone-filtered feedback. Tier-4:
    // the loop is DELAYED feedback (the tap average recirculates with
    // the tap delay as its period — the BBD chorus tail). The tier-1
    // code chased its own filter state and froze the loop at zero, so
    // the feedback slider did nothing at any value.
    let k = st.tone_c;
    st.lp += ((st.pwet as f64 - st.lp as f64) * k) as f32;
    let wr = (mid + st.lp as f64 * feed) as f32;
    st.buf[st.wptr & RING_MASK] = wr;
    st.pwet = ((wetl + wetr) * 0.5) as f32;
    st.wptr = (st.wptr + 1) & RING_MASK;

    // v125 FIX (card t_d201dfe7): the pair must be rebuilt as L=mid+side,
    // R=mid-side. The old form dropped `side` from L and ADDED it to R,
    // so the dry R literally was the LEFT input: mix=0 was no pass-through
    // and hard-panned sources vanished from their own channel (mono feeds
    // have side=0, which is why every mono pin kept passing).
    let dm = 1.0 - mix;
    let ol = ((mid + side) * dm + wetl * mix) * out;
    let orv = ((mid - side) * dm + wetr * mix) * out;
    if !(ol.is_finite() && orv.is_finite()) {
        st.lp = 0.0;
        st.pwet = 0.0;
        unsafe { *out_r = 0.0 };
        return 0.0;
    }
    unsafe { *out_r = orv as f32 };
    ol as f32
}

static PARAMS: [EffectParamV1; NPARAMS] = [
    EffectParamV1 { label: c"rate".as_ptr(), min: 0.05, max: 8.0, default: 0.8 },
    EffectParamV1 { label: c"depth ms".as_ptr(), min: 0.0, max: 15.0, default: 3.5 },
    EffectParamV1 { label: c"base ms".as_ptr(), min: 0.0, max: 30.0, default: 12.0 },
    EffectParamV1 { label: c"feedback".as_ptr(), min: 0.0, max: 0.9, default: 0.25 },
    EffectParamV1 { label: c"tone".as_ptr(), min: 400.0, max: 12000.0, default: 5500.0 },
    EffectParamV1 { label: c"mix".as_ptr(), min: 0.0, max: 1.0, default: 0.5 },
    EffectParamV1 { label: c"out".as_ptr(), min: 0.0, max: 2.0, default: 1.0 },
    EffectParamV1 { label: c"voices".as_ptr(), min: 1.0, max: 4.0, default: 2.0 },
    EffectParamV1 { label: c"spread".as_ptr(), min: 0.0, max: 1.0, default: 1.0 },
];

pub static DESC: EffectInfoV1 = EffectInfoV1 {
    abi: SLOOPER_EFFECT_ABI,
    name: c"Chorus Doubler".as_ptr(),
    author: c"slooper".as_ptr(),
    description:
        c"Modulated-delay chorus: wide at base 12+ ms, flanger at base 0-5 ms with high feedback. ABI v3: per-side tap banks (wide-ensemble spread).".as_ptr(),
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
// `process` drops the fraction, hence SLOOPER_PARAM_FLOOR.
#[repr(C)]
struct Labels<const N: usize>([*const core::ffi::c_char; N]);
// SAFETY: read-only statics of pointers to literals, shared one way.
unsafe impl<const N: usize> Sync for Labels<N> {}
static VOICE_LABELS: Labels<4> =
    Labels([c"1".as_ptr(), c"2".as_ptr(), c"3".as_ptr(), c"4".as_ptr()]);

static META: [ParamMetaV1; NPARAMS] = [
    ParamMetaV1 { unit: SLOOPER_UNIT_HZ, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_MS, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_MS, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_HZ, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_TIMES, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: SLOOPER_PARAM_FLOOR, step: 1.0, labels: VOICE_LABELS.0.as_ptr(), n_labels: 4 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
];

pub static DESC4: EffectInfoV4 = EffectInfoV4 {
    abi: SLOOPER_EFFECT_ABI_V4,
    name: c"Chorus Doubler".as_ptr(),
    author: c"slooper".as_ptr(),
    description:
        c"Modulated-delay chorus: wide at base 12+ ms, flanger at base 0-5 ms with high feedback. ABI v3: per-side tap banks (wide-ensemble spread).".as_ptr(),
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

// Reuse the shared history palette; the two extra voice tones also clear
// 3:1 across KIT_BG and the stock light/dark panels.
const VOICE_COLORS: [Rgba; MAX_VOICES] = [
    INPUT,
    OUTPUT,
    rgb(157, 117, 190), // 3.46:1
    rgb(199, 117, 80),  // 3.25:1
];

extern "C" fn viz_create(_sr: f64) -> *mut c_void {
    Box::into_raw(Box::new(core::ptr::null::<TapHistory>())).cast()
}

extern "C" fn viz_destroy(gui: *mut c_void) {
    // FxEditor keeps the instance alive until this callback has returned.
    let history = *unsafe { Box::from_raw(gui.cast::<*const TapHistory>()) };
    if let Some(history) = unsafe { history.as_ref() } {
        history.set_open(false);
    }
}

fn caption(api: &GuiApiV1, x: f32, y: f32, align: u32, [r, g, b, a]: Rgba, text: &CStr) {
    (api.text)(api.ctx, x, y, 12.0, align, r, g, b, a, text.as_ptr());
}

extern "C" fn viz_draw(gui: *mut c_void, state: *mut c_void, frame: *const GuiFrameV1, api: *const GuiApiV1) {
    if state.is_null() { return; }
    let (history, frame, api) = unsafe { (&(*state.cast::<Chorus>()).history, &*frame, &*api) };
    unsafe { *gui.cast::<*const TapHistory>() = history; }
    history.set_open(true);

    let [left, right, top, bottom] = [40.0, frame.width - 12.0, 55.0, frame.height - 24.0];
    let gap = 14.0;
    let width = (right - left - gap) * 0.5;
    let height = bottom - top;
    if width < 70.0 || height < 30.0 { return; }

    let frames = history.snapshot_points();
    caption(api, 10.0, 16.0, 0, AXIS, c"Delay (ms)");
    let mut x = 10.0 + (api.text_width)(api.ctx, 12.0, c"Delay (ms)".as_ptr()) + 18.0;
    for (text, color) in [c"Voice 1", c"Voice 2", c"Voice 3", c"Voice 4"].into_iter().zip(VOICE_COLORS) {
        caption(api, x, 16.0, 0, color, text);
        x += (api.text_width)(api.ctx, 12.0, text.as_ptr()) + 12.0;
    }
    for (row, text) in [c"45", c"30", c"15", c"0"].into_iter().enumerate() {
        caption(api, left - 7.0, top + height * (row as f32 / 3.0), 2, AXIS, text);
    }
    for (bank, title) in [c"Left", c"Right"].into_iter().enumerate() {
        let x = left + bank as f32 * (width + gap);
        let Some(plot) = LinearPlot::new([x, top, width, height], [0.0, 45.0]) else { return; };
        caption(api, x + width * 0.5, 36.0, 1, AXIS, title);
        caption(api, x, bottom + 12.0, 0, AXIS, c"3 s ago");
        caption(api, x + width, bottom + 12.0, 2, AXIS, c"Now");
        plot.draw_grid(api, [3, 3], GRID);
        for (voice, color) in VOICE_COLORS.into_iter().enumerate() {
            plot.draw_samples(api, &frames, bank * MAX_VOICES + voice, color);
        }
    }
}

static VIZ: EffectGuiV1 = EffectGuiV1 {
    abi: SLOOPER_EFFECT_GUI_ABI,
    want_width: 420.0,
    want_height: 200.0,
    create: viz_create,
    draw: viz_draw,
    destroy: viz_destroy,
};

#[no_mangle]
pub extern "C" fn slooper_effect_viz() -> *const EffectGuiV1 {
    &VIZ
}
