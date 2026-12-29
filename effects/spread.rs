// ============================================================ slooper ==
// spread.rs — stereo widener / image processor: a mid/side spreader
// fed by a decorrelating delay (Haas), because every source upstream
// of a slooper chain is MONO: "width" must be MANUFACTURED, not
// preserved.
// ABI v3 (first stock scripts — see effect_api.rs §ABI v3): the host
// hands process_st a real pair and carries the emitted pair to the
// track pan.
//
// The decorrelator is `side = x - lp(delay(x, haas))`: a lowpass-comb
// whose energy sits in the SIDES only (mid is untouched), so the mono
// downmix never loses body and no Haas comb is audible in mono (the lp
// keeps the mono sum's phase sane). `rotate` slowly walks the L/R image
// with a shared sine; `flip` drops the right side 180 degrees.
//
// Params:
//   width     — side gain applied with opposite signs (0..2)
//   haas ms   — decorrelation delay 0..40 ms (5..25 = the wide spot)
//   side lp   — lowpass on the delayed side 300..12000 Hz
//   rotate Hz — image rotation rate (0 = still; 0.05..0.5 drifts nicely)
//   flip R    — 1 = right side polarity inverted
//   mix       — 0 dry .. 1 wet
//   gain      — output trim
// ---------------------------------------------------------------------------

include!("effect_api.rs");

const NPARAMS: usize = 7;
const D_BITS: usize = 12; // 4096 samples (85 ms at 48k) covers 40 ms
const D_SZ: usize = 1 << D_BITS;
const D_MASK: usize = D_SZ - 1;

use core::sync::atomic::{fence, AtomicU64, Ordering::{Acquire, Relaxed, Release}};

struct St {
    audio: Audio,
    field: Field,
}

struct Audio {
    sr: f64,
    dl: Vec<f32>,
    wp: usize,
    lp: f64,  // side lowpass state
    th: f64,   // rotation phase (turns)
    // v230 (OPT-R2, k_* guard idiom — effects/limiter.rs, f32::NAN
    // sentinels per v226 space_echo): the side-LP pole and the rotation
    // rate depend ONLY on knobs; the exp() and a division used to run
    // every sample.
    k_lp: f64,
    c_lp: f64,
    k_rot: f64,
    rot_inc: f64,
    capture: FieldCapture,
}

/// `flip R`: on from the midpoint up.
fn flipped(v: f32) -> bool {
    v >= 0.5
}

extern "C" fn create(sample_rate: f64) -> *mut core::ffi::c_void {
    let sr = if sample_rate <= 0.0 { 48000.0 } else { sample_rate };
    Box::into_raw(Box::new(St {
        audio: Audio {
            sr,
            dl: vec![0.0f32; D_SZ],
            wp: 0,
            lp: 0.0,
            th: 0.0,
            k_lp: f64::NAN,
            c_lp: 0.0,
            k_rot: f64::NAN,
            rot_inc: 0.0,
            capture: FieldCapture::new(sr),
        },
        field: Field::new(),
    })) as *mut core::ffi::c_void
}

extern "C" fn destroy(state: *mut core::ffi::c_void) {
    if !state.is_null() {
        drop(unsafe { Box::from_raw(state as *mut St) });
    }
}

/// v1 entry / graceful fallback: with a mono bus there is no image to
/// spread — pass through.
extern "C" fn process(_state: *mut core::ffi::c_void, input: f32, _params: *const f32) -> f32 {
    input
}

