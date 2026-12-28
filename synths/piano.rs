// ============================================================ slooper ==
// slooper-synth-version: 12
// piano.rs — the default slooper synthesizer: a modelled piano.
//
// Every note is computed, not played back: a struck string is a sum of
// decaying partials. The string model is adapted from the open-source
// fan455_piano_synthesis (https://github.com/fan455/fan455_piano_synthesis,
// arXiv:2409.03481), MIT, Copyright (c) 2024 fan455. Its copyright and
// permission notice ships in THIRD-PARTY-NOTICES.md next to this file.
//
// Taken from that model:
//   * partial n is `amp_n * e^(-damp_n * t) * sin(phase_n)`;
//   * damping grows with the mode number (`damp_n = damp0 * n`), so a note
//     starts bright and settles warm;
//   * amplitudes fall roughly as 1/n, and alternate partials start in
//     opposite phase, as when a hammer strikes near the string's end.
//
// Added here for a playable keyboard:
//   * a velocity tilt: harder hits are brighter as well as louder;
//   * stiff-string stretch, f_n = n * f0 * sqrt(1 + B * n^2), B larger in
//     the bass;
//   * a decay time per register (about 13 s at A0 to 1.6 s at C8);
//   * damper, sustain pedal, pitch bend, note pressure, N-EDO tuning and
//     the A4 reference.
//
// Each partial is a complex number turned by a fixed step per sample, so
// the audio loop needs no sin(). 16 voices, allocation-free.
// ---------------------------------------------------------------------------

include!("synth_api.rs");

const VOICES: usize = 16;
const NP: usize = 16; // partials per voice
const TAU: f64 = core::f64::consts::TAU;
/// Damper time constant after a key is released, seconds.
const DAMPER_S: f64 = 0.04;
/// A voice whose loudest partial falls below this (-100 dB) is finished.
const FLOOR: f64 = 1.0e-5;

#[derive(Clone, Copy)]
struct Voice {
    on: bool,
    /// The damper is on the string.
    rel: bool,
    /// Key released while the sustain pedal was down.
    held: bool,
    ch: u8,
    note: u8,
    /// Note pressure, 0..=1.
    press: f64,
    /// Onset ramp, 0 -> 1.
    atk: f64,
    /// Fundamental decay rate, 1/s; partial n decays n times as fast.
    damp0: f64,
    /// Unbent partial frequencies, Hz.
    freq: [f64; NP],
    /// Bend ratio the steps below were computed for (0 = not yet).
    ratio: f64,
    // Partial state (re, im), its per-sample step, and the gain that fades
    // a partial out as it nears Nyquist.
    re: [f64; NP],
    im: [f64; NP],
    step_re: [f64; NP],
    step_im: [f64; NP],
    fade: [f64; NP],
}

impl Voice {
    const SILENT: Voice = Voice {
        on: false,
        rel: false,
        held: false,
        ch: 0,
        note: 0,
        press: 0.0,
        atk: 0.0,
        damp0: 0.0,
        freq: [0.0; NP],
        ratio: 0.0,
        re: [0.0; NP],
        im: [0.0; NP],
        step_re: [0.0; NP],
        step_im: [0.0; NP],
        fade: [0.0; NP],
    };

    /// Loudest partial right now.
    fn peak(&self) -> f64 {
        let mut m = 0.0f64;
        for i in 0..NP {
            m = m.max(self.re[i] * self.re[i] + self.im[i] * self.im[i]);
        }
        m.sqrt()
    }

    /// Recompute the per-sample steps for a bend ratio. The partial state is
    /// untouched, so a bend or the damper never jumps the waveform.
    fn retune(&mut self, ratio: f64, sr: f64) {
        self.ratio = ratio;
        let damper = if self.rel { 1.0 / DAMPER_S } else { 0.0 };
        for i in 0..NP {
            let f = self.freq[i] * ratio;
            let decay = (-(self.damp0 * (i + 1) as f64 + damper) / sr).exp();
            let (s, c) = (TAU * f / sr).sin_cos();
            self.step_re[i] = decay * c;
            self.step_im[i] = decay * s;
            self.fade[i] = nyquist_fade(f, sr);
        }
    }

    fn damp(&mut self) {
        self.rel = true;
        self.held = false;
        self.ratio = 0.0; // the steps change: retune in the next block
    }
}

struct Piano {
    sr: f64,
    voices: [Voice; VOICES],
    // Per MIDI channel: bend in semitones, pressure 0..=1, sustain pedal.
    bend_st: [f64; 16],
    press: [f64; 16],
    sustain: [bool; 16],
}

