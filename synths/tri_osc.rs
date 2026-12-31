// ============================================================ slooper ==
// slooper-synth-version: 9
// tri_osc.rs — the subtractive synth workhorse.
//
// The classic three-oscillator subtractive analog is all one machine —
// waveform oscs + detune + sub + a resonant low-pass with an envelope on
// it. This is that machine. Three oscillators per voice (main, detuned
// twin, sub an octave down), a 24 dB low-pass, a simple A/R amp envelope
// with filter-envelope and optional glide. Harmonic-limited waveforms keep
// aliasing down without a wavetable engine.
//
// Params:
//   gain     — output trim
//   waveform — choice: sine, triangle, saw, square (see `mode_of`)
//   octave   — choice: -2, -1, 0, +1 (see `octave_of`)
//   sub      — sub-oscillator level (one octave below, sine)
//   detune   — cents between main and twin (width / fatness)
//   cutoff   — low-pass base cutoff in Hz
//   res      — low-pass resonance (Q ~ 0.5..8)
//   fenv     — how far the envelope sweeps the cutoff (0 = none)
//   attack   — seconds to full level
//   release  — seconds to silence after note-off
//   glide    — portamento seconds between notes (0 = off)
//
// 8 voices, oldest-steal, allocation-free DSP, NaN-guarded, pedal aware.
// ---------------------------------------------------------------------------

// v106: MPE note pressure (poly_at) raises the pressured voice up to
// +3.5 dB — the note still sounds normally at rest, like every older
// slooper release (no pressure = the exact pre-v106 render).

include!("synth_api.rs");

const VOICES: usize = 8;
const TAU: f64 = core::f64::consts::TAU;

#[derive(Clone, Copy, PartialEq)]
enum Stage {
    Attack,
    Sustain,
    Release,
    Dead,
}

#[derive(Clone, Copy)]
struct Voice {
    alive: bool,
    note: u8,
    stage: Stage,
    pedal_held: bool,
    env: f64,
    vel: f64,
    press: f64,
    freq: f64,     // current pitch (glide slews this toward target)
    target: f64,
    o1: f64,
    o2: f64,
    o3: f64,
    // Two cascaded Chamberlin 2-poles = 24 dB low-pass.
    // v489: TPT-SVF integrator states of the two 2-pole low-pass stages.
    ic1a: f64, ic2a: f64, ic1b: f64, ic2b: f64,
    age: f64,
}

struct TriOsc {
    sr: f64,
    voices: [Voice; VOICES],
    next: usize,
    last_freq: f64, // glide source
    bend_st: f64, // v100: pitch bend (roll GLIDE lane), semitones
    pedal: bool,
}

impl Voice {
    const DEAD: Voice = Voice {
        alive: false, note: 0, stage: Stage::Dead, pedal_held: false,
        env: 0.0, vel: 0.0, press: 0.0, freq: 0.0, target: 0.0, o1: 0.0, o2: 0.0, o3: 0.0,
        ic1a: 0.0, ic2a: 0.0, ic1b: 0.0, ic2b: 0.0, age: 0.0,
    };
}

