// ============================================================ slooper ==
// flanger.rs — modulated short-delay flanger with a "voices" unison
// stack (the flanger + unison-flange duties consolidated in one box).
//
// Each voice is the same comb with a phase-offset sine LFO; N voices with
// even phase spreading produce the thick flanged-unison sound.
//
// TIER-4 FIX (2026-11-06): the ring reads used ABSOLUTE slots
// (`sidx(d)`) instead of write-head-relative positions. The taps then
// swept the whole ring once per wrap instead of holding a constant
// delay — the feedback loop starved and an impulse came out as
// (dry * (1−mix)) plus a slow smear. Same bug class as delay.rs (see
// its header for the full post-mortem). Reads are head-relative now, the
// base time is slew-limited, and the NaN path no longer wipes 256 KB of
// ring per bad sample (the loop self-heals once filters are clean).
// `tier4_feedback_loops_ring` pins that the comb actually rings.
//
// TIER-5 (ABI v3): stereo flanger over ONE shared comb — the ring stores
// the mid, each side reads its voice taps at its own LFO phase, and the
// R bank is offset by `spread` (0..1 of a sweep cycle). A centre source
// therefore flanges with opposite-sweep sides (decorrelated comb tail)
// while the LEFT path is the exact tier-4 mono circuit — the v1 fallback
// returns it, so the tier-4 structure pins keep measuring it unchanged.
// spread = 0 → identical taps both sides → bit-exact mono for identical
// inputs. Params 0..6 are sticky (tier 1/4); `spread` (7) was APPENDED.
include!("effect_api.rs");

use core::ffi::{c_void, CStr};
use core::sync::atomic::{AtomicU64, Ordering::Relaxed};
use level_history::{DbPlot, Rgba};
use level_history::palette::{AXIS, GRID, INPUT as LEFT, OUTPUT as RIGHT};

const NPARAMS: usize = 8;
const P_RATE: usize = 0; //   0.02..8 Hz
const P_DEPTH: usize = 1; //  0..1 (of 8 ms swing)
const P_BASE: usize = 2; //   0.2..10 ms base delay
const P_FB: usize = 3; //    0..0.9
const P_VOICES: usize = 4; // 1..4 comb voices
const P_MIX: usize = 5; //   0..1
const P_OUT: usize = 6;
const P_SPREAD: usize = 7; // 0..1 LFO phase offset of the R taps (tier 5)

const MAXD: usize = 65536; // power-of-two ring mask (>= 500 ms at 48k+)

struct St {
    audio: Audio,
    comb: CombSnapshot,
}

struct Audio {
    sr: f64,
    buf: Vec<f32>,
    widx: usize,
    phase: f64,
    /// Slew-limited nominal delay in ms (tier-4: zipper-click guard).
    bt: f64,
    // v230 (OPT-R2): the base-time slew pole is SAMPLE-RATE ONLY — create().
    slew_c: f64,
    // v230 k_* guards (effects/limiter.rs idiom, NAN sentinel): the LFO
    // phase-step (a division per frame) rides the rate knob.
    k_rate: f64,
    rate_inc: f64,
    // v230 shared-clock trig (v226 space_echo comb pattern): ONE sin_cos
    // per bank angle per frame replaces up to 8 per-voice sin()s; the
    // voices-guarded table holds (sin, cos) of the even spread
    // vi/voices turns x TAU. Angle sum: sin(a+b) = sin a cos b + cos a sin b.
    k_voices: f32,
    voice_tab: [(f64, f64); 4],
}

extern "C" fn create(sample_rate: f64) -> *mut core::ffi::c_void {
    let sr = if sample_rate <= 0.0 { 48000.0 } else { sample_rate };
    Box::into_raw(Box::new(St {
        audio: Audio {
            sr,
            buf: vec![0.0f32; MAXD],
            widx: 0,
            phase: 0.0,
            bt: 1.8,
            slew_c: 1.0 - (-core::f64::consts::TAU * 35.0 / sr).exp(),
            k_rate: f64::NAN,
            rate_inc: 0.0,
            k_voices: f32::NAN,
            voice_tab: [(0.0, 1.0); 4],
        },
        comb: CombSnapshot(AtomicU64::new(0)),
    })) as *mut core::ffi::c_void
}

