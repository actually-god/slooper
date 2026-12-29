// ============================================================ slooper ==
// slooper-synth-version: 13
// sampler.rs — pitch-following audio-clip synthesizer (multi-sample).
//
// Plays ANY audio asset from the rack as an instrument. A note plays the
// mapped sample whose ROOT NOTE is closest to it, transposed by the
// semitone distance — the classic sampler trick, now with a whole KEY MAP:
// the sampler section binds as many rack samples as you like, one root
// note each (drag a sample onto a piano key). With one sample the map is
// exactly the old single-asset behavior.
//
// Two selection modes (set in the map section):
//   hard cutoff — zones switch at the halfway point between neighbor
//                 roots; a note exactly halfway plays the LOWER sample.
//   crossfade   — the two nearest samples (one below, one above) are both
//                 bent to the note's pitch and mixed by inverse distance:
//                 samples on A2 and E3, note C3 = 3 st above A2 and 4
//                 below E3 -> A2 gets 4/7 of the volume, E3 gets 3/7.
//                 Notes outside the map's range play the extreme sample.
//
// v52 R2 — VELOCITY LAYERS: several slots may share one root, each with
// its own velocity value, and BOTH modes apply on the velocity axis too.
//   hard cutoff — within the winning root, switch to the highest layer
//                 whose velocity is at/below the note velocity; when the
//                 note is under every layer, the LOWEST layer answers.
//   crossfade   — within each bracketing root, blend the two layers whose
//                 velocities bracket the note velocity by inverse
//                 distance, multiplied into the pitch-axis weights.
// A layer at velocity 127 (the default) answers every note, so maps saved
// before v52 keep the exact old behavior.
//
// v57 — UNITY-REFERENCE GAIN: a layer's velocity marks the DYNAMIC the
// sample was RECORDED at, and that point is "volume 0" (unity gain).
// A note played at the layer's velocity plays the sample at its natural
// level; harder hits add gain (note/layer ratio), softer hits pull back
// — so recordings made at various dynamics sit together as one
// instrument instead of every soft sample playing quietly. Boost caps at
// x4 (+12 dB) so a whisper sample hit fortissimo cannot detonate the
// mix. Default (127) layers reduce to the old note/127 curve exactly.
//
// Legacy params (the map is authoritative when it is non-empty):
//   asset     — rack asset id to sample (fallback single sample).
//   root note — MIDI note that fallback sample sounds at (default C3 = 48).
//   gain      — output trim.
//
// The map rides the host table (SynthHostV1::load_map): `process` polls
// it (cheap array compare) and picks up any changed asset buffer at a block
// boundary, so edits are live — no rebind, no restart. Samples are never
// copied (v2310): the cache and every sounding voice HOLD the rack's own
// buffer (SynthHostV1::hold_asset), so a voice finishes on the audio it
// started with. Each previewed key is a fresh instance, and copying a 3 min
// sample in its first audio block took longer than the block. 24-voice poly.
// Slots pack `(asset << 16) | (velocity << 8) | root`.
// ---------------------------------------------------------------------------

// v183 (card t_a5130261) — PER-NOTE RELEASE: a key-up releases ITS OWN
// note only. Voices carry (ch, note) + the press id of the note_on call
// that started them; note_off fades the OLDEST still-audible press of
// that key out as a group (crossfade can start up to 4 voices per press)
// along an exponential gain ramp (tau = 50 ms; voice silent at
// rel < 1e-3, ~345 ms), so retriggered presses (on-on-off) never lose
// the newest voice to the earlier key-up. All other held keys sustain
// untouched. all_off stays an instant kill (host safety net).

// v187 (card t_d1583352) — SAMPLE LOOP: when the host's loop region for
// an asset is ON (sample-edit window; polled per block via
// SynthHostV1::load_loop, so toggling it is live without a rebind), a
// voice plays the buffer up to `end`, wraps back to `start` (subtracting
// the exact span, so even a 16x pitch rate cannot skip the boundary),
// and keeps wrapping until the voice dies — INCLUDING through the v183
// release ramp: a releasing voice loops while it fades. The head before
// `start` plays once, before the first wrap, and never again. The region
// arrives pre-clamped by the host (0 <= start < end <= len-1, span >= 32
// frames), so a looping voice never falls off the buffer end. Loop OFF
// (the default) skips the wrap branch entirely — byte-identical to the
// pre-v187 render.

// v190 (card t_22ddd221) — ATTACK/TAIL TRIM: the host's trim window for
// an asset (polled per block via SynthHostV1::load_trim, like load_loop)
// gives each voice its START frame (`ts`, leading silence/click never
// sounds) and its exclusive STOP frame (`te` — the voice dies the moment
// its position reaches it, so the cut tail never sounds). The host
// already folds the v187 loop region into the window, so a looping voice
// wraps strictly inside [ts, te) forever. load_trim answering 0 (both
// offsets 0 — the default) leaves ts/te at 0: the voice starts at frame
// 0 and the stop check is skipped — byte-identical to the pre-v190
// render.

// v188 (card t_16b88781) — CROSSFADE CURVES: BOTH crossfade axes (root
// zones + velocity layers) run their blend fraction `t` through the
// curve selected in the map window (docs/SAMPLER-XFADE.md § 3), which
// arrives in bits 8..15 of the map word (`load_map` reply). ids:
// 0 linear (the inverse-distance/linear mix VERBATIM — bit-exact, § 6),
// 1 sine (sin/cos equal-power — the one constant-sum exception), 2
// cosine (smoothstep), 3/4 exp in/out, 255 custom (§ 4 degradation: a
// dangling selection — no table from the host — evaluates as linear).
// A curve change re-syncs exactly like a mode change: the change-detect
// below compares the FULL bits word, not just the mode. Hard cutoff (mode 0)
// never consults the curve — its render stays bit-exact regardless.

// v193 (card t_2330024a) — CUSTOM CROSSFADE CURVES: `load_xf` answers
// the selected custom curve's node table (host-normalized: sorted,
// endpoint-exact (0,0)→(1,1), `c` = the automation curvature law). The
// table is polled EVERY sync_map — BEFORE the unchanged-map fast path,
// because an in-place library EDIT keeps the map bits identical. The
// 255 arm below runs `t` through the node segments (same law as the
// host's src/xfcurve.rs, f64 here); n == 0 (or a degenerate table)
// stays the linear fallback — never a panic, never silence (§ 4).

