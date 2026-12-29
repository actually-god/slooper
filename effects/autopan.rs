// ============================================================ slooper ==
// autopan.rs — LFO pan + volume wheel over a stereo pair (the trim
// half is the track fader here). ABI v3 pair effect: the wheel shapes
// the pair the track pan then folds into the mix, so the image moves
// for REAL — on a mono channel the two output "pan wheels" animate
// the same way.
//
// Three LFO shapes drive a smooth equal-power pan angle; the volume
// wheel is a second LFO at another shape/rate mapped through an
// amplitude curve. `slew ms` glides the ratio changes so square wheels
// don't click.
//
// v126: `centre` biases the SHARED wheel angle (th = wheel + centre)
// and ONE equal-power law turns th into (gl, gr) — mirroring the engine
// pan_gains: equal power at every angle, centre = 1/sqrt2 per side,
// + = right like the track pan. Pre-v126 each side carried its own
// cent offset, which made `centre` a static gain kill/boost that never
// panned (cent=-1 muted the pair, cent=+1 hot-summed it to mono).
//
// v130: vol shape "hold" is a real sample & hold. Pre-v130 the latch
// tested `(th2 + 1e-12) < hold_th` with hold_th starting at 0.0 while
// th2 stays in [0,1) — never true, so `hold` kept its initial 1.0 and
// the volume wheel was DEAD at any depth/rate. Now every vol-LFO phase
// wrap latches a new deterministic LCG gain (classic stepped S&H
// waveform): piecewise-constant tremolo, exactly one new value per
// cycle, identical sequence every run. Both sides step together —
// `phase off` does not apply to hold.
//
// Params:
//   pan shape   — 0 sine / 1 tri / 2 square / 3 saw (quantised)
//   pan rate Hz — 0.005..24
//   pan depth   — 0..1 (0 = centre, 1 = full left/right)
//   centre      — image bias -1..1 (-1 = full left, +1 = full right)
//   phase off   — LFO phase offset 0..1 (L leads R; 0.5 = true L/R alternation)
//   vol shape   — 0 sine / 1 tri / 2 square / 3 saw
//                 / 4 hold (sample & hold: new stepped-random gain each
//                 vol-LFO cycle; L/R step together, phase off ignored)
//   vol rate Hz — 0.005..24
//   vol depth   — 0..1 tremolo depth
//   slew ms     — glide time for shape steps 1..200
//   gain        — output trim
//
// ABI v4 (tier 6): `host = song` drives BOTH wheels from the transport
// push (rates then mean cycles per beat) — the tempo-lock.
// host = free (default — pre-v4 sessions move not at all) keeps the
// free-running clocks. Param metadata renders pickers/units in the auto
// window (the scripted editor keeps its classic look + a host row).
// ---------------------------------------------------------------------------

include!("effect_api.rs");

use core::ffi::{c_void, CStr};
use level_history::{palette::{AXIS, GRID, INPUT as LEFT, OUTPUT as RIGHT}, DbPlot, History, PeakCapture, Peaks, Rgba, CAPACITY};

const NPARAMS: usize = 11;

struct St {
    dsp: Dsp,
    capture: PeakCapture,
    history: History,
}

// Only the audio callbacks borrow this state. The editor borrows History alone.
struct Dsp {
    sr: f64,
    th1: f64, // pan LFO phase (turns)
    th2: f64, // volume LFO phase
    gl: f32,  // slewed left pan gain
    gr: f32,  // slewed right pan gain
    hold: f32,
    // v130 hold (sample & hold) state, audio thread only:
    prev_th2: f64, // vol LFO phase one sample back (wrap = re-latch)
    sh_state: u32, // stepped-random LCG; fixed seed => replayable runs
    // Tier-6 sync state (audio thread only; see the ABI v4 contract).
    sync_beats: f64,
    sync_bps: f64,
    sync_playing: bool,
    sync_in: i64,
    sync_ready: bool,
    // v230 (OPT-R2, k_* guard idiom — effects/limiter.rs, f32::NAN
    // sentinels per v226 space_echo): the two LFO phase-steps (a division
    // each) and the slew one-pole (an exp) depend ONLY on knobs; they used
    // to run EVERY sample. The pan-wheel trig below stays per-sample — it
    // tracks the live wheel angle (an LFO value, not a coefficient).
    k_prate: f64,
    k_vrate: f64,
    k_slew: f64,
    inc1: f64,
    inc2: f64,
    slew_c: f32,
}

