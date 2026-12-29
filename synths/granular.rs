// ============================================================ slooper ==
// slooper-synth-version: 9
// granular.rs — granular cloud engine for rack samples.
//
// Granular pads and textures in one engine. Like a granulator's
// keyboard mapping, each
// held NOTE owns a playhead through the asset buffer: the key selects its
// start position (0..127 spans the clip), and the `scan`
// slider sends playheads walking forward. Every held note spawns its own
// grain cloud — chords are clusters. Grains are windowed fragments with
// random pitch scatter, spray and size jitter.
//
// EDO (v399): the key -> position map follows the project tuning via
// `slooper_vnote` (the key's fractional 12-EDO slot, v164 N-EDO): at
// N != 12 a key lands where its EDO pitch sits on the 0..127 slot axis
// (clamped to the clip), so 19-EDO keys step the playhead by EDO steps.
// 12-EDO is bit-identical to the raw note/127 map. Grain pitch is NOT
// note-driven here (the `pitch` slider + scatter set it), so tuning moves
// the playhead only.
//
// The rack asset (by id) is read in place, looked up again for every span,
// so editing the sample live-refreshes the cloud. No private copy (v2040):
// each previewed key is a fresh instance, and copying a 3 min sample in its
// first audio block took longer than the block.
//
// v134 (card t_5a1658c9) contract lanes — the cloud now honours every
// expression input like its sibling synths:
//   * note velocity scales the owning voice's grains by (vel/127)^1.3
//     (vel = 127 leaves the render bit-identical to pre-v134),
//   * the piano-roll GLIDE lane (ABI v2/v3 `bend`, ±12 st) shifts every
//     live grain's read rate by 2^(st/12) — held clouds bend with the ramp,
//   * poly-AT (MPE note pressure) per held note lifts that voice's cloud
//     density (spawn rate ×(1+pressure)) and its grains' brightness
//     (pre-emphasis up to ×1.5·pressure) — pressure is per-note and never
//     touches other voices.
//
// Params:
//   asset   — rack asset id to granulate
//   gain    — output trim
//   size    — grain length in ms (1..2000)
//   density — grains per second per note (0.1..500)
//   spray   — random read-position jitter, ms (0..2000)
//   pitch   — base grain pitch in semitones (-48..48)
//   scatter — random pitch jitter, semitones (0..48)
//   scan    — playhead speed: 0 = frozen, 1 = real-time forward, negative =
//             backwards (-4..4); grains themselves always play forwards
//   shape   — grain window: 0 = square, 1 = Hann (0..1)
//   start   — offset from the key's start position, % of the sample, wrapping
//             at both ends (-100..100). Added as each grain spawns, so held
//             notes follow it too.
//
// 8 note-voices, allocation-free DSP (process() walks long blocks in
// 256-sample spans), NaN-guarded.
//
// Grain limit (v2250): 32 for all voices while size <= 200 ms and density <=
// 120 Hz, the ranges before v2250, so older projects keep their sound. Beyond
// them it grows to MAX_GRAINS, the CPU limit. There, held notes share it
// evenly by spawning less often instead of leaving later notes without grains,
// and denser clouds than the old ranges could make are turned down.
// ---------------------------------------------------------------------------

include!("synth_api.rs");

const VOICES: usize = 8;
/// The grain limit inside the ranges from before v2250.
const GRAINS: usize = 32;
/// The most grains that ever sound at once.
const MAX_GRAINS: usize = 512;
/// Room for the grain each new note starts at once, on top of the limit.
const POOL: usize = MAX_GRAINS + 64;
const OLD_SIZE: f64 = 0.2; // seconds
const OLD_DENSITY: f64 = 120.0;
/// Grains vary around `size` by 30%.
const LONGEST: f64 = 1.3;
/// Longest ramp of the square window, as a part of the grain. The 1 ms ramps
/// of a grain under 1 ms would never meet at full height; this is what the
/// shortest grain before v2250 (1.4 ms) had.
const LONGEST_RAMP: f64 = 0.001 / 0.0014;

