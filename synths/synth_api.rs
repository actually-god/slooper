// ============================================================ slooper ==
// synth_api.rs — the slooper synthesizer ABI, version 1.
//
// THIS FILE IS NOT AUTHORED BY HAND AS A STANDALONE PROGRAM. It is a shared
// contract, written into every synths folder by slooper itself and embedded
// in the binary — the copy in the slooper source tree (synths/synth_api.rs)
// is the single source of truth. Synth scripts
// pull it in with:
//
//     include!("synth_api.rs");
//
// ---------------------------------------------------------------------------
// What a synth is
// ---------------------------------------------------------------------------
// A synth script is one standalone Rust file, compiled by slooper with
//
//     rustc --edition 2021 --crate-type cdylib -C opt-level=2 <file>
//
// and instantiated PER TRACK (each track plays its MIDI clips through its
// own synth; no binding means the built-in `piano`). Where an effect turns
// audio into audio, a synth turns NOTES into audio:
//
//   * `create(sr, host)`      — allocate your voice state. `host` may be
//                              null (never used outside a track); keep the
//                              pointer only if you need host.load_asset.
//   * `destroy(s)`            — free it.
//   * `note_on(s, ch, note, vel)`  — start a voice (vel 1..=127).
//   * `note_off(s, ch, note)`      — release it.
//   * `all_off(s)`            — panic stop: every voice off, immediately.
//   * `cc(s, ch, num, val)`   — a controller change from a clip.
//   * `press(s, ch, val)`     — channel pressure from a clip.
//   * `process(s, out, n, params)` — append n mono samples to `out`
//     (already zeroed), on the audio thread. Allocation-free, no locks,
//     no I/O, must never panic. `params` points to n_params f32 sliders.
//
// v2 additions (SLOW-rolling: your script keeps working on v1 unchanged —
// see SynthInfoV2 below for the ladder recipe):
//   * `bend(s, ch, st)`       — channel pitch bend in SEMITONES; this is
//     where the piano roll's GLIDE lane lands (a full deflection = ±12).
//     Multiply voice pitch by 2^(st/12) for every live voice on `ch` —
//     oscillator-style voices can re-pitch each block; delay-loop models
//     (Karplus-Strong plucks) freeze the loop length at strike time, so
//     they apply the bend at trigger, which is ABI-legal for them.
//
// v3 additions (see SynthInfoV3 below — same ladder, add-only):
//   * `poly_at(s, ch, note, val)` — PER-NOTE aftertouch (MPE note
//     pressure), raw 0..=127 exactly like press/cc: your curve, your
//     meaning. Apply to the live voice (ch, note) only — leave the
//     others alone. val = 0 means released pressure, not silence.
//
// Named choices (see SynthMetaV1 below - optional, add-only): a param with a
// few fixed settings can be a dropdown of names instead of a slider.
//
// Notes arrive with sample-accurate batching: slooper calls note_on /
// note_off / cc / press immediately BEFORE the process call that covers
// that audio block segment, so you may start a voice directly in note_on.
//
// ---------------------------------------------------------------------------
// The host table (optional, for samplers)
// ---------------------------------------------------------------------------
// `SynthHostV1::load_asset(host, id, out)` copies the current description
// of audio asset `id` from the rack into `out` (data pointer, length,
// sample rate) and returns 1, or 0 when the id is unknown. The pointer is
// ONLY valid until the next load_asset call on the same thread. To keep the
// sample longer, take a hold on it with `hold_asset` (that is what the
// bundled sampler does). Do not copy it: copying a long sample takes longer
// than an audio block lasts.
//
// REQUIRED pieces (mirrors the effect ABI):
//   1. `pub static DESC: SynthInfoV1`
//   2. `#[no_mangle] pub extern "C" fn slooper_synth_info() -> *const SynthInfoV1`
//   3. every function pointer in DESC non-null.
// ---------------------------------------------------------------------------

pub const SLOOPER_SYNTH_ABI: u32 = 1;
pub const SLOOPER_MAX_SYNTH_PARAMS: usize = 16;

#[repr(C)]
pub struct SynthParamV1 {
    pub label: *const core::ffi::c_char,
    pub min: f32,
    pub max: f32,
    pub default: f32,
}