// v106: MPE note pressure (poly_at) raises the pressured voice up to
// +3.5 dB — the note still sounds normally at rest, like every older
// slooper release (no pressure = the exact pre-v106 render).

// v195 (card t_0743a172) — LOOP-SEAM CROSSFADE: a looping voice no
// longer hard-wraps at `lend` when its region can carry a crossfade.
// Across the LAST xf frames before `lend` it plays the fading tail
// (LOW) together with the head read from `lst` (HIGH), weighted per
// sample through the SAME xf_weights table as the note-on axes
// (docs/SAMPLER-XFADE.md § 7). The seam curve id arrives from
// SynthHostV1::load_loop_xf (per-asset, polled like the region);
// default 1 = sine = equal-power. A `custom` (255) seam evaluates the
// track's selected custom table through the shared v193 load_xf feed
// (per-seam named selection is future work); empty table = linear,
// the § 4 degradation law. The wrap subtracts span - xf, so
// the head plays exactly once and the seam is continuous at BOTH
// ends. Inert (byte-identical v187 hard wrap): hard-cutoff mode 0
// (§ 7), too-short regions, too-short auto-sized xf — see
// SEAM_XF_* below for the sizing rule.

include!("synth_api.rs");

const VOICES: usize = 24;
const MAX_SLOTS: usize = 64;
const MAX_XF_NODES: usize = 64;

/// v183: release-envelope time constant (seconds) and the gain floor at
/// which a releasing voice is switched off (~345 ms after the key-up).
const RELEASE_TAU: f64 = 0.05;
const RELEASE_FLOOR: f64 = 1.0e-3;

/// v195 (SAMP-LP-3): the loop-SEAM crossfade sizing rule, documented
/// per the card. During the LAST `xf` frames before `lend` the voice
/// plays the fading tail (LOW) together with the head read from `lst`
/// (HIGH) — `xf_weights(curve, u)` at the seam fraction `u`, per
/// sample (§ 7; equal-power `sine` holds the seam's energy flat).
/// The wrap then subtracts `span - xf` so the blend lands exactly at
/// the wrap point and playback resumes at `lst + xf`: the head plays
/// exactly once per period and the seam is continuous at BOTH ends
/// (no spike at u = 0, no jump at the wrap — the only overlap scheme
/// without double-play or a silent gap; the period shrinks by xf,
/// inherent to overlapping the seam). Auto-size from the region:
///
/// ```text
/// xf = min(SEAM_XF_FRAC · span, SEAM_XF_MAX_MS @ buffer rate)
/// ```
///
/// — a quarter of the region, capped at 40 ms so a 4 s pad still
/// crossfades in a musically short span. The seam is INERT (plain
/// v187 hard wrap, byte-identical) when mode = 0 (hard cutoff never
/// crossfades anywhere, § 7), when the region is shorter than
/// SEAM_XF_MIN_SPAN (host floor MIN_LOOP_FRAMES = 32, doubled — a
/// crossfade that short is its own click), or when the auto-sized xf
/// would be shorter than SEAM_XF_MIN_FRAMES.
const SEAM_XF_FRAC: f64 = 0.25;
const SEAM_XF_MAX_MS: f64 = 40.0;
const SEAM_XF_MIN_SPAN: f64 = 64.0;
const SEAM_XF_MIN_FRAMES: f64 = 16.0;

/// v444 (card t_534717e9): the per-recording amplitude ENVELOPE. Each
/// voice snapshots the asset's `SynthEnvV1` at note_on (`resolve_env`);
/// an UNSET attack/release takes the v445 AUTO declick ramp
/// (`slooper_auto_env` in synth_api.rs: the shortest ramp that hides the
/// start/end step, 0 ms for a recording that already starts/ends near 0 —
/// such a recording renders byte-identically to v442); the other unset
/// fields take the AUTO_* identity constants below. Shape law, all times
/// in OUTPUT samples, every ramp runs through `xf_weights(curve)`:
///   attack  : level = hi(age / A)                    (0 -> 1)
///   decay   : level = 1 - (1 - S) * hi((age-A) / D)  (1 -> S, then holds S)
///   release : level = lvl_at_off * lo(rel_age / R)   (to 0, then voice off)
///   tail    : the last R output samples before the tail-cut / buffer-end
///             hard stop fade by lo(1 - rem / R) — release_ms ALSO sizes
///             this ramp-out (the v445 AUTO release when release is unset), so a
///             sample that does not end at 0 no longer steps at its end.
/// The envelope clock is per NOTE (`age` never resets at a loop wrap) and a
/// looping voice has no tail ramp (it never reaches the end). A release_ms
/// that is SET replaces the v183 exponential ramp; unset keeps it.
const AUTO_DECAY_MS: f64 = 0.0;
const AUTO_SUSTAIN: f64 = 1.0;
const AUTO_CURVE: u32 = 0;
/// A decay toward sustain < 1 never shorter than this (a 0 ms decay is a
/// step — the very click this series removes).
const ENV_MIN_DECAY_MS: f64 = 1.0;

/// Resolved per-voice envelope (output samples). `on` = false is the
/// identity: the voice takes none of the envelope code paths.
#[derive(Clone, Copy)]
struct EnvR {
    on: bool,
    a: f64,
    d: f64,
    s: f64,
    r_set: bool,
    r: f64,
    tail: f64,
    curve: u32,
}

const ENV_OFF: EnvR = EnvR { on: false, a: 0.0, d: 0.0, s: 1.0, r_set: false, r: 0.0, tail: 0.0, curve: 0 };

fn resolve_env(e: &SynthEnvV1, sr: f64, auto: (f64, f64)) -> EnvR {
    let ms = |bit: u32, v: f32, auto: f64| if e.mask & bit != 0 { v as f64 } else { auto };
    let a = ms(1, e.attack_ms, auto.0).max(0.0) * 0.001 * sr;
    let mut d = ms(2, e.decay_ms, AUTO_DECAY_MS).max(0.0) * 0.001 * sr;
    let s = if e.mask & 4 != 0 { (e.sustain as f64).clamp(0.0, 1.0) } else { AUTO_SUSTAIN };
    if s < 1.0 {
        d = d.max(ENV_MIN_DECAY_MS * 0.001 * sr);
    }
    let r_set = e.mask & 8 != 0;
    let r = if r_set { (e.release_ms as f64).max(0.0) * 0.001 * sr } else { 0.0 };
    let tail = if r_set { r } else { auto.1 * 0.001 * sr };
    let curve = if e.mask & 16 != 0 { e.curve } else { AUTO_CURVE };
    let on = a > 0.0 || s < 1.0 || r_set || tail > 0.0;
    if !on {
        return ENV_OFF;
    }
    EnvR { on, a, d, s, r_set, r, tail, curve }
}