extern "C" fn create(sample_rate: f64) -> *mut c_void {
    let sr = if sample_rate <= 0.0 { 48000.0 } else { sample_rate };
    Box::into_raw(Box::new(St {
        dsp: Dsp {
            sr,
            th1: 0.0,
            th2: 0.0,
            gl: 1.0,
            gr: 1.0,
            hold: 1.0,
            prev_th2: f64::MAX, // sentinel: the FIRST sample latches immediately
            sh_state: 0x9E37_79B9,
            sync_beats: 0.0,
            sync_bps: 0.0,
            sync_playing: false,
            sync_in: 0,
            sync_ready: false,
            k_prate: f64::NAN,
            k_vrate: f64::NAN,
            k_slew: f64::NAN,
            inc1: 0.0,
            inc2: 0.0,
            slew_c: 1.0,
        },
        capture: PeakCapture::new(sr),
        history: History::new(),
    })).cast()
}

extern "C" fn destroy(state: *mut core::ffi::c_void) {
    if !state.is_null() {
        drop(unsafe { Box::from_raw(state as *mut St) });
    }
}

/// Tier-6: block-start transport push; process self-advances it.
extern "C" fn set_sync(state: *mut core::ffi::c_void, sync: *const SyncInfoV1) {
    if state.is_null() || sync.is_null() {
        return;
    }
    let s = unsafe { &mut (*state.cast::<St>()).dsp };
    let sy = unsafe { &*sync };
    if sy.abi == SLOOPER_SYNC_ABI && sy.sample_rate > 0.0 {
        s.sync_beats = if sy.pos_beats.is_finite() && sy.pos_beats >= 0.0 {
            sy.pos_beats
        } else {
            0.0
        };
        s.sync_bps = if sy.bpm > 0.0 && sy.bpm.is_finite() {
            sy.bpm / (60.0 * sy.sample_rate)
        } else {
            0.0
        };
        s.sync_playing = sy.playing != 0;
        s.sync_in = 0;
        s.sync_ready = true;
    }
}

#[inline]
fn fract01(x: f64) -> f64 {
    let f = x - x.floor();
    if f < 0.0 || !f.is_finite() {
        0.0
    } else {
        f
    }
}

/// The shape a saved value plays: the fraction is dropped, not rounded.
fn shape_of(v: f32, last: i32) -> i32 {
    (v as i32).clamp(0, last)
}

/// `host`: song above the midpoint.
fn host_on(v: f32) -> bool {
    v > 0.5
}

/// Shape evaluator: -1..1 (shape 4 = "hold" handled by the caller).
fn shape(k: i32, t: f64) -> f64 {
    match k {
        1 => {
            // triangle through -1 at t=0
            let x = if t < 0.5 { t * 2.0 } else { 2.0 - t * 2.0 };
            x * 2.0 - 1.0
        }
        2 => {
            if t < 0.5 {
                -1.0
            } else {
                1.0
            }
        }
        3 => t * 2.0 - 1.0,
        _ => {
            let tau = core::f64::consts::TAU;
            (t * tau - core::f64::consts::FRAC_PI_2).sin()
        }
    }
}

/// v1 entry / graceful fallback on a mono bus: the pan wheel has nothing
/// to pan ACROSS, but the volume wheel still works — apply only the
/// amplitude half.
extern "C" fn process(state: *mut core::ffi::c_void, input: f32, params: *const f32) -> f32 {
    if state.is_null() {
        return input;
    }
    let mut or = input;
    let ol = process_st(state, input, input, params, 0.0, &mut or);
    (ol + or) * 0.5
}

/// v2 entry: same half (the host has no pair; volume still applies).
extern "C" fn process_sc(
    state: *mut core::ffi::c_void,
    input: f32,
    params: *const f32,
    _sc: f32,
) -> f32 {
    process(state, input, params)
}