extern "C" fn destroy(state: *mut core::ffi::c_void) {
    if !state.is_null() {
        drop(unsafe { Box::from_raw(state as *mut St) });
    }
}

#[inline]
fn sidx(v: i64) -> usize {
    // negative-safe index into the ring
    ((v % MAXD as i64) + MAXD as i64) as usize % MAXD
}

#[inline]
fn read_lin(buf: &[f32], widx: usize, frac: f64) -> f32 {
    // Linear-interpolated read `frac` samples BEHIND the write head.
    // (Tier-1 read buf[d] absolutely — see the file header; keep this
    // head-relative or the flanger stops being a flanger.)
    let frac = frac.max(1.0);
    let p = widx as f64 - frac;
    if p < 1.0 {
        return 0.0;
    }
    let d = p.floor();
    let f = p - d;
    let di = d as i64;
    let i0 = sidx(di);
    let i1 = sidx(di + 1);
    let a = buf[i0] as f64;
    let b = buf[i1] as f64;
    (a + (b - a) * f) as f32
}

/// The v3 stereo step: one shared feedback comb written with the mid,
/// voice taps read per side with a `spread`-offset LFO on the R bank.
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
    // Borrow only the audio fields mutably; draw may hold &comb.
    let state = state.cast::<St>();
    let s = unsafe { &mut (*state).audio };
    let rate = unsafe { *params.add(P_RATE) } as f64;
    let depth = unsafe { *params.add(P_DEPTH) } as f64;
    let base = unsafe { *params.add(P_BASE) } as f64;
    let fb = unsafe { *params.add(P_FB) } as f64;
    let voices_p = unsafe { *params.add(P_VOICES) };
    let voices = (voices_p as i32).clamp(1, 4) as usize;
    let mix = unsafe { *params.add(P_MIX) } as f64;
    let out = unsafe { *params.add(P_OUT) } as f64;
    let spread = (unsafe { *params.add(P_SPREAD) } as f64).clamp(0.0, 1.0);

    let xl = l as f64;
    let xr = r as f64;
    if !(xl.is_finite() && xr.is_finite()) {
        // Re-anchor the slewed time so the first clean sample does not
        // chase a stale target; the ring drains itself within one loop.
        s.bt = base.max(0.2) as f64;
        unsafe { *out_r = 0.0 };
        return 0.0;
    }

    // Slew the nominal delay (~5 ms) so base-slider drags glide instead
    // of stepping every tap by whole samples.
    let ks = s.slew_c;
    s.bt += (base.max(0.2) - s.bt) * ks;
    let bt = s.bt.max(0.15);

    // Write the mid (with feedback read head-relative one base-delay
    // back). For identical sides (l == r) the mid IS the tier-4 mono
    // write — the comb behaves exactly like the historical circuit.
    let xm = (xl + xr) * 0.5;
    let w = MAXD - 1;
    let wr = (s.widx & w) as usize;
    s.buf[wr] = (xm + read_lin(&s.buf, s.widx, bt * 0.001 * s.sr) as f64 * fb) as f32;
    s.widx = s.widx.wrapping_add(1);

    if rate != s.k_rate {
        s.k_rate = rate;
        s.rate_inc = rate / s.sr;
    }
    s.phase += s.rate_inc;
    if s.phase > 1.0 {
        s.phase -= (s.phase as i64) as f64;
    }

    // Sum modulated voices with even phase spreading; the R bank is
    // offset by `spread` (one clock, two read heads — never drift).
    // v230 shared clock: ONE sin_cos per bank base angle; each voice's
    // even spread rides the voices-guarded (sin, cos) table via the
    // angle-sum identity (v226 space_echo pattern; LSB reassociation,
    // goldened by v230 pins).
    if voices_p != s.k_voices {
        s.k_voices = voices_p;
        for vi in 0..voices {
            s.voice_tab[vi] = (vi as f64 / voices as f64 * core::f64::consts::TAU).sin_cos();
        }
    }
    let swing_ms = depth * 8.0;
    let mut wet = [0.0f64; 2];
    for (side, wett) in wet.iter_mut().enumerate() {
        let off = if side == 1 { spread } else { 0.0 };
        let mut ph0 = s.phase + off;
        if ph0 > 1.0 {
            ph0 -= 1.0;
        }
        let (s0, c0) = (ph0 * core::f64::consts::TAU).sin_cos();
        for vi in 0..voices {
            let (vs, vc) = s.voice_tab[vi];
            let modu = 0.5 + 0.5 * (s0 * vc + c0 * vs);
            let dms = bt + modu * swing_ms;
            *wett += read_lin(&s.buf, s.widx, dms.max(0.15) * 0.001 * s.sr) as f64;
        }
        *wett /= voices as f64;
    }

    if s.widx & 255 == 0 {
        unsafe { &(*state).comb }.publish(s.phase, bt);
    }

    let ol = (xl * (1.0 - mix) + wet[0] * mix) * out;
    let or = (xr * (1.0 - mix) + wet[1] * mix) * out;
    if !ol.is_finite() {
        unsafe { *out_r = 0.0 };
        return 0.0;
    }
    if !or.is_finite() {
        unsafe { *out_r = 0.0 };
        return ol.clamp(-2.5, 2.5) as f32;
    }
    unsafe { *out_r = or.clamp(-2.5, 2.5) as f32 };
    ol.clamp(-2.5, 2.5) as f32
}