/// Held level (attack -> decay -> sustain) at `age` output samples.
fn env_held(e: &EnvR, xf: &[XfNodeV1], age: f64) -> f64 {
    if e.a > 0.0 && age < e.a {
        return xf_weights(e.curve, xf, age / e.a).1;
    }
    if e.s < 1.0 {
        let t = age - e.a;
        if t >= e.d {
            return e.s;
        }
        return 1.0 - (1.0 - e.s) * xf_weights(e.curve, xf, t / e.d).1;
    }
    1.0
}

/// Longest playable stretch of a sample, in frames.
const MAX_FRAMES: usize = 12 * 1024 * 1024;

/// v2310: a hold on one rack buffer. Clone and drop only count references.
struct Held {
    host: *const SynthHostV1,
    asset: SynthAssetV1,
}

impl Held {
    const NONE: Held = Held {
        host: core::ptr::null(),
        asset: SynthAssetV1 { data: core::ptr::null(), len: 0, sample_rate: 0 },
    };

    /// `asset` must come from this thread's latest `load_asset`, or be held.
    unsafe fn new(host: *const SynthHostV1, asset: SynthAssetV1) -> Held {
        ((*host).hold_asset)(&asset);
        Held { host, asset }
    }
}

impl Clone for Held {
    fn clone(&self) -> Held {
        if self.host.is_null() {
            return Held::NONE;
        }
        unsafe { Held::new(self.host, self.asset) }
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        if !self.host.is_null() {
            unsafe { ((*self.host).release_asset)(&self.asset) }
        }
    }
}

impl core::ops::Deref for Held {
    type Target = [f32];
    fn deref(&self) -> &[f32] {
        if self.host.is_null() {
            return &[];
        }
        unsafe { core::slice::from_raw_parts(self.asset.data, (self.asset.len as usize).min(MAX_FRAMES)) }
    }
}

/// One cached rack asset (identity = host pointer + length, so a
/// re-recorded/trimmed sample under the SAME id is picked up, v0.10 rule).
/// `lst`/`lend` are the v187 loop region in buffer frames (end EXCLUSIVE;
/// lend == 0.0 means OFF) — re-queried EVERY sync, because toggling the
/// loop or moving the region leaves the buffer bytes untouched and would
/// otherwise never be picked up. `lxf` is the v195 seam curve id, polled
/// in the same breath for the same reason. `ts`/`te` are the v190 attack/tail
/// trim window (start inclusive, end EXCLUSIVE; te == 0.0 means no trim),
/// polled on the same every-sync rule via SynthHostV1::load_trim.
struct Buf {
    id: u32,
    rate: f64,
    lst: f64,
    lend: f64,
    lxf: u32,
    ts: f64,
    te: f64,
    /// v442: per-recording envelope record (SynthHostV1::load_env), polled
    /// every sync like the region/trim; v444 snapshots it into each voice
    /// at note_on (`resolve_env`).
    env: SynthEnvV1,
    data: Held,
}

/// A mapped slot: rack asset, the note the sample IS, and the velocity
/// the layer answers (v52 R2).
#[derive(Clone, Copy)]
struct Slot {
    asset: u32,
    root: f64,
    vel: u8,
}

struct Voice {
    on: bool,
    pos: f64,
    rate: f64,
    vel: f64,
    note: u8,
    // v183: per-note release identity + envelope.
    ch: u8,          // the channel this voice was played on
    pid: u64,        // press id of the note_on CALL that started it
    rel: f64,        // release gain (1.0 while held, ramps after off)
    releasing: bool, // note_off fired for this voice's press
    press: f64,
    // v187: loop region snapshot from the buffer cache at note_on
    // (frames, end EXCLUSIVE; lend == 0.0 = OFF → the wrap is skipped).
    lst: f64,
    lend: f64,
    // v190: trim window snapshot at note_on (frames, end EXCLUSIVE;
    // te == 0.0 = no trim → start 0 and the stop check is skipped).
    ts: f64,
    te: f64,
    // v195: sized seam crossfade (frames; 0.0 = hard wrap — OFF, mode 0,
    // too-short region) and its curve id (§ 3 id space), both snapshotted
    // from the cache + map mode at note_on like lst/lend.
    seam: f64,
    seam_curve: u32,
    // v444: envelope snapshot + per-note clocks (output samples). `age`
    // runs from note_on and is NEVER reset by the loop wrap; `lvl` is
    // the held level, frozen at the note-off; `rel_age` counts the
    // explicit release ramp (only when the env sets release_ms).
    env: EnvR,
    age: f64,
    lvl: f64,
    rel_age: f64,
    buf: Held,
}

struct Sampler {
    host: *const SynthHostV1,
    sr: f64,
    // Legacy params from the last processed param frame — `note_on` runs
    // between blocks, so this is exact for anything the user can set.
    asset: i32,
    root: f64,
    // Last EFFECTIVE map seen (change detection; raw order = host order).
    // v188: `raw_bits` holds the FULL map word (mode | curve << 8 |
    // exists<<31) — the compare is bits, so a curve change re-pushes
    // state exactly like a mode change does (SAMPLER-XFADE.md § 3).
    raw: [u64; MAX_SLOTS],
    raw_n: usize,
    raw_bits: u32,
    has_map: bool,
    // Effective slots, SORTED ascending by root (params fallback merged).
    slots: std::vec::Vec<Slot>,
    mode: u32,
    // v188: the selected crossfade curve id (bits 8..15; see xf_weights).
    curve: u32,
    // v193: the selected CUSTOM curve's node table as published by the
    // host (normalized at publish: sorted, endpoint-exact — see the
    // load_xf ABI doc). Empty = no custom table (degrade to linear).
    xf: std::vec::Vec<XfNodeV1>,
    // One entry per mapped asset, ascending by id. Like `slots` and `xf`,
    // sized once in `create`, so the audio thread never grows it.
    cache: std::vec::Vec<Buf>,
    bend_st: f64, // v100: pitch bend (roll GLIDE lane), semitones
    // v183: monotonic press id — one increment per note_on CALL; every
    // voice that call starts shares it, which is what a key-up matches.
    pid: u64,
    voices: [Voice; VOICES],
    next: usize,
}