/// Harmonic-limited waveforms — triangle 5 partials (k <= 9 odd), saw 8,
/// square 5; naive waves alias badly at synth pitches. Truncation is a
/// bandlimit TRADE-OFF, not a guarantee: a partial above Nyquist folds at
/// its own amplitude (measured, note 108 @ 44.1k: the folded triangle
/// 7th/9th harmonics sit <= -43 dB below the fundamental — quiet there,
/// but the fold level follows the partial's 1/k amplitude, never a
/// silence guarantee). `mode` is already quantized to 0..=3.
fn osc(p: f64, mode: i32) -> f64 {
    match mode {
        0 => p.sin(),
        1 => {
            // Triangle: odd harmonics, 1/k^2, alternating sign.
            let mut s = 0.0;
            let mut k = 1;
            let mut n = 0;
            while k <= 9 {
                let sign = if n % 2 == 0 { 1.0 } else { -1.0 };
                s += sign * (k as f64 * p).sin() / (k as f64 * k as f64);
                k += 2;
                n += 1;
            }
            s * 8.0 / (core::f64::consts::PI * core::f64::consts::PI) * 1.25
        }
        2 => {
            // Saw: all harmonics 1/k.
            let mut s = 0.0;
            let mut k = 1;
            while k <= 8 {
                s += (k as f64 * p).sin() / k as f64;
                k += 1;
            }
            s * 2.0 / core::f64::consts::PI * 1.05
        }
        _ => {
            // Square: odd harmonics 1/k.
            let mut s = 0.0;
            let mut k = 1;
            while k <= 9 {
                s += (k as f64 * p).sin() / k as f64;
                k += 2;
            }
            s * 4.0 / core::f64::consts::PI * 0.95
        }
    }
}

/// The waveform a param value plays: 0 sine, 1 triangle, 2 saw, 3 square.
extern "C" fn mode_of(v: f32) -> u32 {
    (v.clamp(0.0, 3.0) + 0.5) as u32
}

/// The param value that plays two octaves down.
const TWO_DOWN: f32 = -1.997;

/// The octave a param value plays. The slider this param used to be cut
/// `v + 0.5` toward zero: -2 played one octave down, -1 played none, and
/// nothing played two down. Saved projects and automation hold those values,
/// so they keep their meaning and two down has a value of its own (0.1 % of
/// the range, which the Set value box can show and type).
fn octave_of(v: f32) -> i32 {
    if (v - TWO_DOWN).abs() < 0.000_05 {
        return -2;
    }
    (v.clamp(-2.0, 1.0) + 0.5) as i32
}

extern "C" fn octave_index(v: f32) -> u32 {
    (octave_of(v) + 2) as u32
}

extern "C" fn create(sr: f64, host: *const SynthHostV1) -> *mut core::ffi::c_void {
    // v164: capture the host vtable for the tuning callback.
    unsafe { SLOOPER_HOST = host; }
    let s = Box::new(TriOsc {
        sr: if sr > 1.0 { sr } else { 48000.0 },
        voices: [Voice::DEAD; VOICES],
        next: 0,
        bend_st: 0.0,
        last_freq: slooper_a4_hz(),
        pedal: false,
    });
    Box::into_raw(s) as *mut core::ffi::c_void
}

extern "C" fn destroy(s: *mut core::ffi::c_void) {
    if !s.is_null() {
        drop(unsafe { Box::from_raw(s as *mut TriOsc) });
    }
}

extern "C" fn note_on(s: *mut core::ffi::c_void, _ch: u8, note: u8, vel: u8) {
    if s.is_null() {
        return;
    }
    let p = unsafe { &mut *(s as *mut TriOsc) };
    let mut idx = None;
    for k in 0..VOICES {
        if !p.voices[k].alive {
            idx = Some(k);
            break;
        }
    }
    let idx = idx.unwrap_or_else(|| {
        let mut best = p.next;
        let mut best_age = -1.0;
        for k in 0..VOICES {
            if p.voices[k].age > best_age {
                best_age = p.voices[k].age;
                best = k;
            }
        }
        p.next = (best + 1) % VOICES;
        best
    });
    let mut v = Voice::DEAD;
    v.alive = true;
    v.note = note;
    v.target = slooper_a4_hz() * (2.0f64).powf((slooper_vnote(note) - 69.0) / 12.0);
    // Glide starts from wherever the synth last was; hard-attack snaps.
    v.freq = p.last_freq;
    v.vel = (vel.max(1) as f64 / 127.0).powf(0.7);
    v.press = 0.0;
    v.stage = Stage::Attack;
    p.last_freq = v.target;
    p.voices[idx] = v;
}