/// v2 entry: no pair exists on a mono bus, and the side component
/// cancels in the host's fold — emit the mid (graceful dry).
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
    let st = state.cast::<St>();
    // Split the audio-owned DSP from the atomic field shared with draw.
    let (s, field) = unsafe { (&mut (*st).audio, &(*st).field) };
    let sr = s.sr;

    let width = unsafe { *params.add(0) }.clamp(0.0, 2.0) as f64;
    let haas = unsafe { *params.add(1) }.clamp(0.0, 40.0) as f64;
    let lp_hz = unsafe { *params.add(2) }.clamp(300.0, 12000.0) as f64;
    let rot = unsafe { *params.add(3) }.clamp(0.0, 5.0) as f64;
    let flip = flipped(unsafe { *params.add(4) });
    let mix = unsafe { *params.add(5) }.clamp(0.0, 1.0) as f64;
    let gain = unsafe { *params.add(6) }.clamp(0.0, 2.0) as f64;

    let li = if l.is_finite() { l } else { 0.0 };
    let ri = if r.is_finite() { r } else { 0.0 };

    // Delay read (linear) at `haas`.
    let dpos = haas * 1e-3 * sr;
    let di = dpos as usize;
    let df = (dpos - di as f64) as f32;
    let i0 = s.wp.wrapping_sub(1 + di) & D_MASK;
    let i1 = s.wp.wrapping_sub(2 + di) & D_MASK;
    let dly = s.dl[i0] * (1.0 - df) + s.dl[i1] * df;

    // Store input (mid) into the ring.
    let mid_f = (li + ri) * 0.5;
    s.dl[s.wp & D_MASK] = mid_f;
    s.wp = s.wp.wrapping_add(1);

    // Side lowpass (true-Hz one-pole). v230: k_* guard on the knob-only pole.
    if lp_hz != s.k_lp {
        s.k_lp = lp_hz;
        s.c_lp = 1.0 - (-core::f64::consts::TAU * lp_hz / sr).exp();
    }
    let a = s.c_lp;
    s.lp += (dly as f64 - s.lp as f64) * a;
    if !s.lp.is_finite() {
        s.lp = 0.0;
    }

    // Decorrelated side: what the comb REMOVED from mid is by
    // construction side-band energy.
    let side = (mid_f as f64 - s.lp) * width;

    // Image rotation: shared angle turns the (mid,side) pair.
    let rot_a = if rot > 0.001 {
        if rot != s.k_rot {
            s.k_rot = rot;
            s.rot_inc = rot / sr;
        }
        s.th += s.rot_inc;
        if s.th >= 1.0 {
            s.th -= 1.0;
        }
        let ang = (s.th * core::f64::consts::TAU).sin() * 0.5;
        ang
    } else {
        0.0
    };

    let mut os = side * (1.0 - rot_a.abs());
    if flip {
        os = -os;
    }
    let mut ol = mid_f as f64 + os;
    let mut orv = mid_f as f64 - os;
    // Rotation blends a little cross-coupling in (the image drifts).
    ol += rot_a * os * 0.5;
    orv -= rot_a * os * 0.5;

    let fl = (li as f64 * (1.0 - mix) + ol * mix) * gain as f64;
    let fr = (ri as f64 * (1.0 - mix) + orv * mix) * gain as f64;

    let (fl, fr) = (fl as f32, fr as f32);
    if !fl.is_finite() || !fr.is_finite() {
        s.lp = 0.0;
        s.dl.iter_mut().for_each(|v| *v = 0.0);
        s.capture.record(field, 0.0, 0.0);
        unsafe { *out_r = 0.0 };
        return 0.0;
    }
    s.capture.record(field, fl, fr);
    unsafe { *out_r = fr };
    fl
}

// ===================== scripted editor ========================

// 20 ms of native stereo output, decimated to a bounded vector path. A
// sample's two rails occupy one atomic word; the GUI consumes only complete
// windows and never holds a slot. No capture work after the closed check.
const FIELD_POINTS: usize = 120;

struct FieldWindow {
    stamp: AtomicU64,
    session: AtomicU64,
    pairs: [AtomicU64; FIELD_POINTS],
}

impl FieldWindow {
    const fn new() -> Self {
        Self {
            stamp: AtomicU64::new(0),
            session: AtomicU64::new(0),
            pairs: [const { AtomicU64::new(0) }; FIELD_POINTS],
        }
    }
}

struct Field {
    session: AtomicU64, // odd while open; distinguishes consecutive editors
    head: AtomicU64,
    windows: [FieldWindow; 2],
}

impl Field {
    fn new() -> Self {
        Self { session: AtomicU64::new(0), head: AtomicU64::new(0), windows: [const { FieldWindow::new() }; 2] }
    }

    // One editor controller, on the GUI thread.
    fn set_open(&self, open: bool) -> u64 {
        let mut session = self.session.load(Relaxed);
        if (session & 1 != 0) != open {
            session = session.wrapping_add(1);
            self.session.store(session, Relaxed);
        }
        session
    }

    fn slot(&self, stamp: u64) -> &FieldWindow {
        &self.windows[(stamp & 1) as usize]
    }

    fn snapshot(&self, session: u64) -> Option<[[f32; 2]; FIELD_POINTS]> {
        let stamp = self.head.load(Acquire);
        let slot = self.slot(stamp);
        if stamp == 0 || slot.stamp.load(Acquire) != stamp || slot.session.load(Relaxed) != session {
            return None;
        }
        let pairs = slot.pairs.each_ref().map(|p| {
            let word = p.load(Relaxed);
            [f32::from_bits(word as u32), f32::from_bits((word >> 32) as u32)]
        });
        // Match the writer's release fence: if we read any replacement
        // data, we must also see invalidation on this second stamp read.
        fence(Acquire);
        (slot.stamp.load(Relaxed) == stamp).then_some(pairs)
    }
}