extern "C" fn create(sr: f64, host: *const SynthHostV1) -> *mut core::ffi::c_void {
    // v164 (card t_0c73850c): capture the host vtable so slooper_vnote
    // can ask the host for the EDO-tuned key position (null stays the
    // pre-v164 identity).
    unsafe { SLOOPER_HOST = host; }
    let s = Box::new(Sampler {
        host,
        sr: if sr > 1.0 { sr } else { 48000.0 },
        asset: -1,
        root: 48.0,
        raw: [0u64; MAX_SLOTS],
        raw_n: 0,
        raw_bits: 0,
        has_map: false,
        slots: std::vec::Vec::with_capacity(MAX_SLOTS),
        mode: 0,
        curve: 0,
        xf: std::vec::Vec::with_capacity(MAX_XF_NODES),
        cache: std::vec::Vec::with_capacity(MAX_SLOTS),
        voices: core::array::from_fn(|_| Voice {
            on: false,
            pos: 0.0,
            rate: 1.0,
            vel: 0.0,
            note: 0,
            ch: 0,
            pid: 0,
            rel: 1.0,
            releasing: false,
            press: 0.0,
            lst: 0.0,
            lend: 0.0,
            ts: 0.0,
            te: 0.0,
            seam: 0.0,
            seam_curve: 0,
            env: ENV_OFF,
            age: 0.0,
            lvl: 1.0,
            rel_age: 0.0,
            buf: Held::NONE,
        }),
        next: 0,
        bend_st: 0.0,
        pid: 0,
    });
    Box::into_raw(s) as *mut core::ffi::c_void
}

extern "C" fn destroy(s: *mut core::ffi::c_void) {
    if !s.is_null() {
        drop(unsafe { Box::from_raw(s as *mut Sampler) });
    }
}

/// Pull the current key map from the host and, if it (or the asset
/// contents under it) changed, rebuild the slot table + buffer cache.
/// Only touches the host when something actually moved, so calling it
/// from both `process` and `note_on` is cheap.
fn sync_map(s: &mut Sampler) {
    if s.host.is_null() {
        return;
    }
    let host = unsafe { &*s.host };
    if host.abi != SLOOPER_SYNTH_ABI {
        return;
    }
    let mut packed = [0u64; MAX_SLOTS];
    let mut bits = 0u32;
    let n = ((host.load_map)(packed.as_mut_ptr(), MAX_SLOTS as u32, &mut bits) as usize)
        .min(MAX_SLOTS);
    let has_map = bits & 0x8000_0000 != 0;
    let mode = bits & 0xFF;
    // v188: the crossfade curve id rides bits 8..15 (SAMPLER-XFADE.md § 3).
    let curve = (bits >> 8) & 0xFF;
    // v193: poll the custom crossfade node table BEFORE any early return
    // — an in-place library EDIT keeps the map bits identical, so the
    // table needs its own change-detect (§ 5; the host published it
    // normalized, capped by XF_MAX_NODES < the buffer below).
    {
        let mut xn = [XfNodeV1::default(); MAX_XF_NODES];
        let nx = ((host.load_xf)(xn.as_mut_ptr(), MAX_XF_NODES as u32) as usize).min(MAX_XF_NODES);
        if nx != s.xf.len() || s.xf.iter().zip(xn.iter()).any(|(a, b)| a != b) {
            s.xf.clear();
            s.xf.extend_from_slice(&xn[..nx]);
        }
    }
    // Effective slot list: the map if the track has one, else the legacy
    // params as a single slot.
    let mut eff = [0u64; MAX_SLOTS];
    let mut en = 0usize;
    if has_map {
        eff[..n].copy_from_slice(&packed[..n]);
        en = n;
    } else if s.asset >= 0 {
        // Legacy fallback: one slot answering every velocity.
        eff[0] = ((s.asset as u64) << 16) | (127u64 << 8) | ((s.root as u64) & 0xFF);
        en = 1;
    }
    // v188: FULL-word compare (mode + curve + exists bit) — selecting a
    // new curve must re-push state exactly like selecting a new mode.
    if en == s.raw_n && bits == s.raw_bits && eff[..en] == s.raw[..en] {
        // Same set in the same order (the host publishes stably) — only
        // the asset CONTENTS under it may have moved.
        sync_bufs(s);
        return;
    }
    // Rebuild the slot list sorted by (root, vel), so each root's velocity
    // layers sit in a contiguous ascending run. Insert after equals: two
    // slots on the same root keep their map order and the LOWER-indexed one
    // wins the cutoff scan. (`sort_by` allocates past 20 slots.)
    s.slots.clear();
    for e in &eff[..en] {
        let sl = Slot {
            asset: (e >> 16) as u32,
            root: (e & 0xFF) as f64,
            vel: ((e >> 8) & 0xFF) as u8,
        };
        let at = s.slots.partition_point(|o| (o.root, o.vel) <= (sl.root, sl.vel));
        s.slots.insert(at, sl);
    }
    s.mode = mode;
    s.curve = curve;
    s.raw[..en].copy_from_slice(&eff[..en]);
    s.raw_n = en;
    s.raw_bits = bits;
    s.has_map = has_map;
    // Drop cache entries no slot references anymore, then refresh all.
    let slots = &s.slots;
    s.cache.retain(|b| slots.iter().any(|sl| sl.asset == b.id));
    sync_bufs(s);
}

/// Where asset `id` is in the cache, or where it belongs.
fn cached(s: &Sampler, id: u32) -> Result<usize, usize> {
    s.cache.binary_search_by_key(&id, |b| b.id)
}