/// v1 entry / graceful fallback: the LEFT side of the pair path — with
/// l == r the mid IS x and the L taps carry the tier-4 phase, so this is
/// the historical mono circuit bit-for-bit.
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
    EffectParamV1 { label: c"rate".as_ptr(), min: 0.02, max: 8.0, default: 0.22 },
    EffectParamV1 { label: c"depth".as_ptr(), min: 0.0, max: 1.0, default: 0.7 },
    EffectParamV1 { label: c"base ms".as_ptr(), min: 0.2, max: 10.0, default: 1.8 },
    EffectParamV1 { label: c"feedback".as_ptr(), min: 0.0, max: 0.9, default: 0.6 },
    EffectParamV1 { label: c"voices".as_ptr(), min: 1.0, max: 4.0, default: 3.0 },
    EffectParamV1 { label: c"mix".as_ptr(), min: 0.0, max: 1.0, default: 0.5 },
    EffectParamV1 { label: c"out".as_ptr(), min: 0.0, max: 2.0, default: 1.0 },
    EffectParamV1 { label: c"spread".as_ptr(), min: 0.0, max: 1.0, default: 0.5 },
];

const DESC_TEXT: &core::ffi::CStr =
    c"Modulated comb flanger with 1-4 phase-spread voices (phase-spread unison), feedback and tone-friendly delay range. ABI v3: shared comb, opposite-sweep sides (spread).";