/// A rack asset handed to a sampler (see SynthHostV1::load_asset).
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct SynthAssetV1 {
    pub data: *const f32,
    pub len: u32,
    pub sample_rate: u32,
}

/// Host services available to synths at create time.
///
/// Host fields are APPEND-ONLY: the ABI marker stays at 1 because scripts
/// only ever read fields their own `synth_api.rs` copy knows, and the
/// struct layout prefix is frozen. A script compiled against an older
/// copy is handed the same (longer) table and never touches the new
/// fields.
#[repr(C)]
pub struct SynthHostV1 {
    pub abi: u32,
    /// Fill `out` with asset `id`; 1 = filled, 0 = unknown id. The pointer
    /// stays valid only until the next load_asset on this thread, unless
    /// you take a hold on it (`hold_asset`).
    pub load_asset: extern "C" fn(id: u32, out: *mut SynthAssetV1) -> u8,
    /// v51: the multi-sample key map of the track whose synth is calling
    /// (valid synchronously while the host is inside your `process()` or
    /// `note_on()` — exactly like `load_asset`). Fill `slots[0..n]` with
    /// the mapped samples, each packed as
    /// `(asset_id << 16) | (velocity << 8) | root_note` — read the parts
    /// back with `slot >> 16` (rack asset id), `(slot >> 8) & 0xFF`
    /// (velocity layer) and `slot & 0xFF` (root note, a MIDI number
    /// 0..=127). The velocity byte carries per-slot velocity layers
    /// (v52 R2): several slots may share one root note, each answering a
    /// dynamic. Hard cutoff picks, within the winning root, the highest
    /// layer whose velocity is at/below the played velocity (the lowest
    /// layer answers notes under every layer); crossfade blends the two
    /// layers whose velocities bracket the played velocity by inverse
    /// distance (the same pitch-axis rule applies between roots). A
    /// layer at velocity 127 answers every note, so single-layer maps
    /// behave exactly like the pre-v52 key map. Write
    /// the map mode to `*mode` (low bits: 0 = hard cutoff, switch at the
    /// midpoint, a note exactly halfway uses the lower sample; 1 =
    /// crossfade, bend the two nearest samples to the note and mix them
    /// by inverse distance. Bit 31: this track HAS a key map — with
    /// n == 0 that means "mapped to nothing", i.e. silence, NOT the
    /// legacy params), and return n (at most `max`). n == 0 with bit 31
    /// clear means no map at all — the legacy single-asset params rule.
    pub load_map: extern "C" fn(slots: *mut u64, max: u32, mode: *mut u32) -> u32,
    /// v164 (card t_0c73850c): the live N-EDO tuning of the track whose
    /// synth is calling — returns the FRACTIONAL 12-EDO key position of
    /// `note` relative to A4 (the same units the old literal
    /// `note as f64 - 69.0` produced). At the default 12-EDO tuning the
    /// answer is bit-for-bit `note as f64 - 69.0`, so `slooper_vnote(note)`
    /// below equals `note as f64` and an unretuned render is byte-identical.
    /// Valid synchronously inside any callback, like `load_asset`.
    pub tune_key: extern "C" fn(note: u8) -> f64,
    /// v187 (card t_d1583352): the sample-loop region the host recorded
    /// for rack asset `id` (the sample-edit window's loop controls).
    /// Fills `*start` / `*end` with FRAME indices into the exact buffer
    /// `load_asset` serves for the same id (end EXCLUSIVE — a voice plays
    /// frame `end` never, it wraps there) and returns 1; returns 0 when
    /// looping is off, the id is unknown, or the buffer is too short to
    /// loop. The host has ALREADY clamped: `0 <= start < end <= len - 1`
    /// and `end - start >= 32` frames, so `start + (pos - end)` wrapping
    /// stays inside the buffer at every legal pitch rate. A script that
    /// loops must wrap its voice position by subtracting
    /// `end - start` while `pos >= end` (survives rates above one frame),
    /// keep looping through its release envelope until the voice actually
    /// dies, and — when this returns 0 — behave exactly as if it had
    /// never asked. Valid synchronously inside any callback, like
    /// `load_asset`; call it whenever you poll the rack, since the
    /// region can change while the buffer bytes stay identical.
    pub load_loop: extern "C" fn(id: u32, start: *mut f64, end: *mut f64) -> u8,
    /// v190 (card t_22ddd221): the attack/tail trim of rack asset `id`
    /// (the sample-edit window's `attack_offset_ms` / `tail_cut_ms`).
    /// Fills `*start` with the FIRST frame a voice plays (the attack
    /// offset — leading silence/click is skipped) and `*end` with the
    /// frame playback stops AT (end EXCLUSIVE — frame `end` and everything
    /// after it never sounds; that is the tail cut), and returns 1.
    /// Returns 0 when the asset plays through untouched (both offsets 0,
    /// the id is unknown, or the buffer is too short to trim). The host
    /// has ALREADY clamped: `0 <= start < end <= len - 1` and
    /// `end - start >= 32` frames, and a `load_loop` region for the same
    /// id is clamped INSIDE this window, so a looping voice can never
    /// leave it. A script that trims starts its voices at `start` and
    /// silences a voice when its position reaches `end`; when this
    /// returns 0 it must behave exactly as if it had never asked. Valid
    /// synchronously inside any callback, like `load_asset`; call it
    /// whenever you poll the rack, since the offsets can change while
    /// the buffer bytes stay identical.
    pub load_trim: extern "C" fn(id: u32, start: *mut f64, end: *mut f64) -> u8,
    /// v195 (card t_0743a172): the LOOP-SEAM crossfade curve id for
    /// rack asset `id` (the sample-edit loop section's seam-shape
    /// selection, docs/SAMPLER-XFADE.md § 7). Returns the curve id
    /// (u8 widened to u32) from the SAME id space `load_map` puts in
    /// bits 8..15: 0 linear, 1 sine, 2 cosine, 3 exp in, 4 exp out,
    /// 255 custom — but the seam default is 1 (`sine`, the equal-power
    /// pair), NOT 0, because a seamless loop is the whole point. The
    /// value is only meaningful when `load_loop` returned 1 for the
    /// same id; off/unknown answers 0 (linear, inert anyway). Unknown
    /// or custom (255) ids must evaluate as LINEAR in the script until
    /// the custom node library transport lands — degrade, never panic,
    /// never silence (§ 4). A looping script crossfades its seam:
    /// across the last xf frames before `end` it plays the fading tail
    /// (LOW) together with the head read from `start` (HIGH) weighted
    /// by the curve at the seam fraction u, then continues from
    /// `start + xf` — the wrap subtracts `end - start - xf` so the head
    /// plays exactly once and the seam is continuous at both ends.
    /// Valid synchronously inside any callback, like `load_asset`.
    pub load_loop_xf: extern "C" fn(id: u32) -> u32,
    /// v193 (card t_2330024a, SAMP-XF-3): the selected CUSTOM crossfade
    /// curve of the track whose synth is calling (docs/SAMPLER-XFADE.md
    /// § 5). Fill `nodes[0..n]` with the curve's nodes — sorted by `t`,
    /// endpoint-exact (`(0,0)` first, `(1,1)` last, the host normalized
    /// them), all values in [0,1] except `c` in [-1,1] — and return n
    /// (at most `max`). `n == 0` means no custom curve is in effect:
    /// evaluate the built-in table instead (a dangling selection
    /// degrades to `linear` — never panic, never silence, § 4). The
    /// node `c` curvature follows the automation-manager law: `0` =
    /// line, `+` = soft arrival at THIS node, `−` = rushing arrival.
    /// Call it whenever you poll the map — the table can change while
    /// the map bits stay identical (an in-place edit keeps its name
    /// selected).
    /// Valid synchronously inside any callback, like `load_asset`.
    pub load_xf: extern "C" fn(nodes: *mut XfNodeV1, max: u32) -> u32,
    /// v442 (card t_64880107, sampler envelope series): the per-recording
    /// amplitude ENVELOPE of rack asset `id` (the sample-edit `env_*`
    /// fields). Fills `*out` and returns 1 when AT LEAST ONE field is set
    /// (`out.mask != 0`); returns 0 — leaving `*out` untouched — when
    /// every field is unset/auto, the id is unknown, or `out` is null.
    /// Presence is a BITMASK, never a sentinel value (the v60 ABI trap:
    /// a -1 in an integer field zero-extends on Windows x64): bit 0
    /// attack, 1 decay, 2 sustain, 3 release, 4 curve. A field whose bit
    /// is clear is UNSET: the script substitutes its own default and must
    /// ignore that slot's value. The host has ALREADY clamped every SET
    /// field (finite, `*_ms` in 0..=5000, `sustain` in 0..=1, `curve`
    /// folded into the `XfCurve` id space, unknown ids to 0 = linear).
    /// APPEND-ONLY: this field and [`SynthEnvV1`] were added after
    /// `load_xf`; the ABI number stays 1. Valid synchronously inside any
    /// callback, like `load_asset`; poll it every sync (the envelope can
    /// change while the buffer bytes stay identical).
    pub load_env: extern "C" fn(id: u32, out: *mut SynthEnvV1) -> u8,
    /// v1055 (card t_fbce4948): the live A4 REFERENCE in Hz — the
    /// frequency the tuning model calls A4 (440.0 = the shipped standard
    /// default; the user's choice persists in Config and is published at
    /// boot). Oscillator scripts multiply it instead of the bare 440
    /// literal: `slooper_a4_hz() * 2^((slooper_vnote(note) - 69) / 12)`.
    /// Bit-for-bit 440.0 at the default reference. APPEND-ONLY: added
    /// after `load_env` (v164 `tune_key` precedent); the ABI number
    /// stays 1 — the `SynthInfoV1` descriptor is untouched. Valid
    /// synchronously inside any callback, like `load_asset`.
    pub a4_hz: extern "C" fn() -> f64,
    /// v2310: keep the sample `*asset` describes readable until you call
    /// `release_asset` with the same description, even after the user edits
    /// or deletes it. `*asset` must be what `load_asset` last filled in on
    /// this thread, or a sample you already hold; holds stack, one release
    /// each. No copy, lock or allocation, so both are safe on the audio
    /// thread. Release every hold in `destroy` at the latest. APPEND-ONLY:
    /// these two were added after `a4_hz`; the ABI number stays 1.
    pub hold_asset: extern "C" fn(asset: *const SynthAssetV1),
    pub release_asset: extern "C" fn(asset: *const SynthAssetV1),
}