/// Hold every changed asset in the cache.
fn sync_bufs(s: &mut Sampler) {
    let host = unsafe { &*s.host };
    for i in 0..s.slots.len() {
        let id = s.slots[i].asset;
        let mut info = SynthAssetV1::default();
        let ok = (host.load_asset)(id, &mut info) == 1 && info.len > 0 && !info.data.is_null();
        let at = cached(s, id);
        if !ok {
            if let Ok(k) = at {
                s.cache.remove(k);
            }
            continue;
        }
        // v187: the loop region is polled on EVERY sync, not only when
        // the buffer moves — toggling the loop or dragging the region
        // leaves the sample bytes exactly as they were.
        let mut ls = 0.0;
        let mut le = 0.0;
        if (host.load_loop)(id, &mut ls, &mut le) != 1 {
            ls = 0.0;
            le = 0.0;
        }
        // v190: the trim window is polled on the same every-sync rule
        // (same values, same reason).
        let mut tstart = 0.0;
        let mut tend = 0.0;
        if (host.load_trim)(id, &mut tstart, &mut tend) != 1 {
            tstart = 0.0;
            tend = 0.0;
        }
        // v195: seam curve id polled with the region (same live-edit
        // reason). Meaningless while the region is OFF — the voice only
        // consults it behind `lend > lst`, so 0 = linear is safe here.
        let lxf = if ls < le { (host.load_loop_xf)(id) } else { 0 };
        // v442: envelope record, same every-sync rule; mask 0 = all auto.
        let mut env = SynthEnvV1::default();
        if (host.load_env)(id, &mut env) != 1 {
            env = SynthEnvV1::default();
        }
        if let Ok(k) = at {
            let b = &mut s.cache[k];
            if b.data.asset.data == info.data && b.data.asset.len == info.len {
                b.env = env;
                b.lst = ls;
                b.lend = le;
                b.lxf = lxf;
                b.ts = tstart;
                b.te = tend;
                continue; // buffer contents unchanged
            }
        }
        let rate = if info.sample_rate > 1 {
            info.sample_rate as f64
        } else {
            s.sr
        };
        let buf = Buf {
            id,
            rate,
            lst: ls,
            lend: le,
            lxf,
            ts: tstart,
            te: tend,
            env,
            data: unsafe { Held::new(s.host, info) },
        };
        match at {
            Ok(k) => s.cache[k] = buf,
            Err(k) => s.cache.insert(k, buf),
        }
    }
}

/// v57: gain relative to the layer's RECORDED dynamic — that velocity
/// is unity (0 dB); the note's velocity scales around it, capped so a
/// soft layer hit hard cannot detonate the mix.
fn vel_gain(note_vel: u8, rec_vel: u8) -> f64 {
    (note_vel as f64 / (rec_vel.max(1) as f64)).min(4.0)
}

/// v188 (SAMP-XF-1): the in-script duplicate of the host `src/xfcurve.rs`
/// table (scripts compile standalone and cannot import host modules;
/// SAMPLER-XFADE.md § 2: both sides agree to ≤1 ulp on non-linear arms,
/// and the linear arm returns `t` / `1 − t` VERBATIM so the default
/// reproduces the pre-series engine bit-for-bit, § 6). Every arm is
/// endpoint-exact (f(0)=0, f(1)=1) and monotonic; `sine` is the ONLY
/// equal-power pair (its complement is cos — the others are constant-sum
/// by law). v193 (SAMP-XF-3): id 255 evaluates the host-published node
/// table through `xf_custom` below; a degenerate table (or n == 0 —
/// nothing published) degrades to linear, and so does any unknown id
/// — never a panic, never silence (§ 4).
fn xf_weights(curve: u32, xf: &[XfNodeV1], t: f64) -> (f64, f64) {
    match curve {
        1 => {
            let a = std::f64::consts::FRAC_PI_2 * t;
            (a.cos(), a.sin())
        }
        2 => {
            let h = (1.0 - (std::f64::consts::PI * t).cos()) * 0.5;
            (1.0 - h, h)
        }
        3 | 4 => {
            // e⁴ − 1 from the SAME expression the numerator uses, so
            // t = 1 divides a value by itself: exactly 1.0 (endpoint law).
            let den = 4.0f64.exp() - 1.0;
            let h = if curve == 3 {
                ((4.0 * t).exp() - 1.0) / den
            } else {
                1.0 - ((4.0 * (1.0 - t)).exp() - 1.0) / den
            };
            (1.0 - h, h)
        }
        255 => match xf_custom(xf, t) {
            Some(h) => (1.0 - h, h),
            None => (1.0 - t, t),
        },
        _ => (1.0 - t, t),
    }
}

/// v193: f64 duplicate of the automation curvature law (`warp`) — the
/// script runtime is a separate compilation unit, so the math must live
/// here (same idiom as `vel_gain`, SAMPLER-XFADE.md § 1/§ 5).
fn warp_f64(c: f64, u: f64) -> f64 {
    let u = u.clamp(0.0, 1.0);
    let c = c.clamp(-1.0, 1.0);
    if c >= 0.0 {
        1.0 - (1.0 - u).powf(1.0 + 2.0 * c)
    } else {
        u.powf(1.0 - 2.0 * c)
    }
}

/// v193 (SAMP-XF-3): evaluate the host-published custom node table at
/// blend position `t` — the in-script duplicate of the host's
/// `xfcurve::eval_custom` (binary search for the first node at/after
/// `t`, exact hit returns the node value, segment warp through
/// `warp_f64` with `b.c`). The table arrives normalized (sorted,
/// endpoints exact); any degenerate input — fewer than 2 nodes or a
/// non-finite field — returns None so the caller degrades to linear
/// (§ 4). Allocation-free, RT-safe.
fn xf_custom(xf: &[XfNodeV1], t: f64) -> Option<f64> {
    if xf.len() < 2 {
        return None;
    }
    if xf.iter().any(|n| !(n.t.is_finite() && n.v.is_finite() && n.c.is_finite())) {
        return None;
    }
    let t = t.clamp(0.0, 1.0);
    let hi = match xf.binary_search_by(|n| (n.t as f64).partial_cmp(&t).unwrap_or(core::cmp::Ordering::Equal)) {
        Ok(i) => return Some(xf[i].v as f64),
        Err(i) => i,
    };
    if hi == 0 {
        return Some(xf[0].v as f64);
    }
    if hi >= xf.len() {
        return Some(xf[xf.len() - 1].v as f64);
    }
    let a = xf[hi - 1];
    let b = xf[hi];
    let span = b.t as f64 - a.t as f64;
    if span <= 0.0 {
        return Some(b.v as f64);
    }
    let u = ((t - a.t as f64) / span).clamp(0.0, 1.0);
    let k = warp_f64(b.c as f64, u);
    Some(a.v as f64 + (b.v as f64 - a.v as f64) * k)
}