/// v3 stereo step: real pair through the wheels.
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
    let s = unsafe { &mut (*state.cast::<St>()).dsp };
    let sr = s.sr;

    let psh = shape_of(unsafe { *params.add(0) }, 3);
    let prate = unsafe { *params.add(1) }.clamp(0.005, 24.0) as f64;
    let pdep = unsafe { *params.add(2) }.clamp(0.0, 1.0) as f64;
    let cent = unsafe { *params.add(3) }.clamp(-1.0, 1.0) as f64;
    let phoff = unsafe { *params.add(4) }.clamp(0.0, 1.0);
    let vsh = shape_of(unsafe { *params.add(5) }, 4);
    let vrate = unsafe { *params.add(6) }.clamp(0.005, 24.0) as f64;
    let vdep = unsafe { *params.add(7) }.clamp(0.0, 1.0) as f64;
    let slew = (unsafe { *params.add(8) }.clamp(1.0, 200.0) / 1000.0) as f64;
    let gain = unsafe { *params.add(9) }.clamp(0.0, 2.0) as f32;
    let host = host_on(unsafe { *params.add(10) });

    // Wheel phases (sample-exact): free-running clocks, or the host
    // transport between pushes (tier 6; rates = cycles per beat there).
    let (th1, th2) = if host && s.sync_ready {
        let b = s.sync_beats + if s.sync_playing { s.sync_in as f64 * s.sync_bps } else { 0.0 };
        if s.sync_playing && s.sync_in < i64::MAX / 2 {
            s.sync_in += 1;
        }
        (fract01(b * prate), fract01(b * vrate))
    } else {
        if prate != s.k_prate {
            s.k_prate = prate;
            s.inc1 = prate / sr;
        }
        if vrate != s.k_vrate {
            s.k_vrate = vrate;
            s.inc2 = vrate / sr;
        }
        s.th1 += s.inc1;
        if s.th1 >= 1.0 {
            s.th1 -= 1.0;
        }
        s.th2 += s.inc2;
        if s.th2 >= 1.0 {
            s.th2 -= 1.0;
        }
        (s.th1, s.th2)
    };

    // v126: ONE shared wheel angle — the wheel swings the image around
    // `centre` (-1 = full L .. +1 = full R, the track-pan direction).
    // House pan law (mirrors engine pan_gains): one equal-power law for
    // both sides, so gl^2 + gr^2 = 1 at EVERY angle — biasing or
    // sweeping moves the image at constant loudness, never mutes and
    // never hot-sums.
    let w = shape(psh, th1); // -1..1
    let th = (w * pdep + cent).clamp(-1.0, 1.0);
    let a = (th * 0.5 + 0.5) * core::f64::consts::FRAC_PI_2; // 0..pi/2
    // One sincos computes BOTH equal-power gains with the same argument
    // reduction (sin_cos() returns exactly what separate sin()/cos() do).
    let (gr, gl) = a.sin_cos();
    let gl = gl as f32;
    let gr = gr as f32;

    // v130: sample & hold re-latches exactly once per vol-LFO cycle.
    // Wrap detection covers both clocks (free accumulators and the
    // host-sync fract); a transport seek/loop re-anchors the phase and
    // may re-latch once when the new fraction lands lower — measured
    // (ctypes 48k, six seek/loop offsets): the cost is one bounded gain
    // step (at most one full hold-range step), never a dropout, NaN,
    // or stall. Fixed-seed LCG: the same step sequence every instance,
    // replayable pins, no std::rand on the audio thread.
    if th2 < s.prev_th2 {
        s.sh_state = s.sh_state.wrapping_mul(1664525).wrapping_add(1013904223);
        s.hold = ((s.sh_state >> 8) as f32) * (1.0 / 16777216.0);
    }
    s.prev_th2 = th2;

    // Volume wheel (phase-offset L/R; hold steps both sides together).
    let t2l = th2;
    let t2r = (th2 as f32 + phoff).fract();
    let v2l = if vsh == 4 {
        s.hold // latched once per cycle just above (v130)
    } else {
        (shape(vsh, t2l).mul_add(0.5, 0.5)) as f32
    };
    let v2r = if vsh == 4 {
        v2l
    } else {
        (shape(vsh, t2r as f64).mul_add(0.5, 0.5)) as f32
    };
    let vol_l = 1.0 - vdep as f32 + vdep as f32 * v2l;
    let vol_r = 1.0 - vdep as f32 + vdep as f32 * v2r;

    // Slew gains (click-free squares) — one pole toward the targets.
    if slew != s.k_slew {
        s.k_slew = slew;
        s.slew_c = 1.0 - (-1.0 / (slew * sr)).exp() as f32;
    }
    let a = s.slew_c;
    s.gl += (gl - s.gl) * a;
    s.gr += (gr - s.gr) * a;

    let fl = s.gl * vol_l * l * gain;
    let fr = s.gr * vol_r * r * gain;

    let (fl, fr) = if !fl.is_finite() || !fr.is_finite() {
        s.gl = 0.0;
        s.gr = 0.0;
        (0.0, 0.0)
    } else {
        (fl, fr)
    };
    // Borrow the audio accumulator and shared history separately. The
    // closure doesn't run at all with the editor closed. Store L/R peaks
    // and a signed gain balance from the last sample of the same bucket;
    // the editor converts that balance back to an equal-power pan angle.
    let (capture, history) = unsafe { (&mut (*state.cast::<St>()).capture, &(*state.cast::<St>()).history) };
    capture.record_with_detector(history, || (
        Peaks { input: fl, output: fr, ..Peaks::default() },
        (s.gr - s.gl) / (s.gr + s.gl),
    ));
    unsafe { *out_r = fr };
    fl
}

