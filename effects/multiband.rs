// ============================================================ slooper ==
// multiband.rs — three-band split dynamics: low/mid/high crossovers
// with independent compressor + output gain per band, plus a limiter
// per band for maximising.
//
// Crossovers are Linkwitz-Riley (2nd-order Butterworth pairs) — the summed
// output stays near flat, which is what mastering needs. Each band runs a
// peak-envelope compressor/limiter; bands are recombined and trimmed.
//
// v207 (MIX-SC-3): `ext sc` (0..1) blends this slot's sidechain key row
// into EVERY band detector: det = (1-amt)*|band| + amt*|key| — a single
// external key ducks/maximises all three bands (standard ext-SC
// multiband). Sources are picked per slot (mixer SC popup,
// docs/SIDECHAIN.md § per-consumer); amt = 0 is bit-exact pre-v207.
// Pure v2 SC shape (process_sc, no process_st) so the loader flags this
// script sidechain-capable and the slot picker appears.
include!("effect_api.rs");

use core::ffi::{c_void, CStr};
use level_history::{DbPlot, History, PeakCapture, Peaks, Rgba};

const NPARAMS: usize = 15;
// Crossovers
const P_LO: usize = 0; //   40..800   Hz  low/mid
const P_HI: usize = 1; //   1000..8000 Hz mid/high
// Per band: threshold + gain; ratio/attack/release shared across bands.
const P_THR_LO: usize = 2;
const P_THR_MID: usize = 3;
const P_THR_HI: usize = 4;
const P_GAIN_LO: usize = 5;
const P_GAIN_MID: usize = 6;
const P_GAIN_HI: usize = 7;
const P_RATIO: usize = 8; // 1..12
const P_ATT: usize = 9; //  0.05..50 ms
const P_REL: usize = 10; // 5..800 ms
const P_MIX: usize = 11; // 0..1
const P_OUT: usize = 12; //  0..2
const P_MODE: usize = 13; // 0..1 0 = compress down, 1 = maximise (limit up)
const P_EXT_SC: usize = 14; // 0..1 band-detector key blend (v207, appended)

/// A 2nd-order Butterworth section (low or high). Coefficients recomputed
/// only when the crossover frequency moves.
// v352: the DF1 biquad + NaN-reset run() moved to the shared
// `dsp::DspBiquad` (byte-identical laws); butter_lp/butter_hp below still
// build the coefficients field-by-field.
type Biquad = dsp::DspBiquad;

fn butter_lp(fc: f64, sr: f64) -> Biquad {
    let w = (core::f64::consts::TAU * fc / sr).min(core::f64::consts::PI * 0.95);
    let (sn, cs) = w.sin_cos();
    let q = core::f64::consts::FRAC_1_SQRT_2; // 0.7071 Butterworth
    let alpha = dsp::rbj_alpha(sn, q);
    let a0 = 1.0 + alpha;
    Biquad {
        b0: ((1.0 - cs) / 2.0) / a0,
        b1: (1.0 - cs) / a0,
        b2: ((1.0 - cs) / 2.0) / a0,
        a1: (-2.0 * cs) / a0,
        a2: (1.0 - alpha) / a0,
        x1: 0.0,
        x2: 0.0,
        y1: 0.0,
        y2: 0.0,
    }
}

fn butter_hp(fc: f64, sr: f64) -> Biquad {
    let w = (core::f64::consts::TAU * fc / sr).min(core::f64::consts::PI * 0.95);
    let (sn, cs) = w.sin_cos();
    let q = core::f64::consts::FRAC_1_SQRT_2;
    let alpha = dsp::rbj_alpha(sn, q);
    let a0 = 1.0 + alpha;
    Biquad {
        b0: ((1.0 + cs) / 2.0) / a0,
        b1: (-(1.0 + cs)) / a0,
        b2: ((1.0 + cs) / 2.0) / a0,
        a1: (-2.0 * cs) / a0,
        a2: (1.0 - alpha) / a0,
        x1: 0.0,
        x2: 0.0,
        y1: 0.0,
        y2: 0.0,
    }
}

/// Peak-envelope compressor for one band.
#[derive(Clone, Copy)]
struct Band {
    env: f64,
    gain: f64,
}