/// v442: per-asset envelope record served by [`SynthHostV1::load_env`].
/// `mask` bit 0 = `attack_ms` set, 1 = `decay_ms`, 2 = `sustain`,
/// 3 = `release_ms`, 4 = `curve`; a slot whose bit is clear is UNSET and
/// its value is meaningless (0).
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct SynthEnvV1 {
    pub mask: u32,
    /// `XfCurve` id widened to u32 (valid when mask bit 4 is set).
    pub curve: u32,
    pub attack_ms: f32,
    pub decay_ms: f32,
    pub sustain: f32,
    pub release_ms: f32,
}

/// v193: one node of a custom crossfade curve (see
/// [`SynthHostV1::load_xf`]). Same normalized [0,1]-axis shape as the
/// host's `xfcurve::XfNode` — the two structs are layout-identical by
/// law; only the script-facing one lives in this ABI file.
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq)]
pub struct XfNodeV1 {
    pub t: f32,
    pub v: f32,
    pub c: f32,
}

/// v164: host vtable captured by a script's `create` (see the
/// `slooper_vnote` helper — bundled scripts keep one call site for pitch).
#[allow(dead_code)]
pub static mut SLOOPER_HOST: *const SynthHostV1 = core::ptr::null();

/// v164: fractional 12-EDO position (rel. A4) of `note` at the live tuning.
/// Safe: the host pointer is captured once by `create`, strictly before
/// the instance can reach any other thread, and never changes after.
#[inline]
#[allow(dead_code)]
pub fn slooper_tune_key(note: u8) -> f64 {
    let h = unsafe { SLOOPER_HOST };
    if h.is_null() {
        // No host captured (create never ran?): the pre-v164 identity.
        return note as f64 - 69.0;
    }
    unsafe { ((*h).tune_key)(note) }
}

