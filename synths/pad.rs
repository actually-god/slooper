// ============================================================ slooper ==
// slooper-synth-version: 9
// pad.rs — a slow, warm analog-style pad.
//
// Per voice: three sine partials (fundamental, a detuned twin for the
// chorus shimmer, and a sub an octave down), run through a Chamberlin
// state-variable low-pass whose cutoff the envelope sweeps open. Long
// attack, sustain while the key is held, long release — the classic pad
// shape. Notes crossfade on overlapping voices; sustain pedal (CC 64)
// holds notes until the pedal lifts.
//
// Params:
//   gain     — output trim
//   attack   — seconds to full level (slow is the point: 0.3..1.5 s)
//   release  — seconds to silence after note-off
//   cutoff   — low-pass ceiling in Hz (brightness ceiling)
//   detune   — cents between the two upper partials (chorus width)
//   bright   — how much velocity and the envelope open the filter
//
// 10 voices, oldest-steal, allocation-free DSP, NaN-guarded.
// ---------------------------------------------------------------------------

// v106: MPE note pressure (poly_at) raises the pressured voice up to
// +3.5 dB — the note still sounds normally at rest, like every older
// slooper release (no pressure = the exact pre-v106 render).

include!("synth_api.rs");

const VOICES: usize = 10;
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
    pedal_held: bool, // note gone, waiting for pedal-up
    env: f64,
    vel: f64,
    press: f64,
    freq: f64,
    p1: f64,
    p2: f64,
    p3: f64,
    // v546: TPT-SVF integrator states of the two 2-pole low-pass stages.
    ic1a: f64,
    ic2a: f64,
    ic1b: f64,
    ic2b: f64,
    age: f64,
}

struct Pad {
    sr: f64,
    bend_st: f64, // v100: pitch bend (roll GLIDE lane), semitones
    voices: [Voice; VOICES],
    next: usize,
    pedal: bool,
}

impl Voice {
    const DEAD: Voice = Voice {
        alive: false, note: 0, stage: Stage::Dead, pedal_held: false,
        env: 0.0, vel: 0.0, press: 0.0, freq: 0.0, p1: 0.0, p2: 0.0, p3: 0.0,
        ic1a: 0.0, ic2a: 0.0, ic1b: 0.0, ic2b: 0.0, age: 0.0,
    };
}

extern "C" fn create(sr: f64, host: *const SynthHostV1) -> *mut core::ffi::c_void {
    // v164: capture the host vtable for the tuning callback.
    unsafe { SLOOPER_HOST = host; }
    let s = Box::new(Pad {
        sr: if sr > 1.0 { sr } else { 48000.0 },
        voices: [Voice::DEAD; VOICES],
        next: 0,
        bend_st: 0.0,
        pedal: false,
    });
    Box::into_raw(s) as *mut core::ffi::c_void
}

extern "C" fn destroy(s: *mut core::ffi::c_void) {
    if !s.is_null() {
        drop(unsafe { Box::from_raw(s as *mut Pad) });
    }
}

extern "C" fn note_on(s: *mut core::ffi::c_void, _ch: u8, note: u8, vel: u8) {
    if s.is_null() {
        return;
    }
    let p = unsafe { &mut *(s as *mut Pad) };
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
    v.freq = slooper_a4_hz() * (2.0f64).powf((slooper_vnote(note) - 69.0) / 12.0);
    v.vel = (vel.max(1) as f64 / 127.0).powf(0.8);
    v.press = 0.0;
    v.stage = Stage::Attack;
    p.voices[idx] = v;
}