impl Band {
    /// `key`/`amt`: v207 external-key blend into this band's follower
    /// target — (1-amt)*|x| + amt*|key|. amt = 0 keeps the |x| path
    /// untouched (bit-exact pre-v207).
    fn run(&mut self, x: f64, thr: f64, ratio: f64, c_att: f64, c_rel: f64, maxim: bool, key: f64, amt: f64) -> f64 {
        let a = x.abs();
        let a = if amt > 0.0 { a + (key - a) * amt } else { a };
        if a > self.env {
            self.env += (a - self.env) * (1.0 - c_att);
        } else {
            self.env += (a - self.env) * (1.0 - c_rel);
        }
        if !self.env.is_finite() {
            self.env = 0.0;
        }
        let target = if maxim {
            // Maximise: push UP to the threshold floor (expander-ish), then
            // the shared soft ceiling catches peaks.
            if self.env < thr && self.env > 1e-6 {
                (thr / self.env).min(8.0)
            } else {
                1.0
            }
        } else if self.env > thr && thr > 1e-6 {
            ((thr / self.env).powf(1.0 - 1.0 / ratio.max(1.0001))).max(0.01)
        } else {
            1.0
        };
        let gc = if target < self.gain { c_att } else { c_rel };
        self.gain += (target - self.gain) * (1.0 - gc.clamp(0.0, 0.999999));
        if !self.gain.is_finite() {
            self.gain = 1.0;
        }
        x * self.gain
    }
}

struct St {
    sr: f64,
    lo1: Biquad,
    lo2: Biquad, // LR = two Butterworth sections
    hp1: Biquad,
    hp2: Biquad,
    b2lo1: Biquad, // mid split stage 2 (high side split again at hi)
    b2lo2: Biquad,
    b2hi1: Biquad,
    b2hi2: Biquad,
    k_lo: f32,
    k_hi: f32,
    lo_env: Band,
    mid_env: Band,
    hi_env: Band,
    c_att: f64,
    c_rel: f64,
    k_att: f32,
    k_rel: f32,
}

struct Multiband {
    dsp: St,
    captures: [PeakCapture; 3],
    histories: [History; 3],
}

extern "C" fn create(sample_rate: f64) -> *mut core::ffi::c_void {
    let sr = if sample_rate <= 0.0 { 48000.0 } else { sample_rate };
    let f1 = 160.0f64;
    let f2 = 3000.0f64;
    let st = St {
        sr,
        lo1: butter_lp(f1, sr),
        lo2: butter_lp(f1, sr),
        hp1: butter_hp(f1, sr),
        hp2: butter_hp(f1, sr),
        b2lo1: butter_lp(f2, sr),
        b2lo2: butter_lp(f2, sr),
        b2hi1: butter_hp(f2, sr),
        b2hi2: butter_hp(f2, sr),
        k_lo: f1 as f32,
        k_hi: f2 as f32,
        lo_env: Band { env: 0.0, gain: 1.0 },
        mid_env: Band { env: 0.0, gain: 1.0 },
        hi_env: Band { env: 0.0, gain: 1.0 },
        c_att: tc(3.0, sr),
        c_rel: tc(120.0, sr),
        k_att: 3.0,
        k_rel: 120.0,
    };
    Box::into_raw(Box::new(Multiband {
        dsp: st,
        captures: core::array::from_fn(|_| PeakCapture::new(sr)),
        histories: core::array::from_fn(|_| History::new()),
    })).cast()
}

extern "C" fn destroy(state: *mut core::ffi::c_void) {
    if !state.is_null() {
        drop(unsafe { Box::from_raw(state.cast::<Multiband>()) });
    }
}

#[inline]
fn tc(ms: f64, sr: f64) -> f64 {
    // v352: shared one-pole law; the 0.01 ms floor + coeff clamp stay local.
    dsp::one_pole_ms(ms.max(0.01), sr).clamp(0.0, 0.999999)
}

extern "C" fn process(state: *mut core::ffi::c_void, input: f32, params: *const f32) -> f32 {
    run(state, input, params, 0.0)
}

/// v2 entry (v207): `sc` is this slot's sidechain row; `ext sc` blends
/// it into all three band detectors.
extern "C" fn process_sc(
    state: *mut core::ffi::c_void,
    input: f32,
    params: *const f32,
    sc: f32,
) -> f32 {
    run(state, input, params, sc)
}