// ===================== scripted editor ========================

extern "C" fn gui_create(_sample_rate: f64) -> *mut c_void {
    Box::into_raw(Box::new(core::ptr::null::<History>())).cast()
}

extern "C" fn gui_destroy(gs: *mut c_void) {
    if !gs.is_null() {
        let history = *unsafe { Box::from_raw(gs.cast::<*const History>()) };
        // FxEditor keeps the instance alive until this callback returns.
        if let Some(history) = unsafe { history.as_ref() } {
            history.set_open(false);
        }
    }
}

fn caption(api: &GuiApiV1, x: f32, y: f32, align: u32, [r, g, b, a]: Rgba, text: &CStr) {
    (api.text)(api.ctx, x, y, 12.0, align, r, g, b, a, text.as_ptr());
}

fn level_caption(rail: char, peak: Option<f32>) -> std::ffi::CString {
    let text = match peak {
        None => format!("{rail} -- dBFS"),
        Some(0.0) => format!("{rail} -inf dBFS"),
        Some(peak) => format!("{rail} {:.1} dBFS", 20.0 * peak.log10()),
    };
    std::ffi::CString::new(text).expect("ASCII level caption")
}

fn draw_pan_history(api: &GuiApiV1, history: &History, w: f32, h: f32) {
    // Leave the existing controls in place, and use only the canvas below.
    let [left, right, top, bottom] = [56.0, w - 16.0, 242.0, h - 52.0];
    if bottom - top < 36.0 { return; }
    let Some(plot) = DbPlot::new([left, top, right - left, bottom - top], [-1.0, 1.0]) else { return; };
    let frames = history.snapshot_with_readback(|peaks, balance| (peaks.input, peaks.output, balance));

    caption(api, 16.0, top - 18.0, 0, AXIS, c"Pan position");
    caption(api, left - 7.0, top, 2, AXIS, c"Right");
    caption(api, left - 7.0, (top + bottom) * 0.5, 2, AXIS, c"Center");
    caption(api, left - 7.0, bottom, 2, AXIS, c"Left");
    caption(api, left, bottom + 13.0, 0, AXIS, c"3 s ago");
    caption(api, right, bottom + 13.0, 2, AXIS, c"Now");
    plot.draw_grid(api, [3, 2], GRID);

    let [r, g, b, a] = AXIS;
    let mut xy = [0.0; CAPACITY * 2];
    let mut len = 0;
    let pad = CAPACITY - frames.len();
    let draw_segment = |xy: &[f32]| {
        if xy.len() >= 4 {
            (api.polyline)(api.ctx, xy.as_ptr(), (xy.len() / 2) as u32, 0, 1.6, r, g, b, a);
        }
    };
    for (i, &(_, _, balance)) in frames.iter().enumerate() {
        if !balance.is_finite() {
            draw_segment(&xy[..len]);
            len = 0;
            continue;
        }
        // atan((R-L)/(R+L)) == atan2(R,L) - pi/4 for positive gains.
        let pan = balance.atan() * (4.0 / core::f32::consts::PI);
        xy[len] = left + (right - left) * ((pad + i) as f32 / (CAPACITY - 1) as f32);
        xy[len + 1] = bottom - (bottom - top) * (pan * 0.5 + 0.5);
        len += 2;
    }
    if frames.len() == 1 && len == 2 {
        xy[2] = xy[0];
        xy[3] = xy[1];
        xy[0] -= (right - left) / (CAPACITY - 1) as f32;
        len = 4;
    }
    draw_segment(&xy[..len]);

    let level_y = bottom + 34.0;
    caption(api, 16.0, level_y, 0, AXIS, c"Output peaks");
    let latest = frames.last();
    caption(api, w * 0.42, level_y, 0, LEFT, &level_caption('L', latest.map(|p| p.0)));
    caption(api, right, level_y, 2, RIGHT, &level_caption('R', latest.map(|p| p.1)));
}