extern "C" fn note_off(s: *mut core::ffi::c_void, _ch: u8, note: u8) {
    if s.is_null() {
        return;
    }
    let p = unsafe { &mut *(s as *mut TriOsc) };
    for v in &mut p.voices {
        if v.alive && v.note == note {
            if p.pedal {
                v.pedal_held = true;
            } else {
                v.stage = Stage::Release;
            }
        }
    }
}

extern "C" fn all_off(s: *mut core::ffi::c_void) {
    if s.is_null() {
        return;
    }
    let p = unsafe { &mut *(s as *mut TriOsc) };
    for v in &mut p.voices {
        v.alive = false;
        v.stage = Stage::Dead;
    }
    p.pedal = false;
}

extern "C" fn cc(s: *mut core::ffi::c_void, _ch: u8, num: u8, val: u8) {
    if s.is_null() {
        return;
    }
    let p = unsafe { &mut *(s as *mut TriOsc) };
    if num == 64 {
        let on = val >= 64;
        if !on && p.pedal {
            for v in &mut p.voices {
                if v.alive && v.pedal_held {
                    v.pedal_held = false;
                    v.stage = Stage::Release;
                }
            }
        }
        p.pedal = on;
    }
}

extern "C" fn press(_s: *mut core::ffi::c_void, _ch: u8, _val: u8) {}