fn run(state: *mut core::ffi::c_void, input: f32, params: *const f32, sc: f32) -> f32 {
    if state.is_null() {
        return input;
    }
    let state = state.cast::<Multiband>();
    // The GUI borrows only histories; never take &mut to the whole instance.
    let (s, captures, histories) = unsafe { (&mut (*state).dsp, &mut (*state).captures, &(*state).histories) };
    let lo_x = unsafe { *params.add(P_LO) };
    let hi_x = unsafe { *params.add(P_HI) };
    let ratio = unsafe { *params.add(P_RATIO) } as f64;
    let att = unsafe { *params.add(P_ATT) };
    let rel = unsafe { *params.add(P_REL) };
    let mix = unsafe { *params.add(P_MIX) } as f64;
    let out = unsafe { *params.add(P_OUT) } as f64;
    let maxim = (unsafe { *params.add(P_MODE) } as f64) > 0.5;
    let amt = unsafe { *params.add(P_EXT_SC) }.clamp(0.0, 1.0) as f64;
    let key = if amt > 0.0 && sc.is_finite() { sc.abs() as f64 } else { 0.0 };

    let x = input as f64;
    if !x.is_finite() {
        s.lo_env.env = 0.0;
        s.mid_env.env = 0.0;
        s.hi_env.env = 0.0;
        return 0.0;
    }

    // Rebuild crossover coefficients when a knob moves.
    if (lo_x - s.k_lo).abs() > 0.01 {
        s.k_lo = lo_x;
        s.lo1 = butter_lp(lo_x as f64, s.sr);
        s.lo2 = butter_lp(lo_x as f64, s.sr);
        s.hp1 = butter_hp(lo_x as f64, s.sr);
        s.hp2 = butter_hp(lo_x as f64, s.sr);
    }
    if (hi_x - s.k_hi).abs() > 0.01 {
        s.k_hi = hi_x;
        s.b2lo1 = butter_lp(hi_x as f64, s.sr);
        s.b2lo2 = butter_lp(hi_x as f64, s.sr);
        s.b2hi1 = butter_hp(hi_x as f64, s.sr);
        s.b2hi2 = butter_hp(hi_x as f64, s.sr);
    }
    if att != s.k_att {
        s.k_att = att;
        s.c_att = tc(att as f64, s.sr);
    }
    if rel != s.k_rel {
        s.k_rel = rel;
        s.c_rel = tc(rel as f64, s.sr);
    }

    // ---- split: LR crossover lo, then hi splits the high side -----------
    let mut low = s.lo2.run(s.lo1.run(x));
    let hs = s.hp2.run(s.hp1.run(x));
    let mut mid = s.b2lo2.run(s.b2lo1.run(hs));
    let mut hi = s.b2hi2.run(s.b2hi1.run(hs));
    let band_inputs = [low, mid, hi];

    // ---- per-band dynamics ------------------------------------------------
    let db2lin = |d: f32| (d as f64 * 0.05).exp2();
    low = s.lo_env.run(low, db2lin(unsafe { *params.add(P_THR_LO) }), ratio, s.c_att, s.c_rel, maxim, key, amt);
    mid = s.mid_env.run(mid, db2lin(unsafe { *params.add(P_THR_MID) }), ratio, s.c_att, s.c_rel, maxim, key, amt);
    hi = s.hi_env.run(hi, db2lin(unsafe { *params.add(P_THR_HI) }), ratio, s.c_att, s.c_rel, maxim, key, amt);

    low *= unsafe { *params.add(P_GAIN_LO) } as f64;
    mid *= unsafe { *params.add(P_GAIN_MID) } as f64;
    hi *= unsafe { *params.add(P_GAIN_HI) } as f64;

    let wet = (low + mid + hi) * out;
    let o = x * (1.0 - mix) + wet * mix;

    for (((capture, history), input), band) in captures.iter_mut().zip(histories)
        .zip(band_inputs).zip([&s.lo_env, &s.mid_env, &s.hi_env])
    {
        // Pre-dynamics signal, independent of the key. Read the actual
        // smoothed gain before makeup/mix; maximiser boost is not reduction.
        // PeakCapture never runs this closure with the editor closed.
        capture.record(history, || Peaks {
            input: input as f32,
            gain_reduction_db: if band.gain < 1.0 { -dsp::db(band.gain as f32) } else { 0.0 },
            ..Peaks::default()
        });
    }
    if !o.is_finite() {
        return 0.0;
    }
    o.clamp(-4.0, 4.0) as f32
}