extern "C" fn note_off(s: *mut core::ffi::c_void, _ch: u8, note: u8) {
    if s.is_null() {
        return;
    }
    let p = unsafe { &mut *(s as *mut Pad) };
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
    let p = unsafe { &mut *(s as *mut Pad) };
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
    let p = unsafe { &mut *(s as *mut Pad) };
    if num == 64 {
        // Sustain pedal.
        let on = val >= 64;
        if !on && p.pedal {
            // Pedal lifted: everything held by the pedal releases now.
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
    let p = unsafe { &mut *(s as *mut Pad) };
    let sr = p.sr;

    let gain = unsafe { *params.add(0) }.clamp(0.0, 1.0) as f64;
    let attack = unsafe { *params.add(1) }.clamp(0.01, 3.0) as f64;
    let release = unsafe { *params.add(2) }.clamp(0.05, 5.0) as f64;
    let cutoff = unsafe { *params.add(3) }.clamp(150.0, 9000.0) as f64;
    let detune = unsafe { *params.add(4) }.clamp(0.0, 30.0) as f64;
    let bright = unsafe { *params.add(5) }.clamp(0.0, 1.0) as f64;

    let k_att = 1.0 / (attack * sr);
    let k_rel = 1.0 / (release * sr);
    // v546: 4th-order (24 dB/oct) low-pass = two cascaded TPT-SVF 2-pole
    // stages at the 4th-order BUTTERWORTH pole Qs (0.5412, 1.3066): flat
    // passband, -3 dB at the cutoff, no peak. The old chain cascaded two
    // IDENTICAL Chamberlin stages at Q = 1.8 (gain Q^2 = +10 dB at the
    // cutoff) and its sin() coefficient folded back above sr/6.
    let inv_q1 = 1.0 / 0.5412;
    let inv_q2 = 1.0 / 1.3066;

    let bend_ratio = (p.bend_st * (1.0 / 12.0)).exp2(); // v100: glide lane
    for k in 0..n {
        for v in &mut p.voices {
            if !v.alive {
                continue;
            }
            // --- envelope (linear attack, sustain, exponential release) ---
            match v.stage {
                Stage::Attack => {
                    v.env += k_att;
                    if v.env >= 1.0 {
                        v.env = 0.8;
                        v.stage = Stage::Sustain;
                    }
                }
                Stage::Sustain => {
                    // Settle toward 0.8 so repeated notes stay even.
                    v.env += (0.8 - v.env) * 0.0005;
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

            // --- oscillators: fundamental + detuned twin + sub octave ---
            let f = v.freq * bend_ratio;
            let cents = (detune / 1200.0).exp2(); // semitone ratio for the twin
            v.p1 += TAU * f / sr;
            v.p2 += TAU * f * cents / sr;
            v.p3 += TAU * f * 0.5 / sr;
            let osc = v.p1.sin() + 0.7 * v.p2.sin() + 0.35 * v.p3.sin();

            // --- 24 dB low-pass (v546: Butterworth TPT-SVF pair), cutoff swept by env & velocity ---
            let fcut = (cutoff * (0.25 + 0.75 * v.env) * (0.6 + 0.4 * v.vel * bright.max(0.5))
                + 120.0)
                .min(sr * 0.45);
            let g = (core::f64::consts::PI * fcut / sr).tan();
            // stage A
            let a1 = 1.0 / (1.0 + g * (g + inv_q1));
            let (a2, a3) = (g * a1, g * g * a1);
            let v3 = osc - v.ic2a;
            let v1 = a1 * v.ic1a + a2 * v3;
            let v2 = v.ic2a + a2 * v.ic1a + a3 * v3;
            v.ic1a = 2.0 * v1 - v.ic1a;
            v.ic2a = 2.0 * v2 - v.ic2a;
            // stage B
            let b1 = 1.0 / (1.0 + g * (g + inv_q2));
            let (b2, b3) = (g * b1, g * g * b1);
            let w3 = v2 - v.ic2b;
            let w1 = b1 * v.ic1b + b2 * w3;
            let w2 = v.ic2b + b2 * v.ic1b + b3 * w3;
            v.ic1b = 2.0 * w1 - v.ic1b;
            v.ic2b = 2.0 * w2 - v.ic2b;

            let smp = w2 * v.env * v.vel * (1.0 + 0.5 * v.press) * gain * 0.35;
            if smp.is_finite() {
                unsafe { *out.add(k) += smp as f32 };
            }
            v.age += 1.0 / sr;
        }
    }
}

static PARAMS: [SynthParamV1; 6] = [
    SynthParamV1 { label: c"gain".as_ptr(), min: 0.0, max: 1.0, default: 0.7 },
    SynthParamV1 { label: c"attack".as_ptr(), min: 0.01, max: 3.0, default: 0.6 },
    SynthParamV1 { label: c"release".as_ptr(), min: 0.05, max: 5.0, default: 1.4 },
    SynthParamV1 { label: c"cutoff".as_ptr(), min: 150.0, max: 9000.0, default: 2400.0 },
    SynthParamV1 { label: c"detune".as_ptr(), min: 0.0, max: 30.0, default: 9.0 },
    SynthParamV1 { label: c"bright".as_ptr(), min: 0.0, max: 1.0, default: 0.6 },
];

pub static DESC: SynthInfoV1 = SynthInfoV1 {
    abi: SLOOPER_SYNTH_ABI,
    name: c"pad".as_ptr(),
    author: c"slooper".as_ptr(),
    description:
        c"Warm analog pad: detuned sines through an envelope-swept low-pass, sustain pedal aware.".as_ptr(),
    n_params: 6,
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
    unsafe { &mut *(s as *mut Pad) }.bend_st = st as f64;
}

// v106 (card t_a4df161f): MPE note pressure (raw MIDI byte) lifts the
// matching live voice's level by up to +3.5 dB (x1.5 at 127; 0 = normal).
#[no_mangle]
pub extern "C" fn poly_at(s: *mut core::ffi::c_void, _ch: u8, note: u8, val: u8) {
    if s.is_null() {
        return;
    }
    let p = unsafe { &mut *(s as *mut Pad) };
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