extern "C" fn process(s: *mut core::ffi::c_void, out: *mut f32, n: usize, params: *const f32) {
    if s.is_null() {
        return;
    }
    let p = unsafe { &mut *(s as *mut TriOsc) };
    let sr = p.sr;

    let gain = unsafe { *params.add(0) }.clamp(0.0, 1.0) as f64;
    let mode = mode_of(unsafe { *params.add(1) }) as i32;
    let oct = octave_of(unsafe { *params.add(2) }) as f64;
    let oct_f = 2.0f64.powf(oct);
    let sub = unsafe { *params.add(3) }.clamp(0.0, 1.0) as f64;
    let detune = unsafe { *params.add(4) }.clamp(0.0, 50.0) as f64;
    let cutoff = unsafe { *params.add(5) }.clamp(40.0, 16000.0) as f64;
    let res = unsafe { *params.add(6) }.clamp(0.0, 1.0) as f64;
    let fenv = unsafe { *params.add(7) }.clamp(0.0, 1.0) as f64;
    let attack = unsafe { *params.add(8) }.clamp(0.001, 2.0) as f64;
    let release = unsafe { *params.add(9) }.clamp(0.01, 6.0) as f64;
    let glide = unsafe { *params.add(10) }.clamp(0.0, 0.5) as f64;

    let k_att = 1.0 / (attack * sr);
    let k_rel = 1.0 / (release * sr);
    // v489: 4th-order (24 dB/oct) low-pass = two cascaded TPT-SVF 2-pole
    // stages at the 4th-order BUTTERWORTH pole Qs (0.5412, 1.3066): flat
    // passband, -3 dB at the cutoff, no peak at res 0. The old chain cascaded
    // FOUR identical Chamberlin stages each at Q = 0.5 + 7.5*res, so the gain
    // at the cutoff was Q^4 (+24 dB at the defaults, +50 dB at res 0.5) and
    // the Chamberlin form folded back above sr/6 (stopband leak at 16 kHz
    // cutoff). Resonance now only raises the SECOND stage's Q (the pair
    // peaks together near the cutoff): measured peak +0.2 dB at the default
    // res 0.2, +2.5 dB at 0.5, +15 dB at 1.0 (cutoff well below Nyquist).
    let inv_q1 = 1.0 / 0.5412;
    let inv_q2 = 1.0 / (1.3066 * 8.0f64.powf(res * res));
    let cents = (detune / 1200.0).exp2();
    let glide_k = if glide > 0.0005 {
        1.0 - (-1.0 / (glide * sr)).exp()
    } else {
        1.0
    };

    let bend_ratio = (p.bend_st * (1.0 / 12.0)).exp2(); // v100: glide lane
    for k in 0..n {
        for v in &mut p.voices {
            if !v.alive {
                continue;
            }
            // --- envelope ---
            match v.stage {
                Stage::Attack => {
                    v.env += k_att;
                    if v.env >= 1.0 {
                        v.env = 0.75;
                        v.stage = Stage::Sustain;
                    }
                }
                Stage::Sustain => {
                    v.env += (0.75 - v.env) * 0.0005;
                }
                Stage::Release => {
                    v.env *= (-k_rel).exp();
                    if v.env < 1.0e-4 {
                        v.alive = false;
                        continue;
                    }
                }
                Stage::Dead => {
                    v.alive = false;
                    continue;
                }
            }

            // --- pitch (glide toward target) and oscillators ---
            v.freq += (v.target - v.freq) * glide_k;
            let f = v.freq * oct_f * bend_ratio;
            if f < 6.0 || f > sr * 0.4 {
                v.alive = false;
                continue;
            }
            let inc = TAU * f / sr;
            v.o1 += inc;
            v.o2 += inc * cents;
            v.o3 += inc * 0.5;
            if v.o1 > TAU { v.o1 -= TAU; }
            if v.o2 > TAU { v.o2 -= TAU; }
            if v.o3 > TAU { v.o3 -= TAU; }
            let mut mix = osc(v.o1, mode) + 0.7 * osc(v.o2, mode);
            mix += sub * v.o3.sin();

            // --- 24 dB low-pass (v489: Butterworth TPT-SVF pair), cutoff swept by the amp envelope ---
            let sweep = (1.0 - fenv) + fenv * (0.1 + 0.9 * v.env) * (0.5 + 0.5 * v.vel);
            let fcut = (cutoff * sweep).clamp(40.0, sr * 0.45);
            let g = (core::f64::consts::PI * fcut / sr).tan();
            // stage A
            let a1 = 1.0 / (1.0 + g * (g + inv_q1));
            let (a2, a3) = (g * a1, g * g * a1);
            let v3 = mix - v.ic2a;
            let v1 = a1 * v.ic1a + a2 * v3;
            let v2 = v.ic2a + a2 * v.ic1a + a3 * v3;
            v.ic1a = 2.0 * v1 - v.ic1a;
            v.ic2a = 2.0 * v2 - v.ic2a;
            let stage_a = v2;
            // stage B (carries the resonance)
            let b1 = 1.0 / (1.0 + g * (g + inv_q2));
            let (b2, b3) = (g * b1, g * g * b1);
            let w3 = stage_a - v.ic2b;
            let w1 = b1 * v.ic1b + b2 * w3;
            let w2 = v.ic2b + b2 * v.ic1b + b3 * w3;
            v.ic1b = 2.0 * w1 - v.ic1b;
            v.ic2b = 2.0 * w2 - v.ic2b;

            let smp = w2 * v.env * v.vel * (1.0 + 0.5 * v.press) * gain * 0.22;
            if smp.is_finite() {
                unsafe { *out.add(k) += smp as f32 };
            } else {
                *v = Voice::DEAD;
                continue;
            }
            v.age += 1.0 / sr;
        }
    }
}

static PARAMS: [SynthParamV1; 11] = [
    SynthParamV1 { label: c"gain".as_ptr(), min: 0.0, max: 1.0, default: 0.8 },
    SynthParamV1 { label: c"waveform".as_ptr(), min: 0.0, max: 3.0, default: 2.0 },
    SynthParamV1 { label: c"octave".as_ptr(), min: -2.0, max: 1.0, default: 0.0 },
    SynthParamV1 { label: c"sub".as_ptr(), min: 0.0, max: 1.0, default: 0.3 },
    SynthParamV1 { label: c"detune cents".as_ptr(), min: 0.0, max: 50.0, default: 12.0 },
    SynthParamV1 { label: c"cutoff Hz".as_ptr(), min: 40.0, max: 16000.0, default: 4000.0 },
    SynthParamV1 { label: c"resonance".as_ptr(), min: 0.0, max: 1.0, default: 0.2 },
    SynthParamV1 { label: c"filter env".as_ptr(), min: 0.0, max: 1.0, default: 0.5 },
    SynthParamV1 { label: c"attack s".as_ptr(), min: 0.001, max: 2.0, default: 0.006 },
    SynthParamV1 { label: c"release s".as_ptr(), min: 0.01, max: 6.0, default: 0.35 },
    SynthParamV1 { label: c"glide s".as_ptr(), min: 0.0, max: 0.5, default: 0.0 },
];