/// 1 below 0.44 * sr, 0 above 0.48 * sr: bent or high partials fade out
/// instead of folding back into the audible range.
fn nyquist_fade(f: f64, sr: f64) -> f64 {
    ((0.48 - f / sr) / 0.04).clamp(0.0, 1.0)
}

/// Keyboard position of a sounding pitch: 0 = A0, 1 = C8.
fn register(key: f64) -> f64 {
    ((key - 21.0) / 87.0).clamp(0.0, 1.0)
}

extern "C" fn create(sr: f64, host: *const SynthHostV1) -> *mut core::ffi::c_void {
    // v164: capture the host vtable for the tuning callbacks.
    unsafe { SLOOPER_HOST = host; }
    let p = Box::new(Piano {
        sr: if sr > 1.0 { sr } else { 48000.0 },
        voices: [Voice::SILENT; VOICES],
        bend_st: [0.0; 16],
        press: [0.0; 16],
        sustain: [false; 16],
    });
    Box::into_raw(p) as *mut core::ffi::c_void
}

extern "C" fn destroy(s: *mut core::ffi::c_void) {
    if !s.is_null() {
        drop(unsafe { Box::from_raw(s as *mut Piano) });
    }
}

extern "C" fn note_on(s: *mut core::ffi::c_void, ch: u8, note: u8, vel: u8) {
    if s.is_null() || note > 127 || vel == 0 {
        return;
    }
    let p = unsafe { &mut *(s as *mut Piano) };
    // Pitch AND register follow the tuned key (what actually sounds); note
    // off, pedal and pressure stay on the physical key.
    let key = slooper_vnote(note);
    let f0 = slooper_a4_hz() * (2.0f64).powf((key - 69.0) / 12.0);
    let t = register(key);
    let b = 3.0e-4 * (1.0 - t) + 1.8e-5 * t;
    let nv = vel.min(127) as f64 / 127.0;
    let hardness = nv * nv;

    let mut v = Voice::SILENT;
    v.on = true;
    v.ch = ch & 15;
    v.note = note;
    v.damp0 = 1.0 / (13.0 * (1.0 - t) + 1.6 * t);
    let mut sum = 0.0f64;
    for i in 0..NP {
        let n = (i + 1) as f64;
        v.freq[i] = n * f0 * (1.0 + b * n * n).sqrt();
        let a = n.powf(-1.15) * (1.0 + hardness * n.sqrt() * 0.9);
        // Alternate partials start in opposite phase, all at a zero crossing.
        v.re[i] = if i % 2 == 0 { a } else { -a };
        sum += a;
    }
    // Over ALL partials, faded or not, so the top octaves (few audible
    // partials) do not come out louder than the rest.
    let gain = 0.62 / sum * nv.powf(1.55);
    for a in v.re.iter_mut() {
        *a *= gain;
    }

    // A free voice, else the quietest damped one, else the quietest.
    let mut slot = 0usize;
    let mut best = f64::INFINITY;
    for (i, o) in p.voices.iter().enumerate() {
        let cost = match (o.on, o.rel) {
            (false, _) => -1.0,
            (true, true) => o.peak(),
            (true, false) => 1.0e3 + o.peak(),
        };
        if cost < best {
            best = cost;
            slot = i;
        }
    }
    p.voices[slot] = v;
}

extern "C" fn note_off(s: *mut core::ffi::c_void, ch: u8, note: u8) {
    if s.is_null() {
        return;
    }
    let p = unsafe { &mut *(s as *mut Piano) };
    let ch = ch & 15;
    let pedal = p.sustain[ch as usize];
    for v in p.voices.iter_mut() {
        if v.on && !v.rel && v.ch == ch && v.note == note {
            if pedal {
                v.held = true;
            } else {
                v.damp();
            }
        }
    }
}

extern "C" fn all_off(s: *mut core::ffi::c_void) {
    if s.is_null() {
        return;
    }
    let p = unsafe { &mut *(s as *mut Piano) };
    for v in p.voices.iter_mut() {
        v.on = false;
    }
}

extern "C" fn cc(s: *mut core::ffi::c_void, ch: u8, num: u8, val: u8) {
    if s.is_null() {
        return;
    }
    if num == 123 || num == 120 {
        all_off(s);
        return;
    }
    if num != 64 {
        return;
    }
    let p = unsafe { &mut *(s as *mut Piano) };
    let ch = ch & 15;
    let down = val >= 64;
    p.sustain[ch as usize] = down;
    if !down {
        // Pedal lifted: damp everything released while it was down.
        for v in p.voices.iter_mut() {
            if v.on && v.ch == ch && v.held {
                v.damp();
            }
        }
    }
}