static PARAMS: [EffectParamV1; NPARAMS] = [
    EffectParamV1 { label: c"low/mid Hz".as_ptr(), min: 40.0, max: 800.0, default: 160.0 },
    EffectParamV1 { label: c"mid/high Hz".as_ptr(), min: 1000.0, max: 8000.0, default: 3000.0 },
    EffectParamV1 { label: c"low thr dB".as_ptr(), min: -60.0, max: 0.0, default: -18.0 },
    EffectParamV1 { label: c"mid thr dB".as_ptr(), min: -60.0, max: 0.0, default: -20.0 },
    EffectParamV1 { label: c"high thr dB".as_ptr(), min: -60.0, max: 0.0, default: -22.0 },
    EffectParamV1 { label: c"low gain".as_ptr(), min: 0.0, max: 4.0, default: 1.0 },
    EffectParamV1 { label: c"mid gain".as_ptr(), min: 0.0, max: 4.0, default: 1.0 },
    EffectParamV1 { label: c"high gain".as_ptr(), min: 0.0, max: 4.0, default: 1.0 },
    EffectParamV1 { label: c"ratio".as_ptr(), min: 1.0, max: 12.0, default: 3.0 },
    EffectParamV1 { label: c"attack ms".as_ptr(), min: 0.05, max: 50.0, default: 3.0 },
    EffectParamV1 { label: c"release ms".as_ptr(), min: 5.0, max: 800.0, default: 120.0 },
    EffectParamV1 { label: c"mix".as_ptr(), min: 0.0, max: 1.0, default: 1.0 },
    EffectParamV1 { label: c"out".as_ptr(), min: 0.0, max: 2.0, default: 1.0 },
    EffectParamV1 { label: c"maximise".as_ptr(), min: 0.0, max: 1.0, default: 0.0 },
    EffectParamV1 { label: c"ext sc".as_ptr(), min: 0.0, max: 1.0, default: 0.0 },
];

const DESC_TXT: &core::ffi::CStr =
    c"Three-band dynamics (LR crossovers): independent compressor or maximiser per band with per-band gain. ext sc keys all band detectors from this slot's sidechain sources (mixer SC popup).";

