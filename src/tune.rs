//! v164 (card t_0c73850c): arbitrary N-EDO tuning core.
//!
//! ONE primitive maps a physical MIDI key to a sounding pitch:
//!
//! ```text
//! tune_key(n, root, k) = (k − root) · (12.0 / N) + (root − 69.0)
//! ```
//!
//! the *fractional 12-EDO key position relative to A4*, so every consumer
//! keeps working in the units it already knows:
//!
//! * pitch(k) = a4_ref · 2^(tune_key/12) ≡ root_freq · 2^(k/N) — the
//!   card's model, with root_freq = a4_ref·2^((root−69)/12). v1055
//!   (card t_fbce4948) made the A4 reference `a4_ref` a field (default
//!   440.0 Hz — at it every formula here is bit-identical to the old
//!   440 literal);
//! * scripted synths fetch it through the append-only
//!   [`crate::synth_api::SynthHostV1::tune_key`] host callback and just add
//!   69.0 to get a "virtual note number" (`note as f64` today);
//! * hosted plugins play the NEAREST 12-EDO key and receive the residual
//!   `r(k) = tune_key − round(tune_key)` (|r| < 0.5 st, always representable
//!   in a roll-space pitch bend — see `audio::stage_edo`);
//! * GUI labeling (edo-2) derives every key name from the same function.
//!
//! # N = 12 is bit-identical by construction
//!
//! `12.0 / 12.0 == 1.0` exactly and every intermediate value is an exact
//! integer in f64, so `tune_key(12, root, k) == k as f64 − 69.0` bit-for-bit
//! for EVERY root (pin `v164_tune_n12_bitexact`). The residual is exactly
//! 0.0, so the plugin path injects no bends and script frequencies feed the
//! same f64 the old literal did.
//!
//! # Live state
//!
//! The current (N, root) pair is a process-wide packed atomic: the RT
//! callback, the script host trampoline and the UI all read/write it
//! lock-free (`set` clamps N into [1, 128]; 1 = octave drone, 128 ≈ 9.4 ¢).
//! Persistence lives in Config/Project (`edo_n`/`edo_root`); whoever loads
//! state calls [`set`] — the atomics are the single runtime truth.
//!
//! v1055 (card t_fbce4948): the A4 REFERENCE (`a4_ref`, Hz) rides the
//! same law — a second process-wide atomic ([`A4_REF`]), default 440.0,
//! sanitized by [`sanitize_ref`], published by [`set_ref`], persisted in
//! Config/Project (`a4_ref`). Every runtime note→frequency conversion
//! derives from it: script synths through the `a4_hz` host callback,
//! hosted plugins through [`ref_offset_st`] folded into the staged
//! residual. At the default nothing changes bit-for-bit.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

/// Inclusive clamp bounds for the divisions-per-octave setting.
pub const EDO_MIN: u32 = 1;
pub const EDO_MAX: u32 = 128;
/// Standard 12-EDO — the shipped default, bit-identical to pre-v164.
pub const EDO_DEFAULT_N: u32 = 12;
/// Root note = MIDI C4 (the "root C" default of the card).
pub const EDO_DEFAULT_ROOT: u8 = 60;

/// `(n << 8) | root` — one relaxed atomic read answers any tuning question,
/// RT-safe on any thread.
#[inline]
const fn pack(n: u32, root: u8) -> u32 {
    (n << 8) | root as u32
}

static TUNE: AtomicU32 = AtomicU32::new(pack(EDO_DEFAULT_N, EDO_DEFAULT_ROOT));

/// Publish the live tuning (clamped into [EDO_MIN, EDO_MAX]).
#[inline]
pub fn set(n: u32, root: u8) {
    TUNE.store(pack(n.clamp(EDO_MIN, EDO_MAX), root), Ordering::Relaxed);
}

/// Read the live tuning `(N, root)`.
#[inline]
pub fn get() -> (u32, u8) {
    let p = TUNE.load(Ordering::Relaxed);
    (p >> 8, (p & 0xFF) as u8)
}

// ---------------------------------------------------------------------------
// v1055 (card t_fbce4948): the A4 REFERENCE — the ONE home of the note→
// frequency standard. Every runtime conversion derives from it; nothing
// else in the repo may hardcode the reference (the PR's grep audit).
// ---------------------------------------------------------------------------

/// The shipped default reference: the 440 Hz standard (the pre-v1055
/// literal, one home). Also the Config/Project serde default.
pub const A4_DEFAULT_HZ: f64 = 440.0;
/// Sanity band for the reference: the full audible range — NOT a musical
/// narrowing (every historical pitch standard, 415 Baroque up to 466+,
/// sits inside it; the card's reading check demands a CONTINUOUS value,
/// 440/432/415/442 or any custom Hz, never an enum).
pub const A4_MIN_HZ: f64 = 16.0;
pub const A4_MAX_HZ: f64 = 4096.0;

/// The live A4 reference as f64 bits — one relaxed atomic read answers
/// any pitch question, RT-safe on any thread (the [`TUNE`] packed
/// atomic's pattern, widened to carry a float).
static A4_REF: AtomicU64 = AtomicU64::new(A4_DEFAULT_HZ.to_bits());

/// Sanitize a raw reference: non-finite folds to the default, everything
/// else clamps into [A4_MIN_HZ, A4_MAX_HZ]. THE clamp authority — every
/// publish seam (config load, project load, MCP apply, Settings widget)
/// goes through here, so the atomic never holds a poison value.
#[inline]
pub fn sanitize_ref(hz: f64) -> f64 {
    if !hz.is_finite() {
        A4_DEFAULT_HZ
    } else {
        hz.clamp(A4_MIN_HZ, A4_MAX_HZ)
    }
}

/// Publish the live A4 reference in Hz (sanitized — see [`sanitize_ref`]).
#[inline]
pub fn set_ref(hz: f64) {
    A4_REF.store(sanitize_ref(hz).to_bits(), Ordering::Relaxed);
}

/// Read the live A4 reference in Hz.
#[inline]
pub fn get_ref() -> f64 {
    f64::from_bits(A4_REF.load(Ordering::Relaxed))
}

/// The reference offset in SEMITONES from the 440 standard:
/// `12·log2(ref/440)` — EXACTLY 0.0 at the default (`1.0.log2()` is
/// bit-exact zero, so every identity path is untouched). The delivery
/// seams add it to what they stage for a note: the plugin bend/carrier
/// residual ([`crate::audio::stage_edo`]); the script synths take the
/// reference itself through the `a4_hz` host callback (they multiply,
/// they do not shift).
#[inline]
pub fn ref_offset_st() -> f64 {
    12.0 * (get_ref() / A4_DEFAULT_HZ).log2()
}

/// Pure primitive (see the module doc). NOT clamped: `n` must already be
/// within [EDO_MIN, EDO_MAX] (callers read it back through [`get`], and
/// pins pass it directly). v168 (pbc-2) widened the row to any integer:
/// a drawn pitch curve bends far beyond the 0..=127 keyboard, and the
/// continuous-pitch labelers below name those rows too (`k` as u8 keeps
/// working — every existing caller compiles unchanged).
#[inline]
pub fn key<K: Into<f64>>(n: u32, root: u8, k: K) -> f64 {
    (k.into() - root as f64) * (12.0 / n as f64) + (root as f64 - 69.0)
}

/// Primitive at the LIVE tuning — the script host trampoline and every
/// key-driven consumer call this.
#[inline]
pub fn tune_key(k: u8) -> f64 {
    let (n, r) = get();
    key(n, r, k)
}

/// Cent width of one EDO step.
#[allow(dead_code)] // the R1 identity pin reads it (v345: was pub)
#[inline]
fn cents_per_step(n: u32) -> f64 {
    1200.0 / n as f64
}

/// Plugin-path pair for physical key `k`: the 12-EDO key to actually play
/// and the residual in SEMITONES (`roll-space` pitch-bend currency) that
/// lands the note on the exact EDO pitch. `nearest + 69.0` is clamped into
/// the MIDI key range (an extreme root like 127 can push it out); the
/// residual is reported unmodified so callers can still see the intent.
#[inline]
pub fn residual(n: u32, root: u8, k: u8) -> (u8, f32) {
    let tk = key(n, root, k);
    let nearest = tk.round();
    let note = (nearest + 69.0).clamp(0.0, 127.0) as u8;
    (note, (tk - nearest) as f32)
}

// ---------------------------------------------------------------------------
// edo-2 (card t_cdca60c1): note LABELING — the ONLY note-name generator in
// the repo. Every labeled surface (piano-roll key rows, sampler-map strip,
// MIDI/status echoes, Settings) calls these functions; a per-surface name
// table or inline formatter is a contract violation pinned by
// `v166_single_home_source_scan`.
// ---------------------------------------------------------------------------

/// Standard name of a 12-EDO MIDI row (60 = "C4"). This function owns the
/// repo's single name table. i32 rows beyond the keyboard stay fully named
/// (the octave math extends: `std_name(128) == "C10"`), so EDO anchors may
/// name rows the 128-key board only reaches through its own index. Plain
/// letters + '#' only: the default fonts carry no accident glyphs beyond
/// the proven-safe set, and names ride widgets.
#[inline]
pub fn std_name(midi: i32) -> String {
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    format!(
        "{}{}",
        NAMES[midi.rem_euclid(12) as usize],
        midi.div_euclid(12) - 1
    )
}

/// The display label of one physical key at a tuning, plus whether it sits
/// on a standard 12-EDO row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoteLabel {
    /// Anchor: the standard name (`"C#4"`); intermediate: the nearest
    /// standard name plus an explicit-signed residual in cents
    /// (`"C4+50c"`). Always the DEFAULT naming — status/MIDI echoes read
    /// this even when a font pack decorates the painted rows.
    pub text: String,
    /// True when the step's pitch is an exact integer number of semitones
    /// from A4 — i.e. it coincides with the 12-EDO row the name says.
    pub anchor: bool,
    /// v172 (edo-3, card t_7ca820d3): the font-pack decoration for this
    /// step, `Some` only when a pack is bound to this EDO and the step is
    /// an intermediate. Painted surfaces compose it; text-only consumers
    /// keep using [`Self::text`] (the pack NEVER rewrites the default).
    pub pack: Option<PackPart>,
}