struct FieldCapture {
    session: u64,
    window_samples: usize,
    phase: usize,
    index: usize,
}

impl FieldCapture {
    fn new(sr: f64) -> Self {
        let window_samples = ((sr * 0.020).round() as u32) as usize;
        Self { session: 0, window_samples: window_samples.max(FIELD_POINTS), phase: 0, index: 0 }
    }

    #[inline]
    fn record(&mut self, field: &Field, l: f32, r: f32) {
        let session = field.session.load(Relaxed);
        if session & 1 == 0 { return; }
        if session != self.session {
            self.session = session;
            self.phase = 0;
            self.index = 0;
        }
        self.phase += FIELD_POINTS;
        if self.phase < self.window_samples { return; }
        self.phase -= self.window_samples;
        let stamp = field.head.load(Relaxed).wrapping_add(1);
        let slot = field.slot(stamp);
        if self.index == 0 {
            slot.stamp.store(0, Relaxed);
            fence(Release);
            slot.session.store(session, Relaxed);
        }
        slot.pairs[self.index].store(u64::from(l.to_bits()) | (u64::from(r.to_bits()) << 32), Relaxed);
        self.index += 1;
        if self.index == FIELD_POINTS {
            if field.session.load(Relaxed) == session {
                slot.stamp.store(stamp, Release);
                field.head.store(stamp, Release);
            }
            self.index = 0;
        }
    }
}

struct Gs {
    field: *const Field,
    session: u64,
    latest: Option<[[f32; 2]; FIELD_POINTS]>,
}

impl Gs {
    fn update(&mut self, state: *const St) {
        if state.is_null() { return; }
        // Only Field is shared with audio. A GUI may retain the pointer
        // because its host keeps the owning audio instance alive until drop.
        let field = unsafe { &(*state).field };
        self.field = field;
        let session = field.set_open(true);
        if self.session != session {
            self.session = session;
            self.latest = None;
        }
        if let Some(pairs) = field.snapshot(session) { self.latest = Some(pairs); }
    }
}

fn draw_field(api: &GuiApiV1, w: f32, pairs: Option<&[[f32; 2]; FIELD_POINTS]>) {
    use level_history::palette;
    let c = api.ctx;
    // Equal scale on both axes: a one-sided signal lies at 45 degrees.
    // Keep the drawing in the old 54-point meter band, even when resized.
    let (x, y, scale) = (w * 0.5, 27.0, 20.0);
    let [r, g, b, a] = palette::GRID;
    (api.rect_stroke)(c, x - scale, y - scale, scale * 2.0, scale * 2.0, 1.0, r, g, b, a);
    (api.line)(c, x - scale, y, x + scale, y, 1.0, r, g, b, a);
    (api.line)(c, x, y - scale, x, y + scale, 1.0, r, g, b, a);

    let [r, g, b, a] = palette::AXIS;
    (api.text)(c, x - scale - 8.0, 39.0, 11.0, 2, r, g, b, a, c"Mid (L+R)".as_ptr());
    (api.text)(c, x + scale + 8.0, 27.0, 11.0, 0, r, g, b, a, c"Side (L-R)".as_ptr());
    let [r, g, b, a] = palette::INPUT;
    (api.text)(c, x - scale - 8.0, 15.0, 11.0, 2, r, g, b, a, c"Output stereo field".as_ptr());
    if let Some(pairs) = pairs {
        let mut xy = [0.0; FIELD_POINTS * 2];
        for (pt, &[l, r]) in xy.chunks_exact_mut(2).zip(pairs) {
            // Scale first so even very large finite rails cannot overflow
            // before subtraction. Clamp display coordinates, not audio.
            let mid = l * 0.5 + r * 0.5;
            let side = l * 0.5 - r * 0.5;
            pt[0] = x + scale * side.clamp(-1.0, 1.0);
            pt[1] = y - scale * mid.clamp(-1.0, 1.0);
        }
        (api.polyline)(c, xy.as_ptr(), FIELD_POINTS as u32, 0, 1.6, r, g, b, a);
    }
}

extern "C" fn gui_create(_sample_rate: f64) -> *mut core::ffi::c_void {
    Box::into_raw(Box::new(Gs { field: core::ptr::null(), session: 0, latest: None })).cast()
}