pub static DESC: EffectInfoV1 = EffectInfoV1 {
    abi: SLOOPER_EFFECT_ABI,
    name: c"Multiband".as_ptr(),
    author: c"slooper".as_ptr(),
    description: DESC_TXT.as_ptr(),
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
// Labels for the `maximise` mode toggle (ABI v4 meta): process gates at
// > 0.5, so the two equally-spaced picker slots {0, 1} are exact.
struct Labels<const N: usize>([*const core::ffi::c_char; N]);
unsafe impl<const N: usize> Sync for Labels<N> {}
static MODE_LABELS: Labels<2> = Labels([c"compress".as_ptr(), c"maximise".as_ptr()]);

static META: [ParamMetaV1; NPARAMS] = [
    ParamMetaV1 { unit: SLOOPER_UNIT_HZ, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_HZ, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_DB, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_DB, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_DB, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_TIMES, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_TIMES, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_TIMES, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_TIMES, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_MS, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_MS, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_TIMES, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: MODE_LABELS.0.as_ptr(), n_labels: 2 },
    ParamMetaV1 { unit: SLOOPER_UNIT_PERCENT, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
];

pub static DESC4: EffectInfoV4 = EffectInfoV4 {
    abi: SLOOPER_EFFECT_ABI_V4,
    name: c"Multiband".as_ptr(),
    author: c"slooper".as_ptr(),
    description: DESC_TXT.as_ptr(),
    n_params: NPARAMS as u32,
    params: PARAMS.as_ptr(),
    create,
    destroy,
    process,
    process_sc: Some(process_sc),
    // Pure v2 SC shape (v207): no process_st — the loader flags this
    // script sidechain-capable, which surfaces the per-slot picker.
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

// Read-only inline canvas: reuse the compressor's script data palette. The
// host owns the editor chrome, preset strip, sliders and sidechain routing.
// Opaque WCAG contrast vs KIT_BG / stock dark / stock light panels:
const AXIS: Rgba = rgb(126, 133, 151);      // 4.86 / 4.67 / 3.48 : 1
const LEVEL: Rgba = rgb(93, 142, 192);      // 5.20 / 5.00 / 3.24 : 1
const REDUCTION: Rgba = rgb(199, 117, 80);  // 5.20 / 4.99 / 3.25 : 1
const CROSSOVER: Rgba = rgb(169, 126, 49);  // 4.88 / 4.69 / 3.46 : 1
const GRID: Rgba = rgb(104, 112, 129);      // 3.61 / 3.46 / 4.68 : 1

const fn rgb(r: u8, g: u8, b: u8) -> Rgba {
    [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0]
}

extern "C" fn viz_create(_sr: f64) -> *mut c_void {
    Box::into_raw(Box::new(core::ptr::null::<[History; 3]>())).cast()
}

extern "C" fn viz_destroy(gui: *mut c_void) {
    // The bridge keeps the audio instance alive through this callback.
    let histories = *unsafe { Box::from_raw(gui.cast::<*const [History; 3]>()) };
    if let Some(histories) = unsafe { histories.as_ref() } {
        for history in histories { history.set_open(false); }
    }
}

fn caption(api: &GuiApiV1, x: f32, y: f32, align: u32, [r, g, b, a]: Rgba, text: &CStr) {
    (api.text)(api.ctx, x, y, 12.0, align, r, g, b, a, text.as_ptr());
}

fn bar(api: &GuiApiV1, x: f32, y: f32, height: f32, [r, g, b, a]: Rgba) {
    (api.rect_filled)(api.ctx, x, y, 4.0, height, r, g, b, a);
}

extern "C" fn viz_draw(gui: *mut c_void, state: *mut c_void, frame: *const GuiFrameV1, api: *const GuiApiV1) {
    if state.is_null() { return; }
    let (histories, frame, api) = unsafe { (&(*state.cast::<Multiband>()).histories, &*frame, &*api) };
    unsafe { *gui.cast::<*const [History; 3]>() = histories; }
    for history in histories { history.set_open(true); }

    let [left, right, top, bottom] = [42.0, frame.width - 42.0, 44.0, frame.height - 24.0];
    let Some(plot) = DbPlot::new([left, top, right - left, bottom - top], [-60.0, 0.0]) else { return; };
    let x_at = |hz: f32| left + (right - left) * (hz / 20.0).log10() / 3.0;
    let crossover = |k: usize| {
        let p = &PARAMS[k];
        let hz = (api.get_param)(api.ctx, k as u32);
        x_at(if hz.is_finite() { hz.clamp(p.min, p.max) } else { p.default })
    };
    let edges = [left, crossover(P_LO), crossover(P_HI), right];

    caption(api, left, 13.0, 0, LEVEL, c"Band input (dBFS)");
    caption(api, right, 13.0, 2, REDUCTION, c"Gain reduction (dB)");
    plot.draw_grid(api, [0, 3], GRID);
    let h = bottom - top;
    for (i, (dbfs, gr)) in [(c"0", c"0"), (c"-20", c"20"), (c"-40", c"40"), (c"-60", c"60")].into_iter().enumerate() {
        let y = top + h * i as f32 / 3.0;
        caption(api, left - 7.0, y, 2, AXIS, dbfs);
        caption(api, right + 7.0, y, 0, AXIS, gr);
    }
    for (hz, align, label) in [(20.0, 0, c"20 Hz"), (100.0, 1, c"100"), (1000.0, 1, c"1k"),
        (10000.0, 1, c"10k"), (20000.0, 2, c"20k")]
    {
        caption(api, x_at(hz), bottom + 12.0, align, AXIS, label);
    }
    let [r, g, b, a] = CROSSOVER;
    for &x in &edges[1..3] {
        (api.line)(api.ctx, x, top, x, bottom, 1.25, r, g, b, a);
    }
    for (i, (history, label)) in histories.iter().zip([c"Low", c"Mid", c"High"]).enumerate() {
        let x = (edges[i] + edges[i + 1]) * 0.5;
        caption(api, x, 30.0, 1, AXIS, label);
        let peaks = history.snapshot().last().copied().unwrap_or_default();
        let db = dsp::db(peaks.input);
        if db > -60.0 {
            let height = (1.0 + db.min(0.0) / 60.0) * h;
            bar(api, x - 5.0, bottom - height, height, LEVEL);
        }
        if peaks.gain_reduction_db >= 0.1 {
            let height = (peaks.gain_reduction_db / 60.0).min(1.0) * h;
            bar(api, x + 1.0, top, height, REDUCTION);
        }
    }
}

static VIZ: EffectGuiV1 = EffectGuiV1 {
    abi: SLOOPER_EFFECT_GUI_ABI,
    want_width: 420.0,
    want_height: 158.0,
    create: viz_create,
    draw: viz_draw,
    destroy: viz_destroy,
};

#[no_mangle]
pub extern "C" fn slooper_effect_viz() -> *const EffectGuiV1 {
    &VIZ
}