/// v172 (edo-3, card t_7ca820d3): how a bound notation font pack decorates
/// one intermediate label. Anchors NEVER get a pack part — the standard
/// names are the pack-free floor of the notation (the manifest keys glyph
/// tables by residual cents, and an anchor's cents is 0 by law).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PackPart {
    /// The pack's manifest has a glyph for this step's residual cents:
    /// paint `base` (the standard nearest-row name, e.g. `"C4"`) in the
    /// default family, then `glyph` in family `family` (e.g. a half-sharp
    /// sign). The `+50c` text suffix is REPLACED by the glyph.
    Glyph {
        base: String,
        glyph: String,
        family: String,
    },
    /// The bound pack ships NO manifest glyph table: paint the whole
    /// default text `text` in family `family` (fonts that re-draw the
    /// digits and signs of the plain `C4+50c` spelling).
    Whole { text: String, family: String },
}

/// Anchor law: key `k` lands on an exact 12-EDO row iff its EDO offset from
/// `root` is a whole number of semitones: `(k − root) · 12 / n` integral.
/// Equivalent to `tune_key` being integral — the equivalence is pinned
/// exhaustively (`v166_label_anchor_law`). NOTE: the anchor period is
/// `n / gcd(n, 12)` steps (e.g. 19-EDO anchors every 19 steps; 24-EDO every
/// 2), NOT every n — the naive `1200·s % n` test is wrong (n=16 would call
/// every step an anchor).
#[inline]
pub(crate) fn is_anchor(n: u32, root: u8, k: u8) -> bool {
    ((k as i64 - root as i64) * 12) % n as i64 == 0
}

/// The label of physical key `k` at `(n, root)` — the single entry point
/// for readable note names (edo-2).
///
/// * Anchor: `std_name(tune_key + 69)` — the standard name of the exact
///   12-EDO row the step sits on, so octaves align: a 24-EDO octave above
///   the root reads `"C5"` exactly where 12-EDO's C5 sits. For n = 12 every
///   key is an anchor and the text is byte-identical to the historical
///   `note_name` (`v166_12edo_all_anchors_identical`).
/// * Intermediate: nearest standard row + signed cents. An exact
///   half-semitone tie takes the LOWER row, so 50-cent steps always render
///   as `<lower>+50c` (the card's `C4+50c`), never a root/sign-dependent
///   mix of `+50c` and `-50c`.
///
/// v222 (card t_ee0bd359, OPT-R2): paint-path memo. The piano-roll key
/// strip asks for every visible row EVERY frame, and with a bound pack
/// the uncached path paid two registry locks plus a `format!` per row
/// (and the old entry clone its TTF bytes on top). The whole 0..=127
/// table at one `(n, root)` + registry epoch is static content, so the
/// wrapper caches it and a repaint only clones; retunes re-key (one
/// rebuild), pack/binding publications bump the epoch (see `memo_hit`).
pub fn label(n: u32, root: u8, k: u8) -> NoteLabel {
    let gen = PACKS_GEN.load(Ordering::Relaxed);
    if let Some(row) = memo_hit(n, root, gen, k) {
        return row;
    }
    if k as usize >= LABEL_MEMO_ROWS {
        // A synthetic row past the keyboard (reachable only through the
        // i32 continuous-pitch path's callers) — stay on the direct twin.
        return label_direct(n, root, k);
    }
    // Build OUTSIDE the memo lock (it must never nest the registry locks)
    // and stamp the gen read above: a publication racing the build leaves
    // the stamp stale, and the next read rebuilds — never a stale paint.
    let table = Arc::new(LabelTable {
        n,
        root,
        gen,
        rows: (0..LABEL_MEMO_ROWS as u8).map(|kk| label_direct(n, root, kk)).collect(),
    });
    let out = table.rows[k as usize].clone();
    LABEL_MEMO_BUILDS.fetch_add(1, Ordering::Relaxed);
    *LABEL_MEMO.write().unwrap_or_else(|p| p.into_inner()) = Some(table);
    out
}

/// The uncached builder — the memo pins' twin (`v222_memo_table_equals_
/// direct_every_tuning` asserts memo == direct for every key and tuning).
fn label_direct(n: u32, root: u8, k: u8) -> NoteLabel {
    let tk = key(n, root, k);
    if is_anchor(n, root, k) {
        return NoteLabel {
            text: std_name(tk.round() as i32 + 69),
            anchor: true,
            pack: None,
        };
    }
    nearest_row_label(n, tk)
}

/// The label for an ARBITRARY sounding pitch in semitones-relative-to-A4:
/// the nearest standard 12-EDO row plus its explicit-signed residual —
/// exact half-semitone ties go to the LOWER row (`tk.floor()`), so 50-cent
/// steps always render `<lower>+50c`, never a root/sign-dependent mix.
/// A pitch that lands (after cent-rounding) on a standard row reads as
/// the plain anchor name. Shared by [`label`]'s intermediate path and the
/// v168 continuous-pitch labelers — ONE tie law in the repo.
fn nearest_row_label(n: u32, tk: f64) -> NoteLabel {
    // A true tie is NOT binary-exact for every (n, root, k): at N=88 the
    // product `(k − root)·(12.0/88)` carries rounding error, so `tk` lands a
    // few ulp below the exact half (e.g. −7.499999999999999 for exact −7.5)
    // and an `== 0.5` test round-tripped those ties to the UPPER row (16 of
    // the 0..=127 keys at root 69..=84, 97 over the bent range; pin
    // `v640_tune_tie_law_matches_exact_arithmetic`). Compare with a 1e-9
    // tolerance instead: the nearest true non-tie sits ≥ 1/254 (~0.0039)
    // from a half for every n ≤ 128, so the window cannot swallow a non-tie.
    let nearest = if ((tk - tk.floor()) - 0.5).abs() < 1e-9 {
        tk.floor()
    } else {
        tk.round()
    };
    let cents = ((tk - nearest) * 100.0).round() as i64;
    if cents == 0 {
        return NoteLabel {
            text: std_name(nearest as i32 + 69),
            anchor: true,
            pack: None,
        };
    }
    let name = std_name(nearest as i32 + 69);
    let text = format!("{name}{cents:+}c");
    let pack = pack_part_for(n, cents, &name, &text);
    NoteLabel { text, anchor: false, pack }
}

/// [`label`] at the live tuning (the packed atomic).
#[inline]
pub fn label_live(k: u8) -> NoteLabel {
    let (n, r) = get();
    label(n, r, k)
}

/// [`label_live`]'s text — the echo/status convenience wrapper.
#[inline]
pub fn label_text_live(k: u8) -> String {
    label_live(k).text
}

// ---------------------------------------------------------------------------
// v168 (card t_73fea549, pbc-2-gui): CONTINUOUS-pitch labeling — the drawn
// pitch curve bends a row by an arbitrary cents offset far past the
// keyboard; every live echo (drag/hover/release) names THAT pitch through
// these wrappers. Same single home, same tie law as [`label`].
// ---------------------------------------------------------------------------

/// The label of the CONTINUOUS pitch "row `k` (an i32 — bends may leave
/// the 0..=127 keyboard) bent by `cents_off`" at `(n, root)`. The pitch is
/// the sounding position `key(n, root, k) + cents_off/100` semitones from
/// A4, then [`nearest_row_label`] — so at N = 12 `label_pitch(12, 60, 60,
/// 300) == "F4"`, at 24-EDO row 61 reads `"C4+50c"`, and a grid point bent
/// by 0 cents is byte-identical to [`label`] (`v168_label_pitch_grid_
/// matches_label`).
#[inline]
pub(crate) fn label_pitch(n: u32, root: u8, k: i32, cents_off: f32) -> NoteLabel {
    nearest_row_label(n, key(n, root, k) + f64::from(cents_off) / 100.0)
}

/// [`label_pitch`] at the live tuning (the packed atomic).
#[inline]
pub(crate) fn label_pitch_live(k: i32, cents_off: f32) -> NoteLabel {
    let (n, r) = get();
    label_pitch(n, r, k, cents_off)
}

/// [`label_pitch_live`]'s text — the echo/status convenience wrapper.
#[inline]
pub fn label_pitch_text_live(k: i32, cents_off: f32) -> String {
    label_pitch_live(k, cents_off).text
}

// ---------------------------------------------------------------------------
// edo-3 (v172, card t_7ca820d3): NOTATION FONT PACKS — user fonts bound per
// EDO number. A pack is a folder (or a loose font file) under
// `<data_dir>/edo-fonts/` (paths::data_dir — the DATA_DIR parity home, so
// `%LOCALAPPDATA%\slooper\edo-fonts` on Windows): a .ttf/.otf/.ttc font plus
// an OPTIONAL `pack.toml` manifest (tiny key=value subset — the repo carries
// no TOML crate; see [`parse_pack_manifest`]).
//
// Law, in order:
// * A pack's font bytes are validated with the EXACT parser egui builds its
//   atlas with (`skrifa::FontRef::from_index`, epaint 0.36) — egui PANICS on
//   undecodable FontData, so anything the scanner accepts structurally
//   cannot panic the atlas; anything it rejects degrades to a status echo.
// * The registry here is the runtime truth (the packed TUNE atomic's
//   pattern): consumers never re-read the disk. Config owns persistence.
// * Callers MUST install the egui families (ctx.set_fonts) BEFORE publishing
//   a pack here — an unbound family FontId is an egui-internal panic
//   (`FontFamily::... is not bound to any fonts`). ui.rs enforces the order
//   at both publish points (first-frame hook, settings rescan).
// * Only intermediates get decorated; the default `NoteLabel::text` is
//   NEVER rewritten, so echoes and every non-bound EDO keep v166 names.
// ---------------------------------------------------------------------------

/// A discovered, font-validated notation pack (see the module's edo-3 law).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackInfo {
    /// Display/binding name: the pack folder name, or a loose font file's
    /// stem. Unique inside a scan.
    pub name: String,
    /// The egui `FontFamily::Name` this pack installs under
    /// ([`pack_family_name`] of `name`).
    pub family: String,
    /// The manifest's `edo = N` suggestion (UI hint only — bindings are
    /// ALWAYS the user's explicit choice in Settings).
    pub edo_hint: Option<u32>,
    /// Residual cents -> glyph string (may be multiple chars). Empty =
    /// whole-family mode ([`PackPart::Whole`]).
    pub glyphs: BTreeMap<i64, String>,
    /// The validated font bytes (installed into egui at publish time).
    pub font_bytes: Vec<u8>,
}

/// Result of a pack scan: usable packs plus one line per skipped
/// candidate (the status echo; a bad file is NEVER fatal).
#[derive(Clone, Debug, Default)]
pub struct PackScan {
    pub packs: Vec<PackInfo>,
    pub errors: Vec<String>,
}