static WAVEFORMS: [SynthChoiceV1; 4] = [
    SynthChoiceV1 { label: c"sine".as_ptr(), value: 0.0 },
    SynthChoiceV1 { label: c"triangle".as_ptr(), value: 1.0 },
    SynthChoiceV1 { label: c"saw".as_ptr(), value: 2.0 },
    SynthChoiceV1 { label: c"square".as_ptr(), value: 3.0 },
];

static OCTAVES: [SynthChoiceV1; 4] = [
    SynthChoiceV1 { label: c"-2".as_ptr(), value: TWO_DOWN },
    SynthChoiceV1 { label: c"-1".as_ptr(), value: -2.0 },
    SynthChoiceV1 { label: c"0".as_ptr(), value: 0.0 },
    SynthChoiceV1 { label: c"+1".as_ptr(), value: 1.0 },
];

static CHOICES: [SynthParamChoicesV1; 2] = [
    SynthParamChoicesV1 { param: 1, n_choices: 4, choices: WAVEFORMS.as_ptr(), index_of: Some(mode_of) },
    SynthParamChoicesV1 { param: 2, n_choices: 4, choices: OCTAVES.as_ptr(), index_of: Some(octave_index) },
];

static META: SynthMetaV1 =
    SynthMetaV1 { abi: SLOOPER_SYNTH_META_ABI, n_params: 2, params: CHOICES.as_ptr() };

#[no_mangle]
pub extern "C" fn slooper_synth_meta() -> *const SynthMetaV1 {
    &META
}

pub static DESC: SynthInfoV1 = SynthInfoV1 {
    abi: SLOOPER_SYNTH_ABI,
    name: c"tri_osc".as_ptr(),
    author: c"slooper".as_ptr(),
    description:
        c"Subtractive workhorse: 3 oscillators (detune + sub) into a 24 dB env-swept low-pass. The three-osc subtractive workhorse role. Pedal aware.".as_ptr(),
    n_params: 11,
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

// --- v100 (card t_52aa65b1): channel pitch bend = the piano-roll GLIDE lane.
// The host decodes 14-bit MIDI bend to SEMITONES (full deflection = ±12) and
// calls this before the next process() block; every sounding voice's pitch is
// multiplied by 2^(st/12) there, so baked glide bends HELD notes live.
#[no_mangle]
pub extern "C" fn bend(s: *mut core::ffi::c_void, _ch: u8, st: f32) {
    if s.is_null() {
        return;
    }
    unsafe { &mut *(s as *mut TriOsc) }.bend_st = st as f64;
}

// v106 (card t_a4df161f): MPE note pressure (raw MIDI byte) lifts the
// matching live voice's level by up to +3.5 dB (x1.5 at 127; 0 = normal).
#[no_mangle]
pub extern "C" fn poly_at(s: *mut core::ffi::c_void, _ch: u8, note: u8, val: u8) {
    if s.is_null() {
        return;
    }
    let p = unsafe { &mut *(s as *mut TriOsc) };
    for v in p.voices.iter_mut() {
        if v.alive && v.note == note {
            v.press = val as f64 / 127.0;
        }
    }
}

static DESC_V3: SynthInfoV3 = SynthInfoV3 { abi: SLOOPER_SYNTH_ABI_V3, bend, poly_at };

#[no_mangle]
pub extern "C" fn slooper_synth_info_v3() -> *const SynthInfoV3 {
    &DESC_V3
}