/// Start one voice on slot `idx` transposed to `note`, scaled by `w`.
/// All voices started by ONE `note_on` call share its press id `pid` and
/// the channel `ch` (v183 release identity).
fn start_voice(s: &mut Sampler, idx: usize, ch: u8, note: u8, vel: u8, w: f64, pid: u64) {
    let slot = s.slots[idx];
    let (buf, lst, lend, ts, te, lxf, brate, env) = match cached(s, slot.asset) {
        Ok(k) => {
            let b = &s.cache[k];
            (b.data.clone(), b.lst, b.lend, b.ts, b.te, b.lxf, b.rate, b.env)
        }
        Err(_) => return,
    };
    let mut vi = None;
    for k in 0..VOICES {
        if !s.voices[k].on {
            vi = Some(k);
            break;
        }
    }
    let vi = vi.unwrap_or_else(|| {
        let k = s.next;
        s.next = (s.next + 1) % VOICES;
        k
    });
    // Pitch = semitone distance from THIS slot's root note (v164: the
    // EDO-mapped virtual note — bit-identical at the default 12-EDO).
    // v164 (card t_0c73850c): EDO-aware semitone offset — tuned key
    // position minus tuned ROOT position, so the root key always sounds
    // the sample natively and the ladder fans EDO steps around it. At the
    // default 12-EDO this is bit-identical to `note - root`.
    let semis = slooper_vnote(note) - slooper_vnote(slot.root as u8);
    let native = (brate / s.sr).clamp(0.25, 4.0);
    let v = &mut s.voices[vi];
    v.on = true;
    // v190: start at the attack frame (ts == 0.0 without a trim — the
    // exact pre-v190 `v.pos = 0.0`).
    v.pos = ts;
    v.rate = ((2.0f64).powf(semis / 12.0) * native).clamp(0.0625, 16.0);
    v.vel = vel_gain(vel, slot.vel) * w;
    v.note = note;
    v.ch = ch;
    v.pid = pid;
    v.rel = 1.0;
    v.releasing = false;
    v.press = 0.0;
    v.lst = lst;
    v.lend = lend;
    v.ts = ts;
    v.te = te;
    // v195: size the seam crossfade once per note (rule documented at
    // SEAM_XF_*). Hard-cutoff mode 0 never crossfades anywhere (§ 7),
    // so the seam stays inert there — that mode's render is bit-exact
    // v187 REGARDLESS of the curve fields (pinned).
    let span = (lend - lst).max(0.0);
    v.seam = if s.mode != 0 && span >= SEAM_XF_MIN_SPAN {
        let xf = (SEAM_XF_FRAC * span).min(SEAM_XF_MAX_MS * brate / 1000.0);
        if xf >= SEAM_XF_MIN_FRAMES && xf < span {
            xf
        } else {
            0.0
        }
    } else {
        0.0
    };
    v.seam_curve = lxf;
    // v445: the AUTO declick ramp is measured on the PLAYABLE window
    // (attack-offset start .. tail-cut stop) — the samples that will
    // actually sound at the edges. O(8) reads, no allocation.
    let auto = {
        let blen = buf.len() as f64 - 1.0;
        let end = if te > 0.0 && te < blen { te } else { blen };
        let (a, b) = (ts as usize, end as usize);
        if a < b && b <= buf.len() {
            slooper_auto_env(&buf[a..b], brate)
        } else {
            (0.0, 0.0)
        }
    };
    v.env = resolve_env(&env, s.sr, auto);
    v.age = 0.0;
    v.lvl = 1.0;
    v.rel_age = 0.0;
    v.buf = buf;
}

/// First/last index of the same-root run containing `i` (slots are sorted
/// by (root, vel), so a root's velocity layers are contiguous).
fn root_run(s: &Sampler, i: usize) -> (usize, usize) {
    let r = s.slots[i].root;
    let mut g0 = i;
    while g0 > 0 && (s.slots[g0 - 1].root - r).abs() < 1e-6 {
        g0 -= 1;
    }
    let mut g1 = i;
    while g1 + 1 < s.slots.len() && (s.slots[g1 + 1].root - r).abs() < 1e-6 {
        g1 += 1;
    }
    (g0, g1)
}

/// Hard-cutoff layer pick inside a root: the HIGHEST layer velocity at or
/// below the note velocity (ties keep the first-listed slot); when every
/// layer sits above the note, the LOWEST layer answers.
fn cutoff_layer(s: &Sampler, i: usize, vel: u8) -> usize {
    let (g0, g1) = root_run(s, i);
    let mut best: Option<(u8, usize)> = None;
    for j in g0..=g1 {
        let ev = s.slots[j].vel;
        if ev <= vel && best.map_or(true, |(bv, _)| ev > bv) {
            best = Some((ev, j));
        }
    }
    best.map_or(g0, |(_, j)| j)
}

/// Crossfade layer mix inside a root: the two layers whose velocities
/// bracket the note velocity, blended by inverse distance. One layer (or
/// note under/over every layer) -> that single layer at full weight, plus
/// an entry of weight 0, which starts no voice.
fn crossfade_layers(s: &Sampler, i: usize, vel: u8) -> [(usize, f64); 2] {
    let (g0, g1) = root_run(s, i);
    let v = vel as i32;
    let mut lo: Option<(i32, usize)> = None; // highest vel <= v
    let mut hi: Option<(i32, usize)> = None; // lowest vel > v
    for j in g0..=g1 {
        let ev = s.slots[j].vel as i32;
        if ev <= v && lo.map_or(true, |(lv, _)| ev > lv) {
            lo = Some((ev, j));
        }
        if ev > v && hi.map_or(true, |(hv, _)| ev < hv) {
            hi = Some((ev, j));
        }
    }
    match (lo, hi) {
        (Some((lv, jl)), Some((hv, jh))) => {
            let t = ((v - lv) as f64 / (hv - lv) as f64).clamp(0.0, 1.0);
            // v188: the blend fraction runs through the selected curve
            // (§ 3: each axis evaluates its own t through the same
            // table). The linear arm returns the exact old (1 − t, t).
            let (w_lo, w_hi) = xf_weights(s.curve, &s.xf, t);
            [(jl, w_lo), (jh, w_hi)]
        }
        (Some((_, j)), None) | (None, Some((_, j))) => [(j, 1.0), (j, 0.0)],
        (None, None) => [(i, 1.0), (i, 0.0)],
    }
}