/// v164: the EDO-mapped key as a "virtual note number" — substitute it for
/// `note as f64` in pitch arithmetic. Bit-for-bit `note as f64` at the
/// default 12-EDO tuning.
#[inline]
#[allow(dead_code)]
pub fn slooper_vnote(note: u8) -> f64 {
    slooper_tune_key(note) + 69.0
}

/// v1055 (card t_fbce4948): the live A4 reference in Hz (the
/// [`SynthHostV1::a4_hz`] feed) — substitute it for the bare `440.0` in
/// pitch arithmetic. Bit-for-bit 440.0 at the default reference. Safe:
/// same host-capture law as [`slooper_tune_key`].
#[inline]
#[allow(dead_code)]
pub fn slooper_a4_hz() -> f64 {
    let h = unsafe { SLOOPER_HOST };
    if h.is_null() {
        // No host captured (create never ran?): the 440 standard — the
        // same identity class as [`slooper_tune_key`]'s fallback.
        return 440.0;
    }
    unsafe { ((*h).a4_hz)() }
}

#[repr(C)]
pub struct SynthInfoV1 {
    pub abi: u32,
    pub name: *const core::ffi::c_char,
    pub author: *const core::ffi::c_char,
    pub description: *const core::ffi::c_char,
    pub n_params: u32,
    pub params: *const SynthParamV1,
    pub create: extern "C" fn(sample_rate: f64, host: *const SynthHostV1) -> *mut core::ffi::c_void,
    pub destroy: extern "C" fn(s: *mut core::ffi::c_void),
    pub note_on: extern "C" fn(s: *mut core::ffi::c_void, ch: u8, note: u8, vel: u8),
    pub note_off: extern "C" fn(s: *mut core::ffi::c_void, ch: u8, note: u8),
    pub all_off: extern "C" fn(s: *mut core::ffi::c_void),
    pub cc: extern "C" fn(s: *mut core::ffi::c_void, ch: u8, num: u8, val: u8),
    pub press: extern "C" fn(s: *mut core::ffi::c_void, ch: u8, val: u8),
    pub process:
        extern "C" fn(s: *mut core::ffi::c_void, out: *mut f32, n: usize, params: *const f32),
}