/// Registry state (replaced whole on every scan — the disk listing IS the
/// truth; a failed read is skipped with an echo).
static PACKS: RwLock<BTreeMap<String, PackInfo>> = RwLock::new(BTreeMap::new());
/// EDO number -> pack name. Empty key = unbound (v166 default labels).
static PACK_BINDINGS: RwLock<BTreeMap<u32, String>> = RwLock::new(BTreeMap::new());

/// Poison never panics a paint: the lock bodies are plain data, so the
/// inner value of a poisoned lock is always still valid to use.
fn rd<T>(l: &RwLock<T>) -> std::sync::RwLockReadGuard<'_, T> {
    l.read().unwrap_or_else(|p| p.into_inner())
}

// v222 (card t_ee0bd359, OPT-R2): the label memo (see `label`). The epoch
// is bumped AFTER each map is replaced, so a table can never be stamped
// fresh against stale registry content; the (n, root) pair keys the table,
// so a retune rebuilds once and steady frames clone.

/// Registry epoch for the label memo (invalidation law, see `label`).
static PACKS_GEN: AtomicU64 = AtomicU64::new(0);
/// The cached 0..=127 label table for one `(n, root)` + epoch.
static LABEL_MEMO: RwLock<Option<Arc<LabelTable>>> = RwLock::new(None);
/// Cold-path diagnostic: one increment per TABLE build, never per row.
/// The paint-shape pin proves a steady repaint costs at most one.
pub(crate) static LABEL_MEMO_BUILDS: AtomicU64 = AtomicU64::new(0);
/// Rows cached per table: the physical keyboard. `label` calls with a
/// higher k (synthetic rows past 127 — the i32 pitch path's callers) stay
/// on the direct builder.
const LABEL_MEMO_ROWS: usize = 128;

struct LabelTable {
    n: u32,
    root: u8,
    gen: u64,
    rows: Vec<NoteLabel>,
}

/// Memo fast path: clone the row only when key AND epoch match. The read
/// guard dies with this call — the build path never holds it while taking
/// the registry locks (the memo lock is a leaf: nothing nests under it).
fn memo_hit(n: u32, root: u8, gen: u64, k: u8) -> Option<NoteLabel> {
    let m = rd(&LABEL_MEMO);
    let t = m.as_ref()?;
    if t.n == n && t.root == root && t.gen == gen {
        t.rows.get(k as usize).cloned()
    } else {
        None
    }
}

/// Publish the discovered packs (callers MUST install the egui families
/// first — see the edo-3 law block above).
pub fn set_packs(packs: Vec<PackInfo>) {
    let mut w = PACKS.write().unwrap_or_else(|p| p.into_inner());
    *w = packs.into_iter().map(|p| (p.name.clone(), p)).collect();
    PACKS_GEN.fetch_add(1, Ordering::Relaxed);
}

/// The discovered packs, sorted by name.
pub fn packs() -> Vec<PackInfo> {
    rd(&PACKS).values().cloned().collect()
}

/// Publish the EDO -> pack-name bindings (Config is the persistent copy).
pub fn set_pack_bindings(map: BTreeMap<u32, String>) {
    let mut w = PACK_BINDINGS.write().unwrap_or_else(|p| p.into_inner());
    *w = map;
    PACKS_GEN.fetch_add(1, Ordering::Relaxed);
}

#[cfg(test)]
/// The live bindings (test-only snapshot for the PackGuard + UI pins; no
/// production reader — the scan/label paths read `PACK_BINDINGS` directly).
pub fn pack_bindings() -> BTreeMap<u32, String> {
    rd(&PACK_BINDINGS).clone()
}

/// The egui font family a pack name installs under: `slooper-edo-` plus the
/// name lowercased with non-alphanumerics collapsed to single `-`.
/// Sanitized names colliding across different pack names is a scan error
/// (only the first pack with a family survives).
pub fn pack_family_name(name: &str) -> String {
    let mut s = String::from("slooper-edo-");
    let mut prev_dash = false;
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            s.push(c.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash {
            s.push('-');
            prev_dash = true;
        }
    }
    s.trim_end_matches('-').to_owned()
}

/// The pack decoration for ONE intermediate step (called only from the
/// label builder — the single home). `None` (=> default text) when nothing
/// is bound to `n`, the bound name is not (or no longer) on disk, or the
/// pack's glyph table has no entry for these exact cents.
///
/// v222 (card t_ee0bd359, OPT-R2): the lookup reads through HELD guards
/// and clones only its OWN output strings. An entry carries the pack's
/// whole validated font file (`font_bytes`) — copying one here charged
/// 100–500 KB per painted key row per frame (the sweep's HIGH finding).
fn pack_part_for(n: u32, cents: i64, base: &str, text: &str) -> Option<PackPart> {
    let binds = rd(&PACK_BINDINGS);
    let name = binds.get(&n)?;
    let packs = rd(&PACKS);
    let p = packs.get(name)?;
    if p.glyphs.is_empty() {
        return Some(PackPart::Whole {
            text: text.to_owned(),
            family: p.family.clone(),
        });
    }
    let glyph = p.glyphs.get(&cents)?.clone();
    Some(PackPart::Glyph {
        base: base.to_owned(),
        glyph,
        family: p.family.clone(),
    })
}

/// Folder name under [`crate::paths::data_dir`] holding the notation packs.
pub const PACKS_DIR: &str = "edo-fonts";
/// Manifest file name inside a pack folder (optional).
pub const PACK_MANIFEST: &str = "pack.toml";

/// `<data_dir>/edo-fonts` — chained single-component join (the mixed-
/// separator Windows law: every app-state-compared path is scan-form).
pub fn packs_dir() -> PathBuf {
    crate::paths::data_dir().join(PACKS_DIR)
}

/// Scan the user pack folder; missing/unreadable folder = EMPTY scan, zero
/// errors (the default state, not a failure).
pub fn scan_packs() -> PackScan {
    scan_packs_at(&packs_dir())
}

/// The scanner body over an explicit root (pins point this at a sandbox
/// without touching env). A pack = `<root>/<name>/` with a font file +
/// optional [`PACK_MANIFEST`], or a loose `<root>/<stem>.<ext>` font file
/// (stem = name, whole-family mode). Hidden entries are ignored.
pub(crate) fn scan_packs_at(root: &Path) -> PackScan {
    let mut scan = PackScan::default();
    let mut map: BTreeMap<String, PackInfo> = BTreeMap::new();
    let entries = match std::fs::read_dir(root) {
        Ok(e) => e,
        Err(_) => return scan,
    };
    let mut dirs: Vec<(String, PathBuf)> = Vec::new();
    let mut loose: Vec<PathBuf> = Vec::new();
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let p = e.path();
        if p.is_dir() {
            dirs.push((name, p));
        } else if is_font_file(&p) {
            loose.push(p);
        }
    }
    dirs.sort();
    for (name, dir) in &dirs {
        let mut notes: Vec<String> = Vec::new();
        let mut hint = None;
        let mut glyphs = BTreeMap::new();
        let mp = dir.join(PACK_MANIFEST);
        if mp.is_file() {
            match std::fs::read_to_string(&mp) {
                Ok(t) => parse_pack_manifest(&t, &mut hint, &mut glyphs, &mut notes),
                Err(e) => notes.push(format!("manifest unreadable: {e}")),
            }
        }
        // The font is the alphabetically-first font file in the folder.
        let mut font: Option<PathBuf> = None;
        if let Ok(rd2) = std::fs::read_dir(dir) {
            let mut cands: Vec<PathBuf> = rd2
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_file() && is_font_file(p))
                .collect();
            cands.sort();
            font = cands.into_iter().next();
        }
        let Some(fp) = font else {
            scan.errors.push(format!("pack {name}: no .ttf/.otf/.ttc font file"));
            scan.errors.extend(notes.iter().map(|n| format!("pack {name}: {n}")));
            continue;
        };
        match std::fs::read(&fp)
            .map_err(|e| format!("pack {name}: font unreadable: {e}"))
            .and_then(|b| validate_font_bytes(&b).map_err(|m| format!("pack {name}: {m}")))
        {
            Ok(()) => {}
            Err(msg) => {
                scan.errors.push(msg);
                scan.errors.extend(notes.iter().map(|n| format!("pack {name}: {n}")));
                continue;
            }
        }
        let bytes = std::fs::read(&fp).unwrap_or_default();
        let fam = pack_family_name(name);
        if map.contains_key(name) {
            scan.errors.push(format!("pack {name}: name skipped (duplicate)"));
        } else if map.values().any(|p| p.family == fam) {
            scan.errors.push(format!("pack {name}: family {fam} taken by another pack"));
        } else {
            map.insert(
                name.clone(),
                PackInfo {
                    name: name.clone(),
                    family: fam,
                    edo_hint: hint,
                    glyphs,
                    font_bytes: bytes,
                },
            );
        }
        scan.errors.extend(notes.iter().map(|n| format!("pack {name}: {n}")));
    }
    loose.sort();
    for p in loose {
        let stem = p
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        match std::fs::read(&p)
            .map_err(|e| format!("pack {stem}: font unreadable: {e}"))
            .and_then(|b| validate_font_bytes(&b).map_err(|m| format!("pack {stem}: {m}")))
        {
            Ok(()) => {}
            Err(msg) => {
                scan.errors.push(msg);
                continue;
            }
        }
        let bytes = std::fs::read(&p).unwrap_or_default();
        let fam = pack_family_name(&stem);
        if map.contains_key(&stem) {
            scan.errors.push(format!("pack {stem}: name skipped (duplicate)"));
        } else if map.values().any(|p| p.family == fam) {
            scan.errors.push(format!("pack {stem}: family {fam} taken by another pack"));
        } else {
            map.insert(
                stem.clone(),
                PackInfo {
                    name: stem,
                    family: fam,
                    edo_hint: None,
                    glyphs: BTreeMap::new(),
                    font_bytes: bytes,
                },
            );
        }
    }
    scan.packs = map.into_values().collect();
    scan
}

fn is_font_file(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "ttf" | "otf" | "ttc"))
}

/// The load gate: parse the font with the SAME skrifa entry point epaint
/// uses for every FontData (`FontRef::from_index`, panic at fonts.rs:990 on
/// failure). Accepting here is a proof egui can install the bytes.
fn validate_font_bytes(bytes: &[u8]) -> Result<(), String> {
    if bytes.len() < 32 {
        return Err("file too small to be a font".to_owned());
    }
    skrifa::FontRef::from_index(bytes, 0)
        .map(|_| ())
        .map_err(|e| format!("font file rejected by the font engine ({e})"))
}