extern "C" fn gui_draw(
    gs: *mut c_void,
    state: *mut c_void,
    frame: *const GuiFrameV1,
    api: *const GuiApiV1,
) {
    if gs.is_null() || state.is_null() || frame.is_null() || api.is_null() {
        return;
    }
    let f = unsafe { &*frame };
    let api = unsafe { &*api };
    let c = api.ctx;
    let w = f.width;
    let h = f.height;
    (api.rect_filled)(c, 0.0, 0.0, w, h, 0.09, 0.10, 0.13, 1.0);

    let y0 = 14.0;
    let colw = (w - 48.0) * 0.5;
    let rh = 32.0;
    macro_rules! sl {
        ($k:expr, $col:expr, $row:expr, $min:expr, $max:expr, $lab:expr, $curve:expr) => {{
            let x = 16.0 + $col as f32 * (colw + 16.0);
            let y = y0 + $row as f32 * rh;
            let mut v = (api.get_param)(c, $k);
            if (api.slider)(c, x, y, colw, rh - 8.0, $lab, &mut v, $min, $max, $curve) != 0 {
                (api.set_param)(c, $k, v);
            }
        }};
    }
    // Named settings: a dropdown in the slot a slider would take.
    let pick = |k: u32, col: f32, row: f32, label: &CStr, names: &[_], index: u32| {
        let slot = [16.0 + col * (colw + 16.0), y0 + row * rh, colw, rh - 8.0];
        if let Some(i) = unsafe { gui_picker(api, slot, label, names, index) } {
            (api.set_param)(c, k, i as f32);
        }
    };
    let now = |k: u32| (api.get_param)(c, k);
    pick(0, 0.0, 0.0, c"pan shape", &PAN_SHAPES.0, shape_of(now(0), 3) as u32);
    pick(5, 1.0, 0.0, c"vol shape", &VOL_SHAPES.0, shape_of(now(5), 4) as u32);
    sl!(1, 0, 1, 0.005, 24.0, c"pan rate hz".as_ptr(), 0.0);
    sl!(6, 1, 1, 0.005, 24.0, c"vol rate hz".as_ptr(), 0.0);
    sl!(2, 0, 2, 0.0, 1.0, c"pan depth".as_ptr(), 1.0);
    sl!(7, 1, 2, 0.0, 1.0, c"vol depth".as_ptr(), 1.0);
    sl!(3, 0, 3, -1.0, 1.0, c"centre".as_ptr(), 1.0);
    sl!(4, 1, 3, 0.0, 1.0, c"phase off".as_ptr(), 1.0);
    sl!(8, 0, 4, 1.0, 200.0, c"slew ms".as_ptr(), 0.5);
    sl!(9, 1, 4, 0.0, 2.0, c"gain".as_ptr(), 1.0);
    pick(10, 0.0, 5.0, c"host", &HOST_LABELS.0, host_on(now(10)) as u32);

    let history = unsafe { &(*state.cast::<St>()).history };
    unsafe { *gs.cast::<*const History>() = history };
    history.set_open(true);
    draw_pan_history(api, history, w, h);
}