/// ABI v2 marker (v100, card t_52aa65b1). [`SLOOPER_SYNTH_ABI`] stays 1
/// forever for legacy scripts — follow the fx ABI ladder: a script ADDs
/// v2 support, it never rewrites its v1 entry point.
pub const SLOOPER_SYNTH_ABI_V2: u32 = 2;

/// v100: pitch-bend-capable synth description — a LEAN companion table.
/// Only the additions live here; the script's identity remains its frozen
/// [`SynthInfoV1`] DESC + `slooper_synth_info`. A v2-capable script ADDS
/// exactly:
///
/// ```ignore
/// static DESC_V2: SynthInfoV2 = SynthInfoV2 { abi: SLOOPER_SYNTH_ABI_V2, bend };
/// #[no_mangle]
/// pub extern "C" fn slooper_synth_info_v2() -> *const SynthInfoV2 { &DESC_V2 }
/// ```
///
/// The host probes `slooper_synth_info_v2` ALONGSIDE the v1 table; a
/// missing probe hit means the script loads fine but bend is ignored
/// (pre-v100 behavior). Older slooper binaries load such a script through
/// the v1 entry point and never look at DESC_V2 (fx ABI ladder discipline).
#[repr(C)]
pub struct SynthInfoV2 {
    /// Must be [`SLOOPER_SYNTH_ABI_V2`].
    pub abi: u32,
    /// Channel pitch bend — this is where the piano roll's GLIDE lane
    /// lands. `st` is SEMITONES in the roll's own space: a full deflection
    /// (a 12 st glide note, or raw MIDI bend at full) is ±12.0.
    /// Channel-wide like MIDI: apply to every live voice on `ch`, and
    /// derive the rate/frequency of a voice starting NOW from the value in
    /// effect NOW. Arrives on the audio thread immediately BEFORE the
    /// `process` segment that covers it, exactly like note_on/note_off —
    /// allocation-free, no locks, never panics. Voices are usually pitched
    /// by `2^(st / 12)`.
    pub bend: extern "C" fn(s: *mut core::ffi::c_void, ch: u8, st: f32),
}