/// `pack.toml` parser: a line-based key = value subset (NO TOML crate in the
/// repo, and nothing here needs more):
/// * `edo = 24` — the target-EDO suggestion (one u32).
/// * `glyph = 50 𝄪` — residual cents, then the glyph string to its end
///   (one pair of surrounding double quotes is stripped). Negative cents
///   and multi-char glyphs are fine; keys may repeat.
/// * `#` comments and blank lines are skipped; anything else is a NOTE
///   (echoed, never fatal) and the line is skipped.
fn parse_pack_manifest(
    text: &str,
    hint: &mut Option<u32>,
    glyphs: &mut BTreeMap<i64, String>,
    notes: &mut Vec<String>,
) {
    for (i, line) in text.lines().enumerate() {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        let (key, val) = match t.split_once('=') {
            Some(kv) => kv,
            None => {
                notes.push(format!("line {}: expected key = value", i + 1));
                continue;
            }
        };
        match key.trim().to_ascii_lowercase().as_str() {
            "edo" => match val.trim().parse::<u32>() {
                Ok(n) => *hint = Some(n),
                Err(_) => notes.push(format!("line {}: edo must be a number", i + 1)),
            },
            "glyph" => {
                let v = val.trim();
                let sp = v.find(char::is_whitespace);
                let (cs, g) = match sp {
                    Some(i2) => (&v[..i2], v[i2..].trim()),
                    None => {
                        notes.push(format!("line {}: glyph needs '<cents> <chars>'", i + 1));
                        continue;
                    }
                };
                let g = g
                    .strip_prefix('"')
                    .and_then(|s| s.strip_suffix('"'))
                    .unwrap_or(g);
                match cs.parse::<i64>() {
                    Ok(c) if !g.is_empty() => {
                        glyphs.insert(c, g.to_owned());
                    }
                    Ok(_) => notes.push(format!("line {}: glyph string is empty", i + 1)),
                    Err(_) => notes.push(format!("line {}: glyph cents is not a number", i + 1)),
                }
            }
            other => notes.push(format!("line {}: unknown key {other:?}", i + 1)),
        }
    }
}

// ---------------------------------------------------------------------------
// v336 (card t_76bb6854): the BUNDLED 24-EDO notation pack.
//
// The edo-3 scan only ever sees `<data_dir>/edo-fonts` — so the bundled
// pack ships IN THE BINARY (embedded below) and is SEEDED into that folder
// at boot, following the seed_api law: stamped content is ours (refresh on
// content difference), an unstamped file is the user's and is NEVER touched
// (a user's own pack under the bundled name survives byte-identical). The
// seed is idempotent and offline; every write rides the
// `crate::paths::data_dir()` joins (the mixed-separator Windows law), and a
// failed write is a skipped pack, never a boot failure — the scanner's
// existing malformed-pack path degrades to default labels.
//
// Glyphs: the SMuFL Stein quarter-tone pair — U+E282 "half sharp (quarter-
// tone sharp)" for the +50 residual and U+E280 "reversed flat (quarter-tone
// flat)" for -50 — subset from Bravura 1.482 (OFL-1.1, (c) 2026 Steinberg
// Media Technologies GmbH) and RENAMED per OFL section 3 (a Modified
// Version may not use the Reserved Font Name "Bravura"; the subset's name
// table reads "Slooper Edo Accidentals", the copyright + license records
// ride verbatim). The v166 tie law makes EVERY 24-EDO intermediate read
// (lower anchor)+50c, so +50 is the glyph 24-EDO paints; -50 is the
// mirrored half-flat convention and fires under other EDO bindings (signed
// residuals exist in non-tie EDOs, e.g. 19-EDO's -37).
// ---------------------------------------------------------------------------

/// Folder name of the bundled pack under [`PACKS_DIR`] — the display/binding
/// name, listed with a "bundled" marker in the Settings combo.
pub const BUNDLED_PACK_NAME: &str = "24edo-standard";
/// The EDO the bundled pack binds to BY DEFAULT — only while the user has
/// made no explicit choice (see [`ensure_bundled_default`]).
pub const BUNDLED_PACK_EDO: u32 = 24;
/// The EXPLICIT unbind marker stored in `Config::edo_packs`: the Settings
/// "(default)" pick writes this instead of removing the key, so "no choice
/// yet" (absent — the bundled default may fill it) and "user said default"
/// (explicit — never overwritten) stay distinguishable. An empty name
/// matches no pack, so [`pack_part_for`] degrades it to default labels.
pub const PACK_UNBOUND: &str = "";
/// Font file name inside the bundled pack folder (the subset).
pub const BUNDLED_FONT_NAME: &str = "edo-accidentals.otf";
/// License file name inside the bundled pack folder (OFL-1.1 verbatim —
/// the packaging precedent ships the same text beside THIRD-PARTY-NOTICES).
pub const BUNDLED_LICENSE_NAME: &str = "OFL.txt";
/// The stamp line marking a seeded manifest as OURS (the seed_api law:
/// stamped = bundled content, refreshed on difference; unstamped = the
/// user's, never touched). It is a comment, so the manifest parser skips
/// it — the stamp is echo-free.
const BUNDLED_STAMP: &str = "# slooper-bundled-pack: 24edo-standard v1";

/// The bundled subset (~16 KB: exactly U+E280 + U+E282 — the reproducible
/// pyftsubset command rides in the manifest's header comment).
const BUNDLED_FONT: &[u8] =
    include_bytes!("../assets/edo-fonts/24edo-standard/edo-accidentals.otf");
/// The bundled manifest (stamp + provenance + `edo = 24` + glyph map).
const BUNDLED_MANIFEST: &str = include_str!("../assets/edo-fonts/24edo-standard/pack.toml");
/// The bundled license text (OFL-1.1, verbatim from the release).
const BUNDLED_LICENSE: &str = include_str!("../assets/edo-fonts/24edo-standard/OFL.txt");

/// Seed the bundled pack into [`packs_dir`] — the boot call site, BEFORE
/// the boot scan (App::new).
pub fn seed_bundled_pack() {
    seed_bundled_pack_at(&packs_dir());
}

/// The seed body over an explicit root (pins point this at a sandbox
/// without touching env — the `scan_packs_at` idiom). Rules:
/// * folder absent → seed font + manifest + license;
/// * manifest carries [`BUNDLED_STAMP`] → ours: refresh on content
///   difference ([`write_if_diff`] keeps steady boots write-free);
/// * anything else — a manifest without the stamp, or a folder whose
///   manifest cannot be read — is the user's: NEVER write into it.
pub(crate) fn seed_bundled_pack_at(root: &Path) {
    let dir = root.join(BUNDLED_PACK_NAME);
    let mp = dir.join(PACK_MANIFEST);
    match std::fs::read_to_string(&mp) {
        // Ours: refresh below.
        Ok(t) if t.lines().any(|l| l.trim() == BUNDLED_STAMP) => {}
        // A manifest without our stamp is the user's pack — never touch.
        Ok(_) => return,
        // No manifest: seed only a truly absent folder; a folder we cannot
        // read a manifest from is not ours to write into.
        Err(_) if dir.exists() => return,
        Err(_) => {}
    }
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    write_if_diff(&dir.join(BUNDLED_FONT_NAME), BUNDLED_FONT);
    write_if_diff(&mp, BUNDLED_MANIFEST.as_bytes());
    write_if_diff(&dir.join(BUNDLED_LICENSE_NAME), BUNDLED_LICENSE.as_bytes());
}

/// Write only on content difference (the seed_api staleness law). A failed
/// write is a skipped seed, never a panic — the next boot retries.
fn write_if_diff(path: &Path, bytes: &[u8]) {
    if std::fs::read(path).map(|b| b != bytes).unwrap_or(true) {
        let _ = std::fs::write(path, bytes);
    }
}

/// True when the published registry holds a pack under `name` (the
/// default-binding gate — a binding to a pack that is not loadable would
/// only ever degrade to default labels anyway).
pub fn has_pack(name: &str) -> bool {
    rd(&PACKS).contains_key(name)
}