struct Grain {
    on: bool,
    past: bool,  // spawned beyond the old ranges
    pre: f64,    // samples of delayed start (sub-block spawn timing)
    pos: f64,    // read position (fractional samples)
    rate: f64,   // playback rate (pitch)
    age: f64,    // seconds
    len: f64,    // seconds
    amp: f64,
    prev: f64,   // v134: previous read sample (brightness pre-emphasis)
    bright: f64, // v134: poly-AT pressure of the owning voice (0..1)
}

#[derive(Clone, Copy)]
struct Voice {
    held: bool,
    note: u8,
    placed: bool, // `pos` has been set from the key
    fresh: bool,  // no grain spawned yet
    pos: f64,  // playhead (fractional samples)
    timer: f64, // seconds until next grain
    vel: f64,  // v134: velocity gain law (vel/127)^1.3, 1.0 at 127
    at: f64,   // v134: poly-AT pressure 0..1 (density + brightness)
}

struct Granular {
    sr: f64,
    host: *const SynthHostV1,
    voices: [Voice; VOICES],
    grains: Vec<Grain>,
    rng: u32,
    bend_st: f64, // v134: pitch bend (roll GLIDE lane), semitones
}

fn lcg(s: &mut u32) -> f64 {
    *s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    (*s >> 8) as f64 / 16_777_216.0
}

extern "C" fn create(sr: f64, host: *const SynthHostV1) -> *mut core::ffi::c_void {
    // v164: capture the host vtable (`slooper_vnote` reads the live tuning).
    unsafe { SLOOPER_HOST = host; }
    let s = Box::new(Granular {
        sr: if sr > 1.0 { sr } else { 48000.0 },
        host,
        voices: [Voice { held: false, note: 0, placed: false, fresh: false, pos: 0.0, timer: 0.0, vel: 1.0, at: 0.0 }; VOICES],
        grains: (0..POOL)
            .map(|_| Grain { on: false, past: false, pre: 0.0, pos: 0.0, rate: 1.0, age: 0.0, len: 0.0, amp: 0.0, prev: 0.0, bright: 0.0 })
            .collect(),
        rng: 0x5bd1_e995,
        bend_st: 0.0,
    });
    Box::into_raw(s) as *mut core::ffi::c_void
}

extern "C" fn destroy(s: *mut core::ffi::c_void) {
    if !s.is_null() {
        drop(unsafe { Box::from_raw(s as *mut Granular) });
    }
}

/// The rack asset `want` and its sample rate; empty when it is missing.
/// The host keeps the buffer alive until the next `load_asset` on this
/// thread, so the slice must not outlive the span that asked for it.
fn borrow_asset<'a>(host: *const SynthHostV1, want: i32, sr: f64) -> (&'a [f32], f64) {
    if host.is_null() {
        return (&[], sr);
    }
    let mut info = SynthAssetV1::default();
    let ok = (unsafe { &*host }.load_asset)(want.max(0) as u32, &mut info) == 1;
    if !ok || info.len == 0 || info.data.is_null() {
        return (&[], sr);
    }
    let rate = if info.sample_rate > 1 { info.sample_rate as f64 } else { sr };
    (unsafe { core::slice::from_raw_parts(info.data, info.len as usize) }, rate)
}

extern "C" fn note_on(s: *mut core::ffi::c_void, _ch: u8, note: u8, vel: u8) {
    if s.is_null() || vel == 0 {
        // vel == 0 is MIDI's note-off, not an ultra-quiet voice (like the
        // sibling scripts, v134).
        return;
    }
    let p = unsafe { &mut *(s as *mut Granular) };
    for v in &mut p.voices {
        if !v.held {
            v.held = true;
            v.note = note;
            v.fresh = true;
            v.placed = false; // positioned from the note in process (needs the asset)
            v.pos = 0.0;
            v.timer = 0.0; // spawn first grain immediately
            // v134: the velocity lane drives grain gain — (vel/127)^1.3 like
            // the siblings, EXACTLY 1.0 at vel=127 so all-127 renders stay
            // bit-identical to pre-v134 (and the RNG stream is untouched).
            v.vel = (vel as f64 / 127.0).powf(1.3);
            v.at = 0.0;
            break;
        }
    }
}