/// ABI v3 marker (v106, card t_a4df161f). Same add-only discipline: a
/// v2 script ADDs v3, it never rewrites its v1 or v2 entry point.
pub const SLOOPER_SYNTH_ABI_V3: u32 = 3;

/// v106: per-note-aftertouch-capable synth description. The companion
/// table is CUMULATIVE: it restates the full post-v1 vocabulary, so a
/// v3 script exports ONLY `slooper_synth_info_v3` and may delete its v2
/// table. The host probes v3 first; a missing, null or mis-stamped v3
/// export falls back to v2 (bend, no poly_at), then to plain v1 — every
/// older script loads and behaves exactly as before.
///
/// ```ignore
/// static DESC_V3: SynthInfoV3 = SynthInfoV3 { abi: SLOOPER_SYNTH_ABI_V3, bend, poly_at };
/// #[no_mangle]
/// pub extern "C" fn slooper_synth_info_v3() -> *const SynthInfoV3 { &DESC_V3 }
/// ```
#[repr(C)]
pub struct SynthInfoV3 {
    /// Must be [`SLOOPER_SYNTH_ABI_V3`].
    pub abi: u32,
    /// Same contract as [`SynthInfoV2::bend`].
    pub bend: extern "C" fn(s: *mut core::ffi::c_void, ch: u8, st: f32),
    /// Per-note aftertouch (MPE note pressure) — one `0xA0` MIDI message
    /// or the engine's poly-AT lane. `val` is the RAW MIDI byte 0..=127,
    /// exactly the vocabulary of `cc`/`press`: the host applies no curve
    /// and no pitch meaning — the script decides (gain, brightness,
    /// vibrato, ...). Target the LIVE voice on (`ch`, `note`) only;
    /// voices that match nothing are simply ignored (the message may
    /// arrive before its note or after its release). A val of 0 is
    /// "pressure released", NOT silence: return the voice to its
    /// pressure-less sound. Arrives on the audio thread immediately
    /// BEFORE the `process` segment that covers it, like every other
    /// callback: allocation-free, no locks, never panics.
    pub poly_at: extern "C" fn(s: *mut core::ffi::c_void, ch: u8, note: u8, val: u8),
}

/// Marker of [`SynthMetaV1`].
pub const SLOOPER_SYNTH_META_ABI: u32 = 1;

/// One entry of a dropdown: the name shown, and the param value it sets.
#[repr(C)]
pub struct SynthChoiceV1 {
    pub label: *const core::ffi::c_char,
    pub value: f32,
}

/// The named settings of one param.
#[repr(C)]
pub struct SynthParamChoicesV1 {
    /// Index into the [`SynthInfoV1`] params.
    pub param: u32,
    /// 2..=32.
    pub n_choices: u32,
    pub choices: *const SynthChoiceV1,
    /// Which choice a value plays. Automation and older projects can hold any
    /// value in the param's range, so share this function with `process`: the
    /// dropdown then always names what is heard. `None` = the nearest value.
    /// Called from the GUI thread.
    pub index_of: Option<extern "C" fn(v: f32) -> u32>,
}

/// Optional table of the params that are a choice instead of an amount. List
/// only those; every other param stays a slider. Export it with
///
/// ```ignore
/// #[no_mangle]
/// pub extern "C" fn slooper_synth_meta() -> *const SynthMetaV1 { &META }
/// ```
///
/// An older slooper ignores it and shows sliders. An entry with a bad index,
/// count, name or value (outside the param's range) is ignored too.
#[repr(C)]
pub struct SynthMetaV1 {
    /// Must be [`SLOOPER_SYNTH_META_ABI`].
    pub abi: u32,
    pub n_params: u32,
    pub params: *const SynthParamChoicesV1,
}