/// v336: the bundled pack is EDO 24's DEFAULT binding — ONLY while the
/// user has made no explicit choice. A missing key gets the bundled pack
/// (when the registry holds it); [`PACK_UNBOUND`] ("") is the user's
/// explicit unbind and is NEVER overwritten; any other name is the user's
/// choice and is never touched. Applied at boot (App::new) and at the MCP
/// apply seam, so a cleared binding set falls back to the same default —
/// and the explicit unbind survives both.
pub fn ensure_bundled_default(map: &mut BTreeMap<u32, String>) {
    if map.contains_key(&BUNDLED_PACK_EDO) || !has_pack(BUNDLED_PACK_NAME) {
        return;
    }
    map.insert(BUNDLED_PACK_EDO, BUNDLED_PACK_NAME.to_owned());
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---- v166 (card t_cdca60c1): the label builder ----

    /// Independent reference naming for the N=12 sabotage polarity
    /// (whitespace-split literal stays apart from the single-home
    /// source-scan needle on purpose).
    fn ref_name(m: i32) -> String {
        let names: Vec<&str> = "C C# D D# E F F# G G# A A# B".split_whitespace().collect();
        format!("{}{}", names[m.rem_euclid(12) as usize], m.div_euclid(12) - 1)
    }

    #[test]
    fn v166_label_anchor_law() {
        // The integer-law and the float-primitive agree for EVERY
        // (n, root, k) triple across four representative roots. The
        // float side compares to within 1e-9: for n ∤ 12·2^k (e.g. 11)
        // the f64 product carries rounding noise around the exact value,
        // while is_anchor is exact integer arithmetic — THE DEFINITION.
        for n in 1..=128u32 {
            for &root in &[0u8, 60, 69, 127] {
                for k in 0..=127u8 {
                    let tk = key(n, root, k);
                    let integral = (tk - tk.round()).abs() < 1e-9;
                    assert_eq!(
                        is_anchor(n, root, k),
                        integral,
                        "anchor law n={n} root={root} k={k}"
                    );
                }
            }
        }
        // The period is n/gcd(n,12) steps, not n (19-EDO: every 19).
        assert!(!is_anchor(19, 60, 61));
        assert!(is_anchor(19, 60, 79));
    }

    #[test]
    fn v166_label_24edo_anchors_octaves() {
        // 24-EDO anchors carry the standard name of the 12-EDO row they
        // coincide with — one octave (24 steps) reads C4..C5, octaves
        // aligned with 12-EDO by construction.
        let expect = [
            "C4", "C#4", "D4", "D#4", "E4", "F4", "F#4", "G4", "G#4", "A4", "A#4", "B4", "C5",
        ];
        for (i, want) in expect.iter().enumerate() {
            let k = (60 + 2 * i) as u8;
            let l = label(24, 60, k);
            assert!(l.anchor, "24-EDO key {k} (step {}) must anchor", 2 * i);
            assert_eq!(l.text, *want, "24-EDO anchor name/octave k={k}");
        }
        assert_eq!(label(24, 60, 36).text, "C3", "octave below aligns too");
        // Bottom of the keyboard: 60 steps below C4 = 30 st = F#1.
        assert_eq!(label(24, 60, 0).text, "F#1");
    }

    #[test]
    fn v166_label_intermediates_relative_cents() {
        let l = label(24, 60, 61);
        assert!(!l.anchor);
        assert_eq!(l.text, "C4+50c", "the card example, byte-exact");
        // 1.5 st above C4 → tie → LOWER row (C#4) +50c: the tie law makes
        // every 50c step read as (lower)+50c, independent of root/sign.
        assert_eq!(label(24, 60, 63).text, "C#4+50c");
        assert_eq!(label(24, 60, 59).text, "B3+50c", "below A4: same law");
        assert_eq!(label(24, 60, 73).text, "F#4+50c");
        // Non-exact residuals round to the nearest cent, sign explicit.
        assert_eq!(label(19, 60, 61).text, "C#4-37c");
        assert_eq!(label(19, 60, 62).text, "C#4+26c");
    }

    #[test]
    fn v166_root_reanchors_naming() {
        // The root choice moves the anchor grid: the same physical key is
        // an anchor under root A but an intermediate under root C.
        let l = label(24, 69, 69);
        assert!(l.anchor);
        assert_eq!(l.text, "A4");
        assert_eq!(label(24, 69, 70).text, "A4+50c", "step above root");
        assert_eq!(label(24, 69, 68).text, "G#4+50c", "step below root");
        // Key 69 at root C: 9 steps = 4.5 st → between E4 and F4 → lower
        // row E4 (+50c) — NOT "A4".
        assert_eq!(label(24, 60, 69).text, "E4+50c");
    }

    #[test]
    fn v166_12edo_all_anchors_identical() {
        // Hard law: at N=12 every key is an anchor and the text equals the
        // historical naming formula for every root. (Reference table lives
        // HERE, in the test — a forked/altered table in tune.rs turns this
        // RED: sabotage polarity.)
        for &root in &[0u8, 60, 69, 127] {
            for k in 0..=127u8 {
                let l = label(12, root, k);
                assert!(l.anchor, "N=12 k={k} must anchor");
                assert_eq!(l.text, ref_name(k as i32), "N=12 k={k} root={root}");
            }
        }
        // std_name matches the historical note_name pins and extends
        // (C9 = 120, so the keyboard's top key names G9 and beyond it
        // the octave math simply keeps counting: 132 = C10).
        assert_eq!(std_name(60), "C4");
        assert_eq!(std_name(0), "C-1");
        assert_eq!(std_name(127), "G9");
        assert_eq!(std_name(-1), "B-2");
        assert_eq!(std_name(128), "G#9");
        assert_eq!(std_name(132), "C10");
    }

    #[test]
    fn v166_label_no_zero_cents() {
        // An intermediate is never an anchor in disguise: no "±0c" text,
        // and anchor texts carry no cents suffix at all.
        for n in 1..=128u32 {
            for &root in &[0u8, 41, 60, 69, 127] {
                for k in 0..=127u8 {
                    let l = label(n, root, k);
                    if l.anchor {
                        assert!(
                            !l.text.contains('c'),
                            "anchor text carries cents: {}",
                            l.text
                        );
                    } else {
                        assert!(
                            !l.text.ends_with("+0c") && !l.text.ends_with("-0c"),
                            "zero-cent intermediate n={n} root={root} k={k}: {}",
                            l.text
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn v166_label_live_wrappers() {
        let back = get();
        set(12, EDO_DEFAULT_ROOT);
        assert_eq!(label_text_live(61), "C#4");
        set(24, 60);
        assert_eq!(label_text_live(61), "C4+50c");
        set(back.0, back.1);
    }

    fn old_formula(k: u8) -> f64 {
        // The exact literal expression every pre-v164 consumer used.
        k as f64 - 69.0
    }

    #[test]
    fn v164_tune_step_cents() {
        // R1: one EDO step = 1200/N cents, for every class of N: exact
        // binary (1, 12, 24), irrational-ish (19, 31, 53) and the max.
        for n in [1u32, 2, 12, 19, 24, 31, 53, 128] {
            let want = 12.0 / n as f64; // st per step
            for root in [60u8, 69] {
                for k in [0u8, 36, 60, 61, 100] {
                    if k + 1 > 127 {
                        continue;
                    }
                    let d = key(n, root, k + 1) - key(n, root, k);
                    assert!(
                        (d - want).abs() <= 1e-9 * want.max(1.0),
                        "step {n}/{root} at {k}: {d} vs {want}"
                    );
                }
            }
            assert!((cents_per_step(n) - 1200.0 / n as f64).abs() < 1e-12);
        }
    }

    #[test]
    fn v164_tune_octave_closes() {
        // R1/R2: an octave closes at exactly N keys — two physical octaves
        // of keys (2N) span two sounded octaves.
        for n in [1u32, 2, 5, 12, 19, 24, 31, 53, 64] {
            for root in [0u8, 60, 69, 127] {
                for k in [0u8, 12, 60] {
                    let kn = match k.checked_add(n as u8) {
                        Some(x) if x <= 127 => x,
                        _ => continue,
                    };
                    let d = key(n, root, kn) - key(n, root, k);
                    assert!(
                        (d - 12.0).abs() < 1e-9,
                        "octave {n}/{root}: {k}->{kn} = {d}"
                    );
                }
            }
        }
    }

    #[test]
    fn v164_tune_root_a() {
        // R3: the root key sits on its own 12-EDO anchor — k = root ⇒
        // tune_key = root − 69 ⇒ 440 Hz when root = A4 = 69, for ANY N.
        for n in [1u32, 12, 19, 24, 53, 128] {
            assert_eq!(key(n, 69, 69), 0.0, "A4 root reads 0.0 for N={n}");
            // The physical root always sounds its 12-EDO pitch.
            for root in [0u8, 36, 60, 69, 127] {
                assert_eq!(key(n, root, root), root as f64 - 69.0);
            }
        }
        // Root C4 default: key 60 = 2^(−9/12) rel. A4 (C4), i.e. the OLD
        // formula at key 60 — the EDO ladder is anchored, not shifted.
        assert_eq!(key(24, 60, 60), -9.0);
    }

    #[test]
    fn v164_tune_n12_bitexact() {
        // R4 (HARD): N=12 is the old world BIT-FOR-BIT for every root and
        // every one of the 128 keys (root is mathematically inert at N=12).
        for root in [0u8, 1, 36, 60, 61, 69, 120, 127] {
            for k in 0..=127u8 {
                assert_eq!(
                    key(12, root, k).to_bits(),
                    old_formula(k).to_bits(),
                    "N=12 root {root} key {k} drifted"
                );
            }
        }
        // And the residual is exactly zero ⇒ the plugin staging pass
        // injects NOTHING at N=12 (byte-identical streams, pin in audio).
        for root in [0u8, 60, 69, 127] {
            for k in 0..=127u8 {
                let (note, r) = residual(12, root, k);
                assert_eq!(note, k, "nearest key drifted at {k}");
                assert_eq!(r.to_bits(), 0.0f32.to_bits(), "residual at {k}");
            }
        }
    }

    #[test]
    fn v164_tune_residual_24() {
        // R6 law at N=24, root C4: even keys stay ON 12-EDO (residual 0),
        // odd keys sit between two keys and land on the NEARER one with a
        // ±50 ¢ residual. Tie law is f64::round = AWAY FROM ZERO in
        // position units, so a −x.5 tie takes the key BELOW (residual
        // +0.5) while a +x.5 tie takes the key ABOVE (residual −0.5) —
        // documented behavior, not an accident.
        let cases: &[(u8, u8, f32)] = &[
            (60, 60, 0.0),
            (61, 60, 0.5),
            (62, 61, 0.0),
            (63, 61, 0.5),
            (64, 62, 0.0),
            (59, 59, 0.5),
            (58, 59, 0.0),
            (79, 70, -0.5),
        ];
        for &(k, note, r) in cases {
            let (n, got) = residual(24, 60, k);
            assert_eq!(n, note, "nearest key for {k}");
            assert_eq!(got, r, "residual for {k}");
            // The pair lands on the exact EDO pitch (st units).
            let landed = (n as f64 - 69.0) + got as f64;
            assert!((landed - key(24, 60, k)).abs() < 1e-6, "land {k}");
        }
    }

    #[test]
    fn v164_tune_atomic_publish() {
        // R8: set/get round-trips with clamping; the packed layout must
        // keep N=128 (does not fit the naive u8 mental model).
        let back = get();
        set(24, 61);
        assert_eq!(get(), (24, 61));
        set(0, 60); // clamp LOW
        assert_eq!(get(), (1, 60));
        set(999, 60); // clamp HIGH
        assert_eq!(get(), (EDO_MAX, 60));
        set(128, 127);
        assert_eq!(get(), (128, 127));
        assert!((tune_key(127) - key(128, 127, 127)).abs() < 1e-12);
        set(back.0, back.1);
        assert_eq!(get(), back);
    }

    // ---- v168 (card t_73fea549, pbc-2-gui): continuous-pitch labels ----

    #[test]
    fn v168_label_pitch_n12_octaves() {
        // The drawn-curve currency at 12-EDO: ±2 octaves land on exact
        // rows, a 35¢ offset names the nearest row + explicit residual,
        // and the −50¢ tie takes the LOWER row (same law as `label`).
        assert_eq!(label_pitch(12, 60, 60, 1200.0).text, "C5");
        assert!(label_pitch(12, 60, 60, 1200.0).anchor);
        assert_eq!(label_pitch(12, 60, 60, 2400.0).text, "C6");
        assert_eq!(label_pitch(12, 60, 60, -2400.0).text, "C2");
        assert_eq!(label_pitch(12, 60, 60, 300.0).text, "D#4", "the name table spells 63 D#");
        assert_eq!(label_pitch(12, 60, 60, 1235.0).text, "C5+35c");
        assert!(!label_pitch(12, 60, 60, 1235.0).anchor);
        assert_eq!(label_pitch(12, 60, 60, -50.0).text, "B3+50c", "tie → LOWER row");
        assert_eq!(label_pitch(12, 60, 60, -49.9).text, "C4-50c", "non-tie takes its side");
    }

    #[test]
    fn v168_label_pitch_grid_matches_label() {
        // A grid point bent by 0 cents labels BYTE-IDENTICALLY to
        // `label()` — text AND anchor flag — for every key at several
        // tunings: the two builders share the one tie/nearest law.
        for &n in &[12u32, 16, 19, 24, 31, 53] {
            for k in 0u8..=127 {
                let a = label(n, 60, k);
                let b = label_pitch(n, 60, i32::from(k), 0.0);
                assert_eq!(b.text, a.text, "n{n} k{k}");
                assert_eq!(b.anchor, a.anchor, "n{n} k{k} anchor");
            }
        }
    }

    #[test]
    fn v168_label_pitch_i32_rows() {
        // Curves bend far beyond the keyboard: the primitive takes i32
        // rows and the names extend (octave math has no 0..=127 edge).
        assert_eq!(key(12, 60, -5i32), -74.0);
        assert_eq!(label_pitch(12, 60, -5, 0.0).text, "G-2");
        assert_eq!(label_pitch(12, 60, 132, 0.0).text, "C10");
        // The tuning is baked into the row pitch: 24-EDO row 61 IS C4+50c,
        // bent +650¢ it sounds exactly G4.
        assert_eq!(label_pitch(24, 60, 61, 0.0).text, "C4+50c");
        assert_eq!(label_pitch(24, 60, 61, 650.0).text, "G4");
        // live wrappers read the packed atomic.
        let back = get();
        set(24, 60);
        assert_eq!(label_pitch_text_live(61, 0.0), "C4+50c");
        assert!(label_pitch_live(61, 650.0).anchor);
        set(back.0, back.1);
    }

    // ---- v172 (card t_7ca820d3, edo-3): notation font packs ----

    /// Snapshot/reset guard for the pack registry statics: the suite runs
    /// ONE process, so leaked bindings would poison the v166 label law.
    struct PackGuard {
        packs: Vec<PackInfo>,
        bindings: BTreeMap<u32, String>,
    }
    impl PackGuard {
        fn new() -> Self {
            let g = Self {
                packs: packs(),
                bindings: pack_bindings(),
            };
            set_packs(vec![]);
            set_pack_bindings(BTreeMap::new());
            g
        }
    }
    impl Drop for PackGuard {
        fn drop(&mut self) {
            set_packs(std::mem::take(&mut self.packs));
            set_pack_bindings(std::mem::take(&mut self.bindings));
        }
    }

    fn v172_pack(name: &str, glyphs: &[(i64, &str)], hint: Option<u32>) -> PackInfo {
        PackInfo {
            name: name.to_owned(),
            family: pack_family_name(name),
            edo_hint: hint,
            glyphs: glyphs.iter().map(|(c, g)| (*c, (*g).to_owned())).collect(),
            // Registry-only pins: bytes never touch egui here.
            font_bytes: vec![7; 64],
        }
    }

    /// Real, egui-parseable font bytes (the default Hack face): scan pins
    /// must ship files the scanner's skrifa gate ACCEPTS, on any OS.
    fn v172_real_font() -> Vec<u8> {
        let fd = egui::FontDefinitions::default();
        fd.font_data["Hack"].font.to_vec()
    }

    #[test]
    fn v172_pack_label_glyph_lookup() {
        let _g = PackGuard::new();
        set_packs(vec![v172_pack("half", &[(50, "\u{03A6}")], Some(24))]);
        set_pack_bindings([
            (24, "half".to_owned()),
            (19, "half".to_owned()),
        ]
        .into_iter()
        .collect());
        let l = label(24, 60, 61);
        assert_eq!(l.text, "C4+50c", "default text is NEVER rewritten");
        assert_eq!(
            l.pack,
            Some(PackPart::Glyph {
                base: "C4".to_owned(),
                glyph: "\u{03A6}".to_owned(),
                family: "slooper-edo-half".to_owned(),
            })
        );
        // Anchors NEVER get decorated, bound pack or not.
        assert!(label(24, 60, 60).pack.is_none());
        assert!(label(24, 60, 62).pack.is_none());
        // A glyph table keys by the EXACT label cents: 19-EDO steps sit at
        // -37/+26 (v166 pins), which the table does not carry -> fallback.
        assert_eq!(label(19, 60, 61).text, "C#4-37c");
        assert!(label(19, 60, 61).pack.is_none(), "no glyph for -37");
        // Unbinding restores the default paint decision.
        set_pack_bindings(BTreeMap::new());
        assert!(label(24, 60, 61).pack.is_none());
    }

    #[test]
    fn v172_pack_label_whole_family_no_manifest() {
        let _g = PackGuard::new();
        set_packs(vec![v172_pack("redraw", &[], None)]);
        set_pack_bindings([(24, "redraw".to_owned())].into_iter().collect());
        assert_eq!(
            label(24, 60, 61).pack,
            Some(PackPart::Whole {
                text: "C4+50c".to_owned(),
                family: "slooper-edo-redraw".to_owned(),
            })
        );
        assert!(label(24, 60, 60).pack.is_none(), "anchors stay free");
    }

    #[test]
    fn v172_pack_label_stale_binding_falls_back() {
        // Bound name not in the registry (pack removed from disk / boot
        // config before rescan): labels degrade to the defaults, no panic.
        let _g = PackGuard::new();
        set_packs(vec![]);
        set_pack_bindings([(24, "ghost".to_owned())].into_iter().collect());
        assert!(label(24, 60, 61).pack.is_none());
        assert_eq!(label(24, 60, 61).text, "C4+50c");
    }

    #[test]
    fn v172_pack_label_n12_never_decorated() {
        // 12-EDO is all anchors: binding even a glyph-for-everything pack
        // decorates NOTHING (the standard keyboard world is pack-free).
        let _g = PackGuard::new();
        let all: Vec<(i64, String)> = (0..100)
            .flat_map(|c| [(c, "x".to_string()), (-c, "y".to_string())])
            .collect();
        let mut glyphs = BTreeMap::new();
        for (c, g) in all {
            glyphs.insert(c, g);
        }
        set_packs(vec![PackInfo {
            name: "all".into(),
            family: pack_family_name("all"),
            edo_hint: None,
            glyphs,
            font_bytes: vec![7; 64],
        }]);
        set_pack_bindings([(12, "all".to_owned())].into_iter().collect());
        for k in 0..=127u8 {
            assert!(label(12, 60, k).pack.is_none(), "N=12 k={k}");
        }
    }

    #[test]
    fn v172_pack_label_pitch_shares_the_law() {
        // The v168 continuous-pitch builder shares ONE tie/nearest/pack law:
        // a grid point bends identically to `label`, and a curve point bent
        // onto the +50 tie takes the LOWER row — whose cents the glyph keys.
        let _g = PackGuard::new();
        set_packs(vec![v172_pack("half", &[(50, "\u{03A6}")], None)]);
        set_pack_bindings([(24, "half".to_owned())].into_iter().collect());
        assert_eq!(label_pitch(24, 60, 61, 0.0).pack, label(24, 60, 61).pack);
        let bent = label_pitch(24, 60, 60, -50.0);
        assert_eq!(bent.text, "B3+50c", "tie goes to the LOWER row (v166 law)");
        assert_eq!(
            bent.pack,
            Some(PackPart::Glyph {
                base: "B3".to_owned(),
                glyph: "\u{03A6}".to_owned(),
                family: "slooper-edo-half".to_owned(),
            })
        );
    }

    #[test]
    fn v172_pack_family_name_sanitize() {
        assert_eq!(pack_family_name("Half-Tones X"), "slooper-edo-half-tones-x");
        assert_eq!(pack_family_name("A  B"), "slooper-edo-a-b");
        assert_eq!(pack_family_name("!!!"), "slooper-edo");
        // Non-ASCII names survive as their ASCII skeleton (families are
        // debuggability aids; the DISPLAY name stays the exact folder name).
        assert_eq!(pack_family_name("K\u{f6}ln"), "slooper-edo-k-ln");
    }

    #[test]
    fn v172_pack_manifest_parser() {
        let src = "# a comment\n\
                   edo = 24\n\
                   glyph = 50 \u{03A6}\n\
                   glyph =-50 '\u{03A8}'\n\
                   glyph = 50 \"\u{03A6}2\"\n\
                   broken line\n\
                   nope = 3\n\
                   glyph = 26\n\
                   glyph = 60 \"\"\n";
        let mut hint = None;
        let mut glyphs = BTreeMap::new();
        let mut notes = Vec::new();
        parse_pack_manifest(src, &mut hint, &mut glyphs, &mut notes);
        assert_eq!(hint, Some(24));
        assert_eq!(glyphs.get(&50).map(String::as_str), Some("\u{03A6}2"), "repeat overwrites");
        assert_eq!(glyphs.get(&-50).map(String::as_str), Some("'\u{03A8}'"));
        assert_eq!(glyphs.len(), 2);
        // Every malformed line is a NOTE (echoed), never a crash: 4 here
        // (broken line, unknown key, missing glyph chars, empty string).
        assert_eq!(notes.len(), 4, "notes: {notes:?}");
    }

    #[test]
    fn v172_pack_scan_tree_and_malformed() {
        // The DATA_DIR-shaped sandbox (chained joins, OS-neutral): a good
        // pack dir (real font + manifest), a loose font file, a folder
        // without a font, a folder with a REJECTED font, and two names that
        // sanitize to the same family. The frame never panics and every
        // skip is one echoed line.
        let root = std::env::temp_dir().join(format!("v172-scan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let hack = v172_real_font();
        let mk = |dir: &str, font: Option<&str>, bytes: &[u8], manifest: Option<&str>| {
            let d = root.join(dir);
            std::fs::create_dir_all(&d).unwrap();
            if let Some(f) = font {
                std::fs::write(d.join(f), bytes).unwrap();
            } else {
                std::fs::write(d.join("README.md"), b"no font here").unwrap();
            }
            if let Some(m) = manifest {
                std::fs::write(d.join("pack.toml"), m.as_bytes()).unwrap();
            }
        };
        mk("good", Some("font.ttf"), &hack, Some("edo = 24\nglyph = 50 \u{03A6}\n"));
        mk("nofont", None, &[], None);
        mk("bad", Some("broken.ttf"), &[0xABu8; 4096], None);
        mk("sp ace", Some("f.ttf"), &hack, None);
        mk("sp-ace", Some("f.ttf"), &hack, None);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("loose.ttf"), &hack).unwrap();
        std::fs::create_dir_all(root.join(".hidden")).unwrap();
        std::fs::write(root.join(".hidden").join("x.ttf"), &hack).unwrap();
        let scan = scan_packs_at(&root);
        let names: Vec<&str> = scan.packs.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["good", "loose", "sp ace"], "sorted usable packs: {names:?}, errors: {:?}", scan.errors);
        let good = scan.packs.iter().find(|p| p.name == "good").unwrap();
        assert_eq!(good.family, "slooper-edo-good");
        assert_eq!(good.edo_hint, Some(24));
        assert_eq!(good.glyphs.get(&50).map(String::as_str), Some("\u{03A6}"));
        assert_eq!(good.font_bytes, hack, "bytes ride the registry");
        let loose = scan.packs.iter().find(|p| p.name == "loose").unwrap();
        assert!(loose.glyphs.is_empty() && loose.edo_hint.is_none(), "loose = whole-family mode");
        // Three echo classes: missing font, engine-rejected font, and the
        // family collision — all non-fatal, each names its pack.
        assert!(scan.errors.iter().any(|e| e.contains("nofont") && e.contains("no .ttf")), "{:?}", scan.errors);
        assert!(scan.errors.iter().any(|e| e.contains("bad") && e.contains("rejected")), "{:?}", scan.errors);
        assert!(scan.errors.iter().any(|e| e.contains("sp-ace") && e.contains("family")), "{:?}", scan.errors);
        assert_eq!(scan.errors.len(), 3, "{:?}", scan.errors);
        // Idempotent (the disk listing is the truth, order-stable).
        let again = scan_packs_at(&root);
        assert_eq!(again.packs, scan.packs);
        // Missing root = empty quiet scan (the default state).
        let none = scan_packs_at(&root.join("no-such-dir"));
        assert!(none.packs.is_empty() && none.errors.is_empty());
        std::fs::remove_dir_all(&root).unwrap();
    }

    // ---- v222 (card t_ee0bd359, OPT-R2): label memo + guard-only lookup ----

    #[test]
    fn v222_memo_table_equals_direct_every_tuning() {
        // The memo is a pure cache: for EVERY physical key at a spread of
        // tunings it must return what the direct twin computes — text,
        // anchor flag AND pack part, byte-identical. Unbound first, then
        // bound with a glyph pack (24) and a whole-family pack (19).
        let _g = PackGuard::new();
        for &n in &[1u32, 12, 16, 19, 24, 31, 53, 72, 128] {
            for &root in &[0u8, 59, 60, 72, 127] {
                for k in 0u8..=127 {
                    assert_eq!(label(n, root, k), label_direct(n, root, k), "n{n} r{root} k{k}");
                }
            }
        }
        set_packs(vec![
            v172_pack("half", &[(50, "\u{03A6}")], None),
            v172_pack("redraw", &[], None),
        ]);
        set_pack_bindings(
            [(24u32, "half".to_owned()), (19, "redraw".to_owned())].into_iter().collect(),
        );
        for (n, root) in [(24u32, 60u8), (19, 60), (24, 0), (19, 127)] {
            for k in 0u8..=127 {
                assert_eq!(label(n, root, k), label_direct(n, root, k), "bound n{n} r{root} k{k}");
            }
        }
    }

    #[test]
    fn v222_memo_rebuild_economy_paint_shape() {
        // The whole point of the memo: a steady repaint of the worst-case
        // strip (all 128 rows, 3 frames) builds the table at most ONCE,
        // and the ONLY invalidation events are publications and retunes —
        // each of which costs exactly one rebuild, never one per row.
        let _g = PackGuard::new();
        let back = get();
        set(24, 60);
        set_packs(vec![v172_pack("half", &[(50, "\u{03A6}")], None)]);
        set_pack_bindings([(24u32, "half".to_owned())].into_iter().collect());
        let b0 = LABEL_MEMO_BUILDS.load(std::sync::atomic::Ordering::Relaxed);
        for _ in 0..3 {
            for k in 0u8..=127 {
                std::hint::black_box(label_live(k));
            }
        }
        let b1 = LABEL_MEMO_BUILDS.load(std::sync::atomic::Ordering::Relaxed);
        assert!(b1 <= b0 + 1, "steady paint rebuilt the memo {} times (law: <=1)", b1 - b0);
        // Unbinding (a publication) forces exactly one rebuild on the next label.
        set_pack_bindings(BTreeMap::new());
        std::hint::black_box(label_live(61));
        let b2 = LABEL_MEMO_BUILDS.load(std::sync::atomic::Ordering::Relaxed);
        assert_eq!(b2, b1 + 1, "a publication forces exactly one rebuild");
        // A retune re-keys the table — again exactly one rebuild.
        set(53, 60);
        for k in 0u8..=127 {
            std::hint::black_box(label_live(k));
        }
        assert_eq!(
            LABEL_MEMO_BUILDS.load(std::sync::atomic::Ordering::Relaxed),
            b2 + 1,
            "retune rebuilds once, not per row"
        );
        set(back.0, back.1);
    }

    #[test]
    fn v222_memo_invalidation_both_setters() {
        // Same (n, root) keys the table, so invalidation rides the epoch:
        // (1) set_packs swapping a pack's CONTENT under the SAME binding
        // name must repaint the new glyph; (2) set_pack_bindings removing
        // the binding must restore the bare default immediately.
        let _g = PackGuard::new();
        let back = get();
        set(24, 60);
        let glyph_of = |l: NoteLabel| match l.pack {
            Some(PackPart::Glyph { ref glyph, .. }) => Some(glyph.clone()),
            _ => None,
        };
        set_packs(vec![v172_pack("half", &[(50, "\u{03A6}")], None)]);
        set_pack_bindings([(24u32, "half".to_owned())].into_iter().collect());
        assert_eq!(glyph_of(label_live(61)).as_deref(), Some("\u{03A6}"));
        set_packs(vec![v172_pack("half", &[(50, "Z")], None)]);
        assert_eq!(glyph_of(label_live(61)).as_deref(), Some("Z"), "pack swap repaints");
        set_pack_bindings(BTreeMap::new());
        assert!(label_live(61).pack.is_none(), "unbind repaints");
        assert_eq!(label_live(61).text, "C4+50c", "default text never rewritten");
        set(back.0, back.1);
    }

    // ---- v336 (card t_76bb6854): the bundled 24-EDO font pack ----

    /// A fresh sandbox root for the seed pins (the v172 scan idiom: unique
    /// dir, cleaned up both ends).
    fn v336_sandbox(tag: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("v336-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        root
    }

    #[test]
    fn v336_bundled_seed_scan_contract() {
        // AC: fresh root -> seed -> the EXACT edo-3 scan the boot uses
        // finds the bundled pack: valid (the skrifa gate passed), hint 24,
        // the Stein half-accidental glyph map, license text beside it.
        let root = v336_sandbox("seed");
        seed_bundled_pack_at(&root);
        let scan = scan_packs_at(&root);
        assert!(scan.errors.is_empty(), "clean seed: {:?}", scan.errors);
        assert_eq!(scan.packs.len(), 1);
        let p = &scan.packs[0];
        assert_eq!(p.name, BUNDLED_PACK_NAME);
        assert_eq!(p.family, "slooper-edo-24edo-standard");
        assert_eq!(p.edo_hint, Some(BUNDLED_PACK_EDO));
        assert_eq!(
            p.glyphs.get(&50).map(String::as_str),
            Some("\u{e282}"),
            "half-sharp (quarter-tone sharp) at +50"
        );
        assert_eq!(
            p.glyphs.get(&-50).map(String::as_str),
            Some("\u{e280}"),
            "half-flat (reversed flat) at -50"
        );
        assert_eq!(p.font_bytes, BUNDLED_FONT, "bytes ride the registry");
        // The stamped manifest is parse-clean (the stamp is a comment).
        let t = std::fs::read_to_string(root.join(BUNDLED_PACK_NAME).join(PACK_MANIFEST)).unwrap();
        let mut hint = None;
        let mut glyphs = BTreeMap::new();
        let mut notes = Vec::new();
        parse_pack_manifest(&t, &mut hint, &mut glyphs, &mut notes);
        assert!(notes.is_empty(), "manifest notes: {notes:?}");
        assert_eq!(hint, Some(24));
        assert_eq!(glyphs.len(), 2);
        // License text ships with the pack (the packaging precedent).
        assert!(root
            .join(BUNDLED_PACK_NAME)
            .join(BUNDLED_LICENSE_NAME)
            .is_file());
        // The decision record's cmap verification, PINNED: the embedded
        // font's own charmap carries exactly the two mapped codepoints
        // (skrifa — the same crate family the loader gate uses).
        let fr = skrifa::FontRef::from_index(BUNDLED_FONT, 0).expect("valid font");
        let cm = skrifa::charmap::Charmap::new(&fr);
        let g_sharp = cm.map(0xE282u32).expect("U+E282 in the subset cmap");
        let g_flat = cm.map(0xE280u32).expect("U+E280 in the subset cmap");
        assert_ne!(g_sharp, g_flat, "distinct glyphs");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn v336_bundled_seed_never_overwrites_user_pack() {
        // AC: a user's OWN pack under the bundled name (no stamp) survives
        // byte-identical — the seed law never writes into it.
        let root = v336_sandbox("user");
        let dir = root.join(BUNDLED_PACK_NAME);
        std::fs::create_dir_all(&dir).unwrap();
        let user_manifest = "edo = 24\nglyph = 50 \u{3A6}\n".as_bytes().to_vec();
        std::fs::write(dir.join("my-font.ttf"), v172_real_font()).unwrap();
        std::fs::write(dir.join(PACK_MANIFEST), &user_manifest).unwrap();
        seed_bundled_pack_at(&root);
        seed_bundled_pack_at(&root); // idempotent, still theirs
        assert_eq!(
            std::fs::read(dir.join(PACK_MANIFEST)).unwrap(),
            user_manifest,
            "the user's manifest is untouched"
        );
        assert!(
            !dir.join(BUNDLED_FONT_NAME).exists(),
            "no bundled font dropped in"
        );
        assert!(
            !dir.join(BUNDLED_LICENSE_NAME).exists(),
            "no license dropped in"
        );
        // Their pack still scans as theirs.
        let scan = scan_packs_at(&root);
        assert_eq!(scan.packs.len(), 1);
        assert_eq!(
            scan.packs[0].glyphs.get(&50).map(String::as_str),
            Some("\u{3A6}")
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn v336_bundled_seed_refreshes_stamped_copy() {
        // Our stamped copy with corrupted bytes refreshes to the embedded
        // content (the seed_api staleness law); a re-seed changes nothing.
        let root = v336_sandbox("refresh");
        seed_bundled_pack_at(&root);
        let dir = root.join(BUNDLED_PACK_NAME);
        let mut bytes = BUNDLED_FONT.to_vec();
        bytes[100] ^= 0xFF;
        std::fs::write(dir.join(BUNDLED_FONT_NAME), &bytes).unwrap();
        // A user edit of a STAMPED manifest is refreshed too (stamped =
        // ours) — the edit KEEPS the stamp line (that is the seeder's
        // rule; a stamp-less manifest is the user's and never touched,
        // pinned by v336_bundled_seed_never_overwrites_user_pack).
        let stamped = std::fs::read_to_string(dir.join(PACK_MANIFEST)).unwrap();
        std::fs::write(dir.join(PACK_MANIFEST), format!("tampered\n{stamped}")).unwrap();
        seed_bundled_pack_at(&root);
        assert_eq!(
            std::fs::read(dir.join(BUNDLED_FONT_NAME)).unwrap(),
            BUNDLED_FONT,
            "font refreshed"
        );
        assert_eq!(
            std::fs::read(dir.join(PACK_MANIFEST)).unwrap(),
            BUNDLED_MANIFEST.as_bytes(),
            "manifest refreshed"
        );
        seed_bundled_pack_at(&root); // steady state
        assert_eq!(std::fs::read(dir.join(BUNDLED_FONT_NAME)).unwrap(), BUNDLED_FONT);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn v336_default_binding_law() {
        // The bundled pack is 24-EDO's default ONLY while the user made no
        // explicit choice: absent key + pack in the registry -> insert;
        // "" (PACK_UNBOUND) and any other name -> never overwritten; no
        // default is invented when the pack is not loadable; only 24.
        let _g = PackGuard::new();
        set_packs(vec![]);
        let mut m = BTreeMap::new();
        ensure_bundled_default(&mut m);
        assert!(m.is_empty(), "absent pack -> no default invented");
        set_packs(vec![v172_pack(BUNDLED_PACK_NAME, &[(50, "\u{e282}")], Some(24))]);
        assert!(has_pack(BUNDLED_PACK_NAME));
        ensure_bundled_default(&mut m);
        assert_eq!(m.get(&24).map(String::as_str), Some(BUNDLED_PACK_NAME));
        m.insert(24, PACK_UNBOUND.to_owned());
        ensure_bundled_default(&mut m);
        assert_eq!(m.get(&24).map(String::as_str), Some(""), "explicit unbind sticks");
        m.insert(24, "my-pack".to_owned());
        ensure_bundled_default(&mut m);
        assert_eq!(m.get(&24).map(String::as_str), Some("my-pack"), "user choice sticks");
        let mut m2 = BTreeMap::new();
        ensure_bundled_default(&mut m2);
        assert_eq!(m2.len(), 1, "only 24 defaults");
    }

    #[test]
    fn v336_bundled_24edo_glyph_law() {
        // The bundled glyph map through the label home: EVERY 24-EDO
        // intermediate at four roots paints the Glyph part (lower-anchor
        // base + U+E282); anchors stay free; 12-EDO never decorates. The
        // exhaustive sweep doubles as the tie-law proof for the map: no
        // 24-EDO row ever carries a -50 residual (the v166 lower-row law),
        // so -50 stays the half-flat convention for other bindings.
        let _g = PackGuard::new();
        set_packs(vec![PackInfo {
            name: BUNDLED_PACK_NAME.to_owned(),
            family: pack_family_name(BUNDLED_PACK_NAME),
            edo_hint: Some(24),
            glyphs: [
                (50i64, "\u{e282}".to_string()),
                (-50, "\u{e280}".to_string()),
            ]
            .into_iter()
            .collect(),
            font_bytes: vec![7; 64],
        }]);
        set_pack_bindings([(24u32, BUNDLED_PACK_NAME.to_owned())].into_iter().collect());
        for &root in &[0u8, 60, 69, 127] {
            for k in 0u8..=127 {
                let l = label(24, root, k);
                if l.anchor {
                    assert!(l.pack.is_none(), "anchor k={k} root={root}");
                } else {
                    // Intermediates read "<lower anchor>+50c" (v166 law) —
                    // strip the suffix to get the composed base.
                    let base = l.text.strip_suffix("+50c").expect("tie law: +50c suffix");
                    assert_eq!(
                        l.pack,
                        Some(PackPart::Glyph {
                            base: base.to_owned(),
                            glyph: "\u{e282}".to_owned(),
                            family: "slooper-edo-24edo-standard".to_owned(),
                        }),
                        "intermediate k={k} root={root}: {:?}",
                        l.text
                    );
                }
            }
        }
        // 12-EDO: all anchors, nothing decorated even with the pack bound.
        for k in 0..=127u8 {
            assert!(label(12, 60, k).pack.is_none(), "N=12 k={k}");
        }
    }

    /// v640 (card t_d3bc59ad, comment sweep): the half-semitone TIE law holds
    /// for EVERY (N, root, key), judged against EXACT integer arithmetic —
    /// not against the f64 the labeler itself computes. The tie test used to
    /// be `tk - tk.floor() == 0.5`, which missed the ties whose f64 product
    /// lands a few ulp below the half (N=88, roots 69..=84: 16 keys read
    /// `<upper>-50c` instead of `<lower>+50c`). RED on the pre-fix code.
    #[test]
    fn v640_tune_tie_law_matches_exact_arithmetic() {
        let mut ties = 0usize;
        for n in 1..=EDO_MAX {
            for root in 0..=127u8 {
                for k in 0..=127u8 {
                    // tune_key = ((k-root)*12 + (root-69)*n) / n, exactly.
                    let num = (k as i64 - root as i64) * 12 + (root as i64 - 69) * n as i64;
                    let is_tie = (2 * num).rem_euclid(2 * n as i64) == n as i64;
                    if !is_tie {
                        continue;
                    }
                    ties += 1;
                    let l = label(n, root, k);
                    assert!(
                        !l.anchor && l.text.ends_with("+50c"),
                        "exact tie N={n} root={root} k={k} must read <lower>+50c, got {:?}",
                        l.text
                    );
                    // The continuous-pitch labeler shares the one tie law.
                    let p = label_pitch(n, root, k as i32, 0.0);
                    assert_eq!(p.text, l.text, "label_pitch tie N={n} root={root} k={k}");
                }
            }
        }
        assert!(ties > 40_000, "the sweep must actually exercise ties, saw {ties}");
    }

    /// v345 (card t_096e194e) dead-pub-surface pin: `cents_per_step` (the
    /// R1 1200/N identity) stays private — tested, not public API.
    /// Needles concat!-split (vacuity doctrine).
    #[test]
    fn v345_dead_surface_tune() {
        let src = include_str!("tune.rs");
        assert!(
            !src.contains(concat!("pub fn ", "cents_per_step(")),
            "cents_per_step must stay private (v345)"
        );
        assert!(src.contains(concat!("fn ", "cents_per_step(n: u32)")));
    }

    /// v700: `pack_bindings()` has no production caller (only the PackGuard
    /// snapshot + ui pins read it), so it stays cfg(test)-gated.
    #[test]
    fn v700_tune_pack_bindings_is_test_only() {
        let src = include_str!("tune.rs");
        let cut = src.find(concat!("\n#[cfg(", "test)]\nmod tests")).expect("tests mod");
        let prod: Vec<&str> = src[..cut].lines().collect();
        let i = prod
            .iter()
            .position(|l| l.contains(concat!("pub fn pack_", "bindings(")))
            .expect("def present");
        let mut j = i;
        while prod[j - 1].trim_start().starts_with("///") {
            j -= 1;
        }
        assert_eq!(prod[j - 1].trim(), concat!("#[cfg(", "test)]"));
    }

    // ---- v1055 (card t_fbce4948): the configurable A4 reference ----

    #[test]
    fn v1055_ref_model_law() {
        let back = get_ref();
        // The shipped default IS the 440 standard, and at it the offset
        // is EXACTLY zero — the identity path every consumer relied on
        // pre-v1055 (bit-exact, not approximately).
        assert_eq!(A4_DEFAULT_HZ, 440.0);
        set_ref(A4_DEFAULT_HZ);
        assert_eq!(get_ref().to_bits(), 440.0f64.to_bits());
        assert_eq!(ref_offset_st().to_bits(), 0.0f64.to_bits());
        // Round-trip through the atomic (continuous values, not an enum).
        for hz in [432.0, 415.0, 442.0, 466.163, 220.5] {
            set_ref(hz);
            assert_eq!(get_ref().to_bits(), hz.to_bits(), "round-trip {hz}");
        }
        // The offset law: 440 · 2^(off/12) == ref, and the closed form
        // 12·log2(ref/440) agrees with it.
        for hz in [432.0, 415.0, 442.0, 466.163] {
            set_ref(hz);
            let off = ref_offset_st();
            assert!(
                (440.0 * (2.0f64).powf(off / 12.0) - hz).abs() < 1e-9,
                "offset law {hz}: {off}"
            );
            assert!((off - 12.0 * (hz / 440.0).log2()).abs() < 1e-12);
        }
        // Sanitize: non-finite folds to the default; out-of-band clamps.
        set_ref(f64::NAN);
        assert_eq!(get_ref().to_bits(), A4_DEFAULT_HZ.to_bits(), "NaN -> default");
        set_ref(f64::INFINITY);
        assert_eq!(get_ref().to_bits(), A4_DEFAULT_HZ.to_bits(), "inf -> default");
        set_ref(-100.0);
        assert_eq!(get_ref().to_bits(), A4_MIN_HZ.to_bits(), "low clamp");
        set_ref(1e9);
        assert_eq!(get_ref().to_bits(), A4_MAX_HZ.to_bits(), "high clamp");
        set_ref(back);
        assert_eq!(get_ref().to_bits(), back.to_bits());
    }
}