/// Channel pressure adds a little bite to the upper partials.
extern "C" fn press(s: *mut core::ffi::c_void, ch: u8, val: u8) {
    if s.is_null() {
        return;
    }
    let p = unsafe { &mut *(s as *mut Piano) };
    p.press[(ch & 15) as usize] = val.min(127) as f64 / 127.0;
}

extern "C" fn process(s: *mut core::ffi::c_void, out: *mut f32, n: usize, params: *const f32) {
    if s.is_null() || n == 0 {
        return;
    }
    let p = unsafe { &mut *(s as *mut Piano) };
    let tone = unsafe { *params.add(0) }.clamp(0.0, 1.0) as f64;
    let level = unsafe { *params.add(1) }.clamp(0.0, 1.0) as f64;
    let out = unsafe { core::slice::from_raw_parts_mut(out, n) };
    let sr = p.sr;
    // tone: 0 = felt, 1 = bright; the default leaves the spectrum as struck.
    let mut tilt = [1.0f64; NP];
    for (i, t) in tilt.iter_mut().enumerate() {
        *t = ((i + 1) as f64).powf(1.3 * (tone - 0.65));
    }
    let atk_step = 1.0 / (0.0005 * sr).max(1.0); // 0.5 ms onset, no click

    for v in p.voices.iter_mut() {
        if !v.on {
            continue;
        }
        if v.peak() < FLOOR {
            v.on = false;
            continue;
        }
        let ch = v.ch as usize;
        let ratio = (p.bend_st[ch] / 12.0).exp2();
        if ratio != v.ratio {
            v.retune(ratio, sr);
        }
        let bite = 1.0 + 0.42 * p.press[ch];
        let g = level * 0.9 * (1.0 + 0.5 * v.press);
        let mut mix = [0.0f64; NP];
        for i in 0..NP {
            mix[i] = g * v.fade[i] * tilt[i] * if i < 6 { 1.0 } else { bite };
        }
        for o in out.iter_mut() {
            let mut acc = 0.0f64;
            for i in 0..NP {
                let (re, im) = (v.re[i], v.im[i]);
                acc += im * mix[i];
                v.re[i] = re * v.step_re[i] - im * v.step_im[i];
                v.im[i] = re * v.step_im[i] + im * v.step_re[i];
            }
            v.atk = (v.atk + atk_step).min(1.0);
            *o += (acc * v.atk) as f32;
        }
    }
}

static PARAMS: [SynthParamV1; 2] = [
    SynthParamV1 { label: c"tone".as_ptr(), min: 0.0, max: 1.0, default: 0.65 },
    SynthParamV1 { label: c"level".as_ptr(), min: 0.0, max: 1.0, default: 0.8 },
];

pub static DESC: SynthInfoV1 = SynthInfoV1 {
    abi: SLOOPER_SYNTH_ABI,
    name: c"piano".as_ptr(),
    author: c"slooper; string model after fan455_piano_synthesis (MIT)".as_ptr(),
    description: c"Modelled piano: struck strings as decaying, slightly stretched partials, brighter when hit harder, with damper and sustain pedal.".as_ptr(),
    n_params: 2,
    params: PARAMS.as_ptr(),
    create,
    destroy,
    note_on,
    note_off,
    all_off,
    cc,
    press,
    process,
};

#[no_mangle]
pub extern "C" fn slooper_synth_info() -> *const SynthInfoV1 {
    &DESC
}

/// v100: channel pitch bend in semitones (the piano roll's GLIDE lane and
/// pitch curves). Sounding voices on `ch` are retuned in the next block.
#[no_mangle]
pub extern "C" fn bend(s: *mut core::ffi::c_void, ch: u8, st: f32) {
    if s.is_null() {
        return;
    }
    unsafe { &mut *(s as *mut Piano) }.bend_st[(ch & 15) as usize] = st as f64;
}

/// v106: note pressure lifts the matching voice by up to +3.5 dB (x1.5 at
/// 127; 0 = the note as struck).
#[no_mangle]
pub extern "C" fn poly_at(s: *mut core::ffi::c_void, ch: u8, note: u8, val: u8) {
    if s.is_null() {
        return;
    }
    let p = unsafe { &mut *(s as *mut Piano) };
    for v in p.voices.iter_mut() {
        if v.on && v.ch == (ch & 15) && v.note == note {
            v.press = val.min(127) as f64 / 127.0;
        }
    }
}

static DESC_V3: SynthInfoV3 = SynthInfoV3 { abi: SLOOPER_SYNTH_ABI_V3, bend, poly_at };

#[no_mangle]
pub extern "C" fn slooper_synth_info_v3() -> *const SynthInfoV3 {
    &DESC_V3
}