extern "C" fn note_off(s: *mut core::ffi::c_void, _ch: u8, note: u8) {
    if s.is_null() {
        return;
    }
    let p = unsafe { &mut *(s as *mut Granular) };
    for v in &mut p.voices {
        if v.held && v.note == note {
            v.held = false;
        }
    }
}

extern "C" fn all_off(s: *mut core::ffi::c_void) {
    if s.is_null() {
        return;
    }
    let p = unsafe { &mut *(s as *mut Granular) };
    for v in &mut p.voices {
        v.held = false;
    }
    for g in &mut p.grains {
        g.on = false;
    }
}

extern "C" fn cc(_s: *mut core::ffi::c_void, _ch: u8, _num: u8, _val: u8) {}
extern "C" fn press(_s: *mut core::ffi::c_void, _ch: u8, _val: u8) {}

// --- v134 (card t_5a1658c9): GLIDE lane (ABI v2/v3 bend). The host decodes
// the 14-bit bend / roll GLIDE lane to SEMITONES (full deflection = ±12) and
// calls this immediately before the next process() block; every live grain's
// read rate is multiplied by 2^(st/12) there, so a baked ramp bends held
// clouds exactly like it bends the sampler's sample playback.
#[no_mangle]
pub extern "C" fn bend(s: *mut core::ffi::c_void, _ch: u8, st: f32) {
    if s.is_null() {
        return;
    }
    unsafe { &mut *(s as *mut Granular) }.bend_st = st as f64;
}

// v134: MPE note pressure (raw MIDI byte) per held note — that voice's
// cloud spawns up to 2x as often and its new grains get brighter
// (pre-emphasis). 0 = pressure released: back to the normal cloud.
#[no_mangle]
pub extern "C" fn poly_at(s: *mut core::ffi::c_void, _ch: u8, note: u8, val: u8) {
    if s.is_null() {
        return;
    }
    let p = unsafe { &mut *(s as *mut Granular) };
    for v in p.voices.iter_mut() {
        if v.held && v.note == note {
            v.at = val as f64 / 127.0;
        }
    }
}

/// `buf` at `pos` >= 0, looping. One division however many times it wraps: a
/// long high grain passes the end of a short sample thousands of times.
#[inline]
fn read(buf: &[f32], pos: f64) -> f64 {
    let len = buf.len() as f64;
    let mut p = pos;
    if p >= len {
        let laps = (p / len) as u64 as f64;
        p -= laps * len;
        if p < 0.0 {
            p += len; // the division rounded up
        }
    }
    let i = (p as usize).min(buf.len() - 1);
    let f = p - i as f64;
    let a = buf[i] as f64;
    let b = buf[(i + 1).min(buf.len() - 1)] as f64;
    a + (b - a) * f
}

/// v551 (card t_3418e71d): longest span the spawn loop runs against the grain
/// pool in one go. A grain slot frees only in the per-sample pass AFTER the
/// spawn loop, so one pass over a block longer than GRAINS/density seconds
/// used to starve the pool; `process` now walks any host block in spans of
/// at most this many samples (5.3 ms at 48 kHz), so the pool sees the same
/// spawn -> render -> free cadence whatever the host block length.
const MAX_SPAN: usize = 256;

extern "C" fn process(s: *mut core::ffi::c_void, out: *mut f32, n: usize, params: *const f32) {
    if s.is_null() {
        return;
    }
    // n == 0 (the host's priming call) still runs one empty span. Blocks
    // <= MAX_SPAN take exactly one span = the pre-v551 single pass,
    // bit-identical.
    let mut done = 0usize;
    loop {
        let span = (n - done).min(MAX_SPAN);
        process_span(s, unsafe { out.add(done) }, span, params);
        done += span;
        if done >= n {
            break;
        }
    }
}