pub static GUI: EffectGuiV1 = EffectGuiV1 {
    abi: SLOOPER_EFFECT_GUI_ABI,
    want_width: 560.0,
    want_height: 400.0,
    create: gui_create,
    draw: gui_draw,
    destroy: gui_destroy,
};

static PARAMS: [EffectParamV1; NPARAMS] = [
    EffectParamV1 { label: c"pan shape".as_ptr(), min: 0.0, max: 3.0, default: 0.0 },
    EffectParamV1 { label: c"pan rate hz".as_ptr(), min: 0.005, max: 24.0, default: 1.5 },
    EffectParamV1 { label: c"pan depth".as_ptr(), min: 0.0, max: 1.0, default: 0.8 },
    EffectParamV1 { label: c"centre".as_ptr(), min: -1.0, max: 1.0, default: 0.0 },
    EffectParamV1 { label: c"phase off".as_ptr(), min: 0.0, max: 1.0, default: 0.0 },
    EffectParamV1 { label: c"vol shape".as_ptr(), min: 0.0, max: 4.0, default: 0.0 },
    EffectParamV1 { label: c"vol rate hz".as_ptr(), min: 0.005, max: 24.0, default: 1.5 },
    EffectParamV1 { label: c"vol depth".as_ptr(), min: 0.0, max: 1.0, default: 0.0 },
    EffectParamV1 { label: c"slew ms".as_ptr(), min: 1.0, max: 200.0, default: 8.0 },
    EffectParamV1 { label: c"gain".as_ptr(), min: 0.0, max: 2.0, default: 1.0 },
    EffectParamV1 { label: c"host".as_ptr(), min: 0.0, max: 1.0, default: 0.0 },
];

// Tier-6 param metadata (auto window): shape pickers, units, host switch.
#[repr(C)]
struct Labels<const N: usize>([*const core::ffi::c_char; N]);
// SAFETY: read-only statics of pointers to literals, shared one way.
unsafe impl<const N: usize> Sync for Labels<N> {}

static PAN_SHAPES: Labels<4> =
    Labels([c"sine".as_ptr(), c"tri".as_ptr(), c"square".as_ptr(), c"saw".as_ptr()]);
static VOL_SHAPES: Labels<5> = Labels([
    c"sine".as_ptr(),
    c"tri".as_ptr(),
    c"square".as_ptr(),
    c"saw".as_ptr(),
    c"hold".as_ptr(),
]);
static HOST_LABELS: Labels<2> = Labels([c"free".as_ptr(), c"song".as_ptr()]);

static META: [ParamMetaV1; NPARAMS] = [
    ParamMetaV1 { unit: 0, flags: SLOOPER_PARAM_FLOOR, step: 0.0, labels: PAN_SHAPES.0.as_ptr(), n_labels: 4 },
    ParamMetaV1 { unit: SLOOPER_UNIT_HZ, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: SLOOPER_PARAM_FLOOR, step: 0.0, labels: VOL_SHAPES.0.as_ptr(), n_labels: 5 },
    ParamMetaV1 { unit: SLOOPER_UNIT_HZ, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_MS, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: HOST_LABELS.0.as_ptr(), n_labels: 2 },
];

static DESC_TXT: &core::ffi::CStr =
    c"LFO pan + volume wheels. Equal-power pan, phase-offset tremolo, slewed squares. ABI v3. ABI v4: host = song locks both wheels to the transport (rates = cycles per beat).";

pub static DESC: EffectInfoV1 = EffectInfoV1 {
    abi: SLOOPER_EFFECT_ABI,
    name: c"Auto Pan".as_ptr(),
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
    name: c"Auto Pan".as_ptr(),
    author: c"slooper".as_ptr(),
    description: DESC_TXT.as_ptr(),
    n_params: NPARAMS as u32,
    params: PARAMS.as_ptr(),
    create,
    destroy,
    process,
    process_sc: Some(process_sc),
    process_st: Some(process_st),
    stereo: 1,
    set_sync: Some(set_sync),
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

#[no_mangle]
pub extern "C" fn slooper_effect_gui() -> *const EffectGuiV1 {
    &GUI
}