extern "C" fn note_on(s: *mut core::ffi::c_void, ch: u8, note: u8, vel: u8) {
    if s.is_null() {
        return;
    }
    let sm = unsafe { &mut *(s as *mut Sampler) };
    // v183: one press id per note_on CALL — every voice this call starts
    // shares it, so a key-up can release the whole crossfade group and
    // never touch a later retrigger of the same key.
    sm.pid += 1;
    let pid = sm.pid;
    // A map edited since the last block must answer THIS note (and the
    // very first note after a rebind may arrive before any process call —
    // the v0.10 "first note dropped" pin).
    sync_map(sm);
    if sm.slots.is_empty() {
        return;
    }
    let n = note as f64;
    if sm.mode == 1 {
        // Crossfade: nearest below + nearest above ROOT, inverse-distance
        // mix; each side then expands across its velocity layers (v52 R2).
        let mut lo = None; // last slot with root <= note
        let mut hi = None; // first slot with root > note
        for (i, sl) in sm.slots.iter().enumerate() {
            if sl.root <= n {
                lo = Some(i);
            } else {
                hi = Some(i);
                break;
            }
        }
        match (lo, hi) {
            (Some(i), _) if (sm.slots[i].root - n).abs() < 1e-6 => {
                for (j, w) in crossfade_layers(sm, i, vel) {
                    if w > 0.0 {
                        start_voice(sm, j, ch, note, vel, w, pid);
                    }
                }
            }
            (Some(i), Some(j)) => {
                let span = sm.slots[j].root - sm.slots[i].root;
                let t = if span > 1e-6 {
                    ((n - sm.slots[i].root) / span).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                // v188: the root axis runs its fraction through the
                // selected curve (linear → bit-identical to pre-series;
                // the exact-root and out-of-range branches above stay
                // weight-1.0 arms, immune to the curve by endpoint law).
                let (w_lo, w_hi) = xf_weights(sm.curve, &sm.xf, t);
                for (k, w) in crossfade_layers(sm, i, vel) {
                    let ww = w_lo * w;
                    if ww > 0.0 {
                        start_voice(sm, k, ch, note, vel, ww, pid);
                    }
                }
                for (k, w) in crossfade_layers(sm, j, vel) {
                    let ww = w_hi * w;
                    if ww > 0.0 {
                        start_voice(sm, k, ch, note, vel, ww, pid);
                    }
                }
            }
            (Some(i), None) => {
                for (j, w) in crossfade_layers(sm, i, vel) {
                    if w > 0.0 {
                        start_voice(sm, j, ch, note, vel, w, pid);
                    }
                }
            }
            (None, Some(j)) => {
                for (j2, w) in crossfade_layers(sm, j, vel) {
                    if w > 0.0 {
                        start_voice(sm, j2, ch, note, vel, w, pid);
                    }
                }
            }
            (None, None) => {}
        }
    } else {
        // Hard cutoff: nearest ROOT wins (exact midpoint tie plays the
        // LOWER sample — strict `<` over the ascending scan keeps the
        // first = lower one); inside that root the velocity layer picks.
        let mut best = 0usize;
        let mut bd = f64::MAX;
        for (i, sl) in sm.slots.iter().enumerate() {
            let d = (sl.root - n).abs();
            if d < bd {
                bd = d;
                best = i;
            }
        }
        let j = cutoff_layer(sm, best, vel);
        start_voice(sm, j, ch, note, vel, 1.0, pid);
    }
}

extern "C" fn note_off(s: *mut core::ffi::c_void, ch: u8, note: u8) {
    // v183 (card t_a5130261): release THIS key only. Match voices by
    // (ch, note) and take the OLDEST press still audible on that key:
    // a retrigger (on-on-off) must release the first press and leave
    // the newest sounding. Every voice of the winning press releases
    // together (crossfade starts up to 4 per note_on). The ramp itself
    // runs in `process` — no clicks, no hard cut.
    if s.is_null() {
        return;
    }
    let sm = unsafe { &mut *(s as *mut Sampler) };
    let mut target = u64::MAX;
    for v in sm.voices.iter() {
        if v.on && !v.releasing && v.ch == ch && v.note == note && v.pid < target {
            target = v.pid;
        }
    }
    if target == u64::MAX {
        return; // no audible voice for this key (one-shot already ended)
    }
    for v in sm.voices.iter_mut() {
        if v.on && v.ch == ch && v.note == note && v.pid == target {
            v.releasing = true;
        }
    }
}

extern "C" fn all_off(s: *mut core::ffi::c_void) {
    if s.is_null() {
        return;
    }
    let sm = unsafe { &mut *(s as *mut Sampler) };
    for v in &mut sm.voices {
        v.on = false;
    }
}

extern "C" fn cc(_s: *mut core::ffi::c_void, _ch: u8, _num: u8, _val: u8) {}
extern "C" fn press(_s: *mut core::ffi::c_void, _ch: u8, _val: u8) {}

extern "C" fn process(s: *mut core::ffi::c_void, out: *mut f32, n: usize, params: *const f32) {
    if s.is_null() {
        return;
    }
    let sm = unsafe { &mut *(s as *mut Sampler) };
    sm.asset = unsafe { *params.add(0) }.round() as i32;
    sm.root = unsafe { *params.add(1) }.round() as f64;
    let gain = unsafe { *params.add(2) }.clamp(0.0, 1.0) as f64;
    sync_map(sm);
    if sm.slots.is_empty() || sm.cache.is_empty() {
        return;
    }
    let bend_ratio = (sm.bend_st * (1.0 / 12.0)).exp2(); // v100: glide lane
    // v183: per-SAMPLE release ramp (same idiom as `v.pos`). A
    // per-block coefficient would mis-time the fade on the offline
    // paths, which render in one giant call between two MIDI events:
    // the envelope law must hold for any block size (RT 512 blocks and
    // offline export bounces alike). One extra f64 mul per releasing
    // voice per sample — RT-safe.
    let rel_step = (-1.0f64 / (RELEASE_TAU * sm.sr)).exp();
    // v195: the seam blend evaluates xf_weights per sample, which needs
    // v193's custom table ALONGSIDE the mutable voice walk — take the
    // two field borrows disjointly once per block (Rust per-field
    // splitting; both are stable for the whole block, sync_map already
    // ran, RT has no other writers).
    let (voices, xf_tbl) = (&mut sm.voices, &*sm.xf);
    for k in 0..n {
        let mut acc = 0.0f64;
        for v in voices.iter_mut() {
            if !v.on {
                continue;
            }
            // v190: tail cut. `te` is the host-clamped exclusive stop
            // frame (0.0 = no trim → the check is skipped entirely and
            // the render stays byte-identical). A looping voice never
            // reaches it: its wrap boundary sits inside the window.
            if v.te > 0.0 && v.pos >= v.te {
                v.on = false;
                continue;
            }
            let buf: &[f32] = &v.buf;
            let i = v.pos as usize;
            if i + 1 >= buf.len() {
                v.on = false;
                continue;
            }
            let frac = v.pos - i as f64;
            let a = buf[i] as f64;
            let b = buf[i + 1] as f64;
            let mut smp = a + (b - a) * frac;
            // v195: seam crossfade window (rule + scheme docs at
            // SEAM_XF_*). LOW = the tail read we just did (continuous
            // from the solo run), HIGH = the head from `lst` read
            // ahead in lockstep. `pos` is always < lend at this point
            // (the wrap below ran on the previous advance), so u is in
            // [0,1) and the head read stays inside the region.
            if v.seam > 0.0 {
                let s0 = v.lend - v.seam;
                if v.pos >= s0 {
                    let u = (v.pos - s0) / v.seam;
                    let (w_lo, w_hi) = xf_weights(v.seam_curve, xf_tbl, u);
                    let hp = v.lst + (v.pos - s0);
                    let j = hp as usize;
                    let hf = hp - j as f64;
                    let head = if j + 1 < buf.len() {
                        let c = buf[j] as f64;
                        c + (buf[j + 1] as f64 - c) * hf
                    } else {
                        buf[j] as f64
                    };
                    smp = w_lo * smp + w_hi * head;
                }
            }
            let mut g = v.vel * v.rel * (1.0 + 0.5 * v.press);
            let adv = v.rate * bend_ratio;
            if v.env.on {
                // v444: held level (frozen at the note-off), explicit
                // release ramp, and the tail ramp-out before the hard stop.
                if !v.releasing {
                    v.lvl = env_held(&v.env, xf_tbl, v.age);
                }
                g *= v.lvl;
                if v.releasing && v.env.r_set {
                    if v.rel_age >= v.env.r {
                        v.on = false;
                        v.releasing = false;
                        continue;
                    }
                    g *= xf_weights(v.env.curve, xf_tbl, v.rel_age / v.env.r).0;
                }
                if v.env.tail > 0.0 && v.lend <= v.lst {
                    let blen = buf.len() as f64 - 1.0;
                    let end = if v.te > 0.0 && v.te < blen { v.te } else { blen };
                    let rem = (end - v.pos) / adv.max(1e-9);
                    if rem < v.env.tail {
                        g *= xf_weights(v.env.curve, xf_tbl, 1.0 - rem / v.env.tail).0;
                    }
                }
                v.age += 1.0;
            }
            acc += smp * g;
            v.pos += adv;
            // v187: loop wrap. `lend` is the host-clamped exclusive
            // boundary (OFF voices keep lend == 0.0 and never enter —
            // the OFF render stays byte-identical). Subtracting the
            // exact span survives pitch rates past one frame; the voice
            // keeps wrapping while it lives, release ramp included.
            // v195: with a sized seam the step is span - xf — that is
            // what lands the voice at `lst + xf` (the head blend
            // already consumed) and keeps the seam continuous.
            if v.lend > v.lst {
                let step = (v.lend - v.lst) - v.seam;
                while v.pos >= v.lend {
                    v.pos -= step;
                }
            }
            if v.releasing && v.env.on && v.env.r_set {
                v.rel_age += 1.0;
            } else if v.releasing {
                v.rel *= rel_step;
                if v.rel < RELEASE_FLOOR {
                    v.on = false;
                    v.releasing = false;
                }
            }
            if v.pos > buf.len() as f64 - 1.0 {
                v.on = false;
            }
        }
        unsafe {
            *out.add(k) += (acc * gain) as f32;
        }
    }
}

static PARAMS: [SynthParamV1; 3] = [
    SynthParamV1 { label: c"asset".as_ptr(), min: 0.0, max: 4095.0, default: 0.0 },
    SynthParamV1 { label: c"root note".as_ptr(), min: 12.0, max: 108.0, default: 48.0 },
    SynthParamV1 { label: c"gain".as_ptr(), min: 0.0, max: 1.0, default: 0.8 },
];

pub static DESC: SynthInfoV1 = SynthInfoV1 {
    abi: SLOOPER_SYNTH_ABI,
    name: c"sampler".as_ptr(),
    author: c"slooper".as_ptr(),
    description:
        c"Play rack assets pitched across the keyboard; the map window binds many samples to key zones".as_ptr(),
    n_params: 3,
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

// Exported by name, except in slooper's own tests: they compile more than one
// script into one program. A plain `#[no_mangle]` does in your own script.
#[cfg_attr(not(test), no_mangle)]
pub extern "C" fn slooper_synth_info() -> *const SynthInfoV1 {
    &DESC
}

// --- v100 (card t_52aa65b1): channel pitch bend = the piano-roll GLIDE lane.
// The host decodes 14-bit MIDI bend to SEMITONES (full deflection = ±12) and
// calls this before the next process() block; every sounding voice's pitch is
// multiplied by 2^(st/12) there, so baked glide bends HELD notes live.
#[cfg_attr(not(test), no_mangle)]
pub extern "C" fn bend(s: *mut core::ffi::c_void, _ch: u8, st: f32) {
    if s.is_null() {
        return;
    }
    unsafe { &mut *(s as *mut Sampler) }.bend_st = st as f64;
}

// v106 (card t_a4df161f): MPE note pressure (raw MIDI byte) lifts the
// matching live voice's level by up to +3.5 dB (x1.5 at 127; 0 = normal).
#[cfg_attr(not(test), no_mangle)]
pub extern "C" fn poly_at(s: *mut core::ffi::c_void, _ch: u8, note: u8, val: u8) {
    if s.is_null() {
        return;
    }
    let p = unsafe { &mut *(s as *mut Sampler) };
    for v in p.voices.iter_mut() {
        if v.on && v.note == note {
            v.press = val as f64 / 127.0;
        }
    }
}

static DESC_V3: SynthInfoV3 = SynthInfoV3 { abi: SLOOPER_SYNTH_ABI_V3, bend, poly_at };

#[cfg_attr(not(test), no_mangle)]
pub extern "C" fn slooper_synth_info_v3() -> *const SynthInfoV3 {
    &DESC_V3
}