fn process_span(s: *mut core::ffi::c_void, out: *mut f32, n: usize, params: *const f32) {
    let p = unsafe { &mut *(s as *mut Granular) };
    let sr = p.sr;

    let asset = unsafe { *params.add(0) }.clamp(0.0, 999.0) as i32;
    let gain = unsafe { *params.add(1) }.clamp(0.0, 1.0) as f64;
    let size = unsafe { *params.add(2) }.clamp(1.0, 2000.0) as f64 / 1000.0;
    let density = unsafe { *params.add(3) }.clamp(0.1, 500.0) as f64;
    let spray = unsafe { *params.add(4) }.clamp(0.0, 2000.0) as f64 / 1000.0;
    let pitch = unsafe { *params.add(5) }.clamp(-48.0, 48.0) as f64;
    let scatter = unsafe { *params.add(6) }.clamp(0.0, 48.0) as f64;
    let scan = unsafe { *params.add(7) }.clamp(-4.0, 4.0) as f64;
    let shape = unsafe { *params.add(8) }.clamp(0.0, 1.0) as f64;
    let start = unsafe { *params.add(9) }.clamp(-100.0, 100.0) as f64 / 100.0;

    let (buf, buf_sr) = borrow_asset(p.host, asset, sr);
    let blen = buf.len() as f64;
    // Kept out of `v.pos`, so held notes follow the slider.
    let offset = start * blen;
    let ratio = buf_sr / sr;

    let spawn_every = 1.0 / density;
    let base_rate = ratio * 2.0f64.powf(pitch / 12.0);
    // v134: GLIDE lane multiplier for live grains. 2^0 = EXACTLY 1.0, so an
    // unbent render is bit-identical to the pre-v134 arithmetic.
    let bend_ratio = (p.bend_st * (1.0 / 12.0)).exp2();

    // One pass per span (v551: `process` walks a host block in spans of at
    // most MAX_SPAN samples): schedule grains + advance playheads. Grain
    // START timing is block-size invariant: `pre` delays each grain to its
    // exact sub-span spawn time, and (v490) the scan playhead is sampled at
    // each grain's own offset instead of the span head. Measured (ctypes
    // probe, fixed seed, isolated-grain cloud — density 12 / 30 ms grains,
    // 2 s): one 1 s block vs 1024/512/256-sample blocks give identical onset
    // counts, |delta| <= 1 sample (ceil quantization of `pre`), identical
    // per-grain peaks and total energy; at scan 0.1 the 1 s vs 256-block
    // renders also match at 0.0 relative energy (pin
    // v490_granular_scheduling_block_size_invariance). v551: the 32-grain
    // pool no longer caps spawns per host block — before the span walk a
    // 1 s block at density 120 spawned 32 grains vs 120 in 256-sample
    // blocks, and the skipped spawns also consumed no RNG draws, desyncing
    // the len/amp jitter stream; now both renders spawn 120 and draw
    // identically (pin v551_granular_long_block_pool_not_starved).
    let dt = n as f64 / sr;
    // How far size and density are past the old ranges; 1 inside them. The
    // cube reaches the CPU limit soon after, without a jump at the edge.
    let past = (size / OLD_SIZE).max(1.0) * (density / OLD_DENSITY).max(1.0);
    let limit = ((GRAINS as f64 * past * past * past) as usize).min(MAX_GRAINS);
    let held = p.voices.iter().filter(|v| v.held).count();
    // Grains from before a range edge was crossed don't count, or turning a
    // long setting down would hold back new grains until the long ones end.
    let mut live = p.grains.iter().filter(|g| g.on && g.past == (past > 1.0)).count();
    for v in &mut p.voices {
        if !v.held {
            continue;
        }
        if !v.placed && blen > 0.0 {
            v.placed = true;
            // First frame of this note: place the playhead by note number
            // (granular keyboard = position mapping).
            // v399: the key's position comes from the LIVE tuning
            // (`slooper_vnote`: the key's fractional 12-EDO slot), so at
            // 19-EDO the keyboard walks the clip by EDO steps instead of
            // by raw MIDI numbers. At 12-EDO vnote == note exactly (bit-
            // identical to pre-v399); out-of-range slots clamp to the clip.
            let slot = slooper_vnote(v.note).clamp(0.0, 127.0);
            v.pos = (slot / 127.0) * blen * 0.999;
        }
        // v134: poly-AT raises this voice's cloud density (up to 2x).
        let mut every = spawn_every / (1.0 + v.at);
        let mut level = 1.0;
        if past > 1.0 {
            // This note's share of the limit, spread evenly over time.
            every = every.max(size * LONGEST * held as f64 / limit as f64);
            // Grains add up to between sqrt(n) (unrelated) and n (identical)
            // times one grain: within a note meet in the middle, from the
            // densest old cloud. Notes read different places, so a chord takes
            // the square root, from the old limit.
            let densest = OLD_SIZE * OLD_DENSITY * (1.0 + v.at);
            let cloud = size / every;
            let chord = cloud.min(densest) * held as f64;
            level = (densest / cloud).min(1.0).powf(0.75) * (GRAINS as f64 / chord).min(1.0).sqrt();
        }
        // A wait begun at a very low density must not outlast raising it.
        v.timer = v.timer.min(every.max(1.0));
        while v.timer <= dt {
            v.timer += every;
            // A note's first grain may use the spare room above the limit.
            let room = if past > 1.0 && v.fresh { POOL } else { limit };
            if live >= room {
                continue;
            }
            if let Some(g) = p.grains.iter_mut().find(|g| !g.on) {
                live += 1;
                v.fresh = false;
                let spr = (lcg(&mut p.rng) * 2.0 - 1.0) * spray * sr;
                let sc = (lcg(&mut p.rng) * 2.0 - 1.0) * scatter;
                g.on = true;
                g.past = past > 1.0;
                // Sub-block spawn offset: host blocks are NOT 1 ms — with
                // block-rate timing a 1.5 s preview bounce collapsed every
                // grain into one burst at the block head (body of the note
                // rendered silence). `pre` delays start to the exact time.
                // v490 (card t_22b41d99): `elapsed` = seconds from the block
                // head to this grain's EXACT start, and the scan playhead is
                // sampled THERE, not at the block head — the playhead advances
                // once per block AFTER this loop, so block-head sampling made
                // every grain of a long block read the same position (the same
                // class as the block-head burst above: a 1 s bounce baked the
                // whole cloud at one playhead spot). At scan=0 the extra term
                // is exactly 0.0 -> bit-identical to pre-v490 renders.
                let elapsed = (v.timer - every).max(0.0);
                g.pre = elapsed * sr;
                g.pos = (v.pos + offset + scan * sr * elapsed + spr).rem_euclid(blen.max(1.0));
                g.rate = base_rate * 2.0f64.powf(sc / 12.0);
                g.age = 0.0;
                g.len = size * (0.7 + 0.6 * lcg(&mut p.rng));
                // v134: velocity law rides the grain (×1.0 at vel=127 — the
                // RNG draw and its product stay bit-identical there); the
                // voice's pressure stamps the grain's brightness.
                g.amp = (0.5 + 0.5 * lcg(&mut p.rng)) * v.vel * level;
                g.bright = v.at;
                g.prev = 0.0;
            }
        }
        v.timer -= dt;
        v.pos += scan * sr * dt;
        if blen > 0.0 {
            v.pos = v.pos.rem_euclid(blen); // also when scanning backwards
        }
    }

    if buf.is_empty() {
        // Nothing to read, but time still passes for the grains.
        for g in p.grains.iter_mut().filter(|g| g.on) {
            g.age += dt;
            g.on = g.age < g.len;
        }
        return;
    }
    let mut acc = [0.0f64; MAX_SPAN];
    for g in p.grains.iter_mut().filter(|g| g.on) {
        // `pre` counts down one per sample; the grain starts once it is spent.
        let first = g.pre.max(0.0).ceil() as usize;
        if first >= n {
            g.pre -= n as f64;
            continue;
        }
        g.pre = 0.0;
        let step = g.rate * bend_ratio;
        let ramp = (0.001 / g.len).min(LONGEST_RAMP);
        // The Hann cosine turns by a fixed angle per sample, so a rotation
        // replaces a cos() per sample; restarted every span, it cannot drift.
        let turn = 2.0 * core::f64::consts::PI / g.len;
        let (mut sin, mut cos) = (turn * g.age).sin_cos();
        let (dsin, dcos) = (turn / sr).sin_cos();
        for out in &mut acc[first..n] {
            let t = g.age / g.len;
            if t >= 1.0 {
                g.on = false;
                break;
            }
            // Window: 1 = Hann, 0 = square with 1 ms ramps to avoid clicks.
            let win = 0.5 * (1.0 - cos);
            let sq = (t.min(1.0 - t) / ramp).min(1.0);
            let env = shape * win + (1.0 - shape) * sq;
            // v134: pressure brightness = per-grain pre-emphasis (HF lift
            // up to +1.5 per sample-difference at full pressure).
            let raw = read(buf, g.pos);
            let smp = raw + 1.5 * g.bright * (raw - g.prev);
            g.prev = raw;
            *out += smp * env * g.amp;
            g.pos += step;
            g.age += 1.0 / sr;
            (sin, cos) = (sin * dcos + cos * dsin, cos * dcos - sin * dsin);
        }
    }
    for (k, a) in acc[..n].iter().enumerate() {
        let smp = a * gain * 0.45;
        if smp.is_finite() {
            unsafe { *out.add(k) += smp as f32 };
        }
    }
}