extern "C" fn gui_destroy(gs: *mut core::ffi::c_void) {
    if !gs.is_null() {
        let gs = unsafe { Box::from_raw(gs.cast::<Gs>()) };
        if let Some(field) = unsafe { gs.field.as_ref() } {
            field.set_open(false);
        }
    }
}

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
    let f = unsafe { &*frame };
    let api = unsafe { &*api };
    let c = api.ctx;
    let w = f.width;
    let h = f.height;

    (api.rect_filled)(c, 0.0, 0.0, w, h, 0.09, 0.10, 0.13, 1.0);

    gs.update(state.cast::<St>());
    draw_field(api, w, gs.latest.as_ref());

    // Existing two-column slider positions are unchanged.
    let y0 = 54.0 + 14.0;
    let colw = (w - 48.0) * 0.5;
    let rh = 34.0;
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
    sl!(0, 0, 0, 0.0, 2.0, c"width".as_ptr(), 1.0);
    sl!(1, 1, 0, 0.0, 40.0, c"haas ms".as_ptr(), 1.0);
    sl!(2, 0, 1, 300.0, 12000.0, c"side lp".as_ptr(), 0.0);
    sl!(3, 1, 1, 0.0, 5.0, c"rotate hz".as_ptr(), 1.0);
    let on = flipped((api.get_param)(c, 4)) as u32;
    let slot = [16.0, y0 + 2.0 * rh, colw, rh - 8.0];
    if let Some(i) = unsafe { gui_picker(api, slot, c"flip R", &FLIP_LABELS.0, on) } {
        (api.set_param)(c, 4, i as f32);
    }
    sl!(5, 1, 2, 0.0, 1.0, c"mix".as_ptr(), 1.0);
    sl!(6, 0, 3, 0.0, 2.0, c"gain".as_ptr(), 1.0);
}

pub static GUI: EffectGuiV1 = EffectGuiV1 {
    abi: SLOOPER_EFFECT_GUI_ABI,
    want_width: 420.0,
    want_height: 190.0,
    create: gui_create,
    draw: gui_draw,
    destroy: gui_destroy,
};

static PARAMS: [EffectParamV1; NPARAMS] = [
    EffectParamV1 { label: c"width".as_ptr(), min: 0.0, max: 2.0, default: 1.2 },
    EffectParamV1 { label: c"haas ms".as_ptr(), min: 0.0, max: 40.0, default: 12.0 },
    EffectParamV1 { label: c"side lp".as_ptr(), min: 300.0, max: 12000.0, default: 2500.0 },
    EffectParamV1 { label: c"rotate hz".as_ptr(), min: 0.0, max: 5.0, default: 0.0 },
    EffectParamV1 { label: c"flip R".as_ptr(), min: 0.0, max: 1.0, default: 0.0 },
    EffectParamV1 { label: c"mix".as_ptr(), min: 0.0, max: 1.0, default: 1.0 },
    EffectParamV1 { label: c"gain".as_ptr(), min: 0.0, max: 2.0, default: 1.0 },
];

pub static DESC: EffectInfoV1 = EffectInfoV1 {
    abi: SLOOPER_EFFECT_ABI,
    name: c"stereo spread".as_ptr(),
    author: c"slooper".as_ptr(),
    description:
        c"Haas-comb stereo widener with image rotation. ABI v3: real L/R to the track pan.".as_ptr(),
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
// Labels for the `flip R` toggle (ABI v4 meta): process gates at >= 0.5,
// so the two equally-spaced picker slots {0, 1} are the exact quantizer.
struct Labels<const N: usize>([*const core::ffi::c_char; N]);
unsafe impl<const N: usize> Sync for Labels<N> {}
static FLIP_LABELS: Labels<2> = Labels([c"off".as_ptr(), c"on".as_ptr()]);

static META: [ParamMetaV1; NPARAMS] = [
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_MS, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_HZ, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_HZ, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: FLIP_LABELS.0.as_ptr(), n_labels: 2 },
    ParamMetaV1 { unit: 0, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
    ParamMetaV1 { unit: SLOOPER_UNIT_TIMES, flags: 0, step: 0.0, labels: core::ptr::null(), n_labels: 0 },
];

pub static DESC4: EffectInfoV4 = EffectInfoV4 {
    abi: SLOOPER_EFFECT_ABI_V4,
    name: c"stereo spread".as_ptr(),
    author: c"slooper".as_ptr(),
    description:
        c"Haas-comb stereo widener with image rotation. ABI v3: real L/R to the track pan.".as_ptr(),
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
pub extern "C" fn slooper_effect_gui() -> *const EffectGuiV1 {
    &GUI
}

#[no_mangle]
pub extern "C" fn slooper_effect_info_v4() -> *const EffectInfoV4 {
    &DESC4
}