pub static DESC: EffectInfoV1 = EffectInfoV1 {
    abi: SLOOPER_EFFECT_ABI,
    name: c"Flanger".as_ptr(),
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
// `process` drops the fraction, hence SLOOPER_PARAM_FLOOR.
#[repr(C)]
struct Labels<const N: usize>([*const core::ffi::c_char; N]);
// SAFETY: read-only statics of pointers to literals, shared one way.
unsafe impl<const N: usize> Sync for Labels<N> {}
static VOICE_LABELS: Labels<4> =
    Labels([c"1".as_ptr(), c"2".as_ptr(), c"3".as_ptr(), c"4".as_ptr()]);

static META: [ParamMetaV1; NPARAMS] = [
    ParamMetaV1 { unit: SLOOPER_UNIT_HZ, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_MS, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: SLOOPER_PARAM_FLOOR, step: 1.0, labels: VOICE_LABELS.0.as_ptr(), n_labels: 4 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_TIMES, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
];

pub static DESC4: EffectInfoV4 = EffectInfoV4 {
    abi: SLOOPER_EFFECT_ABI_V4,
    name: c"Flanger".as_ptr(),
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

// One atomic word gives the editor a coherent phase/base pair. The upper
// 16 bits identify the editor session (odd = open), the low two 24-bit
// fields hold phase and base delay. A zero base field means no sample yet.
// Compare/exchange prevents a pending audio write from reviving a closed
// editor or painting a sample from a previous editor session.
struct CombSnapshot(AtomicU64);

impl CombSnapshot {
    const SESSION_STEP: u64 = 1 << 48;
    const SESSION_MASK: u64 = u64::MAX << 48;
    const FIELD_MASK: u64 = (1 << 24) - 1;
    const PHASE_SCALE: f64 = (1 << 23) as f64;
    const BASE_SCALE: f64 = (1 << 19) as f64;

    // Only the UI thread changes the session. Clear the payload on both edges.
    fn next_session(&self) {
        let session = self.0.load(Relaxed) & Self::SESSION_MASK;
        self.0.store(session.wrapping_add(Self::SESSION_STEP), Relaxed);
    }

    fn publish(&self, phase: f64, base_ms: f64) {
        let prev = self.0.load(Relaxed);
        if prev & Self::SESSION_STEP == 0 { return; }
        let phase = (phase * Self::PHASE_SCALE) as u64 & Self::FIELD_MASK;
        let base = (base_ms * Self::BASE_SCALE) as u64 & Self::FIELD_MASK;
        let next = (prev & Self::SESSION_MASK) | (phase << 24) | base;
        let _ = self.0.compare_exchange(prev, next, Relaxed, Relaxed);
    }

    fn latest(&self) -> Option<(f64, f64)> {
        let word = self.0.load(Relaxed);
        let base = word & Self::FIELD_MASK;
        (base != 0).then(|| (
            ((word >> 24) & Self::FIELD_MASK) as f64 / Self::PHASE_SCALE,
            base as f64 / Self::BASE_SCALE,
        ))
    }
}

extern "C" fn viz_create(_sr: f64) -> *mut c_void {
    Box::into_raw(Box::new(core::ptr::null::<CombSnapshot>())).cast()
}

extern "C" fn viz_destroy(gui: *mut c_void) {
    // The bridge keeps the audio instance alive through this callback.
    let comb = *unsafe { Box::from_raw(gui.cast::<*const CombSnapshot>()) };
    if let Some(comb) = unsafe { comb.as_ref() } { comb.next_session(); }
}

// D(d,w) = (1-frac(d))*z^-floor(d) + frac(d)*z^-(floor(d)+1).
// Model the *linear interpolation*, not an ideal fractional delay;
// the difference is visible near Nyquist.
fn delay_response(samples: f64, w: f64) -> [f64; 2] {
    let n = samples.floor();
    let f = samples - n;
    let (s0, c0) = (-w * n).sin_cos();
    let (s1, c1) = (-w * (n + 1.0)).sin_cos();
    [c0 + (c1 - c0) * f, s0 + (s1 - s0) * f]
}

fn response_db(w: f64, base: f64, taps: &[f64], fb: f64, mix: f64, out: f64) -> f32 {
    let [fr, fi] = delay_response(base, w);
    let (dr, di) = (1.0 - fb * fr, -fb * fi);
    let (mut wr, mut wi) = (0.0, 0.0);
    for &tap in taps {
        let [r, i] = delay_response(tap, w);
        wr += r;
        wi += i;
    }
    let wet = mix / taps.len() as f64;
    // Center input: H = out * ((1-mix) + mix * wet_bank / (1-fb * D(base))).
    let mag = ((1.0 - mix) * dr + wet * wr).hypot((1.0 - mix) * di + wet * wi)
        / dr.hypot(di) * out;
    dsp::db(mag as f32)
}

fn caption(api: &GuiApiV1, x: f32, y: f32, align: u32, [r, g, b, a]: Rgba, text: &CStr) {
    (api.text)(api.ctx, x, y, 12.0, align, r, g, b, a, text.as_ptr());
}

extern "C" fn viz_draw(gui: *mut c_void, state: *mut c_void, frame: *const GuiFrameV1, api: *const GuiApiV1) {
    if state.is_null() { return; }
    let (comb, frame, api) = unsafe { (&(*state.cast::<St>()).comb, &*frame, &*api) };
    let attached = unsafe { &mut *gui.cast::<*const CombSnapshot>() };
    if attached.is_null() {
        *attached = comb;
        comb.next_session();
    }
    let sr = frame.sample_rate;
    let low_hz = 20.0;
    let high_hz = (sr * 0.5).min(20_000.0);
    if !sr.is_finite() || high_hz <= low_hz { return; }

    let [left, right, top, bottom] = [43.0, frame.width - 24.0, 46.0, frame.height - 24.0];
    let width = right - left;
    let height = bottom - top;
    // The feedback and output knobs together can reach almost +26 dB.
    let Some(plot) = DbPlot::new([left, top, width, height], [-36.0, 36.0]) else { return; };
    let y_at = |db: f32| top + height * ((36.0 - db) / 72.0).clamp(0.0, 1.0);
    let log_span = (high_hz / low_hz).ln();
    let x_at = |hz: f64| left + width * ((hz / low_hz).ln() / log_span) as f32;
    let param = |k| f64::from((api.get_param)(api.ctx, k as u32));
    let snapshot = comb.latest();
    let (phase, base_ms) = snapshot.unwrap_or_else(|| (0.0, param(P_BASE).max(0.2)));

    caption(api, 10.0, 14.0, 0, AXIS, c"Comb response");
    if snapshot.is_none() { caption(api, right, 14.0, 2, AXIS, c"Preview"); }
    caption(api, 10.0, 32.0, 0, AXIS, c"dB");
    caption(api, left, 32.0, 0, LEFT, c"Left");
    caption(api, left + 42.0, 32.0, 0, RIGHT, c"Right");
    caption(api, right, 32.0, 2, AXIS, c"Centered input");
    plot.draw_grid(api, [0, 6], GRID);
    for (db, text) in [(36.0, c"+36"), (24.0, c"+24"), (12.0, c"+12"), (0.0, c"0"), (-12.0, c"-12"), (-24.0, c"-24"), (-36.0, c"-36")] {
        caption(api, left - 7.0, y_at(db), 2, AXIS, text);
    }
    let [r, g, b, a] = GRID;
    for (hz, text) in [(20.0, c"20 Hz"), (200.0, c"200"), (2_000.0, c"2 kHz"), (20_000.0, c"20 kHz")] {
        if hz > high_hz { break; }
        let x = x_at(hz);
        (api.line)(api.ctx, x, top, x, bottom, 1.0, r, g, b, a);
        caption(api, x, bottom + 12.0, 1, AXIS, text);
    }
    if high_hz < 20_000.0 {
        (api.line)(api.ctx, right, top, right, bottom, 1.0, r, g, b, a);
        if let Ok(text) = std::ffi::CString::new(format!("{high_hz:.0} Hz")) {
            caption(api, right, bottom + 12.0, 2, AXIS, &text);
        }
    }

    let voices = (param(P_VOICES) as i32).clamp(1, 4) as usize;
    let swing = param(P_DEPTH) * 8.0;
    let spread = param(P_SPREAD).clamp(0.0, 1.0);
    let fb = param(P_FB);
    let mix = param(P_MIX);
    let out = param(P_OUT);
    let base = (base_ms * 0.001 * sr).max(1.0);
    let tau = core::f64::consts::TAU;
    for (offset, [r, g, b, a]) in [(0.0, LEFT), (spread, RIGHT)] {
        let mut taps = [0.0; 4];
        for (i, tap) in taps[..voices].iter_mut().enumerate() {
            let turn = phase + offset + i as f64 / voices as f64;
            let dms = base_ms + (0.5 + 0.5 * (turn * tau).sin()) * swing;
            // The wet read happens *after* the head increment: the sample
            // just written is z^0 and a tap of one reads that same sample.
            *tap = (dms.max(0.15) * 0.001 * sr).max(1.0) - 1.0;
        }
        // Dense enough to resolve the upper notches at maximum delay, while
        // preserving log-spaced detail at the low end. GUI thread only.
        const STEPS: usize = 320;
        let mut xy = Vec::with_capacity(2 * (STEPS + 1601));
        xy.extend_from_slice(&[left, y_at(response_db(tau * low_hz / sr, base, &taps[..voices], fb, mix, out))]);
        let mut from = low_hz;
        for i in 1..=STEPS {
            let to = if i == STEPS { high_hz } else { low_hz * (log_span * i as f64 / STEPS as f64).exp() };
            let n = ((to - from) / 12.5).ceil() as usize;
            for j in 1..=n {
                let hz = from + (to - from) * j as f64 / n as f64;
                let db = response_db(tau * hz / sr, base, &taps[..voices], fb, mix, out);
                xy.extend_from_slice(&[x_at(hz), y_at(db)]);
            }
            from = to;
        }
        (api.polyline)(api.ctx, xy.as_ptr(), (xy.len() / 2) as u32, 0, 1.4, r, g, b, a);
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