static PARAMS: [SynthParamV1; 10] = [
    SynthParamV1 { label: c"asset".as_ptr(), min: 0.0, max: 999.0, default: 0.0 },
    SynthParamV1 { label: c"gain".as_ptr(), min: 0.0, max: 1.0, default: 0.8 },
    SynthParamV1 { label: c"grain ms".as_ptr(), min: 1.0, max: 2000.0, default: 40.0 },
    SynthParamV1 { label: c"density Hz".as_ptr(), min: 0.1, max: 500.0, default: 30.0 },
    SynthParamV1 { label: c"spray ms".as_ptr(), min: 0.0, max: 2000.0, default: 5.0 },
    SynthParamV1 { label: c"pitch st".as_ptr(), min: -48.0, max: 48.0, default: 0.0 },
    SynthParamV1 { label: c"scatter st".as_ptr(), min: 0.0, max: 48.0, default: 1.0 },
    SynthParamV1 { label: c"scan speed".as_ptr(), min: -4.0, max: 4.0, default: 0.1 },
    SynthParamV1 { label: c"window shape".as_ptr(), min: 0.0, max: 1.0, default: 1.0 },
    SynthParamV1 { label: c"start %".as_ptr(), min: -100.0, max: 100.0, default: 0.0 },
];

pub static DESC: SynthInfoV1 = SynthInfoV1 {
    abi: SLOOPER_SYNTH_ABI,
    name: c"granular".as_ptr(),
    author: c"slooper".as_ptr(),
    description:
        c"Granular clouds over a rack sample: notes are playheads, chords are clusters; spray, scatter, scan, window shape.".as_ptr(),
    n_params: 10,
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

// v134: cumulative ABI v3 table (bend + poly_at) — same add-only ladder as
// the sibling scripts; older hosts keep loading the frozen v1 DESC above.
static DESC_V3: SynthInfoV3 = SynthInfoV3 { abi: SLOOPER_SYNTH_ABI_V3, bend, poly_at };

#[no_mangle]
pub extern "C" fn slooper_synth_info_v3() -> *const SynthInfoV3 {
    &DESC_V3
}