unsafe impl Sync for SynthChoiceV1 {}
unsafe impl Sync for SynthParamChoicesV1 {}
unsafe impl Sync for SynthMetaV1 {}
unsafe impl Sync for SynthParamV1 {}
unsafe impl Sync for SynthInfoV1 {}
unsafe impl Sync for SynthInfoV2 {}
unsafe impl Sync for SynthInfoV3 {}
unsafe impl Sync for SynthHostV1 {}
unsafe impl Sync for SynthAssetV1 {}

// ---------------------------------------------------------------------
// v445 (card t_82558bb7, sampler envelope series): the AUTO declick ramp.
// ---------------------------------------------------------------------

/// Largest AUTO attack ramp (ms). A recording that needs more than this
/// to hide its start step still gets only this much — the transient is
/// never softened beyond 5 ms, and a residual step is the lesser evil.
#[allow(dead_code)]
pub const AUTO_ATTACK_CAP_MS: f64 = 5.0;
/// Largest AUTO tail ramp-out (ms). Looser than the attack cap: softening
/// the last 10 ms of a decayed tail costs nothing audible.
#[allow(dead_code)]
pub const AUTO_RELEASE_CAP_MS: f64 = 10.0;
/// A boundary EXCESS (|edge sample| minus the signal's own local slope)
/// at or below this (1e-3 = -60 dBFS) is inaudible: no ramp, so a
/// recording that already starts/ends at ~0 keeps its transient untouched.
#[allow(dead_code)]
pub const AUTO_CLICK_FLOOR: f64 = 1.0e-3;
/// The gentlest ramp that still reads as click-free: the excess may be
/// spread over time no steeper than this many full-scale units per
/// millisecond (0.25/ms = a 0.5 start offset needs 2 ms, a full-scale
/// one 4 ms). Sample-rate independent by construction.
#[allow(dead_code)]
pub const AUTO_SLOPE_MAX_PER_MS: f64 = 0.25;

/// The per-recording AUTO envelope: `(attack_ms, release_ms)` for the
/// PLAYABLE window `buf` (the trimmed slice the voice will actually
/// sound) at sample rate `sr`. `attack_ms` ramps the note start,
/// `release_ms` ramps out before the buffer end / tail cut.
///
/// Rule (pure, allocation-free, RT-safe — evaluated per note-on):
/// the click at an edge is the part of the edge sample that the signal's
/// OWN slope cannot explain: `excess = |x_edge| - mean(|dx|)` over the 4
/// nearest sample pairs. A signal that is already at ~0 or that is
/// simply rising/falling steeply through the edge (a sharp drum attack)
/// has `excess <= AUTO_CLICK_FLOOR` (1e-3) and returns 0 ms — untouched.
/// Otherwise the ramp is the SHORTEST that spreads the excess at no more
/// than `AUTO_SLOPE_MAX_PER_MS` (0.25 per ms): `ms = excess / 0.25`,
/// capped at `AUTO_ATTACK_CAP_MS` (5 ms, start) and
/// `AUTO_RELEASE_CAP_MS` (10 ms, end). Non-finite input, fewer than 8
/// frames or a non-positive `sr` fold to `(0, 0)`.
#[allow(dead_code)]
pub fn slooper_auto_env(buf: &[f32], sr: f64) -> (f64, f64) {
    let n = buf.len();
    if n < 8 || sr.is_nan() || sr <= 0.0 {
        return (0.0, 0.0);
    }
    let ramp = |edge: f64, slope: f64, cap: f64| -> f64 {
        if !edge.is_finite() || !slope.is_finite() {
            return 0.0;
        }
        let excess = edge.abs() - slope;
        if excess <= AUTO_CLICK_FLOOR {
            return 0.0;
        }
        (excess / AUTO_SLOPE_MAX_PER_MS).min(cap)
    };
    let mut s0 = 0.0f64;
    let mut s1 = 0.0f64;
    for k in 0..4 {
        s0 += (buf[k + 1] as f64 - buf[k] as f64).abs();
        s1 += (buf[n - 1 - k] as f64 - buf[n - 2 - k] as f64).abs();
    }
    (
        ramp(buf[0] as f64, s0 * 0.25, AUTO_ATTACK_CAP_MS),
        ramp(buf[n - 1] as f64, s1 * 0.25, AUTO_RELEASE_CAP_MS),
    )
}
