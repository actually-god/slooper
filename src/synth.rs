//! Synthesizer plugin framework — the MIDI counterpart of [`crate::fx`].
//!
//! Every script `*.rs` in the synths folder (`~/.local/share/slooper/synths`)
//! is compiled with rustc into a cdylib and loaded behind the small C ABI in
//! [`crate::synth_api`]. A *track* owns exactly one synth instance (its
//! `Instance` is created on the GUI thread and pushed into the engine, which
//! calls it on the audio thread); a track with no binding falls back to the
//! bundled `piano`. The bundled `piano` and `sampler` scripts live in the
//! repo and are seeded into the folder on first start (updated in place when
//! slooper ships a newer bundled version — same rule as effect scripts).
//!
//! Sliders ride atomics exactly like effect params, and samplers fetch rack
//! audio through the host table ([`set_host_assets`]).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use crate::scriptbuild::rustc_command;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};

pub use crate::synth_api::{
    SynthAssetV1, SynthEnvV1, SynthHostV1, SynthInfoV1, SynthInfoV2, SynthInfoV3, SynthMetaV1, SynthParamV1, XfNodeV1,
    SLOOPER_MAX_SYNTH_PARAMS, SLOOPER_SYNTH_ABI, SLOOPER_SYNTH_ABI_V2, SLOOPER_SYNTH_ABI_V3, SLOOPER_SYNTH_META_ABI,
};

pub const MAX_PARAMS: usize = SLOOPER_MAX_SYNTH_PARAMS;

/// Bundled scripts. `synth_api.rs` is rewritten on every start when its
/// content differs from the embedded copy; the synths themselves are
/// seeded when missing or stale.
/// The repo copy under synths/ is the single source (v149): embedded from
/// there, so this text, the crate module (lib.rs `#[path]`) and the
/// author-facing file can never drift
/// (pin `v149_synth_api_folder_copy_is_the_single_source`).
pub const API_SRC: &str = include_str!("../synths/synth_api.rs");
pub const BUNDLED: &[(&str, &str)] = &[
    ("piano.rs", include_str!("../synths/piano.rs")),
    ("drums.rs", include_str!("../synths/drums.rs")),
    ("pad.rs", include_str!("../synths/pad.rs")),
    ("tri_osc.rs", include_str!("../synths/tri_osc.rs")),
    ("fm.rs", include_str!("../synths/fm.rs")),
    ("pluck.rs", include_str!("../synths/pluck.rs")),
    ("granular.rs", include_str!("../synths/granular.rs")),
    ("additive.rs", include_str!("../synths/additive.rs")),
    ("sampler.rs", include_str!("../synths/sampler.rs")),
    // Copyright and MIT permission text of the piano's string model; the
    // registry only compiles *.rs, so this rides along as documentation.
    (
        "THIRD-PARTY-NOTICES.md",
        include_str!("../synths/THIRD-PARTY-NOTICES.md"),
    ),
];
/// The stamp `// slooper-synth-version: N` on line 2 of every bundled
/// script marks it as OURS (an unstamped same-named file is a hand-edited
/// user file and is never overwritten). Since v0.12 the seed update itself
/// is CONTENT-compared — this constant no longer gates anything at runtime
/// (the exact-match gate froze the sampler fix out of every install; see
/// `v12_seed_stale_stamp_updates_despite_version_skew`), so it lives only
/// for the tests that assert the shipped scripts stay stamped.
#[cfg(test)]
const BUNDLED_VERSION: &str = "12";

/// Default synths folder (overridable with `SLOOPER_SYNTHS_DIR` for tests).
pub fn default_dir() -> PathBuf {
    if let Ok(d) = std::env::var("SLOOPER_SYNTHS_DIR") {
        return PathBuf::from(d);
    }
    crate::paths::data_dir().join("synths")
}

fn cache_dir() -> PathBuf {
    // Folder name predates paths.rs: `<cache home>/slooper-synth`
    // (`~/.cache/slooper-synth` on Linux, `%LOCALAPPDATA%\slooper-synth`
    // on Windows — WINDOWS-PORT W2).
    crate::paths::cache_home().join("slooper-synth")
}

/// Write the ABI contract + bundled scripts into the folder. A bundled
/// script already present that still carries OUR `// slooper-synth-version`
/// stamp in its header and DIFFERS in content from the embedded copy is
/// replaced (backup `<name>.bak`); an unstamped copy is the user's and is
/// never touched — the same content-diff anti-freeze rule that keeps
/// effect-script fixes visible.
pub fn seed_folder(dir: &Path) {
    if std::fs::create_dir_all(dir).is_err() {
        return; // read-only folder: the registry just lists fewer synths
    }
    let api = dir.join("synth_api.rs");
    // The ABI contract is rewritten whenever its CONTENT differs from the
    // embedded copy; scripts then recompile on the next rescan because the
    // artifact name folds the script's content hash (W14 `stamped_artifact`).
    let want_api = API_SRC.to_string();
    let stale_api = std::fs::read_to_string(&api)
        .map(|s| s != want_api)
        .unwrap_or(true);
    if stale_api {
        let _ = std::fs::write(&api, &want_api);
    }
    for (name, src) in BUNDLED {
        let p = dir.join(name);
        match std::fs::read_to_string(&p) {
            Ok(cur) => {
                if cur == *src {
                    continue;
                }
                // Only auto-update copies still carrying OUR version stamp —
                // a hand-edited piano.rs is the user's file. The stamp lives
                // on line 2 (line 1 is the `==== slooper ==` banner), so
                // scan the header block, not just the first line.
                // The v0.12 gate dropped its second condition — "the bundled
                // copy carries the exact current BUNDLED_VERSION string":
                // per-file stamps drift from that folder-wide constant, and
                // every drift silently froze the file on every existing
                // install (the sampler live-resync fix shipped at stamp 4 vs
                // global 6 and never reached a single machine — the v0.12
                // "sampler requires a restart" report). Bundled text is ours
                // by construction: stamped file + content difference updates.
                let stamped = cur
                    .lines()
                    .take(4)
                    .any(|l| l.contains("slooper-synth-version:"))
                    && src.contains("slooper-synth-version:");
                // The notices are ours and carry no stamp: keep them matching
                // the scripts beside them, or an updated install credits
                // material that is gone and lacks a required notice (v1880).
                if *name == "THIRD-PARTY-NOTICES.md" {
                    let _ = std::fs::write(&p, src);
                    continue;
                }
                if stamped && cur != *src {
                    let bak = dir.join(format!("{name}.bak"));
                    let _ = std::fs::write(&bak, cur);
                    let _ = std::fs::write(&p, src);
                }
            }
            Err(_) => {
                let _ = std::fs::write(&p, src);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Host services (rack audio for samplers)
// ---------------------------------------------------------------------------

/// Rack table exposed to samplers; refreshed by the engine on set_project.
static HOST_TABLE: RwLock<Option<(Arc<Vec<crate::assets::AssetData>>, u32)>> = RwLock::new(None);

// Keeps the Arc alive so the pointer returned to a plugin stays valid at
// least until the next load_asset on the same (audio) thread.
thread_local! {
    static HOST_KEEP: std::cell::RefCell<Option<Arc<Vec<crate::assets::AssetData>>>> =
        const { std::cell::RefCell::new(None) };
    static OFFLINE_RACK: std::cell::RefCell<Option<OfflineRack>> = const { std::cell::RefCell::new(None) };
    // The instance the host is currently INSIDE (set by the entry guards on
    // Instance). host_load_map reads it: the map is per track, and this is
    // the only way a bare fn-pointer host call can find "its" instance.
    static CUR_INST: std::cell::Cell<*const Instance> = const { std::cell::Cell::new(std::ptr::null()) };
}

/// RAII: marks `inst` as the host-caller for as long as the guard lives
/// (nesting-safe: the previous value is restored on drop).
struct InstGuard(Option<*const Instance>);
impl InstGuard {
    fn enter(inst: &Instance) -> Self {
        let prev = CUR_INST.with(|c| c.replace(inst));
        InstGuard(if prev.is_null() { None } else { Some(prev) })
    }
}
impl Drop for InstGuard {
    fn drop(&mut self) {
        CUR_INST.with(|c| c.set(self.0.unwrap_or(std::ptr::null())));
    }
}

/// Sample settings indexed in lockstep with the rack PCM.
#[derive(Clone)]
pub(crate) struct SamplerAssetEdits {
    pub loops: Arc<Vec<HostLoop>>,
    pub trims: Arc<Vec<HostTrim>>,
    pub envs: Arc<Vec<HostEnv>>,
}

struct OfflineRack {
    assets: Arc<Vec<crate::assets::AssetData>>,
    rate: u32,
    edits: SamplerAssetEdits,
}

/// Private script instances run synchronously on the export worker. Their
/// host callbacks must read that job's rack, not the manager's live table.
pub(crate) fn with_offline_rack<R>(
    assets: Arc<Vec<crate::assets::AssetData>>,
    rate: u32,
    edits: SamplerAssetEdits,
    render: impl FnOnce() -> R,
) -> R {
    struct Restore(Option<OfflineRack>);
    impl Drop for Restore {
        fn drop(&mut self) {
            OFFLINE_RACK.with(|rack| rack.replace(self.0.take()));
        }
    }
    let _restore = Restore(OFFLINE_RACK.with(|rack| rack.replace(Some(OfflineRack { assets, rate, edits }))));
    render()
}

fn with_asset_table<R>(f: impl FnOnce(&Arc<Vec<crate::assets::AssetData>>, u32) -> R) -> Option<R> {
    OFFLINE_RACK.with(|rack| {
        if let Some(rack) = rack.borrow().as_ref() {
            return Some(f(&rack.assets, rack.rate));
        }
        let live = HOST_TABLE.read().ok()?;
        live.as_ref().map(|(assets, rate)| f(assets, *rate))
    })
}

fn host_edit<T: Copy>(
    id: u32,
    offline: impl FnOnce(&SamplerAssetEdits) -> &[T],
    live: &RwLock<Option<Arc<Vec<T>>>>,
) -> Option<T> {
    OFFLINE_RACK.with(|rack| {
        if let Some(rack) = rack.borrow().as_ref() {
            return offline(&rack.edits).get(id as usize).copied();
        }
        let table = live.read().ok()?;
        table.as_ref()?.get(id as usize).copied()
    })
}

fn host_asset_len(id: u32) -> usize {
    with_asset_table(|assets, _| assets.get(id as usize).map_or(0, |d| d.len())).unwrap_or(0)
}

/// The published asset table's sample rate in Hz (>= 1), 48 kHz before the
/// first publish. v454: the single home of the lookup `host_load_loop` and
/// [`trim_window`] each carried as a private copy.
fn host_rate() -> f64 {
    with_asset_table(|_, rate| rate).unwrap_or(48_000).max(1) as f64
}

pub fn set_host_assets(assets: Arc<Vec<crate::assets::AssetData>>, rate: u32) {
    // The OUTGOING table may hold the last reference to large sample
    // buffers; freeing them while the write guard is held blocks the
    // audio thread's `host_load_asset` read (measured 18 ms vs 0.18 ms
    // for a 256 MiB table), so take it out and drop after the guard.
    let kept: std::collections::HashSet<_> = assets.iter().map(|d| d.as_ptr()).collect();
    let old = HOST_TABLE.write().ok().and_then(|mut t| t.replace((assets, rate)));
    if let (Some((table, _)), Ok(mut gone)) = (&old, RETIRED.lock()) {
        for d in table.iter().filter(|d| !kept.contains(&d.as_ptr())) {
            // One entry per buffer, or its count could never drop to one.
            if !gone.iter().any(|g| Arc::ptr_eq(g, d)) {
                gone.push(d.clone());
            }
        }
    }
    drop(old);
    free_retired();
}

/// v2310: samples that left the rack. The audio thread can still have them
/// (a synth's hold, [`HOST_KEEP`]), and whoever lets go last pays for the
/// free: milliseconds for a long sample. Keeping one reference here makes
/// that [`free_retired`], never the audio thread, which takes no lock.
static RETIRED: Mutex<Vec<crate::assets::AssetData>> = Mutex::new(Vec::new());

/// Free the retired samples nobody else has any more. Not for the audio
/// thread. Runs on every rack publish and on the audio manager's idle tick.
pub fn free_retired() {
    if let Ok(mut gone) = RETIRED.lock() {
        gone.retain(|d| Arc::strong_count(d) > 1);
    }
}

/// v187 (card t_d1583352, SAMP-LP-1): per-asset loop region as stored in
/// `SampleEdit` (ms units, `end_ms == 0.0` = "to buffer end"). Published
/// index-parallel to the asset table — asset ids ARE table indices — by
/// `ui::push_project` on every project push (the v63 snapshot rule).
#[derive(Clone, Copy, Default)]
pub struct HostLoop {
    pub on: bool,
    pub start_ms: f32,
    pub end_ms: f32,
    /// v195 (SAMP-LP-3): seam-crossfade curve id for this asset
    /// (`SampleEdit::loop_xf_curve`, docs/SAMPLER-XFADE.md § 7). Only
    /// meaningful while `on` — a Default entry (no edit) reads 0 = linear
    /// but never reaches a voice, because the region itself is OFF.
    pub xf_curve: u8,
}

/// Smallest loop region the host will hand out (frames). Below this a
/// region is a click-machine (or degenerate at high pitch rates); the
/// clamp widens instead of dropping the loop. LP-3 sizes its seam
/// crossfade from the region span, so this is also the floor below which
/// that crossfade must no-op (the seam's own floors live at the single
/// home `SEAM_XF_*` in `synths/sampler.rs`, which is stricter: it
/// requires span >= 2x this floor before blending).
pub const MIN_LOOP_FRAMES: f64 = 32.0;

static HOST_LOOPS: RwLock<Option<Arc<Vec<HostLoop>>>> = RwLock::new(None);

pub fn set_host_loops(loops: Arc<Vec<HostLoop>>) {
    if let Ok(mut t) = HOST_LOOPS.write() {
        *t = Some(loops);
    }
}

/// v190 (card t_22ddd221): per-asset attack/tail trim (SAMP-LP-2),
/// published by the UI in the same push as [`HostLoop`]. Milliseconds at
/// the table rate; ALL interpretation and clamping lives in
/// [`trim_window`] (single authority, unit-tested).
#[derive(Clone, Copy, Default)]
pub struct HostTrim {
    pub attack_ms: f32,
    pub tail_ms: f32,
}

static HOST_TRIMS: RwLock<Option<Arc<Vec<HostTrim>>>> = RwLock::new(None);

pub fn set_host_trims(trims: Arc<Vec<HostTrim>>) {
    if let Ok(mut t) = HOST_TRIMS.write() {
        *t = Some(trims);
    }
}

/// v442 (card t_64880107): per-asset amplitude envelope (sampler
/// declick series), published by the UI in the same push as
/// [`HostLoop`]/[`HostTrim`] (same id-indexing rule). `None` = UNSET/auto.
/// ALL interpretation and clamping lives in [`env_params`] (single
/// authority, unit-tested); this carries the raw `SampleEdit::env_*`.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct HostEnv {
    pub attack_ms: Option<f32>,
    pub decay_ms: Option<f32>,
    pub sustain: Option<f32>,
    pub release_ms: Option<f32>,
    pub curve: Option<u8>,
}

/// Largest env time the host hands out (ms) — a 5 s ramp is already far
/// past any declick; the cap keeps a typo from muting a voice forever.
pub const ENV_MAX_MS: f32 = 5000.0;

static HOST_ENVS: RwLock<Option<Arc<Vec<HostEnv>>>> = RwLock::new(None);

pub fn set_host_envs(envs: Arc<Vec<HostEnv>>) {
    if let Ok(mut t) = HOST_ENVS.write() {
        *t = Some(envs);
    }
}

/// The clamped envelope record of asset `id`; `None` when the table has
/// no entry or EVERY field is unset (all-auto = the script's own
/// defaults). Clamp law: a non-finite value is UNSET (never NaN into a
/// voice), a negative time folds to 0, times cap at [`ENV_MAX_MS`],
/// sustain clamps into 0..=1, an unknown curve id folds to linear (0).
pub fn env_params(id: u32) -> Option<SynthEnvV1> {
    let h = host_edit(id, |edits| &edits.envs, &HOST_ENVS)?;
    let time = |v: Option<f32>| v.filter(|x| x.is_finite()).map(|x| x.clamp(0.0, ENV_MAX_MS));
    let mut o = SynthEnvV1::default();
    if let Some(v) = time(h.attack_ms) {
        o.mask |= 1;
        o.attack_ms = v;
    }
    if let Some(v) = time(h.decay_ms) {
        o.mask |= 2;
        o.decay_ms = v;
    }
    if let Some(v) = h.sustain.filter(|x| x.is_finite()) {
        o.mask |= 4;
        o.sustain = v.clamp(0.0, 1.0);
    }
    if let Some(v) = time(h.release_ms) {
        o.mask |= 8;
        o.release_ms = v;
    }
    if let Some(c) = h.curve {
        o.mask |= 16;
        o.curve = crate::xfcurve::XfCurve::from_id(c).id() as u32;
    }
    if o.mask == 0 {
        None
    } else {
        Some(o)
    }
}

/// Script-facing query ([`SynthHostV1::load_env`]): 1 + the clamped
/// record, 0 = every field unset/unknown (`*out` untouched).
extern "C" fn host_load_env(id: u32, out: *mut SynthEnvV1) -> u8 {
    if out.is_null() {
        return 0;
    }
    match env_params(id) {
        Some(e) => {
            unsafe { *out = e };
            1
        }
        None => 0,
    }
}

/// Fill `start`/`end` with the loop region of asset `id` in FRAMES into
/// the exact buffer `load_asset` serves, end EXCLUSIVE; 1 = loop, 0 =
/// off/unknown/unloopable. All clamping lives here (single authority,
/// unit-tested): ms→frames at the table rate, region folded into
/// `[0, len-1]` (the voice interpolates `i` and `i+1`), backwards or
/// degenerate spans widened forward to `MIN_LOOP_FRAMES` (anchored so it
/// never spills past the buffer), buffers shorter than the floor stay
/// off. Scripts may call this from any callback, like `load_map`.
extern "C" fn host_load_loop(id: u32, start: *mut f64, end: *mut f64) -> u8 {
    if start.is_null() || end.is_null() {
        return 0;
    }
    let len = host_asset_len(id);
    if (len as f64) < MIN_LOOP_FRAMES + 1.0 {
        return 0;
    }
    let rate = host_rate();
    let Some(h) = host_edit(id, |edits| &edits.loops, &HOST_LOOPS).filter(|h| h.on) else {
        return 0;
    };
    let fpm = rate / 1000.0; // frames per millisecond
    let n1 = len as f64 - 1.0; // inclusive last addressable start frame
    let raw_e = if h.end_ms > 0.0 { h.end_ms as f64 * fpm } else { n1 };
    let mut e = if raw_e.is_finite() { raw_e } else { n1 }.clamp(0.0, n1);
    let mut s = if h.start_ms.is_finite() { (h.start_ms as f64 * fpm).max(0.0) } else { 0.0 };
    // v190 (card t_22ddd221): the trim window is the harder boundary —
    // the loop can neither start before the attack offset nor reach into
    // the cut tail. No trim answers (0.0, n1), so the default path stays
    // byte-identical to the pre-v190 clamp.
    let (ta, te) = trim_window(id, len).unwrap_or((0.0, n1));
    e = e.min(te);
    if s > e {
        s = e; // a backwards span is not a loop — fold start into end...
    }
    if s < ta {
        s = ta;
    }
    if e - s < MIN_LOOP_FRAMES {
        // ...then widen forward, pulling back at the tail so the floor
        // holds without ever leaving the window [ta, te] (te - ta >=
        // MIN by trim_window, so the widen always lands legally).
        e = (s + MIN_LOOP_FRAMES).min(te);
        s = (e - MIN_LOOP_FRAMES).max(ta);
    }
    unsafe {
        *start = s;
        *end = e;
    }
    1
}

/// v195 (card t_0743a172, SAMP-LP-3): the seam-crossfade curve id the
/// host recorded for asset `id` (`SampleEdit::loop_xf_curve`,
/// docs/SAMPLER-XFADE.md § 7). Returns the u8 id widened to u32 (id
/// space = the § 3 table: 0 linear, 1 sine, 2 cosine, 3 exp in,
/// 4 exp out, 255 custom; unknown ids pass through — the script
/// evaluates them as linear, the § 4 degradation law), or 0 when
/// looping is off, the id is unknown, or the table is missing — the
/// value is only meaningful when `load_loop` answers 1 for the same
/// id, and 0 = linear is the safest answer anyway. The host does NOT
/// resolve `loop_xf_name`: a 255 seam evaluates the TRACK's selected
/// custom table (the v193 `load_xf` feed, pin
/// `v449_seam_255_evaluates_the_track_custom_table`); per-seam NAMED
/// selection is unimplemented, and an empty table degrades to linear —
/// the § 4 dangling law, never a panic, never silence. Append-only
/// vtable field: old scripts never touch it
/// (`synth_api.rs` APPEND-ONLY law).
extern "C" fn host_load_loop_xf(id: u32) -> u32 {
    match host_edit(id, |edits| &edits.loops, &HOST_LOOPS) {
        Some(h) if h.on => h.xf_curve as u32,
        _ => 0,
    }
}

extern "C" fn host_load_asset(id: u32, out: *mut SynthAssetV1) -> u8 {
    with_asset_table(|table, rate| {
        let Some(data) = table.get(id as usize).filter(|d| !d.is_empty()) else {
            return 0;
        };
        HOST_KEEP.with(|k| *k.borrow_mut() = Some(table.clone()));
        unsafe {
            (*out).data = Arc::as_ptr(data).cast(); // `held_ptr` turns it back
            (*out).len = data.len() as u32;
            (*out).sample_rate = rate;
        }
        1
    }).unwrap_or(0)
}

/// The rack buffer a script's asset description points at.
///
/// # Safety
/// `asset` must be null or describe a buffer [`host_load_asset`] served that
/// is still alive.
unsafe fn held_ptr(asset: *const SynthAssetV1) -> Option<*const [f32]> {
    let a = asset.as_ref().filter(|a| !a.data.is_null())?;
    Some(std::ptr::slice_from_raw_parts(a.data, a.len as usize))
}

/// [`SynthHostV1::hold_asset`]: one more reference, nothing else.
extern "C" fn host_hold_asset(asset: *const SynthAssetV1) {
    unsafe {
        if let Some(p) = held_ptr(asset) {
            Arc::increment_strong_count(p);
        }
    }
}

/// [`SynthHostV1::release_asset`]: never the last reference to a sample from
/// the live rack, see [`RETIRED`].
extern "C" fn host_release_asset(asset: *const SynthAssetV1) {
    unsafe {
        if let Some(p) = held_ptr(asset) {
            Arc::decrement_strong_count(p);
        }
    }
}

/// v164 (card t_0c73850c): host trampoline for the live N-EDO tuning —
/// lock-free read of the process-wide atomic (see [`crate::tune`]).
extern "C" fn host_tune_key(note: u8) -> f64 {
    crate::tune::tune_key(note)
}

/// v1055 (card t_fbce4948): host trampoline for the live A4 reference —
/// lock-free read of the process-wide atomic (see [`crate::tune`]).
extern "C" fn host_a4_hz() -> f64 {
    crate::tune::get_ref()
}

/// v190 (card t_22ddd221): the EFFECTIVE attack/tail trim window of
/// asset `id` in FRAMES into the `load_asset` buffer — start inclusive,
/// end exclusive, the same boundary convention as [`host_load_loop`].
/// Single clamp authority (unit-tested): ms→frames at the table rate,
/// the tail never cuts below `MIN_LOOP_FRAMES` playable frames, the
/// attack never eats the remaining window, negatives and non-finite
/// inputs fold to 0, and a window that folds back to the full buffer is
/// reported untouched (`None`) so every default path stays byte-exact.
/// Callers substitute `(0.0, len - 1.0)` — `host_load_loop` does exactly
/// that to fold the loop region into the window.
pub fn trim_window(id: u32, len: usize) -> Option<(f64, f64)> {
    let h = host_edit(id, |edits| &edits.trims, &HOST_TRIMS)
        .filter(|h| h.attack_ms != 0.0 || h.tail_ms != 0.0)?;
    h.window(len, host_rate())
}

impl HostTrim {
    fn window(self, len: usize, rate: f64) -> Option<(f64, f64)> {
        let n1 = len as f64 - 1.0; // same exclusive cap as the loop end
        if n1 < MIN_LOOP_FRAMES {
            return None; // cannot hold the floor window at all
        }
        let fpm = rate / 1000.0;
        let tail = if self.tail_ms.is_finite() {
            (self.tail_ms as f64 * fpm).clamp(0.0, n1 - MIN_LOOP_FRAMES)
        } else {
            0.0
        };
        let e = n1 - tail;
        let atk = if self.attack_ms.is_finite() { (self.attack_ms as f64 * fpm).max(0.0) } else { 0.0 };
        let s = atk.min(e - MIN_LOOP_FRAMES);
        if s == 0.0 && e == n1 {
            return None; // the trims folded away: the asset plays untouched
        }
        Some((s, e))
    }

    /// Effective (attack skip, tail cut) in ms for the rendered buffer.
    /// Use the same clamp as the host without waiting for SetProject to
    /// publish the new buffer on the engine side.
    pub(crate) fn effective_ms(self, len: usize, rate: f64) -> (f64, f64) {
        let Some((start, end)) = self.window(len, rate) else { return (0.0, 0.0) };
        let fpm = rate / 1000.0;
        (start / fpm, (len as f64 - 1.0 - end) / fpm)
    }
}

/// Script-facing query ([`SynthHostV1::load_trim`]): 1 with the clamped
/// window frames (`start` inclusive, `end` EXCLUSIVE), 0 = play through.
/// Every clamp lives in [`trim_window`]; the script side is a branch skip.
extern "C" fn host_load_trim(id: u32, start: *mut f64, end: *mut f64) -> u8 {
    if start.is_null() || end.is_null() {
        return 0;
    }
    let len = host_asset_len(id);
    if len == 0 {
        return 0;
    }
    match trim_window(id, len) {
        Some((s, e)) => {
            unsafe {
                *start = s;
                *end = e;
            }
            1
        }
        None => 0,
    }
}

/// The host vtable handed to every synth `create`.
pub static HOST: SynthHostV1 = SynthHostV1 {
    abi: SLOOPER_SYNTH_ABI,
    load_asset: host_load_asset,
    load_map: host_load_map,
    tune_key: host_tune_key,
    load_loop: host_load_loop,
    load_trim: host_load_trim,
    load_xf: host_load_xf,
    load_loop_xf: host_load_loop_xf,
    load_env: host_load_env,
    a4_hz: host_a4_hz,
    hold_asset: host_hold_asset,
    release_asset: host_release_asset,
};

/// v51: hard cap of one track's multi-sample key map (the GUI enforces it
/// too; the bundled sampler keeps a stack array of this size).
pub const MAX_MAP_SLOTS: usize = 64;
/// `mode` bit 31 of the host `load_map` reply: this track HAS a key map
/// (empty map + this bit = silence, without it = legacy params).
pub const MAP_EXISTS: u32 = 0x8000_0000;

/// Copy the calling instance's key map out to a script (see the ABI doc).
/// Slots are packed `(asset_id << 16) | (velocity << 8) | root_note`,
/// slot 0..n dense (v52 R2: the velocity byte enables per-slot VELOCITY
/// LAYERS on a shared root; 127 answers every velocity).
extern "C" fn host_load_map(slots: *mut u64, max: u32, mode: *mut u32) -> u32 {
    let inst = CUR_INST.with(|c| c.get());
    if inst.is_null() {
        if !mode.is_null() {
            unsafe { *mode = 0 };
        }
        return 0;
    }
    unsafe { (*inst).load_map_into(slots, max, mode) }
}

/// v193 (SAMP-XF-3): copy the calling instance's NORMALIZED custom
/// crossfade node table out to a script (see the `load_xf` ABI doc).
/// Same CUR_INST lookup as `host_load_map`; empty table = 0 = no custom
/// curve (the script then evaluates its built-in table, § 4).
extern "C" fn host_load_xf(nodes: *mut XfNodeV1, max: u32) -> u32 {
    if nodes.is_null() {
        return 0;
    }
    let inst = CUR_INST.with(|c| c.get());
    if inst.is_null() {
        return 0;
    }
    unsafe { (*inst).load_xf_into(nodes, max) }
}

// ---------------------------------------------------------------------------
// Descriptors & instances
// ---------------------------------------------------------------------------

/// The named settings of a param that is a choice, not an amount.
#[derive(Clone, Debug)]
pub struct SynthChoices {
    pub names: Vec<String>,
    /// The param value each name sets.
    pub values: Vec<f32>,
    /// The script's own rule; the library stays loaded (see [`LibHandle`]).
    index_of: Option<extern "C" fn(f32) -> u32>,
}

impl SynthChoices {
    /// The choice that plays at param value `v`.
    pub fn index(&self, v: f32) -> usize {
        let last = self.values.len() - 1;
        if let Some(f) = self.index_of {
            return (f(v) as usize).min(last);
        }
        let far = |i: &usize| (self.values[*i] - v).abs();
        (0..=last).min_by(|a, b| far(a).total_cmp(&far(b))).unwrap_or(0)
    }
}

#[derive(Clone, Debug)]
pub struct SynthParamDesc {
    pub label: String,
    pub min: f32,
    pub max: f32,
    pub default: f32,
    /// v2250: set when the range is wider than in older versions.
    pub widened: Option<Widened>,
    /// `None` = a slider.
    pub choices: Option<SynthChoices>,
}

/// v2250: a setting whose range grew. Curves and MIDI binds saved before that
/// (`synth:<k>`) hold 0..=1 of the OLD range and must keep playing it, so new
/// ones use their own target, `synth:<k>:full`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Widened {
    pub old: (f32, f32),
    /// `Some(smallest step above 0)`: the slider and the `:full` domain are
    /// logarithmic, so small values stay easy to set.
    pub log: Option<f32>,
}

/// Label, range now, and what changed, for `granular.rs`. An edited copy that
/// declares other ranges is left alone.
const GRANULAR_WIDENED: [(&str, (f32, f32), Widened); 6] = [
    ("grain ms", (1.0, 2000.0), Widened { old: (2.0, 200.0), log: Some(1.0) }),
    ("density Hz", (0.1, 500.0), Widened { old: (1.0, 120.0), log: Some(0.1) }),
    ("spray ms", (0.0, 2000.0), Widened { old: (0.0, 100.0), log: Some(0.1) }),
    ("pitch st", (-48.0, 48.0), Widened { old: (-24.0, 24.0), log: None }),
    ("scatter st", (0.0, 48.0), Widened { old: (0.0, 12.0), log: None }),
    ("scan speed", (-4.0, 4.0), Widened { old: (0.0, 2.0), log: None }),
];

fn widened(synth: &str, label: &str, min: f32, max: f32) -> Option<Widened> {
    let found = GRANULAR_WIDENED.iter().find(|(l, now, _)| *l == label && *now == (min, max))?;
    (synth == "granular").then_some(found.2)
}

impl SynthParamDesc {
    /// v2250: the id new curves and binds of parameter `k` use.
    pub fn target(&self, k: usize) -> String {
        format!("synth:{k}{}", if self.widened.is_some() { ":full" } else { "" })
    }

    /// Position 0..=1 of a native value in the domain of
    /// [`SynthParamDesc::target`] (v507; the slider position for a widened
    /// setting). Inverse of [`Instance::set_param_full`].
    pub fn norm(&self, v: f32) -> f32 {
        full_norm(self.min, self.max, self.widened, v)
    }
}

fn full_denorm(min: f32, max: f32, widened: Option<Widened>, n: f32) -> f32 {
    match widened.and_then(|w| w.log) {
        Some(low) if n.is_finite() && n > 0.0 => (low * (max / low).powf(n.min(1.0))).clamp(min, max),
        _ => denorm_range(min, max, n),
    }
}

fn full_norm(min: f32, max: f32, widened: Option<Widened>, v: f32) -> f32 {
    match widened.and_then(|w| w.log) {
        Some(low) if v.is_finite() => ((v.max(low) / low).ln() / (max / low).ln()).clamp(0.0, 1.0),
        _ => norm_range(min, max, v),
    }
}

fn denorm_range(min: f32, max: f32, n: f32) -> f32 {
    if !n.is_finite() || max.partial_cmp(&min) != Some(std::cmp::Ordering::Greater) {
        return min;
    }
    min + (max - min) * n.clamp(0.0, 1.0)
}

fn norm_range(min: f32, max: f32, v: f32) -> f32 {
    if !v.is_finite() || max.partial_cmp(&min) != Some(std::cmp::Ordering::Greater) {
        return 0.0;
    }
    ((v - min) / (max - min)).clamp(0.0, 1.0)
}

#[derive(Clone, Debug)]
pub struct SynthDesc {
    pub name: String,
    pub author: Option<String>,
    pub description: Option<String>,
    pub params: Vec<SynthParamDesc>,
}

impl SynthDesc {
    /// The first setting is a rack sample picked by table index (sampler,
    /// granular).
    pub fn plays_sample(&self) -> bool {
        self.params.first().is_some_and(|p| p.label == "asset")
    }

    /// v1990: a sampler, whose sound is the track's key map. "asset" and
    /// "root note" seed the map's first slot; a script with only "asset"
    /// (granular) never reads a map.
    pub fn has_key_map(&self) -> bool {
        self.plays_sample() && self.params.get(1).is_some_and(|p| p.label == "root note")
    }
}

#[derive(Clone, Copy)]
struct SynthFns {
    create: extern "C" fn(sample_rate: f64, host: *const SynthHostV1) -> *mut core::ffi::c_void,
    destroy: extern "C" fn(s: *mut core::ffi::c_void),
    note_on: extern "C" fn(s: *mut core::ffi::c_void, ch: u8, note: u8, vel: u8),
    note_off: extern "C" fn(s: *mut core::ffi::c_void, ch: u8, note: u8),
    all_off: extern "C" fn(s: *mut core::ffi::c_void),
    cc: extern "C" fn(s: *mut core::ffi::c_void, ch: u8, num: u8, val: u8),
    press: extern "C" fn(s: *mut core::ffi::c_void, ch: u8, val: u8),
    process: extern "C" fn(s: *mut core::ffi::c_void, out: *mut f32, n: usize, params: *const f32),
    /// v100 (card t_52aa65b1): pitch-bend callback if the script declares
    /// a SynthInfoV2 table (`slooper_synth_info_v2`). None = ABI v1 script:
    /// `Instance::bend` is a no-op, exactly the pre-v100 drop.
    bend: Option<extern "C" fn(s: *mut core::ffi::c_void, ch: u8, st: f32)>,
    /// v106 (card t_a4df161f): per-note aftertouch callback if the script
    /// declares a SynthInfoV3 table (`slooper_synth_info_v3`). None = ABI
    /// v1/v2 script: `Instance::poly_at` is a no-op, exactly the pre-v106
    /// documented drop.
    poly_at: Option<extern "C" fn(s: *mut core::ffi::c_void, ch: u8, note: u8, val: u8)>,
}

/// Library handle that is NEVER dlclosed — see the identical comment in
/// [`crate::fx`]: closing a Rust-runtime plugin while host teardown
/// destructors still run aborts the process.
struct LibHandle(std::mem::ManuallyDrop<libloading::Library>);
unsafe impl Send for LibHandle {}
unsafe impl Sync for LibHandle {}
impl std::ops::Deref for LibHandle {
    type Target = libloading::Library;
    fn deref(&self) -> &libloading::Library {
        &self.0
    }
}

/// One live synth instance. Param sliders are atomics (the GUI rides them);
/// note traffic is only ever driven by the audio thread.
pub struct Instance {
    fns: SynthFns,
    state: *mut core::ffi::c_void,
    sample_rate: f64,
    n_params: usize,
    /// v507: declared `(min, max)` per param, so the RT automation route
    /// (which has no `SynthDesc`) can map the normalized 0..=1 curve domain
    /// onto native units (`set_param_norm`). Immutable after `new`.
    ranges: Box<[(f32, f32)]>,
    /// v2250: what changed for the settings whose range grew.
    widened: Box<[Option<Widened>]>,
    params: Box<[AtomicU32; MAX_PARAMS]>,
    /// v2480: the values the user set. A playing curve writes only `params`;
    /// exports read these.
    set: Box<[AtomicU32; MAX_PARAMS]>,
    param_gen: AtomicU64,
    /// v51: multi-sample key map (the bundled sampler's piano-roll state).
    /// `map[0..map_n]` holds packed `(asset_id << 16) | (velocity << 8) |
    /// root_note` (v52 R2: the velocity byte carries per-slot velocity
    /// layers); the GUI
    /// writes slots BEFORE bumping the count so a reader that sees the new
    /// count also sees the data. `map_mode` carries the mode in the low
    /// bits plus bit-31 "a map EXISTS" (mode 0 = hard cutoff, 1 =
    /// crossfade; exists+n==0 = deliberately silent, vs "no map" = the
    /// legacy single-asset params). v188 (SAMP-XF-1): bits 8..15 carry
    /// the crossfade CURVE id (`crate::xfcurve`); bits 16..30 stay 0.
    map: [AtomicU64; MAX_MAP_SLOTS],
    map_n: AtomicU32,
    map_mode: AtomicU32,
    /// v193 (SAMP-XF-3): the selected custom crossfade curve's node
    /// table, NORMALIZED at publish time (docs/SAMPLER-XFADE.md § 5).
    /// Empty = no custom table. Written by the GUI thread
    /// (`set_map_nodes`), read by the audio thread through
    /// `host_load_xf` — the same RwLock-read-on-RT pattern as
    /// HOST_TABLE/HOST_LOOPS (writers run on the UI/manager thread once
    /// per edit, and this payload is <= 64 small nodes, so the write
    /// guard is held for nanoseconds; the LARGE payload, the asset
    /// table, swaps old-out-under-guard-free-after: `set_host_assets`).
    map_xf: RwLock<Arc<[crate::xfcurve::XfNode]>>,
    _lib: Arc<LibHandle>,
}
unsafe impl Send for Instance {}
unsafe impl Sync for Instance {}

impl Instance {
    fn new(
        fns: SynthFns,
        lib: Arc<LibHandle>,
        desc: &SynthDesc,
        sample_rate: f64,
        values: &[f32],
    ) -> Option<Arc<Self>> {
        let state = (fns.create)(sample_rate, &HOST);
        if state.is_null() {
            return None;
        }
        let cells = || {
            Box::new(core::array::from_fn(|k| {
                let d = desc.params.get(k).map(|p| p.default).unwrap_or(0.0);
                AtomicU32::new(values.get(k).copied().unwrap_or(d).to_bits())
            }))
        };
        let inst = Arc::new(Instance {
            fns,
            state,
            sample_rate,
            n_params: desc.params.len().min(MAX_PARAMS),
            ranges: desc.params.iter().take(MAX_PARAMS).map(|p| (p.min, p.max)).collect(),
            widened: desc.params.iter().take(MAX_PARAMS).map(|p| p.widened).collect(),
            params: cells(),
            set: cells(),
            param_gen: AtomicU64::new(1),
            map: core::array::from_fn(|_| AtomicU64::new(u64::MAX)),
            map_n: AtomicU32::new(0),
            map_mode: AtomicU32::new(0),
            map_xf: RwLock::new(Arc::new([])),
            _lib: lib,
        });
        Some(inst)
    }

    /// A brand-new instance of the SAME script with the SAME slider values
    /// — offline bounces use one per clip so live state never leaks into a
    /// render (mirrors `fx::Instance::spawn_fresh`).
    pub fn spawn_fresh(&self) -> Option<Arc<Self>> {
        self.spawn_with(self.values())
    }

    /// v2480: [`Self::spawn_fresh`] for an export: the values the user set,
    /// not what a playing curve made of them.
    pub(crate) fn spawn_as_set(&self) -> Option<Arc<Self>> {
        self.spawn_with(self.set[..self.n_params].iter().map(|p| f32::from_bits(p.load(Ordering::Relaxed))).collect())
    }

    fn spawn_with(&self, vals: Vec<f32>) -> Option<Arc<Self>> {
        let desc = SynthDesc {
            name: String::new(),
            author: None,
            description: None,
            // v507: keep the DECLARED range (the fresh copy must still map
            // normalized automation onto native units); the value itself
            // rides `values` below.
            params: vals
                .iter()
                .enumerate()
                .map(|(k, v)| SynthParamDesc {
                    label: String::new(),
                    min: self.ranges.get(k).map_or(*v, |r| r.0),
                    max: self.ranges.get(k).map_or(*v, |r| r.1),
                    default: *v,
                    widened: self.widened.get(k).copied().flatten(),
                    choices: None,
                })
                .collect(),
        };
        let fresh = Self::new(self.fns, self._lib.clone(), &desc, self.sample_rate, &vals)?;
        // v51: audition/preview respawns ride this path — the key map must
        // ride with them or the sampled map preview would play only params.
        let n = (self.map_n.load(Ordering::Acquire) as usize).min(MAX_MAP_SLOTS);
        let slots: Vec<(u32, u8, u8)> = (0..n)
            .map(|i| {
                let p = self.map[i].load(Ordering::Acquire);
                ((p >> 16) as u32, (p & 0xFF) as u8, ((p >> 8) & 0xFF) as u8)
            })
            .collect();
        fresh.set_map_raw(&slots, self.map_mode.load(Ordering::Relaxed));
        // v193: the custom crossfade table rides the respawn too — an
        // audition/preview bounce must play the SAME curve as the track.
        let xf = self.map_xf.read().map(|t| t.clone()).unwrap_or_else(|_| Arc::new([]));
        if let Ok(mut t) = fresh.map_xf.write() {
            *t = xf;
        }
        Some(fresh)
    }

    pub fn set_param(&self, k: usize, v: f32) {
        if k < self.n_params {
            self.set[k].store(v.to_bits(), Ordering::Relaxed);
            self.drive(k, v);
        }
    }

    /// v2570: rewrite a setting that names something by position, after the
    /// positions moved. The user's value and the playing one both follow.
    pub(crate) fn remap_param(&self, k: usize, to: impl Fn(f32) -> f32) {
        if k < self.n_params {
            for cell in [&self.set[k], &self.params[k]] {
                cell.store(to(f32::from_bits(cell.load(Ordering::Relaxed))).to_bits(), Ordering::Relaxed);
            }
            self.param_gen.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// v2480: a parameter no curve is on (`driven` says no) keeps what the
    /// last one left there as the user's value.
    pub(crate) fn keep_params(&self, driven: impl Fn(usize) -> bool) {
        for k in (0..self.n_params).filter(|&k| !driven(k)) {
            self.set[k].store(self.params[k].load(Ordering::Relaxed), Ordering::Relaxed);
        }
    }

    /// v2480: a curve's write. What the user set stays beside it.
    fn drive(&self, k: usize, v: f32) {
        if k < self.n_params {
            self.params[k].store(v.to_bits(), Ordering::Relaxed);
            self.param_gen.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// v507: write one param from the NORMALIZED 0..=1 automation domain
    /// (curve nodes, value-binds): maps onto the declared native range of
    /// param `k` first. The ONE seam the RT route and the GUI apply share
    /// (script-synth twin of `fx::Instance::set_param_norm`); returns the
    /// native value written (None = param not declared, nothing written).
    /// v2250: a widened setting keeps its OLD range here (`synth:<k>`).
    /// v2480: counts as a curve's write; the GUI confirms with `set_param`.
    pub fn set_param_norm(&self, k: usize, n: f32) -> Option<f32> {
        let &range = self.ranges.get(k)?;
        let (min, max) = self.widened.get(k).copied().flatten().map_or(range, |w| w.old);
        let v = denorm_range(min, max, n);
        self.drive(k, v);
        Some(v)
    }

    /// v2250: the same over the whole declared range (`synth:<k>:full`).
    pub fn set_param_full(&self, k: usize, n: f32) -> Option<f32> {
        let &(min, max) = self.ranges.get(k)?;
        let v = full_denorm(min, max, self.widened.get(k).copied().flatten(), n);
        self.drive(k, v);
        Some(v)
    }

    /// v507: param `k`'s native value as its normalized 0..=1 position
    /// (the read seam for curve / value-menu "current"). None = undeclared.
    pub fn norm_of(&self, k: usize, v: f32) -> Option<f32> {
        self.ranges.get(k).map(|&(min, max)| norm_range(min, max, v))
    }

    /// v51: publish this instance's multi-sample key map. Slots beyond
    /// `slots.len()` are erased. Calling this marks the instance as
    /// HAVING a map (even with zero slots = deliberately silent);
    /// instances that never had one fall back to the legacy single-asset
    /// params. The GUI thread owns the map; the audio thread only ever
    /// reads it (through `host_load_map`).
    /// v188 (SAMP-XF-1): publish map + mode + crossfade curve id (curve 0
    /// = `linear`, the bit-exact default; v454 retired the curve-less
    /// `set_map` wrapper — production only ever called this entry). The
    /// curve id occupies bits 8..15 of the map-mode word
    /// (docs/SAMPLER-XFADE.md § 3: `curve = (bits >> 8) & 0xFF`; ids
    /// 0..=4 + 255, see `crate::xfcurve::XfCurve::from_id`); bits 16..30
    /// stay 0, bit 31 keeps its MAP_EXISTS meaning, low 8 bits stay mode.
    /// Version-free transport: an old script masks `& 0xFF` and never
    /// sees the curve; a new script on an old word reads curve 0 = linear.
    pub fn set_map_curve(&self, slots: &[(u32, u8, u8)], mode: u8, curve: u8) {
        self.set_map_raw(
            slots,
            (mode as u32) | ((curve as u32) << 8) | MAP_EXISTS,
        )
    }

    /// v188: the FULL published map-mode word (mode | curve << 8 |
    /// MAP_EXISTS) — pins only (v454: test-gated, no production reader);
    /// the script receives the same word through `host_load_map`.
    #[cfg(test)]
    pub fn map_bits(&self) -> u32 {
        self.map_mode.load(Ordering::Relaxed)
    }

    /// v193 (SAMP-XF-3): publish the selected custom crossfade curve's
    /// node table (docs/SAMPLER-XFADE.md § 5). The table is `normalize`d
    /// here — THE publish path is the single normalization point, so
    /// every consumer (script through `load_xf`, preview pins through
    /// `map_nodes_snapshot`) sees one sorted endpoint-exact table.
    /// Empty input publishes an empty table (= custom dangles, engine
    /// degrades to linear, § 4). Call right after `set_map_curve`; an
    /// in-place entry EDIT keeps the bits identical, so the script
    /// change-detects the table itself (its poll must run before any
    /// unchanged-map early return).
    pub fn set_map_nodes(&self, nodes: &[crate::xfcurve::XfNode]) {
        let mut norm = nodes.to_vec();
        crate::xfcurve::normalize(&mut norm);
        if let Ok(mut t) = self.map_xf.write() {
            *t = Arc::from(norm);
        }
    }

    /// Readback of the published (normalized) custom-curve table — the pin
    /// suite verifies `set_map_nodes` normalization and the `spawn_fresh`
    /// carry-over through it.
    #[allow(dead_code)] // the v193 normalization pin reads it (v345: was pub)
    fn map_nodes_snapshot(&self) -> Vec<crate::xfcurve::XfNode> {
        self.map_xf.read().map(|t| t.to_vec()).unwrap_or_default()
    }

    /// "No key map" — legacy params rule again (rebinding a fresh synth
    /// without a saved map lands here).
    pub fn clear_map(&self) {
        self.set_map_raw(&[], 0);
    }

    fn set_map_raw(&self, slots: &[(u32, u8, u8)], mode_bits: u32) {
        let n = slots.len().min(MAX_MAP_SLOTS);
        for (i, s) in slots.iter().take(n).enumerate() {
            self.map[i].store(
                ((s.0 as u64) << 16) | ((s.2 as u64) << 8) | s.1 as u64,
                Ordering::Release,
            );
        }
        for slot in self.map.iter().skip(n) {
            slot.store(u64::MAX, Ordering::Relaxed);
        }
        // Count LAST: a script that sees n never reads stale slots.
        self.map_n.store(n as u32, Ordering::Release);
        self.map_mode.store(mode_bits, Ordering::Relaxed);
    }

    /// Readback of the published map — pins only (v454: test-gated; the
    /// map editor reads its own `config::SamplerMapSave`, never this).
    /// `mode` is the low-bits mode; `exists` = a map was published.
    #[cfg(test)]
    pub fn map_snapshot(&self) -> (Vec<(u32, u8, u8)>, u8, bool) {
        let n = (self.map_n.load(Ordering::Acquire) as usize).min(MAX_MAP_SLOTS);
        let bits = self.map_mode.load(Ordering::Relaxed);
        let slots = (0..n)
            .map(|i| {
                let p = self.map[i].load(Ordering::Acquire);
                ((p >> 16) as u32, (p & 0xFF) as u8, ((p >> 8) & 0xFF) as u8)
            })
            .collect();
        (slots, (bits & 0xFF) as u8, bits & MAP_EXISTS != 0)
    }

    /// The `host.load_map` worker: copy the packed slots out for the script.
    unsafe fn load_map_into(&self, slots: *mut u64, max: u32, mode: *mut u32) -> u32 {
        let n = (self.map_n.load(Ordering::Acquire) as usize).min(MAX_MAP_SLOTS);
        let out = n.min(max as usize);
        for (i, slot) in self.map[..out].iter().enumerate() {
            *slots.add(i) = slot.load(Ordering::Acquire);
        }
        if !mode.is_null() {
            *mode = self.map_mode.load(Ordering::Relaxed);
        }
        out as u32
    }

    /// The `host.load_xf` worker (v193): copy the normalized custom-
    /// curve table out, capped at `max`; returns the number WRITTEN
    /// (the table may be longer than `max` — the script's buffer is
    /// defensively larger than the host cap, so this stays theoretical).
    unsafe fn load_xf_into(&self, out: *mut XfNodeV1, max: u32) -> u32 {
        let Ok(t) = self.map_xf.read() else {
            return 0;
        };
        let n = t.len().min(max as usize);
        for (i, x) in t.iter().take(n).enumerate() {
            *out.add(i) = XfNodeV1 { t: x.t, v: x.v, c: x.c };
        }
        n as u32
    }

    pub fn param_gen(&self) -> u64 {
        self.param_gen.load(Ordering::Relaxed)
    }

    pub fn read_params(&self, out: &mut [f32; MAX_PARAMS]) {
        for (o, p) in out.iter_mut().zip(&self.params[..self.n_params]) {
            *o = f32::from_bits(p.load(Ordering::Relaxed));
        }
    }

    pub fn values(&self) -> Vec<f32> {
        let mut p = [0.0f32; MAX_PARAMS];
        self.read_params(&mut p);
        p[..self.n_params].to_vec()
    }

    pub fn note_on(&self, ch: u8, note: u8, vel: u8) {
        #[cfg(test)]
        test_calls::note("on");
        let _g = InstGuard::enter(self);
        (self.fns.note_on)(self.state, ch, note, vel)
    }
    pub fn note_off(&self, ch: u8, note: u8) {
        #[cfg(test)]
        test_calls::note("off");
        let _g = InstGuard::enter(self);
        (self.fns.note_off)(self.state, ch, note)
    }
    pub fn all_off(&self) {
        #[cfg(test)]
        test_calls::note("all");
        let _g = InstGuard::enter(self);
        (self.fns.all_off)(self.state)
    }
    pub fn cc(&self, ch: u8, num: u8, val: u8) {
        let _g = InstGuard::enter(self);
        (self.fns.cc)(self.state, ch, num, val)
    }
    pub fn press(&self, ch: u8, val: u8) {
        let _g = InstGuard::enter(self);
        (self.fns.press)(self.state, ch, val)
    }
    /// v100 (card t_52aa65b1): channel pitch bend in SEMITONES (roll space:
    /// a full 14-bit deflection = ±12 st, `midipat::BEND_FULL_ST`). Routed
    /// live/RT, offline-bounce and both audition paths. ABI v1 scripts have
    /// no callback — the call is a no-op for them (the historic drop).
    pub fn bend(&self, ch: u8, st: f32) {
        if let Some(f) = self.fns.bend {
            let _g = InstGuard::enter(self);
            f(self.state, ch, st)
        }
    }
    /// v106 (card t_a4df161f): PER-NOTE aftertouch (MPE note pressure),
    /// RAW MIDI byte 0..=127 (d2 of the 0xA0 message; d1 = note). Routed
    /// live/RT, offline-bounce and both audition paths, like every other
    /// callback. ABI v1/v2 scripts have no callback — the call is a no-op
    /// for them (the documented pre-v106 drop, decision (a) of v104).
    pub fn poly_at(&self, ch: u8, note: u8, val: u8) {
        if let Some(f) = self.fns.poly_at {
            let _g = InstGuard::enter(self);
            f(self.state, ch, note, val)
        }
    }

    /// Render `out.len()` samples (OUT IS ACCUMULATED INTO — the plugin
    /// adds to whatever is there, matching the ABI). `params` is a snapshot.
    ///
    /// # Safety
    /// Only ever called from one thread at a time for this instance.
    pub unsafe fn process_into(&self, out: &mut [f32], params: &[f32; MAX_PARAMS]) {
        let _g = InstGuard::enter(self);
        (self.fns.process)(self.state, out.as_mut_ptr(), out.len(), params.as_ptr())
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        (self.fns.destroy)(self.state);
    }
}

// ---------------------------------------------------------------------------
// Registry
// ---------------------------------------------------------------------------

pub struct SynthEntry {
    pub stem: String,
    pub desc: Option<SynthDesc>,
    fns: Option<SynthFns>,
    pub error: Option<String>,
    _lib: Option<Arc<LibHandle>>,
}

/// The synths folder plus everything loaded from it.
pub struct Registry {
    dir: PathBuf,
    items: Vec<SynthEntry>,
}
unsafe impl Send for Registry {}
unsafe impl Sync for Registry {}

/// v1450: the script scan, before loading any dynamic libraries.
pub(crate) struct Prepared {
    build: PathBuf,
    planned: Vec<(String, PathBuf, PathBuf)>,
    rejected: Vec<(String, String)>,
    done: HashMap<usize, Result<(), String>>,
}

impl Registry {
    pub fn open(dir: PathBuf) -> Self {
        let scan = Self::prepare(&dir);
        Self::from_prepared(dir, scan)
    }

    pub(crate) fn from_prepared(dir: PathBuf, scan: Prepared) -> Self {
        let mut r = Registry { dir, items: Vec::new() };
        r.install(scan);
        r
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Set the directory label for a layout-only pin without seeding or rescanning.
    #[cfg(test)]
    pub(crate) fn set_dir_for_layout_test(&mut self, dir: PathBuf) {
        self.dir = dir;
    }

    pub fn stems(&self) -> Vec<String> {
        self.items
            .iter()
            .filter(|e| e.fns.is_some())
            .map(|e| e.stem.clone())
            .collect()
    }

    pub fn desc(&self, stem: &str) -> Option<&SynthDesc> {
        self.items
            .iter()
            .find(|e| e.stem == stem && e.fns.is_some())
            .and_then(|e| e.desc.as_ref())
    }

    pub fn errors(&self) -> Vec<(String, String)> {
        self.items
            .iter()
            .filter_map(|e| e.error.as_ref().map(|r| (e.stem.clone(), r.clone())))
            .collect()
    }

    fn find(&self, stem: &str) -> Option<&SynthEntry> {
        self.items
            .iter()
            .find(|e| e.stem == stem && e.fns.is_some())
    }

    /// Create a live instance of `stem` (returns None on unknown/stem/reject).
    pub fn create_instance(
        &self,
        stem: &str,
        sample_rate: f64,
        values: &[f32],
    ) -> Option<Arc<Instance>> {
        let e = self.find(stem)?;
        let fns = e.fns?;
        Instance::new(fns, e._lib.clone()?, e.desc.as_ref()?, sample_rate, values)
    }

    /// Recompile what changed and reload. Never panics on bad scripts —
    /// rejections land in `error` for the GUI.
    pub fn rescan(&mut self) {
        self.install(Self::prepare(&self.dir));
    }

    /// Compile without loading any code; startup can do this behind the intro.
    pub(crate) fn prepare(dir: &Path) -> Prepared {
        seed_folder(dir);
        let build = cache_dir();
        let mut rejected = Vec::new();
        let mut files: Vec<PathBuf> = Vec::new();
        if let Ok(rd) = std::fs::read_dir(dir) {
            for f in rd.flatten().map(|e| e.path()) {
                let is_script = f.extension().and_then(|e| e.to_str()) == Some("rs")
                    && f.file_name().map(|n| n != "synth_api.rs").unwrap_or(false);
                if is_script {
                    files.push(f);
                }
            }
        }
        files.sort();
        // v248 (OPT-R2 #7): plan the stamped artifacts first, compile every
        // MISSING or damaged one on the bounded scriptbuild pool, then load sequentially.
        // Content-stamping (W14) makes the compile jobs independent; the one
        // shared resource (an artifact's `.tmp` sidecar) is guarded per
        // artifact inside compile_synth, so the pool needs no global lock.
        let mut planned: Vec<(String, PathBuf, PathBuf)> = Vec::new(); // (stem, src, artifact)
        for src in files {
            let stem = src
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            match stamped_artifact(&build, &stem, &src) {
                Ok(lib) => planned.push((stem, src, lib)),
                Err(e) => rejected.push((stem, e)),
            }
        }
        let mut jobs: Vec<usize> = Vec::new();
        for (i, (_, _, lib)) in planned.iter().enumerate() {
            if !lib.is_file() || crate::scriptbuild::damaged(lib) {
                jobs.push(i);
            }
        }
        let built = crate::scriptbuild::run_bounded(&jobs, |&i| {
            let (_, src, lib) = &planned[i];
            compile_synth(src, lib)
        });
        Prepared { build, planned, rejected, done: jobs.into_iter().zip(built).collect() }
    }

    fn install(&mut self, scan: Prepared) {
        let Prepared { build, planned, rejected, mut done } = scan;
        let mut out: Vec<_> = rejected.into_iter().map(|(stem, err)| rejected_synth(&stem, err)).collect();
        let mut ok: HashMap<String, SynthEntry> = HashMap::new();
        for (i, (stem, src, lib)) in planned.into_iter().enumerate() {
            let entry = match done.remove(&i) {
                Some(r) => match r {
                    Ok(()) => {
                        prune_stale(&build, &stem, &lib);
                        unsafe { load_one(&stem, &lib, None) }
                    }
                    Err(e) => rejected_synth(&stem, e),
                },
                // Artifact was current at plan time — reuse it, or (it
                // vanished mid-scan, e.g. an external cache prune) compile
                // it solo on this thread.
                None if lib.is_file() => unsafe { load_one(&stem, &lib, Some(&src)) },
                None => match compile_synth(&src, &lib) {
                    Ok(()) => {
                        prune_stale(&build, &stem, &lib);
                        unsafe { load_one(&stem, &lib, None) }
                    }
                    Err(e) => rejected_synth(&stem, e),
                },
            };
            if entry.fns.is_some() {
                ok.insert(stem, entry);
            } else {
                out.push(entry);
            }
        }
        // Valid scripts first, alphabetical, then rejections.
        let mut valid: Vec<SynthEntry> = ok.into_values().collect();
        valid.sort_by_key(|e| e.stem.clone());
        out.sort_by_key(|e| e.stem.clone());
        out.splice(0..0, valid);
        self.items = out;
    }
}

fn rejected_synth(stem: &str, error: String) -> SynthEntry {
    SynthEntry {
        stem: stem.to_string(),
        desc: None,
        fns: None,
        error: Some(error),
        _lib: None,
    }
}

/// W14: `<cache>/<stem>-<content-hash>.<dylib-ext>`. The old scheme was a
/// fixed `<stem>.<ext>` rebuilt whenever the source mtime moved — on
/// Windows that is a DEATH CLASS, not a nuisance: the repo never dlcloses,
/// so the moment a script dll is loaded, the next rebuild's staging
/// `rename` targets a MAPPED file and Windows refuses it
/// (ERROR_USER_MAPPED_FILE; Linux silently swaps the inode, so the bug was
/// structurally invisible there). Folding CONTENT instead of mtime+size
/// also stops every re-seed from recompiling all bundled scripts: same
/// bytes → same artifact → reused as-is. Same philosophy as the fx
/// registry's stamped `.build/` artifacts (fx's fold stays mtime+size —
/// unifying the two is a later, optional convergence).
fn stamped_artifact(build: &Path, stem: &str, src: &Path) -> Result<PathBuf, String> {
    let bytes = std::fs::read(src).map_err(|e| format!("stat failed: {e}"))?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    use std::hash::{Hash, Hasher};
    stem.hash(&mut h);
    bytes.hash(&mut h);
    let stamp = h.finish();
    Ok(build.join(format!("{stem}-{stamp:016x}.{}", crate::paths::dylib_ext())))
}

/// True when `name` is a stamped build artifact (or its `.tmp`/`.failed`
/// sidecar) of EXACTLY this stem: `{stem}-{16 hex}.{dylib ext}[.tag]`.
/// Twin of `fx::is_artifact_of` (v485, t_6df255ae).
fn is_artifact_of(name: &str, stem: &str) -> bool {
    let Some(rest) = name.strip_prefix(stem).and_then(|r| r.strip_prefix('-')) else {
        return false;
    };
    let Some((stamp, ext)) = rest.split_once('.') else {
        return false;
    };
    let dy = crate::paths::dylib_ext();
    stamp.len() == 16
        && stamp.bytes().all(|b| b.is_ascii_hexdigit())
        && (ext == dy || ext.strip_prefix(dy).is_some_and(|t| t.starts_with('.')))
}

/// Delete older artifacts of the same stem — extra stamps from edits and
/// the pre-W14 fixed-name file (which nothing looks up anymore).
/// Best-effort: deleting a still-mapped dll fails on Windows and the file
/// lingers (disk only, one artifact) until the next successful compile of
/// the SAME stem re-runs this prune — it is never loaded again, since
/// lookups key on the current content stamp.
fn prune_stale(build: &Path, stem: &str, keep: &Path) {
    if let Ok(rd) = std::fs::read_dir(build) {
        let legacy = format!("{stem}.{}", crate::paths::dylib_ext());
        for ent in rd.flatten() {
            let p = ent.path();
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            // v485: EXACT stem match — a bare `{stem}-` prefix also caught a
            // hyphenated sibling stem (`piano` vs `piano-2`) and deleted its
            // fresh artifact.
            if (is_artifact_of(&name, stem) || name == legacy) && p != keep {
                let _ = std::fs::remove_file(p);
            }
        }
    }
}

/// Compile one script synth. v248 (OPT-R2 #7): builders of the SAME
/// artifact are serialized by a per-artifact lock keyed on the `.tmp`
/// staging sidecar — the actual shared resource the old process-global
/// compile_lock existed for. Distinct artifacts no longer wait on each
/// other, which is what lets [`Registry::rescan`] compile a cold folder
/// on the bounded `scriptbuild` pool.
fn compile_synth(src: &Path, out: &Path) -> Result<(), String> {
    let mu = crate::scriptbuild::compile_mutex_for(out);
    let _serial = mu.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(p) = out.parent() {
        std::fs::create_dir_all(p).map_err(|e| format!("could not create build dir: {e}"))?;
    }
    let stem = out
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("slooper_synth");
    let crate_name = {
        let mut s = String::from("syn_");
        for c in stem.chars() {
            s.push(if c.is_ascii_alphanumeric() || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '_'
            });
        }
        s
    };
    let tmp = crate::paths::build_sidecar(out, "tmp");
    let output = rustc_command()
        .args([
            "--edition",
            "2021",
            "--crate-type",
            "cdylib",
            "-C",
            "opt-level=2",
        ])
        .arg("--crate-name")
        .arg(&crate_name)
        .arg("-o")
        .arg(&tmp)
        .arg(src)
        .output()
        .map_err(|e| {
            // v114: a spawn failure contradicts any cached "available" —
            // drop the latch so the next frame shows the W3 banner.
            crate::fx::rustc_probe_stale();
            format!(
                "could not run rustc: {e} — {}",
                crate::fx::rustc_install_hint()
            )
        })?;
    if !output.status.success() {
        // v114: the toolchain ran but may itself be broken/gone — refresh
        // availability so a vanished rustc stops being claimed.
        crate::fx::rustc_probe_stale();
        let err = String::from_utf8_lossy(&output.stderr);
        std::fs::write(crate::paths::build_sidecar(out, "failed"), err.as_bytes()).ok();
        let mut err: String = err.trim().chars().take(1800).collect();
        err.push('…');
        return Err(format!("compile failed:\n{err}"));
    }
    // W14 (WINDOWS-PORT): a second slooper instance may have built the same
    // content stamp concurrently — on Windows renaming onto a dll THAT
    // PROCESS has mapped fails (the reverse also holds for our own earlier
    // registries, hence content-stamped names). Either way, if the artifact
    // exists now and is whole, it is the file we were trying to produce.
    crate::scriptbuild::flush(&tmp);
    if let Err(e) = std::fs::rename(&tmp, out) {
        if !out.is_file() || crate::scriptbuild::damaged(out) {
            return Err(format!("could not store {}: {e}", out.display()));
        }
        let _ = std::fs::remove_file(&tmp);
    }
    Ok(())
}

/// `cached`: the script, when the build at `lib_path` is from an earlier scan
/// (see [`crate::scriptbuild::open_build`]).
unsafe fn load_one(stem: &str, lib_path: &Path, cached: Option<&Path>) -> SynthEntry {
    let reject = |e: String| SynthEntry {
        stem: stem.to_string(),
        desc: None,
        fns: None,
        error: Some(e),
        _lib: None,
    };
    let lib = match crate::scriptbuild::open_build(lib_path, cached, compile_synth) {
        Ok(l) => Arc::new(LibHandle(std::mem::ManuallyDrop::new(l))),
        Err(e) => return reject(format!("load failed: {e}")),
    };
    let sym: libloading::Symbol<extern "C" fn() -> *const SynthInfoV1> = match lib
        .get(b"slooper_synth_info\0")
    {
        Ok(s) => s,
        Err(_) => {
            return reject("missing entry point slooper_synth_info — see the bundled synths".into())
        }
    };
    let info = sym();
    if info.is_null() {
        return reject("slooper_synth_info returned null".into());
    }
    let d = &*info;
    if d.abi != SLOOPER_SYNTH_ABI {
        return reject(format!(
            "synth ABI {} is not supported (app speaks ABI {SLOOPER_SYNTH_ABI})",
            d.abi
        ));
    }
    if d.n_params as usize > MAX_PARAMS {
        return reject(format!("declares {} params (max {MAX_PARAMS})", d.n_params));
    }
    let cstr = |p: *const core::ffi::c_char| -> Option<String> {
        if p.is_null() {
            return None;
        }
        std::ffi::CStr::from_ptr(p)
            .to_str()
            .ok()
            .map(|s| s.to_string())
    };
    let name = match cstr(d.name) {
        Some(n) if !n.is_empty() => n,
        _ => return reject("name missing or not UTF-8".into()),
    };
    let nulls = [
        d.create as usize,
        d.destroy as usize,
        d.note_on as usize,
        d.note_off as usize,
        d.all_off as usize,
        d.cc as usize,
        d.press as usize,
        d.process as usize,
    ]
    .iter()
    .filter(|p| **p == 0)
    .count();
    if nulls > 0 {
        return reject(format!("{nulls} callback pointer(s) are null"));
    }
    // v100 (card t_52aa65b1): OPTIONAL ABI v2 entry point — the fx ABI
    // ladder is the precedent (v2 scripts export BOTH symbols; the host
    // probes the newer one). A missing, null or mis-stamped v2 export
    // degrades silently to "no bend", i.e. the v1 behavior.
    let mut bend: Option<extern "C" fn(*mut core::ffi::c_void, u8, f32)> = None;
    if let Ok(sym2) = lib.get::<extern "C" fn() -> *const SynthInfoV2>(b"slooper_synth_info_v2\0") {
        let i2 = sym2();
        if !i2.is_null() {
            let d2 = unsafe { &*i2 };
            if d2.abi == SLOOPER_SYNTH_ABI_V2 && d2.bend as usize != 0 {
                bend = Some(d2.bend);
            }
        }
    }
    // v106 (card t_a4df161f): OPTIONAL ABI v3 entry point, probed LAST and
    // WINNING when valid (SynthInfoV3 is cumulative, so its bend restates
    // the v2 one). A missing, null or mis-stamped v3 export degrades
    // silently to the v2 result — exactly the v100 ladder discipline.
    let mut poly_at: Option<extern "C" fn(*mut core::ffi::c_void, u8, u8, u8)> = None;
    if let Ok(sym3) = lib.get::<extern "C" fn() -> *const SynthInfoV3>(b"slooper_synth_info_v3\0") {
        let i3 = sym3();
        if !i3.is_null() {
            let d3 = unsafe { &*i3 };
            if d3.abi == SLOOPER_SYNTH_ABI_V3 && d3.poly_at as usize != 0 {
                poly_at = Some(d3.poly_at);
                if d3.bend as usize != 0 {
                    bend = Some(d3.bend);
                }
            }
        }
    }
    let mut params: Vec<SynthParamDesc> = (0..d.n_params as usize)
        .filter(|_| !d.params.is_null())
        .map(|k| unsafe { &*d.params.add(k) })
        .map(|p| {
            let label = cstr(p.label).unwrap_or_else(|| "p?".to_string());
            SynthParamDesc {
                widened: widened(&name, &label, p.min, p.max),
                label,
                min: p.min,
                max: p.max,
                default: p.default,
                choices: None,
            }
        })
        .collect();
    // OPTIONAL named choices. A missing or mis-stamped table, or a bad entry,
    // leaves the slider in place.
    if let Ok(sym) = lib.get::<extern "C" fn() -> *const SynthMetaV1>(b"slooper_synth_meta\0") {
        let m = sym();
        if !m.is_null() && (*m).abi == SLOOPER_SYNTH_META_ABI && !(*m).params.is_null() {
            for e in std::slice::from_raw_parts((*m).params, ((*m).n_params as usize).min(MAX_PARAMS)) {
                let Some(p) = params.get_mut(e.param as usize) else { continue };
                if e.choices.is_null() || !(2..=32).contains(&e.n_choices) {
                    continue;
                }
                let list = std::slice::from_raw_parts(e.choices, e.n_choices as usize);
                let names: Vec<String> = list.iter().filter_map(|c| cstr(c.label)).collect();
                let values: Vec<f32> = list.iter().map(|c| c.value).collect();
                if names.len() == list.len() && values.iter().all(|v| (p.min..=p.max).contains(v)) {
                    p.choices = Some(SynthChoices { names, values, index_of: e.index_of });
                }
            }
        }
    }
    let desc = SynthDesc {
        name,
        author: cstr(d.author),
        description: cstr(d.description),
        params,
    };
    let fns = SynthFns {
        create: d.create,
        destroy: d.destroy,
        note_on: d.note_on,
        note_off: d.note_off,
        all_off: d.all_off,
        cc: d.cc,
        press: d.press,
        process: d.process,
        bend,
        poly_at,
    };
    SynthEntry {
        stem: stem.to_string(),
        desc: Some(desc),
        fns: Some(fns),
        error: None,
        _lib: Some(lib),
    }
}

/// Seed-value helper shared with the GUI: clamp saved slider values into
/// the freshly-declared ranges, padding with defaults.
pub fn seed_values(saved: &[f32], desc: &SynthDesc) -> Vec<f32> {
    desc.params
        .iter()
        .enumerate()
        .map(|(k, p)| {
            let v = saved.get(k).copied().unwrap_or(p.default);
            if p.max > p.min {
                v.clamp(p.min, p.max)
            } else {
                p.default
            }
        })
        .collect()
}

/// v1630 pins: the note calls scripts received on this thread.
#[cfg(test)]
pub(crate) mod test_calls {
    thread_local!(static LOG: std::cell::RefCell<Vec<&'static str>> = Default::default());
    pub(crate) fn note(call: &'static str) {
        LOG.with(|l| l.borrow_mut().push(call));
    }
    pub(crate) fn take() -> Vec<&'static str> {
        LOG.with(|l| std::mem::take(&mut *l.borrow_mut()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_registry(tag: &str) -> Registry {
        let dir = std::env::temp_dir().join(format!("sp-synth-{tag}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::env::set_var("SLOOPER_SYNTHS_DIR", &dir);
        Registry::open(dir.clone())
    }

    #[test]
    fn seed_folder_updates_stamped_stale_scripts() {
        // The v0.7 modal-piano swap is invisible to existing installs
        // unless an old STAMPED copy updates in place — and the version
        // stamp sits on line 2 of every bundled script (line 1 is the
        // `==== slooper ==` banner), so the header scan must see it.
        let dir = std::env::temp_dir().join("sp-synth-seed");
        let _ = std::fs::remove_dir_all(&dir);
        seed_folder(&dir);
        let piano = dir.join("piano.rs");
        let cur = std::fs::read_to_string(&piano).unwrap();
        assert!(cur.contains(&format!("slooper-synth-version: {BUNDLED_VERSION}")));
        // An install from a previous app version: old content, still stamped.
        let old = "// ============ slooper ==\n// slooper-synth-version: 0\n// old FM voice\n"
            .to_string();
        std::fs::write(&piano, &old).unwrap();
        // A hand-edited script (no stamp in the header) is the user's file.
        let mine = dir.join("sampler.rs");
        std::fs::write(&mine, "// my custom synth\n").unwrap();
        seed_folder(&dir);
        let upd = std::fs::read_to_string(&piano).unwrap();
        assert!(
            upd.contains("fan455_piano_synthesis"),
            "stale stamped piano.rs was not updated in place"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("piano.rs.bak")).unwrap(),
            old,
            "old copy not backed up"
        );
        assert_eq!(
            std::fs::read_to_string(&mine).unwrap(),
            "// my custom synth\n"
        );
        assert!(!dir.join("sampler.rs.bak").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// v1880: existing installs kept the first notices file they were given,
    /// because it has no version stamp.
    #[test]
    fn v1880_seed_refreshes_stale_third_party_notices() {
        let dir = std::env::temp_dir().join("sp-synth-seed-notices");
        let _ = std::fs::remove_dir_all(&dir);
        seed_folder(&dir);
        let notices = dir.join("THIRD-PARTY-NOTICES.md");
        let current = std::fs::read_to_string(&notices).unwrap();
        std::fs::write(&notices, "# Third-party notices\n\nold credits\n").unwrap();
        // a user's own unstamped script is still left alone
        std::fs::write(dir.join("pad.rs"), "// mine\n").unwrap();
        seed_folder(&dir);
        assert_eq!(std::fs::read_to_string(&notices).unwrap(), current);
        assert_eq!(std::fs::read_to_string(dir.join("pad.rs")).unwrap(), "// mine\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v12_seed_stale_stamp_updates_despite_version_skew() {
        // v0.12 "sampler still requires a restart for every new sample":
        // the sampler's live-resync fix shipped in v0.10 with SCRIPT stamp 4,
        // but the folder-wide BUNDLED_VERSION was bumped later, and the old
        // update gate also required the bundled copy to carry the EXACT
        // global version string — so the update was rejected forever and
        // every install holding a stamp-3 sampler kept the pre-fix script.
        // The on-disk stamp marks the file as OURS; a content difference is
        // the only staleness signal that actually works.
        let dir = std::env::temp_dir().join("sp-synth-seed-skew");
        let _ = std::fs::remove_dir_all(&dir);
        seed_folder(&dir);
        let sampler = dir.join("sampler.rs");
        let bundled = std::fs::read_to_string(&sampler).unwrap();
        // Simulate an older install: still stamped, body predates the fix.
        let stale: String = bundled
            .lines()
            .enumerate()
            .map(|(i, l)| {
                if i == 1 {
                    "// slooper-synth-version: 0".to_string()
                } else {
                    l.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";
        let stale = stale.replace("data_ptr", "resync_deferred");
        assert_ne!(
            stale, bundled,
            "fixture must differ from the bundled script"
        );
        std::fs::write(&sampler, &stale).unwrap();
        seed_folder(&dir);
        let upd = std::fs::read_to_string(&sampler).unwrap();
        assert_eq!(
            upd, bundled,
            "stale stamped sampler.rs was never updated (version-skew gate)"
        );
        assert!(
            dir.join("sampler.rs.bak").exists(),
            "old copy not backed up"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// v57: a layer's velocity is its RECORDED dynamic = unity gain.
    /// Peak amplitude of one slot (root 60, vel 64) must scale with
    /// note_vel/64 (capped x4), and a vel-127 layer must keep the old
    /// note/127 curve exactly.
    #[test]
    fn v57_sampler_layer_vel_is_unity_gain_point() {
        if !crate::fx::rustc_available() {
            return; // no compiler on this machine: nothing to exercise (W3 rule)
        }
        let reg = test_registry("v57gain");
        let sine: Arc<[f32]> = (0..4800).map(|i| (i as f32 * 0.05).sin() * 0.5).collect();
        set_host_assets(Arc::new(vec![sine]), 48_000);
        let inst = reg
            .create_instance("sampler", 48_000.0, &[])
            .expect("sampler instance");
        let desc = reg.desc("sampler").unwrap();
        let mut p = [0.0f32; MAX_PARAMS];
        for (k, pd) in desc.params.iter().enumerate() {
            p[k] = pd.default;
        }
        // Unity means unity: take the output-trim param out of the way.
        if let Some(gi) = desc.params.iter().position(|pd| pd.label == "gain") {
            p[gi] = 1.0;
        }
        // One sync block, then (re)set the map and sync again.
        let mut out = vec![0.0f32; 2048];
        unsafe { inst.process_into(&mut out, &p) };
        inst.set_map_curve(&[(0, 60, 64)], 0, 0);
        unsafe { inst.process_into(&mut out, &p) };
        let peak_at = |vel: u8| -> f32 {
            inst.all_off();
            let mut drain = vec![0.0f32; 4096];
            unsafe { inst.process_into(&mut drain, &p) };
            inst.note_on(0, 60, vel);
            let mut buf = vec![0.0f32; 2400];
            unsafe { inst.process_into(&mut buf, &p) };
            buf.iter().fold(0.0f32, |m, x| m.max(x.abs()))
        };
        let p64 = peak_at(64); // unity by definition
        let p127 = peak_at(127);
        let p32 = peak_at(32);
        assert!(p64 > 1e-4, "layer at its own dynamic must sound (peak {p64})");
        // ABSOLUTE check: the 0.5-amplitude asset at its own recorded
        // dynamic must play at 0.5 (unity) — the old note/127 curve
        // played it at 0.25 (the reported defect).
        assert!(
            (p64 - 0.5).abs() < 0.04,
            "layer velocity must be the UNITY gain point: 0.5-asset at its\n \
             own dynamic must peak ~0.5, got {p64}"
        );
        let up = p127 / p64;
        let down = p32 / p64;
        assert!(
            (up - 2.0).abs() < 0.06,
            "note 127 over a vel-64 layer = x2 gain, got {up}"
        );
        assert!(
            (down - 0.5).abs() < 0.02,
            "note 32 over a vel-64 layer = x0.5, got {down}"
        );
        // Default (127) layers keep the historic note/127 curve exactly.
        inst.set_map_curve(&[(0, 60, 127)], 0, 0);
        unsafe { inst.process_into(&mut out, &p) };
        let r = peak_at(100) / peak_at(50);
        assert!(
            (r - 2.0).abs() < 0.06,
            "vel-127 layer must follow note/127 (old behavior), got {r}"
        );
        // Boost cap: vel-16 layer at note 127 would be x7.9 uncapped.
        inst.set_map_curve(&[(0, 60, 16)], 0, 0);
        unsafe { inst.process_into(&mut out, &p) };
        let cap = peak_at(127) / peak_at(16);
        assert!(
            (cap - 4.0).abs() < 0.12,
            "boost must cap at x4 (+12 dB), got {cap}"
        );
        inst.all_off();
    }

    /// Native-suite tier 2: EVERY bundled synth must compile, load, render
    /// audible sound at its own default params, and fall silent on
    /// all_off. The list DERIVES from `BUNDLED` (same rule as the effect
    /// bundle): a new script joins the gate by being bundled.
    #[test]
    fn all_bundled_synths_render_sound() {
        if !crate::fx::rustc_available() {
            return; // no compiler on this machine: nothing to exercise (W3 rule)
        }
        let reg = test_registry("allbundled");
        let sine: Arc<[f32]> = (0..4800).map(|i| (i as f32 * 0.05).sin() * 0.5).collect();
        set_host_assets(Arc::new(vec![sine]), 48_000);
        let mut tested = 0;
        for (name, _src) in BUNDLED {
            if !name.ends_with(".rs") {
                continue;
            }
            let stem = name.trim_end_matches(".rs");
            let inst = reg
                .create_instance(stem, 48_000.0, &[])
                .unwrap_or_else(|| panic!("{stem} instance — errors: {:?}", reg.errors()));
            let desc = reg.desc(stem).unwrap();
            let mut p = [0.0f32; MAX_PARAMS];
            for (k, pd) in desc.params.iter().enumerate() {
                p[k] = pd.default;
            }
            // One sync block (samplers pick up their asset), then notes.
            let mut out = vec![0.0f32; 2048];
            unsafe { inst.process_into(&mut out, &p) };
            inst.note_on(0, 60, 110);
            inst.note_on(0, 64, 100);
            inst.note_on(0, 67, 92);
            // Half a second covers the slowest default attack.
            let mut out = vec![0.0f32; 24000];
            unsafe { inst.process_into(&mut out, &p) };
            let peak = out.iter().fold(0.0f32, |m, x| m.max(x.abs()));
            assert!(peak > 1e-4, "{stem} must make sound (peak {peak})");
            if stem == "piano" || stem == "sampler" {
                // These two have no slow attack: a late start is a defect.
                let onset = out[..2048].iter().fold(0.0f32, |m, x| m.max(x.abs()));
                assert!(onset > 1e-4, "{stem} must sound within 2048 samples (peak {onset})");
            }
            assert!(
                out.iter().all(|x| x.is_finite()),
                "{stem} produced non-finite output"
            );
            inst.all_off();
            let mut out2 = vec![0.0f32; 4096];
            unsafe { inst.process_into(&mut out2, &p) };
            let tail = out2.iter().fold(0.0f32, |m, x| m.max(x.abs()));
            assert!(
                tail < 1e-3,
                "{stem} all_off must stop new sound (tail {tail})"
            );
            tested += 1;
        }
        assert!(tested >= 9, "expected 9 bundled synths, tested {tested}");
    }

    /// v0.8 item 2: "the sampler doesn't currently work" — beyond making
    /// sound, the sampler must PITCH the rack asset by the semitone
    /// distance from its root note: +12 st ⇒ exactly twice the rate.
    #[test]
    fn v08_sampler_plays_asset_pitched() {
        if !crate::fx::rustc_available() {
            return; // no compiler on this machine: nothing to exercise (W3 rule)
        }
        let reg = test_registry("pitched");
        let sine: Arc<[f32]> = (0..48000)
            .map(|i| (i as f64 * 2.0 * std::f64::consts::TAU * 200.0 / 48000.0).sin() as f32 * 0.5)
            .collect();
        set_host_assets(Arc::new(vec![sine]), 48_000);
        let inst = reg
            .create_instance("sampler", 48_000.0, &[])
            .unwrap_or_else(|| panic!("sampler instance — errors: {:?}", reg.errors()));
        let desc = reg.desc("sampler").unwrap();
        let mut p = [0.0f32; MAX_PARAMS];
        for (k, pd) in desc.params.iter().enumerate() {
            p[k] = pd.default;
        }
        p[1] = 60.0; // root note = C4
        let render = |note: u8| -> Vec<f32> {
            let mut out = vec![0.0f32; 8192];
            unsafe { inst.process_into(&mut out, &p) }; // asset sync block
            inst.note_on(0, note, 110);
            let mut out = vec![0.0f32; 8192];
            unsafe { inst.process_into(&mut out, &p) };
            inst.all_off();
            out
        };
        let zc = |x: &[f32]| -> f64 {
            x.iter()
                .skip(256)
                .zip(x.iter().skip(257))
                .filter(|(a, b)| **a * **b < 0.0)
                .count() as f64
        };
        let r60 = render(60); // at root: the sample's own 200 Hz
        let r72 = render(72); // +12 st: 400 Hz
        let (z0, z1) = (zc(&r60), zc(&r72));
        assert!(z0 > 100.0, "root render must be real signal (zc {z0})");
        let ratio = z1 / z0;
        assert!(
            (ratio - 2.0).abs() < 0.25,
            "+12 st must double the pitch: zc {z0} vs {z1} (ratio {ratio})"
        );
    }

    /// Goertzel-style squared magnitude of `x` at frequency `f` over
    /// `x[a..b]` — enough to tell a harmonic line from the noise floor.
    fn tone_power(x: &[f32], f: f64, sr: f64, a: usize, b: usize) -> f64 {
        let (mut re, mut im) = (0.0f64, 0.0f64);
        let w = std::f64::consts::TAU * f / sr;
        for (n, s) in x.iter().enumerate().take(b).skip(a) {
            let ph = w * n as f64;
            re += *s as f64 * ph.cos();
            im -= *s as f64 * ph.sin();
        }
        re * re + im * im
    }

    /// Peak power within ±0.6 % of `f` (covers the synth's stiff-string
    /// partial stretch) — so the test measures "a line lives near n·f0",
    /// not the exact coefficient choice.
    fn line_power(x: &[f32], f: f64, sr: f64, a: usize, b: usize) -> f64 {
        let mut m = 0.0f64;
        let mut k = -3;
        while k <= 3 {
            let ff = f * (1.0 + 0.002 * k as f64);
            m = m.max(tone_power(x, ff, sr, a, b));
            k += 1;
        }
        m
    }

    #[test]
    fn v08_piano_behaves_like_a_piano() {
        // The properties that make the bundled piano a piano and not a toy:
        // correct pitch, harmonic spectrum that falls with frequency,
        // sustain with a live decay, real velocity dynamics, a damper that
        // stops sound, and no NaN.
        if !crate::fx::rustc_available() {
            return; // no compiler on this machine: nothing to exercise (W3 rule)
        }
        let reg = test_registry("grand");
        let inst = reg
            .create_instance("piano", 48_000.0, &[])
            .unwrap_or_else(|| panic!("piano instance — errors: {:?}", reg.errors()));
        let desc = reg.desc("piano").unwrap().clone();
        let mut p = [0.0f32; MAX_PARAMS];
        for (k, pd) in desc.params.iter().enumerate() {
            p[k] = pd.default;
        }
        let sr = 48_000.0f64;
        let render = |note: u8, vel: u8, secs: f64| -> Vec<f32> {
            inst.all_off();
            inst.note_on(0, note, vel);
            let n = (secs * sr) as usize;
            let mut out = vec![0.0f32; n];
            let mut at = 0usize;
            while at < n {
                let end = (at + 1024).min(n);
                let mut blk = vec![0.0f32; end - at];
                unsafe { inst.process_into(&mut blk, &p) };
                out[at..end].copy_from_slice(&blk);
                at = end;
            }
            out
        };
        let rms = |a: &[f32]| -> f64 {
            a.iter().map(|s| (*s as f64) * (*s as f64)).sum::<f64>() / a.len() as f64
        };
        let out = render(57, 110, 3.0); // A3
        assert!(out.iter().all(|s| s.is_finite()), "NaN/inf in piano");
        let f0 = 220.0f64;
        let head = &out[(0.08 * sr) as usize..(0.8 * sr) as usize];
        let tail = &out[(2.3 * sr) as usize..(2.9 * sr) as usize];
        assert!(rms(head) > 1e-4, "piano must make sound");
        assert!(rms(tail) > 1e-9, "a real piano still rings at 2.3 s");
        assert!(rms(head) > 1.3 * rms(tail), "the note must decay");
        // Pitch: strong line at A3 (all zone/octave math baked in).
        let on = line_power(&out, f0, sr, (0.08 * sr) as usize, (0.8 * sr) as usize);
        let off = tone_power(&out, 253.0, sr, (0.08 * sr) as usize, (0.8 * sr) as usize);
        assert!(
            on > 25.0 * off,
            "fundamental must sit at 220 Hz: {on} vs {off}"
        );
        // Harmonic spectrum falling with frequency (no static, no buzz).
        let low = line_power(&out, f0, sr, (0.08 * sr) as usize, (0.8 * sr) as usize);
        let high = line_power(&out, 7000.0, sr, (0.08 * sr) as usize, (0.8 * sr) as usize);
        assert!(low > 10.0 * high, "spectrum must fall with frequency");
        // Velocity dynamics: a 3x softer hit is dramatically quieter
        // ((vel/127)^1.55 = 6x here).
        let loud = render(60, 127, 0.5);
        let soft = render(60, 40, 0.5);
        let (ml, ms) = (
            loud.iter().fold(0f32, |m, s| m.max(s.abs())),
            soft.iter().fold(0f32, |m, s| m.max(s.abs())),
        );
        assert!(ml > 0.05 && ml < 1.2, "sane peak level, got {ml}");
        assert!(
            ml > 4.0 * ms,
            "velocity must move the dynamic (loud {ml} soft {ms})"
        );
        // Damper: sound gone a short while after note-off.
        inst.all_off();
        inst.note_on(0, 60, 110);
        for _ in 0..10 {
            let mut blk = vec![0.0f32; 512];
            unsafe { inst.process_into(&mut blk, &p) };
        }
        inst.note_off(0, 60);
        // The damper takes ~0.2 s to mute the string, so measure the TAIL
        // after it, not the release transient itself.
        let mut blk = vec![0.0f32; 512];
        for _ in 0..18 {
            unsafe { inst.process_into(&mut blk, &p) };
        }
        let mut quiet = 0.0f32;
        for _ in 0..40 {
            let mut blk = vec![0.0f32; 512];
            unsafe { inst.process_into(&mut blk, &p) };
            quiet = quiet.max(blk.iter().fold(0f32, |m, s| m.max(s.abs())));
        }
        assert!(
            quiet < 0.02 * ml,
            "damper must stop the note, tail peak {quiet}"
        );
        inst.all_off();
    }

    // ---- v332 (card t_a4500f4a): the default piano must sound EVERY key
    // at its PLAYED pitch. User report: "Above D6, the default piano synth
    // suddenly jumps multiple octaves up incorrectly." These pins render
    // through the REAL player and demand output pitch == played pitch across
    // that boundary; v1840 below sweeps all 128 keys.

    /// Rectangular-window Goertzel |X(f)|² over `x[a..b]` via the
    /// two-pole recurrence (O(1) state per sample — the pins scan hundreds
    /// of candidates; the transcendental `tone_power` above is too slow).
    fn v332_tone_power(x: &[f32], sr: f64, a: usize, b: usize, f: f64) -> f64 {
        let w = std::f64::consts::TAU * f / sr;
        let cw = w.cos();
        let coeff = 2.0 * cw;
        let (mut s1, mut s2) = (0.0f64, 0.0f64);
        for s in x.iter().take(b).skip(a) {
            let s0 = *s as f64 + coeff * s1 - s2;
            s2 = s1;
            s1 = s0;
        }
        let re = s1 - s2 * cw;
        let im = s2 * w.sin();
        re * re + im * im
    }

    /// Incoherent band power: SUM of |X(f')|² over the ±0.6 % stretch band
    /// around `f` (stiff-string partial tolerance, same band as the v08
    /// pin's `line_power`). Powers, NOT a max: rectangular-window Goertzel
    /// phases cancel destructively between close partials, which made a
    /// max-based estimator read phantom
    /// peaks ~10 cents off the real line (found while tuning this pin —
    /// the player was never at fault).
    fn v332_band_power(x: &[f32], sr: f64, a: usize, b: usize, f: f64) -> f64 {
        let mut s = 0.0;
        for k in -3..=3 {
            s += v332_tone_power(x, sr, a, b, f * (1.0 + 0.002 * k as f64));
        }
        s
    }

    /// Dominant line within ±1 % of `f_target`: the strongest incoherent
    /// band power on a 200-step grid. Returns (cents rel A4, band power).
    fn v332_dominant_cents(x: &[f32], sr: f64, a: usize, b: usize, f_target: f64) -> (f64, f64) {
        let lo = f_target * 0.99;
        let hi = f_target * 1.01;
        let step = (hi - lo) / 200.0;
        let mut best_f = lo;
        let mut best_s = 0.0f64;
        let mut f = lo;
        for _ in 0..=200 {
            let s = v332_band_power(x, sr, a, b, f);
            if s > best_s {
                best_s = s;
                best_f = f;
            }
            f += step;
        }
        (1200.0 * (best_f / 440.0).log2(), best_s)
    }

    /// Strongest center-frequency line ANYWHERE in [45 Hz, 0.48·sr] outside
    /// the target band — the presence denominator. A correct render has its
    /// fundamental dominating the spectrum (post-fix target/floor ratios
    /// measured 6.7..18209 on the player twin); the v332 bug's aliased
    /// output put ~0.2 at the target band and inverted the dominance
    /// (ratios 0.0-0.2), which is what makes this pin RED pre-fix even
    /// though the noise-floor argmax happens to land near the target.
    fn v332_floor_power(x: &[f32], sr: f64, a: usize, b: usize, f_target: f64) -> f64 {
        let mut floor = 0.0f64;
        let hi = 0.48 * sr;
        let mut f = 45.0f64;
        while f <= hi {
            if !(f_target * 0.98..=f_target * 1.02).contains(&f) {
                let s = v332_tone_power(x, sr, a, b, f);
                if s > floor {
                    floor = s;
                }
            }
            f *= 1.01;
        }
        floor
    }

    #[test]
    fn v332_piano_plays_every_key_at_the_played_pitch() {
        if !crate::fx::rustc_available() {
            return; // no compiler on this machine: nothing to exercise (W3 rule)
        }
        // Default shipping tuning (12-EDO, root C4): guards against
        // cross-test atomic drift (the suite is single-threaded).
        crate::tune::set(12, 60);
        let reg = test_registry("v332piano");
        let inst = reg
            .create_instance("piano", 48_000.0, &[])
            .unwrap_or_else(|| panic!("piano instance — errors: {:?}", reg.errors()));
        let desc = reg.desc("piano").unwrap().clone();
        let mut p = [0.0f32; MAX_PARAMS];
        for (k, pd) in desc.params.iter().enumerate() {
            p[k] = pd.default;
        }
        let sr = 48_000.0f64;
        // 57/61: controls below D6; 86 = the boundary note itself; 87 = the
        // first key of the original report; 108 = C8; 127 = the last key.
        for note in [57u8, 61, 86, 87, 91, 103, 108, 127] {
            inst.all_off();
            inst.note_on(0, note, 110);
            let n = (0.30 * sr) as usize;
            let mut out = vec![0.0f32; n];
            let mut at = 0usize;
            while at < n {
                let end = (at + 1024).min(n);
                let mut blk = vec![0.0f32; end - at];
                unsafe { inst.process_into(&mut blk, &p) };
                out[at..end].copy_from_slice(&blk);
                at = end;
            }
            inst.note_off(0, note);
            let a = (0.04 * sr) as usize;
            let b = (0.22 * sr) as usize;
            let rms = (a..b)
                .map(|i| out[i] as f64 * out[i] as f64)
                .sum::<f64>()
                / (b - a) as f64;
            assert!(rms > 1e-6, "note {note}: piano must make sound (rms {rms})");
            let target = (note as f64 - 69.0) * 100.0;
            let f_target = 440.0f64 * 2f64.powf(target / 1200.0);
            let (est, score) = v332_dominant_cents(&out, sr, a, b, f_target);
            let floor = v332_floor_power(&out, sr, a, b, f_target);
            eprintln!(
                "v332 note {note}: target {target:.0}c dom {est:.1}c err {:.1}c ratio {:.1}",
                est - target,
                score / floor.max(1e-30)
            );
            assert!(
                (est - target).abs() <= 10.0,
                "note {note}: output pitch {est:.1} cents is off the played pitch \
                 {target:.0} cents by {:.1} cents",
                est - target
            );
            assert!(
                score >= 3.0 * floor,
                "note {note}: no dominant line at the played pitch (band {score:.3e} \
                 vs floor {floor:.3e}) — the v332 bug aliased every note >= 87 \
                 multiple octaves off"
            );
        }
        inst.all_off();
    }

    // ---- v1055 (card t_fbce4948): the A4 reference through the script ABI ----

    /// Guard: the reference atomic is process state — every pin restores it.
    struct V1055RefGuard(f64);
    impl V1055RefGuard {
        fn new() -> Self {
            Self(crate::tune::get_ref())
        }
    }
    impl Drop for V1055RefGuard {
        fn drop(&mut self) {
            crate::tune::set_ref(self.0);
        }
    }

    #[test]
    fn v1055_ref_host_a4hz() {
        let _g = V1055RefGuard::new();
        // The vtable answers the live atomic (lock-free, RT-safe).
        crate::tune::set_ref(432.0);
        assert_eq!((HOST.a4_hz)().to_bits(), 432.0f64.to_bits());
        crate::tune::set_ref(crate::tune::A4_DEFAULT_HZ);
        assert_eq!((HOST.a4_hz)().to_bits(), 440.0f64.to_bits());
        // The field is a plain extern "C" fn pointer — callable as one.
        let f: extern "C" fn() -> f64 = HOST.a4_hz;
        crate::tune::set_ref(415.0);
        assert_eq!(f().to_bits(), 415.0f64.to_bits());
    }

    /// v1055 (card t_fbce4948): every bundled oscillator formula takes
    /// the reference from the host vtable — no bare 440 in a runtime
    /// pitch path. Positive needle AND the old shape's absence per file
    /// (needles concat!-split; both polarities sabotage-proved).
    #[test]
    fn v1055_ref_script_formula_sites() {
        let pad = include_str!("../synths/pad.rs");
        assert!(
            pad.contains(concat!("v.freq = slooper_a4_hz() ", "* (2.0f64).powf((slooper_vnote")),
            "pad formula rewired"
        );
        assert!(
            !pad.contains(concat!("v.freq = 440.0 ", "* (2.0f64).powf((slooper_vnote")),
            "pad kept a bare 440 base"
        );
        let fm = include_str!("../synths/fm.rs");
        assert!(
            fm.contains(concat!("v.freq = slooper_a4_hz() ", "* (2.0f64).powf((slooper_vnote")),
            "fm formula rewired"
        );
        assert!(
            !fm.contains(concat!("v.freq = 440.0 ", "* (2.0f64).powf((slooper_vnote")),
            "fm kept a bare 440 base"
        );
        let additive = include_str!("../synths/additive.rs");
        assert!(
            additive.contains(concat!("v.freq = slooper_a4_hz() ", "* (2.0f64).powf((slooper_vnote")),
            "additive formula rewired"
        );
        assert!(
            additive.contains(concat!("k as f64 * slooper_", "a4_hz()")),
            "additive formant reference follows the A4 reference"
        );
        assert!(
            !additive.contains(concat!("v.freq = 440.0 ", "* (2.0f64).powf((slooper_vnote")),
            "additive kept a bare 440 base"
        );
        assert!(
            !additive.contains(concat!("k as f64 * ", "440.0")),
            "additive formant kept 440"
        );
        let pluck = include_str!("../synths/pluck.rs");
        assert!(
            pluck.contains(concat!("let f = slooper_", "a4_hz()")),
            "pluck formula rewired"
        );
        assert!(
            !pluck.contains(concat!("let f = ", "440.0f64")),
            "pluck kept a bare 440 base"
        );
        let drums = include_str!("../synths/drums.rs");
        assert!(
            drums.contains(concat!(
                "slooper_a4_hz() ",
                "* (2.0f64).powf((slooper_vnote(note) - 60.0 - 24.0)"
            )),
            "drums tom formula rewired"
        );
        assert!(
            !drums.contains(concat!("(440.0 ", "* (2.0f64).powf((slooper_vnote(note) - 60.0 - 24.0)")),
            "drums kept a bare 440 base"
        );
        let tri = include_str!("../synths/tri_osc.rs");
        assert!(
            tri.contains(concat!("last_freq: slooper_", "a4_hz()")),
            "tri_osc glide origin rewired"
        );
        assert!(
            tri.contains(concat!("v.target = slooper_a4_hz() ", "* (2.0f64).powf((slooper_vnote")),
            "tri_osc target rewired"
        );
        assert!(
            !tri.contains(concat!("last_freq: ", "440.0")),
            "tri_osc kept 440 glide origin"
        );
        assert!(
            !tri.contains(concat!("v.target = ", "440.0 * (2.0f64).powf((slooper_vnote")),
            "tri_osc kept a bare 440 base"
        );
    }

    /// v1055 (card t_fbce4948, AC): a non-default reference measurably
    /// shifts pitch — the native synth's MIDI-69 fundamental lands at
    /// the configured A4 (432 Hz here), NOT the 440 grid. Measured with
    /// the v332 Goertzel tooling on a real rendered note.
    #[test]
    fn v1055_ref_native_synth_432hz() {
        if !crate::fx::rustc_available() {
            return; // no compiler on this machine: nothing to exercise (W3 rule)
        }
        let _g = V1055RefGuard::new();
        let tune_back = crate::tune::get();
        crate::tune::set(12, 60);
        let reg = test_registry("v1055ref");
        let inst = reg
            .create_instance("pad", 48_000.0, &[])
            .unwrap_or_else(|| panic!("pad instance — errors: {:?}", reg.errors()));
        let desc = reg.desc("pad").unwrap().clone();
        let mut p = [0.0f32; MAX_PARAMS];
        for (k, pd) in desc.params.iter().enumerate() {
            p[k] = pd.default;
        }
        let sr = 48_000.0f64;
        let render = |note: u8| -> Vec<f32> {
            inst.all_off();
            inst.note_on(0, note, 110);
            let n = (0.30 * sr) as usize;
            let mut out = vec![0.0f32; n];
            let mut at = 0usize;
            while at < n {
                let end = (at + 1024).min(n);
                let mut blk = vec![0.0f32; end - at];
                unsafe { inst.process_into(&mut blk, &p) };
                out[at..end].copy_from_slice(&blk);
                at = end;
            }
            inst.note_off(0, note);
            out
        };
        let a = (0.06 * sr) as usize;
        let b = (0.28 * sr) as usize;
        let rms_of = |out: &Vec<f32>| -> f64 {
            (a..b).map(|i| out[i] as f64 * out[i] as f64).sum::<f64>() / (b - a) as f64
        };
        // CONTROL at the default reference: MIDI 69 reads ~0 cents rel A4.
        crate::tune::set_ref(crate::tune::A4_DEFAULT_HZ);
        let out = render(69);
        assert!(rms_of(&out) > 1e-6, "default ref: pad must make sound");
        let (est, score) = v332_dominant_cents(&out, sr, a, b, 440.0);
        let floor = v332_floor_power(&out, sr, a, b, 440.0);
        assert!(score >= 3.0 * floor, "default ref: no dominant line at 440");
        assert!(est.abs() <= 15.0, "default ref: MIDI 69 read {est:.1} c rel 440");
        // THE AC: reference 432 -> the same key sounds 432 Hz
        // (= 12·log2(432/440) ≈ -31.77 cents relative to the 440 grid).
        crate::tune::set_ref(432.0);
        let want = 1200.0 * (432.0f64 / 440.0).log2();
        let out = render(69);
        assert!(rms_of(&out) > 1e-6, "ref 432: pad must make sound");
        let (est, score) = v332_dominant_cents(&out, sr, a, b, 432.0);
        let floor = v332_floor_power(&out, sr, a, b, 432.0);
        eprintln!(
            "v1055 ref432 note 69: dom {est:.1} c (want {want:.1} rel 440) ratio {:.1}",
            score / floor.max(1e-30)
        );
        assert!(score >= 3.0 * floor, "ref 432: no dominant line at 432 Hz");
        assert!(
            (est - want).abs() <= 15.0,
            "ref 432: MIDI 69 fundamental {est:.1} c rel 440 = {:.1} Hz, \
             want 432 Hz ({want:.1} c)",
            440.0 * (2.0f64).powf(est / 1200.0)
        );
        assert!(
            est.abs() > 15.0,
            "ref 432: the render must NOT sit on the 440 grid (read {est:.1} c)"
        );
        crate::tune::set(tune_back.0, tune_back.1);
    }

    /// v1301 (card t_16666bbb): 0.4 s of one fm note at velocity 127 with a
    /// flat mod envelope (instant attack, hold 1), then the
    /// amplitude of each of `freqs` over 0.1..0.4 s (Hann-windowed DFT).
    fn v1301_fm_amps(
        reg: &Registry,
        sr: f64,
        note: u8,
        index: f32,
        [feedback, sub, bright]: [f32; 3],
        freqs: &[f64],
    ) -> Vec<f64> {
        let inst = reg
            .create_instance("fm", sr, &[])
            .unwrap_or_else(|| panic!("fm instance — errors: {:?}", reg.errors()));
        let mut p = [0.0f32; MAX_PARAMS];
        // gain, ratio, index, mod a/d/hold, car decay, feedback, sub, bright
        p[..10].copy_from_slice(&[1.0, 2.0, index, 0.0, 1.0, 1.0, 0.0, feedback, sub, bright]);
        inst.note_on(0, note, 127);
        let mut out = vec![0.0f32; (0.4 * sr) as usize];
        for blk in out.chunks_mut(1024) {
            unsafe { inst.process_into(blk, &p) };
        }
        let x = &out[(0.1 * sr) as usize..];
        freqs
            .iter()
            .map(|f| {
                let (mut re, mut im, mut ws) = (0.0f64, 0.0f64, 0.0f64);
                for (i, s) in x.iter().enumerate() {
                    let t = i as f64 / (x.len() - 1) as f64;
                    let w = 0.5 - 0.5 * (std::f64::consts::TAU * t).cos();
                    let a = std::f64::consts::TAU * f * i as f64 / sr;
                    re += *s as f64 * w * a.cos();
                    im += *s as f64 * w * a.sin();
                    ws += w;
                }
                2.0 * re.hypot(im) / ws
            })
            .collect()
    }

    /// Bessel J_n(x) by its power series (converges fast for x <= 12).
    fn v1301_bessel(n: u32, x: f64) -> f64 {
        let mut term = (1..=n).fold(1.0, |t, k| t * x / 2.0 / k as f64);
        let mut sum = term;
        for k in 1..40u32 {
            term *= -(x * x / 4.0) / (k as f64 * (k + n) as f64);
            sum += term;
        }
        sum
    }

    #[test]
    fn v1301_fm_index_is_a_modulation_index() {
        if !crate::fx::rustc_available() {
            return; // no compiler on this machine: nothing to exercise (W3 rule)
        }
        let reg = test_registry("v1301idx");
        for sr in [44_100.0, 48_000.0, 96_000.0] {
            for (note, f) in [(45u8, 110.0), (57, 220.0), (69, 440.0)] {
                for index in [1.0f32, 3.0] {
                    // Ratio 2: line k sits at (2k+1)f and the reflected
                    // negative sideband folds onto it.
                    let freqs: Vec<f64> = (0..5).map(|k| (2 * k + 1) as f64 * f).collect();
                    let got = v1301_fm_amps(&reg, sr, note, index, [0.0, 0.0, 1.0], &freqs);
                    for (k, got) in got.iter().enumerate() {
                        let k = k as u32;
                        let sign = if k.is_multiple_of(2) { 1.0 } else { -1.0 };
                        let want = 0.35
                            * (v1301_bessel(k, index as f64)
                                + sign * v1301_bessel(k + 1, index as f64))
                            .abs();
                        assert!(
                            (got - want).abs() < 0.003,
                            "sr {sr} f {f} index {index}: line {}f = {got:.4}, want {want:.4}",
                            2 * k + 1
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn v1301_fm_dark_patch_same_spectrum_across_rates() {
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = test_registry("v1301dark");
        let freqs: Vec<f64> = (0..8).map(|k| (2 * k + 1) as f64 * 220.0).collect();
        let at = |sr| v1301_fm_amps(&reg, sr, 57, 3.0, [0.2, 0.0, 0.0], &freqs);
        let base = at(48_000.0);
        let peak = base.iter().cloned().fold(0.0, f64::max);
        assert!(peak > 0.02, "dark patch must sound, peak {peak}");
        for sr in [44_100.0, 96_000.0] {
            for (k, (got, want)) in at(sr).iter().zip(&base).enumerate() {
                assert!(
                    (got - want).abs() < 0.03 * peak,
                    "sr {sr}: line {}f = {got:.4}, 48 kHz {want:.4}",
                    2 * k + 1
                );
            }
        }
    }

    #[test]
    fn v1301_fm_sub_sounds_an_octave_below() {
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = test_registry("v1301sub");
        let got = v1301_fm_amps(&reg, 48_000.0, 57, 0.0, [0.0, 1.0, 1.0], &[110.0, 220.0]);
        assert!((got[0] - 0.28).abs() < 0.003, "sub at 110 Hz = {:.4}", got[0]);
        assert!((got[1] - 0.35).abs() < 0.003, "carrier at 220 Hz = {:.4}", got[1]);
    }

    /// v404 (card t_e2e79ccf): one piano note rendered to 0.30 s.
    fn v404_piano_render(inst: &Arc<Instance>, p: &[f32; MAX_PARAMS], note: u8) -> Vec<f32> {
        inst.all_off();
        inst.note_on(0, note, 110);
        let n = (0.30 * 48_000.0) as usize;
        let mut out = vec![0.0f32; n];
        let mut at = 0usize;
        while at < n {
            let end = (at + 1024).min(n);
            let mut blk = vec![0.0f32; end - at];
            unsafe { inst.process_into(&mut blk, p) };
            out[at..end].copy_from_slice(&blk);
            at = end;
        }
        inst.all_off();
        out
    }

    /// The piano's REGISTER (decay time, string stretch) follows the tuned
    /// key, not only its pitch: at 19-EDO root 62, key 62+19m (sounding
    /// pitch 62+12m) must render like the 12-EDO engine's note 62+12m, up
    /// to rounding in the tuning arithmetic.
    #[test]
    fn v404_piano_register_follows_tuned_key_19edo() {
        if !crate::fx::rustc_available() {
            return;
        }
        let back = crate::tune::get();
        let reg = test_registry("v404piano");
        let inst = reg
            .create_instance("piano", 48_000.0, &[])
            .unwrap_or_else(|| panic!("piano — errors: {:?}", reg.errors()));
        let desc = reg.desc("piano").unwrap().clone();
        let mut p = [0.0f32; MAX_PARAMS];
        for (k, pd) in desc.params.iter().enumerate() {
            p[k] = pd.default;
        }
        for m in -3i32..=2 {
            crate::tune::set(12, 60);
            let want = v404_piano_render(&inst, &p, (62 + 12 * m) as u8);
            crate::tune::set(19, 62);
            let got = v404_piano_render(&inst, &p, (62 + 19 * m) as u8);
            crate::tune::set(back.0, back.1);
            let peak = want.iter().fold(0f32, |a, b| a.max(b.abs()));
            assert!(peak > 0.01, "m={m}: 12-EDO control must sound (peak {peak})");
            let diff = want.iter().zip(&got).fold(0f32, |m, (a, b)| m.max((a - b).abs()));
            assert!(
                diff < 1e-4 * peak,
                "m={m}: 19-EDO key {} != 12-EDO note {} (off by {diff}, peak {peak})",
                62 + 19 * m,
                62 + 12 * m
            );
        }
        crate::tune::set(back.0, back.1);
    }

    // ---- v1840 (card t_2e289c8d): the piano is the MIT string model again.

    const V1840_SR: f64 = 48_000.0;

    /// A piano at the default 12-EDO / 440 Hz tuning, and its default params.
    fn v1840_piano(tag: &str) -> (Arc<Instance>, [f32; MAX_PARAMS]) {
        crate::tune::set(12, 60);
        crate::tune::set_ref(crate::tune::A4_DEFAULT_HZ);
        let reg = test_registry(tag);
        let inst = reg
            .create_instance("piano", V1840_SR, &[])
            .unwrap_or_else(|| panic!("piano — errors: {:?}", reg.errors()));
        let mut p = [0.0f32; MAX_PARAMS];
        for (k, pd) in reg.desc("piano").unwrap().params.iter().enumerate() {
            p[k] = pd.default;
        }
        (inst, p)
    }

    fn v1840_run(inst: &Instance, p: &[f32; MAX_PARAMS], secs: f64) -> Vec<f32> {
        let mut out = vec![0.0f32; (secs * V1840_SR) as usize];
        for blk in out.chunks_mut(256) {
            unsafe { inst.process_into(blk, p) };
        }
        out
    }

    fn v1840_peak(x: &[f32]) -> f32 {
        x.iter().fold(0.0, |m, s| m.max(s.abs()))
    }

    /// Hann-windowed amplitude and phase of the line at `f`.
    fn v1840_line(x: &[f32], f: f64) -> (f64, f64) {
        let w = std::f64::consts::TAU / V1840_SR * f;
        let h = std::f64::consts::TAU / x.len() as f64;
        let (mut re, mut im) = (0.0f64, 0.0f64);
        for (i, s) in x.iter().enumerate() {
            let a = *s as f64 * (1.0 - (h * i as f64).cos());
            let (sn, cs) = (w * i as f64).sin_cos();
            re += a * cs;
            im -= a * sn;
        }
        (2.0 * re.hypot(im) / x.len() as f64, im.atan2(re))
    }

    /// The fundamental sits at `want` Hz: a strong line there, nothing an
    /// octave below, and its phase advances at that rate within 3 cents.
    fn v1840_assert_pitch(x: &[f32], want: f64, what: &str) {
        let n = V1840_SR as usize;
        let hop = 480usize; // 10 ms
        let (amp, ph0) = v1840_line(&x[..n], want);
        let (_, ph1) = v1840_line(&x[hop..hop + n], want);
        let (below, _) = v1840_line(&x[..n], want * 0.5);
        let peak = v1840_peak(&x[..n]) as f64;
        assert!(amp > 0.1 * peak && peak > 0.02, "{what}: no fundamental ({amp} of {peak})");
        assert!(below < 0.2 * amp, "{what}: sounds an octave low ({below} vs {amp})");
        let tau = std::f64::consts::TAU;
        let turn = tau * want * hop as f64 / V1840_SR;
        let err = (ph1 - ph0 - turn + tau / 2.0).rem_euclid(tau) - tau / 2.0;
        let got = want + err * V1840_SR / (tau * hop as f64);
        let cents = 1200.0 * (got / want).log2();
        assert!(cents.abs() < 3.0, "{what}: {got:.2} Hz, want {want:.2} ({cents:.1} cents)");
    }

    #[test]
    fn v1840_piano_plays_all_128_keys_and_tunings_at_pitch() {
        if !crate::fx::rustc_available() {
            return; // no compiler on this machine: nothing to exercise (W3 rule)
        }
        let back = crate::tune::get();
        let _g = V1055RefGuard::new();
        let (inst, p) = v1840_piano("v1840pitch");
        let play = |note: u8| {
            inst.all_off();
            inst.note_on(0, note, 100);
            v1840_run(&inst, &p, 1.02)
        };
        for note in 0..=127u8 {
            let want = 440.0 * 2f64.powf((note as f64 - 69.0) / 12.0);
            v1840_assert_pitch(&play(note), want, &format!("note {note}"));
        }
        // 19-EDO around D4, and A4 = 432 Hz.
        crate::tune::set(19, 62);
        for step in [-19i32, -7, 1, 11, 19] {
            let want = 440.0 * 2f64.powf(-7.0 / 12.0 + step as f64 / 19.0);
            v1840_assert_pitch(&play((62 + step) as u8), want, &format!("19-EDO step {step}"));
        }
        crate::tune::set(12, 60);
        crate::tune::set_ref(432.0);
        v1840_assert_pitch(&play(69), 432.0, "A4 = 432 Hz");
        crate::tune::set(back.0, back.1);
    }

    /// Bend, pressure and pedal act on their own channel, a bend holds its
    /// exact interval, and the pedal carries a released note until it lifts.
    #[test]
    fn v1840_piano_bend_pressure_and_pedal_per_channel() {
        if !crate::fx::rustc_available() {
            return;
        }
        let back = crate::tune::get();
        let _g = V1055RefGuard::new();
        let (inst, p) = v1840_piano("v1840ctl");
        for st in [-12.0f32, -0.5, 7.0, 24.0] {
            inst.all_off();
            inst.note_on(3, 57, 100);
            v1840_run(&inst, &p, 0.1);
            inst.bend(4, 5.0); // another channel: no effect
            inst.bend(3, st);
            let want = 220.0 * 2f64.powf(st as f64 / 12.0);
            v1840_assert_pitch(&v1840_run(&inst, &p, 1.02), want, &format!("bend {st}"));
        }
        inst.bend(3, 0.0);

        let level = |ch: u8, val: u8| {
            inst.all_off();
            inst.note_on(3, 57, 100);
            inst.poly_at(ch, 57, val);
            v1840_peak(&v1840_run(&inst, &p, 0.2))
        };
        let plain = level(3, 0);
        assert!((level(3, 127) / plain - 1.5).abs() < 0.01, "full pressure = x1.5");
        assert_eq!(level(4, 127), plain, "pressure on another channel");

        inst.all_off();
        inst.cc(3, 64, 127);
        inst.note_on(3, 57, 100);
        v1840_run(&inst, &p, 0.1);
        inst.note_off(3, 57);
        let held = v1840_peak(&v1840_run(&inst, &p, 0.5)[12_000..]);
        assert!(held > 0.05, "the pedal holds a released note, got {held}");
        inst.cc(4, 64, 0); // another channel's pedal
        let still = v1840_peak(&v1840_run(&inst, &p, 0.5)[12_000..]);
        assert!(still > 0.05, "only its own pedal releases it, got {still}");
        inst.cc(3, 64, 0);
        v1840_run(&inst, &p, 0.6);
        assert_eq!(v1840_peak(&v1840_run(&inst, &p, 0.1)), 0.0, "damped to true silence");
        crate::tune::set(back.0, back.1);
    }

    /// The script holds no recording, nothing names the old one, and the MIT
    /// notice of the model it adapts is complete and current.
    #[test]
    fn v1840_piano_is_the_mit_model_with_its_notice() {
        let file = |name: &str| BUNDLED.iter().find(|(n, _)| *n == name).unwrap().1;
        let piano = file("piano.rs");
        assert!(piano.len() < 32_000, "piano.rs carries data: {} bytes", piano.len());
        assert!(piano.lines().all(|l| l.len() < 200), "an embedded blob line");
        assert!(!piano.contains(concat!("Tim", "GM")) && !piano.contains("GPL"));
        assert!(piano.contains("Copyright (c) 2024 fan455"));
        let author = piano.lines().find(|l| l.trim_start().starts_with("author:")).unwrap();
        assert!(author.contains("fan455_piano_synthesis (MIT)"), "{author}");
        let tool = Path::new(env!("CARGO_MANIFEST_DIR")).join("tools").join("build_piano.py");
        assert!(!tool.exists(), "the sample-blob builder is retired");

        let notices = file("THIRD-PARTY-NOTICES.md");
        let at = notices.find("## fan455_piano_synthesis").expect("fan455 section");
        let sec = notices[at + 3..].split("\n## ").next().unwrap();
        let flat = sec.split_whitespace().collect::<Vec<_>>().join(" ");
        for need in [
            "`slooper/synths/piano.rs` adapts",
            "Copyright (c) 2024 fan455",
            "Permission is hereby granted, free of charge, to any person obtaining a copy",
            "The above copyright notice and this permission notice shall be included in all copies",
            "THE SOFTWARE IS PROVIDED \"AS IS\", WITHOUT WARRANTY OF ANY KIND",
            "OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.",
        ] {
            assert!(flat.contains(need), "fan455 notice lost: {need}");
        }
        assert!(!flat.contains("no longer shipped"), "the notice is current, not historical");
    }

    #[test]
    fn invalid_scripts_are_rejected_with_reasons() {
        let reg = test_registry("reject");
        std::fs::write(
            reg.dir().join("broken.rs"),
            "pub static DESC: u8 = 1; // no ABI at all",
        )
        .unwrap();
        let reg = Registry::open(reg.dir().to_path_buf());
        let errs = reg.errors();
        assert!(errs.iter().any(|(s, _)| s == "broken"), "errors: {errs:?}");
        assert!(!reg.stems().contains(&"broken".to_string()));
    }

    // ===================== v0.10 acceptance pins =====================

    fn v10_host_table(data: Vec<f32>, extra: usize) {
        let mut v: Vec<crate::assets::AssetData> = (0..extra + 1)
            .map(|_| std::sync::Arc::from(Vec::<f32>::new()))
            .collect();
        v[2] = std::sync::Arc::from(data);
        set_host_assets(std::sync::Arc::new(v), 48_000);
    }

    /// AC1.1: a note staged at sample 0 of the very first block must sound
    /// — the sampler syncs its buffer inside process(), and without priming
    /// the first note_on landed on an empty buffer (the "must re-select the
    /// synth for it to work" bug).
    #[test]
    fn v10_sampler_note_at_block_zero_is_not_dropped() {
        if !crate::fx::rustc_available() {
            return; // no compiler on this machine: nothing to exercise (W3 rule)
        }
        let reg = test_registry("v10-first-note");
        v10_host_table(vec![0.8f32; 900], 2);
        let inst = reg
            .create_instance("sampler", 48_000.0, &[2.0, 48.0, 1.0])
            .unwrap_or_else(|| panic!("sampler instance — errors: {:?}", reg.errors()));
        let mut ev = vec![(0u64, 3u8, 0u8, 60u8, 110u8), (40_000, 0, 0, 60, 0)];
        let mut out = vec![0f32; 48_000 / 4];
        crate::audio::render_midi_events(&inst, &mut ev, 0, out.len(), &mut out);
        let peak = out.iter().fold(0f32, |m, x| m.max(x.abs()));
        assert!(peak > 0.05, "first note dropped: peak {peak}");
    }

    /// AC1.2: re-recording / re-deriving a sample keeps its asset id — the
    /// sampler must notice the content moved and replay the NEW data
    /// (previously it kept the stale buffer until the synth was re-bound).
    #[test]
    fn v10_sampler_rereads_asset_when_content_moves() {
        if !crate::fx::rustc_available() {
            return; // no compiler on this machine: nothing to exercise (W3 rule)
        }
        let reg = test_registry("v10-stale");
        v10_host_table(vec![0.9f32; 900], 2);
        let inst = reg
            .create_instance("sampler", 48_000.0, &[2.0, 48.0, 1.0])
            .unwrap_or_else(|| panic!("sampler instance — errors: {:?}", reg.errors()));
        let render = |inst: &Instance| {
            let mut ev = vec![(0u64, 3u8, 0u8, 60u8, 110u8), (40_000, 0, 0, 60, 0)];
            let mut out = vec![0f32; 48_000 / 8];
            crate::audio::render_midi_events(inst, &mut ev, 0, out.len(), &mut out);
            out.iter().fold(0f32, |m, x| m.max(x.abs()))
        };
        let peak1 = render(&inst);
        assert!(peak1 > 0.5, "loud sample must render loud (peak {peak1})");

        // Same asset id, new contents (a quieter take).
        v10_host_table(vec![0.02f32; 700], 2);
        let peak2 = render(&inst);
        assert!(
            peak2 < peak1 / 10.0,
            "sampler replayed STALE data: old {peak1} vs new {peak2}"
        );

        // Nothing moved since: identical render (no re-copy churn).
        let peak3 = render(&inst);
        assert!(
            (peak3 - peak2).abs() < 1e-6,
            "stable table must not alter output"
        );
    }

    #[test]
    fn w3_synth_compile_sidecar_ext() {
        // W3 (WINDOWS-PORT): staging/poison names follow the target suffix.
        if !crate::fx::rustc_available() {
            return; // no compiler on this machine: nothing to exercise
        }
        let dir = std::env::temp_dir().join("sp-synth-w3");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join(format!("pin.{}", crate::paths::dylib_ext()));
        let bad = dir.join("bad.rs");
        std::fs::write(&bad, "fn broken( {").unwrap();
        let e = compile_synth(&bad, &out).unwrap_err();
        assert!(e.contains("compile failed"), "{e}");
        assert!(crate::paths::build_sidecar(&out, "failed").is_file());
        assert!(!out.is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ===================== W14 (WINDOWS-PORT) script-build pins =====================

    #[test]
    fn w14_synth_artifact_is_content_stamped() {
        // The artifact name folds CONTENT, not mtime: an identical re-seed
        // (fresh mtime) must reuse the file, and any content edit must
        // produce a FRESH name (so a rename can never target the mapped
        // old dll — the Windows death class this whole task removes).
        let dir = std::env::temp_dir().join("sp-synth-w14stamp");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("kick.rs");
        std::fs::write(&src, "// v1 identical\n").unwrap();
        let a = stamped_artifact(&dir, "kick", &src).unwrap();
        std::fs::write(&src, "// v1 identical\n").unwrap(); // same bytes, new mtime
        assert_eq!(
            stamped_artifact(&dir, "kick", &src).unwrap(),
            a,
            "same content must reuse the artifact"
        );
        std::fs::write(&src, "// v2 edited\n").unwrap();
        let b = stamped_artifact(&dir, "kick", &src).unwrap();
        assert_ne!(a, b, "edited content must build a FRESH name");
        // shape: flat in the build dir, `{stem}-` prefix, target suffix;
        // and the stem folds into the hash (same bytes, other stem ≠ collide).
        assert_eq!(a.parent().unwrap(), dir);
        let name = a.file_name().unwrap().to_string_lossy().into_owned();
        assert!(
            name.starts_with("kick-") && name.ends_with(&format!(".{}", crate::paths::dylib_ext())),
            "{name}"
        );
        assert_ne!(stamped_artifact(&dir, "snare", &src).unwrap(), b);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn w14_synth_edit_reloads_while_old_artifact_mapped() {
        // THE functional pin for the mapped-dll class: the loaded artifact
        // is LEAKED by design (repo never dlcloses), then the script is
        // edited. Under the pre-W14 fixed-name scheme every Windows rescan
        // after this died on "could not store …: Access is denied"; Linux
        // silently swapped the inode and never saw it.
        if !crate::fx::rustc_available() {
            return; // no compiler on this machine: nothing to exercise (W3 rule)
        }
        let dir = std::env::temp_dir().join("sp-synth-w14edit");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let tri = BUNDLED
            .iter()
            .find(|(n, _)| *n == "tri_osc.rs")
            .map(|(_, s)| (*s).to_string())
            .expect("tri_osc bundled");
        std::fs::write(dir.join("w14live.rs"), &tri).unwrap();
        let art = |stem_src: &Path| stamped_artifact(&cache_dir(), "w14live", stem_src);
        let first = art(&dir.join("w14live.rs")).unwrap();
        let reg = Registry::open(dir.clone());
        assert!(
            reg.create_instance("w14live", 48_000.0, &[]).is_some(),
            "custom script must load: errors {:?}",
            reg.errors()
        );
        // Edit the script (content change; the old artifact stays MAPPED).
        std::fs::write(dir.join("w14live.rs"), format!("{tri}\n// w14 edit\n")).unwrap();
        let second = art(&dir.join("w14live.rs")).unwrap();
        assert_ne!(first, second, "an edit must build a FRESH artifact name");
        let reg = Registry::open(dir.clone());
        assert!(
            reg.create_instance("w14live", 48_000.0, &[]).is_some(),
            "edited script must rebuild and load: errors {:?}",
            reg.errors()
        );
        assert!(
            second.is_file(),
            "the fresh artifact must exist after rescan"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn w14_script_compile_shape_pinned() {
        // Source pins over the seams the W14 design depends on. Span-scoped
        // (comment-stripped, needles built by concatenation) so pin text
        // can never self-match (W12e/W6 vacuity traps).
        let src = include_str!("synth.rs");
        let code: String = src
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        let between = |a: &str, b: &str| -> String {
            let i = code.find(a).unwrap_or_else(|| panic!("anchor {a} gone"));
            let j = code[i..]
                .find(b)
                .unwrap_or_else(|| panic!("end anchor {b} gone"));
            code[i..i + j].to_string()
        };
        let rescan = between("pub fn rescan", "fn stamped_artifact");
        let st_a = ["stamped_artifact(&build, &stem, &sr", "c"].concat();
        let nb = ["needs", "_build"].concat();
        assert!(rescan.contains(&st_a), "rescan must resolve via the stamp");
        assert!(!rescan.contains(&nb), "mtime-based rebuild is back");
        assert!(
            rescan.contains("if !lib.is_file()"),
            "artifact reuse is gone"
        );
        assert!(
            rescan.contains("prune_stale(&build, &stem, &lib)"),
            "stale artifact prune is gone"
        );
        let fallback = ["if !out.is", "_file()"].concat();
        for (start, end) in [
            ("fn compile_synth", "unsafe fn load_one"),
            ("fn compile_effect", "fn sanitize_crate_name"),
        ] {
            let s = if start == "fn compile_synth" {
                between(start, end)
            } else {
                let fxsrc = include_str!("fx.rs");
                let fxc: String = fxsrc
                    .lines()
                    .filter(|l| !l.trim_start().starts_with("//"))
                    .collect::<Vec<_>>()
                    .join("\n");
                let i = fxc.find(start).expect("fx compile gone");
                let j = fxc[i..].find(end).expect("fx end gone");
                fxc[i..i + j].to_string()
            };
            assert!(
                s.contains("if let Err(e) = std::fs::rename(&tmp, out)"),
                "{start}: rename must be fallible-checked"
            );
            assert!(
                s.contains(&fallback),
                "{start}: exists-fallback gone (W14 concurrent-build)"
            );
        }
    }

    // ===================== v2350: damaged builds =====================

    /// The bundled tri_osc under new names, compiled but not loaded: a build
    /// that is already mapped would hide the damage (and Windows would refuse
    /// to overwrite it).
    fn v2350_built(tag: &str, names: &[String], text: &str) -> (PathBuf, Vec<PathBuf>) {
        let dir = std::env::temp_dir().join(format!("sp-synth-v2350-{tag}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let libs = names
            .iter()
            .map(|n| {
                let src = dir.join(format!("{n}.rs"));
                std::fs::write(&src, text).unwrap();
                let lib = stamped_artifact(&cache_dir(), n, &src).unwrap();
                let _ = std::fs::remove_file(crate::paths::build_sidecar(&lib, "failed"));
                let _ = std::fs::remove_file(&lib);
                lib
            })
            .collect();
        Registry::prepare(&dir);
        (dir, libs)
    }

    #[test]
    fn v2350_synth_with_a_damaged_build_is_rebuilt_and_loads() {
        if !crate::fx::rustc_available() {
            return; // no compiler on this machine: nothing to exercise (W3 rule)
        }
        let tri = BUNDLED.iter().find(|(n, _)| *n == "tri_osc.rs").unwrap().1;
        let kinds = crate::scriptbuild::test_damage(&[1; 8192]).map(|(k, _)| k);
        let names = kinds.map(|k| format!("v2350{k}"));
        let (dir, libs) = v2350_built("damage", &names, tri);
        for (i, lib) in libs.iter().enumerate() {
            let good = std::fs::read(lib).expect("prepare() builds every script");
            std::fs::write(lib, &crate::scriptbuild::test_damage(&good)[i].1).unwrap();
        }
        let reg = Registry::open(dir.clone());
        for (name, lib) in names.iter().zip(&libs) {
            let inst = reg.create_instance(name, 48_000.0, &[]);
            assert!(inst.is_some(), "{name} must load: errors {:?}", reg.errors());
            assert!(!crate::scriptbuild::damaged(lib), "{name}: the file itself is replaced");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The script compiles, but its library needs a function nobody has, so
    /// the system refuses every build of it. (Windows refuses to link it.)
    #[cfg(target_os = "linux")]
    #[test]
    fn v2350_unloadable_synth_keeps_its_error_and_is_built_once() {
        if !crate::fx::rustc_available() {
            return;
        }
        let text = "extern \"C\" { fn v2350_nobody_has_this(); }\n#[no_mangle]\npub extern \"C\" fn slooper_synth_info() { unsafe { v2350_nobody_has_this() } }\n";
        let (dir, libs) = v2350_built("broken", &["v2350broken".into()], text);
        let built = || std::fs::metadata(&libs[0]).unwrap().modified().unwrap();
        let error = |reg: &Registry| {
            let e = reg.errors().into_iter().find(|(s, _)| s == "v2350broken").expect("listed").1;
            assert!(e.contains("v2350_nobody_has_this"), "{e}");
        };
        let mut reg = Registry::open(dir.clone());
        error(&reg);
        let once = built();
        for _ in 0..2 {
            reg.rescan();
            error(&reg);
            assert_eq!(built(), once, "an unloadable script is not rebuilt on every scan");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ===================== v248 acceptance pins (scriptbuild pool) =====================

    #[test]
    fn v248_synth_rescan_pool_mixed_builds_and_rejects() {
        // One rescan of a FOLDER-WITH-MISSING-ARTIFACTS exercises the pool
        // end-to-end: every healthy script builds + loads, the broken one
        // lands as a per-file rejection (identical entry semantics to the
        // old serial loop).
        if !crate::fx::rustc_available() {
            return; // no compiler on this machine: nothing to exercise (W3 rule)
        }
        let dir = std::env::temp_dir().join("sp-synth-v248pool");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let tri = BUNDLED
            .iter()
            .find(|(n, _)| *n == "tri_osc.rs")
            .map(|(_, s)| *s)
            .expect("tri_osc bundled");
        for name in ["v248a", "v248b", "v248c"] {
            std::fs::write(dir.join(format!("{name}.rs")), tri).unwrap();
        }
        std::fs::write(dir.join("v248broken.rs"), "fn broken( {").unwrap();
        // Drop any cached artifacts of THESE stems (shared cache_dir): the
        // pin must exercise the compile path, not a warm-cache fallback —
        // a warm cache silently masked a pairing sabotage in the battery.
        for name in ["v248a", "v248b", "v248c", "v248broken"] {
            if let Ok(p) = stamped_artifact(&cache_dir(), name, &dir.join(format!("{name}.rs"))) {
                let _ = std::fs::remove_file(&p);
            }
        }
        let reg = Registry::open(dir.clone());
        for name in ["v248a", "v248b", "v248c"] {
            assert!(
                reg.create_instance(name, 48_000.0, &[]).is_some(),
                "{name} must build on the pool and load: errors {:?}",
                reg.errors()
            );
        }
        let errs = reg.errors();
        assert!(
            errs.iter()
                .any(|(stem, why)| stem == "v248broken" && why.contains("compile failed")),
            "the broken script must land as a rejection: {errs:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v248_synth_global_compile_lock_retired() {
        // The process-global compile_lock serialized EVERY rustc build;
        // v248 replaced it with per-artifact locks (scriptbuild). Guards
        // the retirement (a resurrected global lock would silently
        // re-serialize the pool) AND the per-artifact wiring. Needles are
        // concat-split + comment-stripped so this test never self-matches
        // (W12e/v114 vacuity traps).
        let src = include_str!("synth.rs");
        let code: String = src
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        let gone = ["fn compile_", "lock("].concat();
        assert!(!code.contains(&gone), "the global compile_lock is back");
        let i = code
            .find("fn compile_synth")
            .expect("compile_synth anchor gone");
        let j = code[i..]
            .find("unsafe fn load_one")
            .expect("load_one anchor gone");
        let body = &code[i..i + j];
        let mk = ["compile_mutex", "_for("].concat();
        assert!(
            body.contains(&mk),
            "compile_synth must actively take the per-artifact build lock"
        );
    }

    // ===================== v51 acceptance pins (engine side) =====================
    //
    // Multi-sample key map: the host publishes per-instance slots
    // (asset id + root note) + a mode through SynthHostV1::load_map, and
    // the bundled sampler picks/weights/mixes them live. These pins render
    // the REAL script (compile + audio) — behavior specs, not mocks.

    /// Shared registry: the v51 pins all exercise the same bundled
    /// sampler, so they share one seed dir (built once per binary run —
    /// the compile cache keys on mtime, see needs_build).
    fn v51_registry() -> Registry {
        static ONCE: std::sync::Once = std::sync::Once::new();
        let dir = std::env::temp_dir().join("sp-synth-v51");
        ONCE.call_once(|| {
            let _ = std::fs::remove_dir_all(&dir);
        });
        std::env::set_var("SLOOPER_SYNTHS_DIR", &dir);
        Registry::open(dir.clone())
    }

    /// Asset 0 = a 200 Hz sine, asset 1 = an 800 Hz sine (100 ms), both at
    /// the instance rate so a note at its root plays the raw frequency.
    fn v51_tones() {
        let mk = |f: f64| -> Arc<[f32]> {
            (0..4800)
                .map(|i| (i as f64 * std::f64::consts::TAU * f / 48000.0).sin() as f32 * 0.5)
                .collect()
        };
        set_host_assets(Arc::new(vec![mk(200.0), mk(800.0)]), 48_000);
    }

    /// One note through the instance; returns the render for Goertzel.
    fn v51_render(inst: &Arc<Instance>, note: u8) -> Vec<f32> {
        let mut ev = vec![(0u64, 3u8, 0u8, note, 110u8), (40_000, 0, 0, note, 0)];
        let mut out = vec![0f32; 8192];
        crate::audio::render_midi_events(inst, &mut ev, 0, out.len(), &mut out);
        out
    }

    /// The sampler instance with unity gain and no map (legacy params).
    fn v51_sampler(reg: &Registry) -> Arc<Instance> {
        reg.create_instance("sampler", 48_000.0, &[0.0, 48.0, 1.0])
            .expect("sampler instance")
    }

    #[test]
    fn v51_sampler_map_cutoff_nearest_and_tie_down() {
        // AC3+AC4: roots 48 (200 Hz) and 54 (800 Hz). Closest wins; the
        // exact midpoint (51) plays the LOWER sample (round down); notes
        // outside the range play the extreme sample, never wrap.
        let reg = v51_registry();
        v51_tones();
        let inst = v51_sampler(&reg);
        inst.set_map_curve(&[(0, 48, 127), (1, 54, 127)], 0, 0);
        assert_eq!(inst.map_snapshot(), (vec![(0u32, 48u8, 127u8), (1, 54, 127)], 0, true));
        // A mapped sample plays at its ROOT pitch when the note equals the
        // root, so each case measures the TRANSPOSED frequency.
        let fsh =
            |base: f64, note: i32, root: i32| base * (2.0f64).powf((note - root) as f64 / 12.0);
        let dom = |note: u8, want: f64, off: f64| {
            let x = v51_render(&inst, note);
            let a = tone_power(&x, want, 48000.0, 512, 7680);
            let b = tone_power(&x, off, 48000.0, 512, 7680);
            assert!(
                a > 25.0 * b,
                "note {note}: wanted {want:.1} Hz (p {a}), off-freq {off:.1} leaked (p {b})"
            );
        };
        let n = |x: u8| x as i32;
        dom(48, fsh(200.0, n(48), 48), fsh(800.0, n(48), 54)); // at the low root
        dom(50, fsh(200.0, n(50), 48), fsh(800.0, n(50), 54)); // 2 vs 4 -> lower
        dom(52, fsh(800.0, n(52), 54), fsh(200.0, n(52), 48)); // 4 vs 2 -> upper
        dom(51, fsh(200.0, n(51), 48), fsh(800.0, n(51), 54)); // midpoint -> LOWER
        dom(40, fsh(200.0, n(40), 48), fsh(800.0, n(40), 54)); // below range
        dom(60, fsh(800.0, n(60), 54), fsh(200.0, n(60), 48)); // above range
    }

    #[test]
    fn v51_sampler_map_cutoff_equal_roots_first_wins() {
        // Two slots on the SAME root: the first-listed one wins
        // (deterministic, documented in the script).
        let reg = v51_registry();
        v51_tones();
        let inst = v51_sampler(&reg);
        inst.set_map_curve(&[(0, 48, 127), (1, 48, 127)], 0, 0);
        let x = v51_render(&inst, 48);
        let a = tone_power(&x, 200.0, 48000.0, 512, 7680);
        let b = tone_power(&x, 800.0, 48000.0, 512, 7680);
        assert!(a > 25.0 * b, "first slot must win a root tie: {a} vs {b}");
    }

    #[test]
    fn v51_sampler_map_crossfade_inverse_distance_mix() {
        // AC5 (the user's exact example): samples on A2 (45) and E3 (52),
        // note C3 (48) = 3 st above A2 and 4 below E3 -> A2 gets 4/7 of
        // the volume, E3 gets 3/7. Both are BENT to the note first:
        // A2's 200 Hz plays at 200*2^(3/12), E3's 800 Hz at 800*2^(-4/12).
        let reg = v51_registry();
        v51_tones();
        let inst = v51_sampler(&reg);
        inst.set_map_curve(&[(0, 45, 127), (1, 52, 127)], 1, 0);
        let x = v51_render(&inst, 48);
        let f_lo = 200.0 * (2.0f64).powf(3.0 / 12.0);
        let f_hi = 800.0 * (2.0f64).powf(-4.0 / 12.0);
        // Measure while BOTH shifted reads still sound (the +3 st sample
        // runs out first, at ~4030 frames) — equal window length for both,
        // or power would not be proportional to amplitude squared.
        let plo = line_power(&x, f_lo, 48000.0, 512, 3800);
        let phi = line_power(&x, f_hi, 48000.0, 512, 3800);
        assert!(
            plo > 5e4 && phi > 5e4,
            "both samples must sound: {plo} {phi}"
        );
        // Amplitude ratio 4/7 : 3/7 -> power ratio 16:9 = 1.78.
        let r = plo / phi;
        assert!(
            (r - 16.0 / 9.0).abs() < 0.5,
            "crossfade mix ratio off: power(lo/hi) {r}, wanted ~1.78 (4/7 vs 3/7)"
        );
    }

    #[test]
    fn v51_sampler_map_crossfade_exact_root_and_out_of_range() {
        // A note exactly on a root plays ONLY that sample; a note outside
        // the map range plays the single extreme sample (no phantom other
        // side to blend with).
        let reg = v51_registry();
        v51_tones();
        let inst = v51_sampler(&reg);
        inst.set_map_curve(&[(0, 45, 127), (1, 52, 127)], 1, 0);
        let x = v51_render(&inst, 45); // exact low root
        let a = tone_power(&x, 200.0, 48000.0, 512, 7680);
        let b = tone_power(&x, 800.0 * (2.0f64).powf(-7.0 / 12.0), 48000.0, 512, 7680);
        assert!(
            a > 25.0 * b,
            "exact root must silence the other side: {a} vs {b}"
        );
        let x = v51_render(&inst, 40); // below range -> lowest only
        let a = tone_power(&x, 200.0 * (2.0f64).powf(-5.0 / 12.0), 48000.0, 512, 7680);
        let b = tone_power(&x, 800.0 * (2.0f64).powf(-12.0 / 12.0), 48000.0, 512, 7680);
        assert!(
            a > 25.0 * b,
            "below range must play the lowest sample only: {a} vs {b}"
        );
    }

    #[test]
    fn v51_sampler_map_empty_falls_back_legacy_params_then_clear_is_silent() {
        // No map published -> legacy asset/root params rule (unchanged
        // v0.8/v0.10 behavior). After a map is published and then emptied,
        // the track is deliberately SILENT, not ghosted onto the params.
        let reg = v51_registry();
        v51_tones();
        let inst = v51_sampler(&reg); // params: asset 0, root 48
        let x = v51_render(&inst, 60); // +12 st -> 200 Hz at 400 Hz
        let a = tone_power(&x, 400.0, 48000.0, 512, 7680);
        let b = tone_power(&x, 800.0, 48000.0, 512, 7680);
        assert!(
            a > 25.0 * b,
            "legacy params must rule with no map: {a} vs {b}"
        );
        assert!(!inst.map_snapshot().2, "no map yet -> exists=false");

        inst.set_map_curve(&[(1, 60, 127)], 0, 0); // map up -> params ignored
        let x = v51_render(&inst, 60);
        let a = tone_power(&x, 800.0, 48000.0, 512, 7680);
        let b = tone_power(&x, 400.0, 48000.0, 512, 7680);
        assert!(a > 25.0 * b, "map must override the params: {a} vs {b}");

        inst.set_map_curve(&[], 0, 0); // map exists, zero slots -> silence
        let x = v51_render(&inst, 60);
        let peak = x.iter().fold(0f32, |m, s| m.max(s.abs()));
        assert!(peak < 1e-5, "cleared map must be silent, peak {peak}");
    }

    #[test]
    fn v51_sampler_map_live_edit_and_spawn_fresh_carries() {
        // AC7: a map edit lands on the SAME running instance (no rebind),
        // and a spawn_fresh (the audition path) carries the map+mode.
        let reg = v51_registry();
        v51_tones();
        let inst = v51_sampler(&reg);
        inst.set_map_curve(&[(0, 48, 127)], 0, 0);
        let x = v51_render(&inst, 48);
        assert!(
            tone_power(&x, 200.0, 48000.0, 512, 7680)
                > 25.0 * tone_power(&x, 800.0, 48000.0, 512, 7680),
            "first map must sound"
        );
        inst.set_map_curve(&[(1, 48, 127)], 0, 0); // swap sample on the fly
        let x = v51_render(&inst, 48);
        assert!(
            tone_power(&x, 800.0, 48000.0, 512, 7680)
                > 25.0 * tone_power(&x, 200.0, 48000.0, 512, 7680),
            "live map edit must change the NEXT render with no rebind"
        );
        // Spawn a fresh copy (audition/offline path) — map + mode ride.
        inst.set_map_curve(&[(0, 45, 127), (1, 52, 127)], 1, 0);
        let fresh = inst.spawn_fresh().expect("spawn_fresh");
        assert_eq!(
            fresh.map_snapshot(),
            (vec![(0u32, 45u8, 127u8), (1, 52, 127)], 1, true),
            "spawn_fresh must carry the map + crossfade mode"
        );
        let x = v51_render(&fresh, 48);
        let plo = line_power(&x, 200.0 * (2.0f64).powf(3.0 / 12.0), 48000.0, 512, 3800);
        let phi = line_power(&x, 800.0 * (2.0f64).powf(-4.0 / 12.0), 48000.0, 512, 3800);
        assert!(
            plo > 5e4 && phi > 5e4,
            "the copy must crossfade like the original"
        );
    }

    // ---- v52 R2: velocity LAYERS (several slots on one root) ----

    /// One note at a GIVEN velocity (v51_render is fixed at 110).
    fn v52_render(inst: &Arc<Instance>, note: u8, vel: u8) -> Vec<f32> {
        let mut ev = vec![(0u64, 3u8, 0u8, note, vel), (40_000, 0, 0, note, 0)];
        let mut out = vec![0f32; 8192];
        crate::audio::render_midi_events(inst, &mut ev, 0, out.len(), &mut out);
        out
    }

    #[test]
    fn v52_sampler_velocity_layers_cutoff_switches() {
        // Two layers on ONE root: asset 0 (200 Hz) answers at v<=40,
        // asset 1 (800 Hz) at v<=100. Cutoff SWITCHES on the velocity
        // axis; a note under every layer falls back to the lowest.
        let reg = v51_registry();
        v51_tones();
        let inst = v51_sampler(&reg);
        inst.set_map_curve(&[(1, 48, 100), (0, 48, 40)], 0, 0); // unsorted on purpose
        let dom = |x: &[f32], want: f64, off: f64| {
            let a = tone_power(x, want, 48000.0, 512, 7680);
            let b = tone_power(x, off, 48000.0, 512, 7680);
            assert!(a > 25.0 * b, "wanted {want:.0} Hz: {a} vs {b}");
        };
        dom(&v52_render(&inst, 48, 30), 200.0, 800.0); // under both -> lowest
        dom(&v52_render(&inst, 48, 60), 200.0, 800.0); // highest floor 40
        dom(&v52_render(&inst, 48, 110), 800.0, 200.0); // highest floor 100
    }

    #[test]
    fn v52_sampler_velocity_layers_crossfade_blends() {
        // Layers 40 and 100 on one root: note v=70 sits EXACTLY halfway,
        // so both layers sound with equal BLEND weight (pitch axis
        // untouched — exact root hit). Note v=20 is under every layer ->
        // lowest only.
        // v57 retarget: equal blend weight no longer means equal POWER —
        // each layer plays at its recorded dynamic as unity, so the note
        // over the vel-40 layer (200 Hz) is boosted 70/40 = 1.75x and the
        // one over vel-100 (800 Hz) cut to 70/100 = 0.7x: amplitude ratio
        // 2.5, POWER ratio 6.25. (Was: r ~ 1.0 under note/127 gain.)
        let reg = v51_registry();
        v51_tones();
        let inst = v51_sampler(&reg);
        inst.set_map_curve(&[(0, 48, 40), (1, 48, 100)], 1, 0);
        let x = v52_render(&inst, 48, 70);
        let p0 = tone_power(&x, 200.0, 48000.0, 512, 3800);
        let p1 = tone_power(&x, 800.0, 48000.0, 512, 3800);
        assert!(p0 > 5e4 && p1 > 5e4, "both layers must sound: {p0} {p1}");
        let r = p0 / p1;
        assert!(
            (r - 6.25).abs() < 1.2,
            "v57 unity-reference blend: power ratio ~6.25, got {r}"
        );
        let x = v52_render(&inst, 48, 20);
        let p0 = tone_power(&x, 200.0, 48000.0, 512, 7680);
        let p1 = tone_power(&x, 800.0, 48000.0, 512, 7680);
        assert!(p0 > 25.0 * p1, "under all layers -> lowest only: {p0} {p1}");
    }

    // ---- v396 (card t_377c8451): the EDO sampler contract ----
    //
    // User report 2026-12-14: the sampler "doesn't play nicely with non-12
    // EDO at all, and plays incorrect pitches, samples, or both." These pins
    // pin the contract at 24- and 19-EDO through the REAL bundled script:
    //   * the ROOT key sounds its own sample natively (rate 1.0, any EDO);
    //   * one EDO octave (N steps) closes at exactly +12 st (2x);
    //   * a one-step offset fans by 12/N semitones — the 12-EDO answer is
    //     an OFF frequency the pin rejects;
    //   * zone law is the 12-EDO law: nearest root wins, the exact midpoint
    //     plays the LOWER sample (affine-invariant: the physical midpoint
    //     IS the pitch midpoint under any EDO).
    // 12-EDO bit-identity stays owned by v164_tune_n12_bitexact + the
    // v51/v52 pins above (they run at the default tuning).

    /// 1-second 200/800 Hz tones — the long buffer keeps the Goertzel
    /// window narrow enough to resolve one 19-EDO step (~7.4 Hz at 200 Hz).
    fn v396_tones() {
        let mk = |f: f64| -> Arc<[f32]> {
            (0..96_000)
                .map(|i| (i as f64 * std::f64::consts::TAU * f / 48_000.0).sin() as f32 * 0.5)
                .collect()
        };
        set_host_assets(Arc::new(vec![mk(200.0), mk(800.0)]), 48_000);
    }

    /// One held note (vel 110) over 48k samples; the measure window
    /// [512, 40_000) sits inside the sustain, before the release ramp.
    fn v396_render(inst: &Arc<Instance>, note: u8) -> Vec<f32> {
        let mut ev = vec![(0u64, 3u8, 0u8, note, 110u8), (40_000, 0, 0, note, 0)];
        let mut out = vec![0f32; 48_000];
        crate::audio::render_midi_events(inst, &mut ev, 0, out.len(), &mut out);
        out
    }

    /// The render must be DOMINATED by `want` Hz: an absolute floor (a
    /// silent render can never pass vacuously) plus a 25x power margin
    /// against every off frequency (the v51 law, wide window).
    fn v396_dom(x: &[f32], want: f64, offs: &[f64], ctx: &str) {
        let a = tone_power(x, want, 48000.0, 512, 40_000);
        assert!(a > 1e4, "{ctx}: {want:.2} Hz must SOUND (p {a:.3e})");
        for &off in offs {
            let b = tone_power(x, off, 48000.0, 512, 40_000);
            assert!(
                a > 25.0 * b,
                "{ctx}: wanted {want:.2} Hz (p {a:.3e}), off {off:.2} leaked (p {b:.3e})"
            );
        }
    }

    #[test]
    fn v396_edo_sampler_24edo_root_native_and_zone_laws() {
        let back = crate::tune::get();
        crate::tune::set(24, 60);
        if !crate::fx::rustc_available() {
            crate::tune::set(back.0, back.1);
            return;
        }
        let reg = v51_registry();
        v396_tones();
        let inst = v51_sampler(&reg);
        // The v51 map: roots 48 (200 Hz) and 54 (800 Hz), hard cutoff.
        inst.set_map_curve(&[(0, 48, 127), (1, 54, 127)], 0, 0);
        // LAW 1 — the root key sounds its OWN sample natively, any EDO.
        v396_dom(&v396_render(&inst, 48), 200.0, &[800.0], "24-EDO note 48 = root");
        v396_dom(&v396_render(&inst, 54), 800.0, &[200.0], "24-EDO note 54 = root");
        // LAW 2 — one step = half a semitone at 24-EDO (2 steps = 1 st):
        // key 46 (2 below root 48) plays the 200 Hz sample at -1 st.
        // The 12-EDO answer (-2 st = 178.17) and the wrong slot (599.03)
        // are both rejected.
        v396_dom(
            &v396_render(&inst, 46),
            200.0 * 2.0f64.powf(-1.0 / 12.0),
            &[178.1746, 599.0333],
            "24-EDO note 46 = -1 st, lower root",
        );
        // Key 56 (2 above root 54): 847.70; 12-EDO answer 898.09.
        v396_dom(
            &v396_render(&inst, 56),
            800.0 * 2.0f64.powf(1.0 / 12.0),
            &[898.0895, 251.9809],
            "24-EDO note 56 = +1 st, upper root",
        );
        // LAW 3 — the exact midpoint (51) plays the LOWER sample at
        // +1.5 st (3 steps): 218.10. The 12-EDO midpoint answer (3 st =
        // 237.84) and the wrong slot (733.60) are both rejected.
        v396_dom(
            &v396_render(&inst, 51),
            200.0 * 2.0f64.powf(1.5 / 12.0),
            &[237.8414, 733.6034],
            "24-EDO midpoint -> lower",
        );
        crate::tune::set(back.0, back.1);
    }

    #[test]
    fn v396_edo_sampler_24edo_octave_closes_and_steps_fan() {
        let back = crate::tune::get();
        crate::tune::set(24, 60);
        if !crate::fx::rustc_available() {
            crate::tune::set(back.0, back.1);
            return;
        }
        let reg = v51_registry();
        v396_tones();
        let inst = v51_sampler(&reg);
        // Single slot at root 60: the fan is unambiguous.
        inst.set_map_curve(&[(0, 60, 127)], 0, 0);
        v396_dom(&v396_render(&inst, 60), 200.0, &[400.0], "24-EDO root native");
        // One EDO octave (24 steps) = exactly +12 st = 2x — the octave
        // closes where the 12-EDO keyboard would still be a 9th below.
        v396_dom(&v396_render(&inst, 84), 400.0, &[800.0], "24-EDO EDO octave = 2x");
        // One step above the root: +50c = 205.95. The 12-EDO answer
        // (+100c = 211.86) and native (200) are both rejected.
        v396_dom(
            &v396_render(&inst, 61),
            200.0 * 2.0f64.powf(0.5 / 12.0),
            &[211.8649, 200.0],
            "24-EDO one step = +50c",
        );
        crate::tune::set(back.0, back.1);
    }

    #[test]
    fn v396_edo_sampler_19edo_steps_fan_and_zones() {
        let back = crate::tune::get();
        crate::tune::set(19, 60);
        if !crate::fx::rustc_available() {
            crate::tune::set(back.0, back.1);
            return;
        }
        let reg = v51_registry();
        v396_tones();
        let inst = v51_sampler(&reg);
        // Single slot at root 60: 19 steps = one EDO octave = exactly 2x
        // (the 12-EDO answer would be 19 st = 599.32).
        inst.set_map_curve(&[(0, 60, 127)], 0, 0);
        v396_dom(&v396_render(&inst, 60), 200.0, &[400.0], "19-EDO root native");
        v396_dom(&v396_render(&inst, 79), 400.0, &[599.3241], "19-EDO EDO octave = 2x");
        // One step: +63.16c = 207.43. The 12-EDO answer (211.86) and
        // native (200) are both rejected — the tightest discrimination
        // the pin makes (4.4 Hz / 7.4 Hz at a 39.5k-sample window).
        v396_dom(
            &v396_render(&inst, 61),
            200.0 * 2.0f64.powf((12.0 / 19.0) / 12.0),
            &[211.8649, 200.0],
            "19-EDO one step = +63c",
        );
        // Two-slot zone law: roots 60 (200) / 72 (800). The physical
        // midpoint 66 IS the pitch midpoint (affine) -> LOWER sample at
        // +3.79 st = 248.94; wrong slot 642.73 and the 12-EDO answer
        // (6 st = 282.84) are both rejected.
        let inst2 = v51_sampler(&reg);
        inst2.set_map_curve(&[(0, 60, 127), (1, 72, 127)], 0, 0);
        v396_dom(&v396_render(&inst2, 60), 200.0, &[800.0], "19-EDO low root native");
        v396_dom(&v396_render(&inst2, 72), 800.0, &[200.0], "19-EDO high root native");
        v396_dom(
            &v396_render(&inst2, 66),
            200.0 * 2.0f64.powf((6.0 * 12.0 / 19.0) / 12.0),
            &[642.7289, 282.8427],
            "19-EDO midpoint -> lower",
        );
        crate::tune::set(back.0, back.1);
    }

    #[test]
    fn v396_edo_sampler_crossfade_weights_are_affine_invariant() {
        // Crossfade under 24-EDO: roots 45 (200) / 52 (800), note 48
        // sits at physical fraction 3/7 — the SAME fraction in pitch space
        // (vnote is affine), so the v51 mix law (4/7 : 3/7 amplitude,
        // power 16:9) must hold with the EDO pitches: lo at +1.5 st
        // (218.10), hi at -2 st (712.72).
        let back = crate::tune::get();
        crate::tune::set(24, 60);
        if !crate::fx::rustc_available() {
            crate::tune::set(back.0, back.1);
            return;
        }
        let reg = v51_registry();
        v396_tones();
        let inst = v51_sampler(&reg);
        inst.set_map_curve(&[(0, 45, 127), (1, 52, 127)], 1, 0);
        let x = v396_render(&inst, 48);
        let f_lo = 200.0 * 2.0f64.powf(1.5 / 12.0);
        let f_hi = 800.0 * 2.0f64.powf(-2.0 / 12.0);
        // The 2-second tone buffers outlast the whole render, so the
        // WIDE window is valid here (the v51 pin's 3800 cap exists only
        // for its 100 ms buffers) — and the wide window is what makes
        // the 12-EDO discrimination below resolvable: the lo EDO pitch
        // (218.10) sits 19.7 Hz from the 12-EDO answer (237.84), which
        // is 1.35 Goertzel bins at 3288 samples but 16 bins here.
        let plo = tone_power(&x, f_lo, 48000.0, 512, 40_000);
        let phi = tone_power(&x, f_hi, 48000.0, 512, 40_000);
        assert!(plo > 5e4 && phi > 5e4, "both samples must sound: {plo} {phi}");
        let r = plo / phi;
        assert!(
            (r - 16.0 / 9.0).abs() < 0.5,
            "24-EDO crossfade mix must equal the 12-EDO law: power ratio {r}, wanted ~1.78"
        );
        // The 12-EDO pitches must NOT be what sounds: a sampler that
        // ignored EDO would put the energy there (lo: +3 st = 237.84;
        // hi: -4 st = 634.96 — both far from the EDO answers).
        let p_lo_12 = tone_power(&x, 237.8414, 48000.0, 512, 40_000);
        let p_hi_12 = tone_power(&x, 634.9632, 48000.0, 512, 40_000);
        assert!(plo > 25.0 * p_lo_12, "lo must be the EDO pitch: {plo} vs {p_lo_12}");
        assert!(phi > 25.0 * p_hi_12, "hi must be the EDO pitch: {phi} vs {p_hi_12}");
        crate::tune::set(back.0, back.1);
    }

    #[test]
    fn v396_edo_sampler_velocity_layers_at_a_non_default_edo_root() {
        // The card's explicit ask: EDO ROOT != 60 (here A4 = 69) AND
        // velocity layers. The EDO root CANCELS in the sampler's pitch
        // law — semis = vnote(note) - vnote(slot_root) = (note -
        // slot_root)·12/N — so the root only re-anchors the LABELS,
        // never the sample pitch; the layer law (velocity axis) is
        // tuning-free by construction. Both halves pinned together:
        // 24-EDO root 69, layers vel 40 (200 Hz) / 100 (800 Hz) on root
        // 60, hard cutoff.
        let back = crate::tune::get();
        crate::tune::set(24, 69);
        if !crate::fx::rustc_available() {
            crate::tune::set(back.0, back.1);
            return;
        }
        let reg = v51_registry();
        v396_tones();
        let inst = v51_sampler(&reg);
        inst.set_map_curve(&[(0, 60, 40), (1, 60, 100)], 0, 0);
        // Layer choice on the velocity axis (the 12-EDO law, untouched):
        // cutoff picks the HIGHEST layer at/below the note velocity —
        // vel 30 is under every layer -> the lowest (40); vel 110 -> the
        // 100 layer (the v52 cutoff law, verbatim).
        let ev = |note: u8, vel: u8| {
            let mut e = vec![(0u64, 3u8, 0u8, note, vel), (40_000, 0, 0, note, 0)];
            let mut o = vec![0f32; 48_000];
            crate::audio::render_midi_events(&inst, &mut e, 0, o.len(), &mut o);
            o
        };
        // Root key at vel 30: the 200 Hz layer, NATIVE (rate 1.0 — the
        // root always sounds its sample natively, any EDO, any root).
        v396_dom(&ev(60, 30), 200.0, &[800.0, 211.8649], "root69 vel30 = 200 native");
        // Root key at vel 110: the 800 Hz layer, native.
        v396_dom(&ev(60, 110), 800.0, &[200.0, 898.0895], "root69 vel110 = 800 native");
        // One step above the root at vel 30: +50c on the 200 layer
        // (205.95); the 12-EDO answer (211.86) and the other layer are
        // both rejected.
        v396_dom(
            &ev(61, 30),
            200.0 * 2.0f64.powf(0.5 / 12.0),
            &[211.8649, 800.0],
            "root69 one step = +50c on the soft layer",
        );
        // Two steps above at vel 110: +1 st on the 800 layer (847.70);
        // the 12-EDO answer (+2 st = 898.09) rejected.
        v396_dom(
            &ev(62, 110),
            800.0 * 2.0f64.powf(1.0 / 12.0),
            &[898.0895, 200.0],
            "root69 two steps = +1 st on the loud layer",
        );
        crate::tune::set(back.0, back.1);
    }

    // ---- v100 (card t_52aa65b1): scripted synths must HEAR glide bends ----
    // The glide lane bakes 14-bit pitch bends (kind 5, lsb/msb) that the
    // engine used to drop at both scripted dispatch arms. These pins drive
    // the REAL scripts through the event protocol only — a flat render vs a
    // 0 -> +12 st baked ramp — and measure a zero-crossing (pitch) proxy.

    /// Positive-going zero crossings = whole cycles (pitch proxy).
    fn v100_cycles(x: &[f32]) -> usize {
        x.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count()
    }

    /// Render a held note under a bend ramp: `st_at(frac)` semitones at the
    /// ramp fraction, baked dense (every 10 ms) exactly like `bake_seg`
    /// (step 8 ticks at 120 BPM) and encoded via the editor's st_to_bend.
    fn v100_glide_render(inst: &std::sync::Arc<Instance>, note: u8, st_at: &dyn Fn(f32) -> f32) -> Vec<f32> {
        let mut ev: Vec<(u64, u8, u8, u8, u8)> = vec![(0u64, 3u8, 0u8, note, 110u8)];
        for i in 0..=100 {
            let frac = i as f32 / 100.0;
            let raw = crate::midipat::st_to_bend(st_at(frac));
            ev.push((
                (960 + i * 480) as u64,
                5u8,
                0u8,
                (raw & 0x7F) as u8,
                ((raw >> 7) & 0x7F) as u8,
            ));
        }
        ev.push((47_000, 0, 0, note, 0));
        let mut out = vec![0f32; 48_000];
        crate::audio::render_midi_events(inst, &mut ev, 0, out.len(), &mut out);
        out
    }

    #[test]
    fn v100_baked_glide_audible_on_scripted_sampler() {
        if !crate::fx::rustc_available() {
            return; // no compiler on this machine: nothing to exercise (W3 rule)
        }
        let reg = v51_registry();
        // Asset 0: 2 s of 200 Hz sine at half amplitude — long enough that
        // the glide window lands inside a SUSTAINED sample playback.
        let sine: Arc<[f32]> = (0..96_000)
            .map(|i| (i as f64 * std::f64::consts::TAU * 200.0 / 48_000.0).sin() as f32 * 0.5)
            .collect();
        set_host_assets(Arc::new(vec![sine]), 48_000);
        let inst = reg
            .create_instance("sampler", 48_000.0, &[0.0, 48.0, 1.0])
            .expect("sampler instance (legacy params: asset 0, root 48, gain 1)");
        let flat = v100_glide_render(&inst, 48, &|_| 0.0);
        let up = v100_glide_render(&inst, 48, &|f| 12.0 * f);
        assert_ne!(flat, up, "baked bends never reached the scripted sampler (kind 5 dropped)");
        let late = |x: &[f32]| v100_cycles(&x[38_400..48_000]) as f64;
        let (cf, cu) = (late(&flat), late(&up));
        assert!(cf >= 30.0, "flat window must carry audible cycles: {cf}");
        let r = cu / cf;
        // Ramp ends at +12 st; the late window averages ~+10.8 st -> x1.87.
        assert!(
            r > 1.55 && r < 2.4,
            "baked 0->12 st glide must near-double the late-window pitch \
             (expect ~1.87): got {r:.3} (flat {cf} -> up {cu})"
        );
    }

    #[test]
    fn v100_baked_glide_audible_on_bundled_piano() {
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry();
        let inst = reg.create_instance("piano", 48_000.0, &[]).expect("bundled piano instance");
        let flat = v100_glide_render(&inst, 57, &|_| 0.0);
        let up = v100_glide_render(&inst, 57, &|f| 12.0 * f);
        assert_ne!(flat, up, "baked bends never reached the bundled piano (kind 5 dropped)");
        // Measure DURING the sample's audible life (zones do not loop: the
        // note is silent after ~1-2 s) and late enough into the ramp that a
        // flat render cannot pass: empirically ~1.6x here, vs ~1.25x in an
        // early window (mid-ramp physics, not a bug) and 1.0x in silence.
        let win = |x: &[f32]| v100_cycles(&x[19_200..28_800]) as f64;
        let (cf, cu) = (win(&flat), win(&up));
        assert!(cf >= 20.0, "piano must still sound in the measure window: {cf}");
        let r = cu / cf;
        assert!(
            r > 1.3 && r < 2.8,
            "glide must audibly raise the bundled piano's pitch: got {r:.3} \
             (flat {cf} -> up {cu})"
        );
    }

    // v101 (pb-2): THE render A/B pin the pb-1 spike promised — a
    // per-note PITCH CURVE (control points, not a hand-fed sweep) must
    // drive the scripted render through the REAL v167 carrier: the
    // sample-accurate `pattern_curve_events` generator → kind-7 events →
    // ABI bend(). Both polarities: curve ON vs no curve (flat control
    // with identical timing), plus shape proof: the curve bows UP to
    // +12 st mid-note and back DOWN by the end — a linear-sweep
    // regression would raise the LATE window, this must raise the MID
    // one and drop below flat at the end.

    fn v101_curve_render(reg: &crate::synth::Registry, synth: &str, note: u8, curved: bool) -> Vec<f32> {
        let mut pat = crate::midipat::Pattern::new(120);
        if curved {
            pat.note_bends.push(crate::midipat::NoteBend::new(vec![
                (0.0, -1200.0),
                (0.5, 1200.0),
                (1.0, -1200.0),
            ]));
        }
        pat.notes.push(crate::midipat::Note {
            ch: 0,
            note,
            vel: 110,
            press: 0,
            start: 0,
            len: 960,
            bend: if curved { Some(0) } else { None },
        });
        pat.bake_bends();
        // v167 (pbc-1): the audible lane NEVER carries owned curves —
        // the real carrier is the sample-accurate kind-7 generator used
        // below (the v167_curve_* pins assert the carrier law itself).
        assert!(pat.lane_bends().next().is_none(), "v167: lane excludes owned curves");
        assert_eq!(pat.curve_regions().is_empty(), !curved, "curve owns its note window");
        let inst = reg
            .create_instance(synth, 48_000.0, if synth == "sampler" { &[0.0, 48.0, 1.0] } else { &[] })
            .expect("scripted instance");
        let mut ev: Vec<(u64, u8, u8, u8, u8)> = vec![(0u64, 3u8, 0u8, note, 110u8)];
        if curved {
            ev.extend(crate::audio::pattern_curve_events(&pat, 48_000));
        }
        ev.push((47_000, 0, 0, note, 0));
        let mut out = vec![0f32; 48_000];
        crate::audio::render_midi_events(&inst, &mut ev, 0, out.len(), &mut out);
        out
    }

    #[test]
    fn v101_pitch_curve_drives_scripted_sampler_render() {
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry();
        let sine: Arc<[f32]> = (0..96_000)
            .map(|i| (i as f64 * std::f64::consts::TAU * 200.0 / 48_000.0).sin() as f32 * 0.5)
            .collect();
        set_host_assets(Arc::new(vec![sine]), 48_000);
        let flat = v101_curve_render(&reg, "sampler", 48, false);
        let curve = v101_curve_render(&reg, "sampler", 48, true);
        assert_ne!(flat, curve, "per-note pitch curve never reached the scripted sampler render");
        let win = |x: &[f32], a: usize, b: usize| v100_cycles(&x[a..b]) as f64;
        // MID window (t .40-.60): curve peaks at +12 st there -> ~2x flat.
        let (mf, mc) = (win(&flat, 19_200, 28_800), win(&curve, 19_200, 28_800));
        // END window (t .80-1.0): curve is back at -12 st -> ~0.5x flat.
        let (ef, ec) = (win(&flat, 38_400, 48_000), win(&curve, 38_400, 48_000));
        eprintln!("v101 A/B sampler: mid {mf} -> {mc} ({:.3}x), end {ef} -> {ec} ({:.3}x)", mc / mf, ec / ef);
        assert!(mf >= 30.0, "flat control must carry cycles: {mf}");
        assert!(mc / mf > 1.5, "MID must climb ~2x: got {:.3}", mc / mf);
        // MEASURED ladder: end window averages 0.725x (window mean of a
        // down-ramp, not the endpoint math) — flat regression = 1.0.
        assert!(ec / ef < 0.80, "END must fall below flat (~0.72x measured): got {:.3}", ec / ef);
        // The SHAPE: a bake that ignored the middle control point would not
        // drop from MID to END like this up-and-down curve does.
        assert!(ec / mc < 0.45, "END must fall well below MID (dome shape): got {:.3}", ec / mc);
    }

    #[test]
    fn v101_pitch_curve_drives_bundled_piano_render() {
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry();
        let flat = v101_curve_render(&reg, "piano", 57, false);
        let curve = v101_curve_render(&reg, "piano", 57, true);
        assert_ne!(flat, curve, "pitch curve never reached the bundled piano render");
        let win = |x: &[f32], a: usize, b: usize| v100_cycles(&x[a..b]) as f64;
        let (mf, mc) = (win(&flat, 19_200, 28_800), win(&curve, 19_200, 28_800));
        eprintln!("v101 A/B piano: mid {mf} -> {mc} ({:.3}x)", mc / mf);
        assert!(mf >= 20.0, "piano must sound in the measure window: {mf}");
        assert!(mc / mf > 1.3, "curve must raise the piano's mid-window pitch: got {:.3}", mc / mf);
    }

    /// Third-party scripts compiled against synth_api.rs ABI 1 must keep
    /// loading (append-only doctrine, same rule as the fx ABI ladder), and
    /// an unknown ABI must still be REJECTED.
    #[test]
    #[ignore = "slow-tier: compiles two scripts with rustc (~20 s)"]
    fn v100_legacy_abi1_script_still_loads_and_bogus_rejected() {
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry(); // seeds bundled + writes synth_api.rs
        std::fs::write(
            reg.dir().join("v100_legacy_v1.rs"),
            r#"
include!("synth_api.rs");
extern "C" fn cr(_sr: f64, _h: *const SynthHostV1) -> *mut core::ffi::c_void {
    core::ptr::NonNull::dangling().as_ptr()
}
extern "C" fn de(_s: *mut core::ffi::c_void) {}
extern "C" fn no(_s: *mut core::ffi::c_void, _c: u8, _n: u8, _v: u8) {}
extern "C" fn nf(_s: *mut core::ffi::c_void, _c: u8, _n: u8) {}
extern "C" fn ao(_s: *mut core::ffi::c_void) {}
extern "C" fn cc(_s: *mut core::ffi::c_void, _c: u8, _n: u8, _v: u8) {}
extern "C" fn pr(_s: *mut core::ffi::c_void, _c: u8, _v: u8) {}
extern "C" fn po(_s: *mut core::ffi::c_void, _o: *mut f32, _n: usize, _p: *const f32) {}
pub static DESC: SynthInfoV1 = SynthInfoV1 {
    abi: SLOOPER_SYNTH_ABI,
    name: b"legacy-one\0".as_ptr() as *const core::ffi::c_char,
    author: core::ptr::null(),
    description: core::ptr::null(),
    n_params: 0,
    params: core::ptr::null(),
    create: cr, destroy: de, note_on: no, note_off: nf, all_off: ao,
    cc: cc, press: pr, process: po,
};
#[no_mangle]
pub extern "C" fn slooper_synth_info() -> *const SynthInfoV1 {
    &DESC
}
"#,
        )
        .unwrap();
        std::fs::write(
            reg.dir().join("v100_bogus_abi.rs"),
            r#"
include!("synth_api.rs");
extern "C" fn cr(_sr: f64, _h: *const SynthHostV1) -> *mut core::ffi::c_void {
    core::ptr::NonNull::dangling().as_ptr()
}
extern "C" fn de(_s: *mut core::ffi::c_void) {}
extern "C" fn no(_s: *mut core::ffi::c_void, _c: u8, _n: u8, _v: u8) {}
extern "C" fn nf(_s: *mut core::ffi::c_void, _c: u8, _n: u8) {}
extern "C" fn ao(_s: *mut core::ffi::c_void) {}
extern "C" fn cc(_s: *mut core::ffi::c_void, _c: u8, _n: u8, _v: u8) {}
extern "C" fn pr(_s: *mut core::ffi::c_void, _c: u8, _v: u8) {}
extern "C" fn po(_s: *mut core::ffi::c_void, _o: *mut f32, _n: usize, _p: *const f32) {}
pub static DESC: SynthInfoV1 = SynthInfoV1 {
    abi: 99,
    name: b"bogus-abi\0".as_ptr() as *const core::ffi::c_char,
    author: core::ptr::null(),
    description: core::ptr::null(),
    n_params: 0,
    params: core::ptr::null(),
    create: cr, destroy: de, note_on: no, note_off: nf, all_off: ao,
    cc: cc, press: pr, process: po,
};
#[no_mangle]
pub extern "C" fn slooper_synth_info() -> *const SynthInfoV1 {
    &DESC
}
"#,
        )
        .unwrap();
        let reg = Registry::open(reg.dir().to_path_buf());
        assert!(reg.desc("v100_legacy_v1").is_some(), "ABI 1 script must still load after the v2 bump");
        assert!(reg.create_instance("v100_legacy_v1", 48_000.0, &[]).is_some());
        assert!(reg.desc("v100_bogus_abi").is_none(), "ABI 99 must be rejected");
        assert!(reg.create_instance("v100_bogus_abi", 48_000.0, &[]).is_none());
    }

    // ---- v106 (card t_a4df161f): poly aftertouch must REACH scripted
    // synths. The five kind-4 arms used to be a documented drop (decision
    // (a) of v104 shipped only the hosting half). ABI v3 (SynthInfoV3 +
    // slooper_synth_info_v3) adds poly_at(s, ch, note, val-raw-0..=127);
    // the ladder must degrade for v1/v2 and for a mis-stamped v3.

    /// One staged render of the probe scripts: optional poly-AT event at
    /// offset 960, window measured 4800..19200 (probe tone = 200 Hz).
    fn v106_probe_render(
        inst: &std::sync::Arc<Instance>,
        kind4: Option<(u8, u8, u8)>,
        kind5: Option<u16>,
    ) -> f64 {
        let mut ev: Vec<(u64, u8, u8, u8, u8)> = vec![(0u64, 3, 0, 48, 110)];
        if let Some((ch, note, val)) = kind4 {
            ev.push((960, 4, ch, note, val));
        }
        if let Some(raw) = kind5 {
            ev.push((960, 5, 0, (raw & 0x7F) as u8, ((raw >> 7) & 0x7F) as u8));
        }
        ev.push((47_000, 0, 0, 48, 0));
        let mut out = vec![0f32; 19_200];
        crate::audio::render_midi_events(inst, &mut ev, 0, out.len(), &mut out);
        tone_power(&out, 200.0, 48_000.0, 4_800, 19_200)
    }

    /// Shared boilerplate of the two probe scripts (v1 table + one-voice
    /// 200 Hz tone gated by `amp`; each script supplies `callbacks`).
    const V106_PROBE_HEAD: &str = r#"
include!("synth_api.rs");
use core::ffi::c_void;
struct P { sr: f64, ph: f64, on: bool, amp: f64 }
extern "C" fn cr(sr: f64, _h: *const SynthHostV1) -> *mut c_void {
    Box::into_raw(Box::new(P { sr, ph: 0.0, on: false, amp: 0.0 })) as *mut c_void
}
extern "C" fn de(s: *mut c_void) {
    if !s.is_null() { drop(unsafe { Box::from_raw(s as *mut P) }); }
}
extern "C" fn no(s: *mut c_void, _c: u8, _n: u8, v: u8) {
    let p = unsafe { &mut *(s as *mut P) };
    p.on = v > 0;
    p.amp = 0.0;
}
extern "C" fn nf(s: *mut c_void, _c: u8, _n: u8) { unsafe { &mut *(s as *mut P) }.on = false; }
extern "C" fn ao(s: *mut c_void) { unsafe { &mut *(s as *mut P) }.on = false; }
extern "C" fn cc(_s: *mut c_void, _c: u8, _n: u8, _v: u8) {}
extern "C" fn pr(_s: *mut c_void, _c: u8, _v: u8) {}
"#;

    /// Targeting proof script: valid cumulative v3. poly_at answers ONLY
    /// the exact (ch=1, note=61) live voice with amp = val/127 — so the
    /// render proves channel, note AND pressure byte independently.
    const V106_PROBE_V3: &str = r#"
extern "C" fn bd(_s: *mut c_void, _c: u8, _st: f32) {}
extern "C" fn pa(s: *mut c_void, ch: u8, note: u8, val: u8) {
    let p = unsafe { &mut *(s as *mut P) };
    p.amp = if p.on && ch == 1 && note == 61 { val as f64 / 127.0 } else { 0.0 };
}
extern "C" fn po(s: *mut c_void, out: *mut f32, n: usize, _p: *const f32) {
    let p = unsafe { &mut *(s as *mut P) };
    let out = unsafe { core::slice::from_raw_parts_mut(out, n) };
    let step = (std::f64::consts::TAU * 200.0 / p.sr) as f64;
    for o in out.iter_mut() {
        *o += (p.ph.sin() * 0.5 * p.amp) as f32;
        p.ph += step;
        if p.ph > std::f64::consts::TAU { p.ph -= std::f64::consts::TAU; }
    }
}
pub static DESC: SynthInfoV1 = SynthInfoV1 {
    abi: SLOOPER_SYNTH_ABI,
    name: b"v106-probe-v3\0".as_ptr() as *const core::ffi::c_char,
    author: core::ptr::null(),
    description: core::ptr::null(),
    n_params: 0, params: core::ptr::null(),
    create: cr, destroy: de, note_on: no, note_off: nf, all_off: ao,
    cc: cc, press: pr, process: po,
};
#[no_mangle]
pub extern "C" fn slooper_synth_info() -> *const SynthInfoV1 { &DESC }
static DESC_V3: SynthInfoV3 = SynthInfoV3 { abi: SLOOPER_SYNTH_ABI_V3, bend: bd, poly_at: pa };
#[no_mangle]
pub extern "C" fn slooper_synth_info_v3() -> *const SynthInfoV3 { &DESC_V3 }
"#;

    /// Ladder-proof script: a VALID v2 table (bend lifts amp to 0.5) plus
    /// a MIS-STAMPED v3 table (abi: 77 — poly_at would lift amp to 1.0).
    /// The host must trust the stamp: poly_at stays unwired, bend works.
    const V106_PROBE_BOGUS3: &str = r#"
extern "C" fn bd(s: *mut c_void, _c: u8, st: f32) {
    let p = unsafe { &mut *(s as *mut P) };
    if st > 0.1 { p.amp = 0.5; }
}
extern "C" fn pa(s: *mut c_void, _c: u8, _n: u8, _v: u8) {
    unsafe { &mut *(s as *mut P) }.amp = 1.0;
}
extern "C" fn po(s: *mut c_void, out: *mut f32, n: usize, _p: *const f32) {
    let p = unsafe { &mut *(s as *mut P) };
    let out = unsafe { core::slice::from_raw_parts_mut(out, n) };
    let step = (std::f64::consts::TAU * 200.0 / p.sr) as f64;
    for o in out.iter_mut() {
        *o += (p.ph.sin() * 0.5 * p.amp) as f32;
        p.ph += step;
        if p.ph > std::f64::consts::TAU { p.ph -= std::f64::consts::TAU; }
    }
}
pub static DESC: SynthInfoV1 = SynthInfoV1 {
    abi: SLOOPER_SYNTH_ABI,
    name: b"v106-bogus3\0".as_ptr() as *const core::ffi::c_char,
    author: core::ptr::null(),
    description: core::ptr::null(),
    n_params: 0, params: core::ptr::null(),
    create: cr, destroy: de, note_on: no, note_off: nf, all_off: ao,
    cc: cc, press: pr, process: po,
};
#[no_mangle]
pub extern "C" fn slooper_synth_info() -> *const SynthInfoV1 { &DESC }
static DESC_V2: SynthInfoV2 = SynthInfoV2 { abi: SLOOPER_SYNTH_ABI_V2, bend: bd };
#[no_mangle]
pub extern "C" fn slooper_synth_info_v2() -> *const SynthInfoV2 { &DESC_V2 }
static DESC_V3: SynthInfoV3 = SynthInfoV3 { abi: 77, bend: bd, poly_at: pa };
#[no_mangle]
pub extern "C" fn slooper_synth_info_v3() -> *const SynthInfoV3 { &DESC_V3 }
"#;

    /// Channel, note and the raw pressure byte must all arrive intact at
    /// a valid v3 script; a mis-stamped v3 must degrade to v2 (bend on,
    /// poly_at off) — the v100 ladder discipline one rung higher.
    #[test]
    #[ignore = "slow-tier: compiles two probe scripts with rustc (~20 s)"]
    fn v106_abi_v3_ladder_guards() {
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry();
        std::fs::write(
            reg.dir().join("v106_probe_v3.rs"),
            format!("{V106_PROBE_HEAD}{V106_PROBE_V3}"),
        )
        .unwrap();
        std::fs::write(
            reg.dir().join("v106_bogus3.rs"),
            format!("{V106_PROBE_HEAD}{V106_PROBE_BOGUS3}"),
        )
        .unwrap();
        let reg = Registry::open(reg.dir().to_path_buf());

        // -- valid v3: the callback must observe ch/note/val.
        let a = reg
            .create_instance("v106_probe_v3", 48_000.0, &[])
            .expect("probe v3 instance");
        let full = v106_probe_render(&a, Some((1, 61, 127)), None);
        let half = v106_probe_render(&a, Some((1, 61, 64)), None);
        let wrong_note = v106_probe_render(&a, Some((1, 62, 127)), None);
        let wrong_ch = v106_probe_render(&a, Some((2, 61, 127)), None);
        let none = v106_probe_render(&a, None, None);
        eprintln!(
            "v106 targeting: full {full:.1} half {half:.1} wrong-note {wrong_note:.1} \
             wrong-ch {wrong_ch:.1} none {none:.1}"
        );
        assert!(full > 1e3, "correctly-targeted poly-AT must open the tone: {full}");
        assert!(none < 10.0, "no AT must stay silent: {none}");
        assert!(wrong_note < full / 100.0, "wrong note must NOT open the tone: {wrong_note}");
        assert!(wrong_ch < full / 100.0, "wrong channel must NOT open the tone: {wrong_ch}");
        let r = full / half.max(1e-9);
        assert!(
            r > 3.0 && r < 5.0,
            "pressure must arrive as the raw byte (127 vs 64 = ~4x power): got {r:.2}"
        );

        // -- mis-stamped v3: poly_at unwired, v2 bend still wired.
        let b = reg
            .create_instance("v106_bogus3", 48_000.0, &[])
            .expect("bogus-v3 instance");
        let at = v106_probe_render(&b, Some((1, 61, 127)), None);
        let bend = v106_probe_render(&b, None, Some(crate::midipat::st_to_bend(6.0)));
        eprintln!("v106 ladder bogus3: at {at:.1} bend {bend:.1}");
        assert!(at < 10.0, "a mis-stamped v3 table must NOT wire poly_at: {at}");
        assert!(bend > 1e2, "the v2 bend must survive a bogus v3 export: {bend}");
    }

    /// Contract change (same-commit retarget, the v103 bend-4 precedent):
    /// this v100 guard pinned the scripted poly-AT DROP on the bundled
    /// sampler; v106 moved the subject to bundled `drums` — the last v1
    /// script. v136 completes the bundled v3 migration, so the subject
    /// moves again: a dedicated v1-ONLY probe script (tone oscillator, no
    /// v2/v3 table) keeps the "clean, audio-invisible, panic-free drop"
    /// alive for every third-party script the ladder must degrade for.
    /// Fresh instances per render: the probe's phase is instance state, so
    /// two renders on ONE instance could never be byte-equal. The audible
    /// half lives in v106_pressure_audible_on_bundled_scripts + v136_*.
    #[test]
    #[ignore = "slow-tier: compiles a v1-only probe script with rustc (~10 s)"]
    fn v100_poly_aftertouch_still_dropped_cleanly() {
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry(); // seeds bundled + writes synth_api.rs
        std::fs::write(
            reg.dir().join("v136_v1_subject.rs"),
            format!(
                "{}{}",
                V106_PROBE_HEAD,
                r#"
extern "C" fn po(s: *mut c_void, out: *mut f32, n: usize, _p: *const f32) {
    let p = unsafe { &mut *(s as *mut P) };
    let out = unsafe { core::slice::from_raw_parts_mut(out, n) };
    let step = (std::f64::consts::TAU * 200.0 / p.sr) as f64;
    for o in out.iter_mut() {
        if p.on { *o += (p.ph.sin() * 0.25) as f32; }
        p.ph += step;
        if p.ph > std::f64::consts::TAU { p.ph -= std::f64::consts::TAU; }
    }
}
pub static DESC: SynthInfoV1 = SynthInfoV1 {
    abi: SLOOPER_SYNTH_ABI,
    name: b"v136-v1-subject\0".as_ptr() as *const core::ffi::c_char,
    author: core::ptr::null(),
    description: core::ptr::null(),
    n_params: 0, params: core::ptr::null(),
    create: cr, destroy: de, note_on: no, note_off: nf, all_off: ao,
    cc: cc, press: pr, process: po,
};
#[no_mangle]
pub extern "C" fn slooper_synth_info() -> *const SynthInfoV1 { &DESC }
"#
            ),
        )
        .unwrap();
        let reg = Registry::open(reg.dir().to_path_buf());
        let render = |with_at: bool| -> Vec<f32> {
            let inst = reg
                .create_instance("v136_v1_subject", 48_000.0, &[])
                .expect("v1-only probe instance");
            let mut ev: Vec<(u64, u8, u8, u8, u8)> = vec![(0u64, 3u8, 0u8, 48u8, 110u8)];
            if with_at {
                for i in 0..=100 {
                    ev.push((960 + (i * 480) as u64, 4u8, 0u8, 48u8, (i % 128) as u8));
                }
            }
            ev.push((47_000, 0, 0, 48, 0));
            let mut out = vec![0f32; 48_000];
            crate::audio::render_midi_events(&inst, &mut ev, 0, out.len(), &mut out);
            out
        };
        let plain = render(false);
        let with_at = render(true);
        assert!(
            plain.iter().any(|x| x.abs() > 0.01),
            "v1 subject must actually sound for this guard"
        );
        assert_eq!(plain, with_at, "poly-AT must stay invisible to v1 scripts (no callback)");
    }

    /// The user-visible half: every bundled script that speaks v3 must
    /// HEAR pressure — held note, AT 127 vs no AT: window power rises by
    /// the designed ~2.25x (amp x1.5). Sabotage: drop poly_at from a
    /// script (or the probe from the host) and that stem goes red.
    ///
    /// Drums speaks v3 too (v136, card t_d28458f1) but stays OUT of this
    /// list ON PURPOSE: its AT laws are class-based expression — a CHOKE
    /// for open hats/crash/ride (window power FALLS), a filter-corner
    /// climb for hats/snare/clap, head tension for kick/tom — none is a
    /// power lift. Its audible-and-targeted proof is the v136_* family.
    #[test]
    fn v106_pressure_audible_on_bundled_scripts() {
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry();
        let sine: Arc<[f32]> = (0..96_000)
            .map(|i| (i as f64 * std::f64::consts::TAU * 200.0 / 48_000.0).sin() as f32 * 0.5)
            .collect();
        set_host_assets(Arc::new(vec![sine]), 48_000);
        // granular joins v134: its AT law is density (x2 spawn at 127 ->
        // ~1.87 power lift on overlapping grains, not the x1.5-amp stems'
        // 2.25) — still comfortably inside this window.
        for stem in ["additive", "fm", "granular", "pad", "piano", "pluck", "sampler", "tri_osc"] {
            let params: &[f32] = if stem == "sampler" { &[0.0, 48.0, 1.0] } else { &[] };
            let render = |at: bool| -> f64 {
                // FRESH instance per round: pluck seeds its noise per
                // voice slot, and the slot round-robin would make an
                // A/B on one instance unequal-conditions (measured 2.85).
                let inst = reg
                    .create_instance(stem, 48_000.0, params)
                    .unwrap_or_else(|| panic!("{stem} instance"));
                let mut ev: Vec<(u64, u8, u8, u8, u8)> =
                    vec![(0u64, 3u8, 0u8, 48u8, 110u8)];
                if at {
                    for i in 0..=40 {
                        ev.push((960 + (i * 480) as u64, 4u8, 0u8, 48u8, 127));
                    }
                }
                ev.push((47_000, 0, 0, 48, 0));
                let mut out = vec![0f32; 48_000];
                crate::audio::render_midi_events(&inst, &mut ev, 0, out.len(), &mut out);
                let w = 14_400..48_000;
                out[w.clone()].iter().map(|x| (*x as f64) * (*x as f64)).sum::<f64>()
                    / (48_000 - 14_400) as f64
            };
            let (plain, at) = (render(false), render(true));
            eprintln!("v106 {stem}: plain {plain:.6} at {at:.6} ratio {:.2}", at / plain.max(1e-12));
            assert!(plain > 1e-6, "{stem}: control render must actually sound: {plain}");
            let r = at / plain;
            assert!(
                r > 1.7 && r < 3.0,
                "{stem}: poly-AT at 127 must lift sustained power ~2.25x, got {r:.2} \
                 (plain {plain:.6} at {at:.6})"
            );
        }
    }

    // ---- v134 (card t_5a1658c9): the granular bundle dropped note
    // velocity on the floor and never joined the ABI v2/v3 ladder, so the
    // piano-roll velocity, GLIDE and poly-AT lanes were all silent on a
    // granular track. These pins drive the REAL bundled script through the
    // event protocol only: the velocity law must hold EXACTLY (grains keep
    // their untouched RNG stream, so A/B power ratios are law-precise), a
    // baked glide ramp must bend the live cloud, and pressure must
    // thicken + brighten ONLY the pressured voice.

    /// v134 assets: 0 = 2.5 s of 200 Hz sine (velocity/glide/density
    /// measures), 1 = 220 Hz tone + deterministic LCG noise — brightness
    /// needs broadband material; a pure tone carries no HF to pre-emphasise.
    fn v134_assets() {
        let sine: Arc<[f32]> = (0..120_000)
            .map(|i| (i as f64 * std::f64::consts::TAU * 200.0 / 48_000.0).sin() as f32 * 0.5)
            .collect();
        let tone_noise: Arc<[f32]> = (0..120_000)
            .map(|i| {
                let t = i as f64 / 48_000.0;
                let h = (i as u32).wrapping_mul(2_654_435_761);
                let noise = (h as f64 / u32::MAX as f64) * 2.0 - 1.0;
                (((2.0 * std::f64::consts::TAU * 220.0 * t).sin() + noise) * 0.25) as f32
            })
            .collect();
        set_host_assets(Arc::new(vec![sine, tone_noise]), 48_000);
    }

    /// One granular render through the real event protocol. FRESH instance
    /// per call: the grain RNG re-seeds at create, so same-schedule renders
    /// are byte-comparable and the velocity A/B compares pure gain laws.
    /// `at_note` stages poly-AT (kind 4) as (note, val) across the same
    /// dense schedule every AT round uses (block-split parity: the engine
    /// batches sample-accurately, so the CONTROL must carry the same event
    /// ticks with val=0 = "pressure released"); `bend_up` bakes a dense
    /// 0→+12 st GLIDE ramp (kind 5) like `v100_glide_render`.
    fn v134_render(
        reg: &Registry,
        vel: u8,
        at_note: Option<(u8, u8)>,
        bend_up: bool,
        asset: u32,
    ) -> Vec<f32> {
        let inst = reg
            .create_instance("granular", 48_000.0, &[asset as f32])
            .expect("granular instance");
        let mut ev: Vec<(u64, u8, u8, u8, u8)> = vec![(0u64, 3u8, 0u8, 48u8, vel)];
        if let Some((n, val)) = at_note {
            for i in 0..=40 {
                ev.push((960 + (i * 480) as u64, 4u8, 0u8, n, val));
            }
        }
        if bend_up {
            for i in 0..=100 {
                let raw = crate::midipat::st_to_bend(12.0 * i as f32 / 100.0);
                ev.push((
                    (960 + (i * 480) as u64),
                    5u8,
                    0u8,
                    (raw & 0x7F) as u8,
                    ((raw >> 7) & 0x7F) as u8,
                ));
            }
        }
        ev.push((47_000, 0, 0, 48, 0));
        let mut out = vec![0f32; 48_000];
        crate::audio::render_midi_events(&inst, &mut ev, 0, out.len(), &mut out);
        out
    }

    fn v134_power(x: &[f32], a: usize, b: usize) -> f64 {
        x[a..b].iter().map(|v| (*v as f64) * (*v as f64)).sum::<f64>() / (b - a) as f64
    }

    /// R1: velocity drives grain gain by (vel/127)^1.3 — and because the
    /// law multiplies the untouched RNG grain draw, the sustained-power
    /// ratio vel64/vel127 must sit on (64/127)^2.6 EXACTLY (±3%). vel=1 is
    /// the card's floor case: >=30 dB below vel=127 (measured -55 dB).
    #[test]
    fn v134_velocity_lane_scales_grain_gain() {
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry();
        v134_assets();
        let p = |vel: u8| v134_power(&v134_render(&reg, vel, None, false, 0), 14_400, 48_000);
        let (p127, p64, p1) = (p(127), p(64), p(1));
        let ratio = p64 / p127;
        let expect = (64.0f64 / 127.0).powf(2.6); // (v^1.3)^2 — power law
        eprintln!(
            "v134 vel: p127 {p127:.6} p64 {p64:.6} p1 {p1:.3e} ratio {ratio:.5} expect {expect:.5}"
        );
        assert!(p127 > 1e-5, "vel-127 control render must actually sound: {p127}");
        assert!(
            (ratio / expect - 1.0).abs() < 0.03,
            "velocity must scale grain gain by (vel/127)^1.3: power ratio \
             vel64/vel127 = {ratio:.5}, expected {expect:.5}"
        );
        let d1 = 10.0 * (p1 / p127).log10();
        assert!(d1 < -30.0, "vel=1 must sink >=30 dB under vel=127: got {d1:.1} dB");
    }

    /// R2: the GLIDE lane reaches the cloud — a baked 0→+12 st ramp raises
    /// the late-window pitch proxy of a held note (v100 harness discipline:
    /// zero-crossing cycles of the sine-asset grain stream).
    #[test]
    fn v134_glide_lane_bends_grain_pitch() {
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry();
        v134_assets();
        let flat = v134_render(&reg, 110, None, false, 0);
        let up = v134_render(&reg, 110, None, true, 0);
        assert_ne!(flat, up, "baked bends never reached granular (v3 bend unwired)");
        let late = |x: &[f32]| v100_cycles(&x[38_400..48_000]) as f64;
        let (cf, cu) = (late(&flat), late(&up));
        eprintln!("v134 glide: late cycles {cf} -> {cu} ratio {:.3}", cu / cf);
        assert!(cf >= 10.0, "flat control must carry audible cycles in the late window: {cf}");
        let r = cu / cf;
        assert!(
            r > 1.5 && r < 2.4,
            "0->+12 st glide must near-double the cloud's late pitch: got {r:.3}"
        );
    }

    /// R3: poly-AT lives AND targets. Density: AT=127 doubles the held
    /// voice's spawn rate -> measurable sustained-power lift on the sine
    /// asset. Targeting: AT on a non-held note must be BYTE-INVISIBLE
    /// (same RNG stream, untouched voice law). Brightness: the per-grain
    /// pre-emphasis must raise the HF-vs-total tilt on broadband material.
    #[test]
    fn v134_poly_at_lane_density_brightness_and_targeting() {
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry();
        v134_assets();
        let plain = v134_render(&reg, 110, None, false, 0);
        let at = v134_render(&reg, 110, Some((48, 127)), false, 0);
        let (pw, pa) = (v134_power(&plain, 14_400, 48_000), v134_power(&at, 14_400, 48_000));
        let r = pa / pw;
        eprintln!("v134 at density: {pw:.6} -> {pa:.6} ratio {r:.3}");
        assert!(pw > 1e-6, "control render must actually sound: {pw}");
        assert!(
            r > 1.5 && r < 2.6,
            "poly-AT at 127 must thicken the cloud (density x2 -> power lift): \
             got {r:.3} (plain {pw:.6} at {pa:.6})"
        );
        // Targeting, event-schedule-matched: AT 127 on a NON-held note must
        // behave EXACTLY like val=0 (pressure released, per the v3 contract
        // "a val of 0 is pressure released, NOT silence") — byte-identical
        // output proves the pressure byte was matched against voices, not
        // applied wholesale, and that 0 never mutes the cloud.
        let wrong = v134_render(&reg, 110, Some((49, 127)), false, 0);
        let rel = v134_render(&reg, 110, Some((49, 0)), false, 0);
        assert!(
            wrong == rel,
            "poly-AT on a NON-held note must not touch the held cloud \
             (must equal the val=0 release twin byte-for-byte)"
        );
        let tilt = |x: &[f32]| -> f64 {
            let hf: f64 = x[14_400..48_000]
                .windows(2)
                .map(|d| (d[1] as f64 - d[0] as f64).powi(2))
                .sum::<f64>()
                / (48_000 - 14_400 - 1) as f64;
            hf / v134_power(x, 14_400, 48_000)
        };
        let nplain = v134_render(&reg, 110, None, false, 1);
        let nat = v134_render(&reg, 110, Some((48, 127)), false, 1);
        let (tp, ta) = (tilt(&nplain), tilt(&nat));
        eprintln!("v134 at brightness tilt: {tp:.4} -> {ta:.4} ratio {:.3}", ta / tp);
        assert!(
            ta / tp > 1.5,
            "pressure must brighten the cloud (HF tilt must climb): {tp:.4} -> {ta:.4}"
        );
    }

    // ---- v136 (card t_d28458f1): the drums bundle stayed on ABI v1, so
    // the v100 GLIDE lane and the v106 poly-AT lane were silently dead on
    // drum tracks while every melodic sibling answered them. These pins
    // drive the REAL bundled script through the event protocol only.
    // Drums state is sample-exact (per-sample voice updates, integer event
    // ticks), so byte-identity assertions are valid for the targeting half.

    /// One drums render through the real event protocol. FRESH instance per
    /// call. `at_note` stages poly-AT (kind 4) at (note, val) on the same
    /// dense schedule the AT rounds use (960 + 480*i, like the v106 guard);
    /// pass val=0 for the schedule-matched "pressure released" control, so
    /// event-block-splitting parity is guaranteed between rounds.
    fn v136_drums_render(reg: &Registry, note: u8, at_note: Option<(u8, u8)>) -> Vec<f32> {
        let inst = reg
            .create_instance("drums", 48_000.0, &[])
            .expect("bundled drums instance");
        let mut ev: Vec<(u64, u8, u8, u8, u8)> = vec![(0u64, 3u8, 0u8, note, 110u8)];
        if let Some((n, val)) = at_note {
            for i in 0..=40 {
                ev.push((960 + (i * 480) as u64, 4u8, 0u8, n, val));
            }
        }
        ev.push((47_000, 0, 0, note, 0));
        let mut out = vec![0f32; 48_000];
        crate::audio::render_midi_events(&inst, &mut ev, 0, out.len(), &mut out);
        out
    }

    fn v136_power(x: &[f32], a: usize, b: usize) -> f64 {
        x[a..b].iter().map(|v| (*v as f64) * (*v as f64)).sum::<f64>() / (b - a) as f64
    }

    /// R1: the GLIDE lane reaches the kit — a baked 0->+12 st ramp near-
    /// doubles the late-window pitch of a held pitched TOM (note 60, the
    /// card's "pitched TOM row") and the kick body (note 36). v100 harness
    /// discipline: dense st_to_bend ramp + zero-crossing cycles late.
    #[test]
    fn v136_glide_lane_bends_tom_and_kick_pitch() {
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry();
        for (note, name) in [(60u8, "tom"), (36u8, "kick")] {
            let inst = reg.create_instance("drums", 48_000.0, &[]).expect("drums");
            let flat = v100_glide_render(&inst, note, &|_| 0.0);
            let inst = reg.create_instance("drums", 48_000.0, &[]).expect("drums");
            let up = v100_glide_render(&inst, note, &|f| 12.0 * f);
            assert_ne!(flat, up, "baked bends never reached drums ({name})");
            let late = |x: &[f32]| v100_cycles(&x[38_400..48_000]) as f64;
            let (cf, cu) = (late(&flat), late(&up));
            eprintln!(
                "v136 glide {name} note {note}: late cycles {cf} -> {cu} ratio {:.3}",
                cu / cf
            );
            assert!(cf >= 6.0, "{name}: flat control must carry late cycles: {cf}");
            let r = cu / cf;
            assert!(
                r > 1.5 && r < 2.4,
                "0->+12 st glide must near-double the {name}'s late pitch: got {r:.3}"
            );
        }
    }

    /// R2a: pressure CHOKES the ringing cymbals — open hat (46), crash (55)
    /// and ride (51) held under AT 127 vs the schedule-matched val-0 twin:
    /// power over the AUDIBLE span (0.1..0.4 s — the open hat retires at
    /// ~0.81 s, so a late window would measure decay arithmetic, not the
    /// law) collapses with tau/(1+3*at) = 4x faster decay — yet the AT
    /// render stays non-silent (a pressure is not a mute).
    #[test]
    fn v136_poly_at_choke_open_hat_crash_ride() {
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry();
        // Per-note (ratio window, never-mute floor window): the open hat
        // retires ~0.81 s and rings quietly, the crash rings 2.5 s and its
        // choke only separates LATE, the ride sits between them.
        for (note, ra, rb, fa, fb) in [
            (46u8, 4_800usize, 19_200usize, 960usize, 4_800usize),
            (55, 38_400, 48_000, 4_800, 19_200),
            (51, 19_200, 43_200, 4_800, 19_200),
        ] {
            let plain = v136_drums_render(&reg, note, Some((note, 0)));
            let at = v136_drums_render(&reg, note, Some((note, 127)));
            let (pw, pa) = (v136_power(&plain, ra, rb), v136_power(&at, ra, rb));
            let (pe, ae) = (v136_power(&plain, fa, fb), v136_power(&at, fa, fb));
            let r = pa / pw;
            eprintln!(
                "v136 at-choke note {note}: {pw:.3e} -> {pa:.3e} ratio {r:.4} | \
                 floor early {pe:.3e} -> {ae:.3e}"
            );
            assert!(pw > 1e-7, "note {note} control render must actually sound: {pw}");
            assert!(
                r < 0.3,
                "poly-AT at 127 must choke the ring of note {note} (tau shortens 4x): \
                 got ratio {r:.4} (plain {pw:.6} at {pa:.6})"
            );
            // Never-mute, RELATIVE floor: the first ~0.1 s is before the
            // choke law bites hard, so even at full pressure the attack
            // must keep >=1% of the control power (a mute goes to 0).
            assert!(
                ae > 0.01 * pe,
                "choke must damp, never mute note {note}: early {pe:.3e} -> {ae:.3e}"
            );
        }
    }

    /// R2b: head tension — pressed kick (36) and pitched tom (60) climb in
    /// pitch exactly x1.25 at full pressure, measured as late-window zc
    /// cycles against the schedule-matched val-0 twin.
    #[test]
    fn v136_poly_at_tension_pitches_tom_and_kick() {
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry();
        for (note, name) in [(60u8, "tom"), (36u8, "kick")] {
            let rel = v136_drums_render(&reg, note, Some((note, 0)));
            let at = v136_drums_render(&reg, note, Some((note, 127)));
            // 0.3..1.0 s: wide enough that zc quantisation (±0.5 cycle)
            // cannot move the measured ratio off 1.25 by more than ~0.04.
            let late = |x: &[f32]| v100_cycles(&x[14_400..48_000]) as f64;
            let (c0, c1) = (late(&rel), late(&at));
            eprintln!(
                "v136 at-tension {name}: late cycles {c0} -> {c1} ratio {:.3}",
                c1 / c0
            );
            assert!(c0 >= 6.0, "{name} control must carry late cycles: {c0}");
            let r = c1 / c0;
            assert!(
                r > 1.12 && r < 1.4,
                "poly-AT 127 must raise the {name} pitch by the x1.25 head-tension law: \
                 got {r:.3} ({c0} -> {c1} cycles)"
            );
        }
    }

    /// R2c: brightness — a pressed closed hat (42: HF pre-emphasis at full
    /// pressure) and a pressed clap (37: noise bandpass 1250 -> 2250 Hz)
    /// raise the HF-vs-total tilt of the hit vs the val-0 twin. (A DC-
    /// block-corner law was tried first and is PROVABLY tilt-blind on this
    /// material — measured 1.004 — so brightness rides the proven v134
    /// pre-emphasis instead; threshold 1.2 sits between the law-off
    /// sabotage value 1.0 and the measured ~1.45.)
    #[test]
    fn v136_poly_at_brightens_hat_and_clap() {
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry();
        // Window covers the full audible hit (hat tail is ~0.1 s); the
        // ratio floor 1.3 is set after measuring the law (hat x1.5 cutoff
        // -> ~1.45, clap BP x1.8 -> ~2.0) so sabotage (law off = 1.0)
        // fails with a wide margin and libm drift cannot reach it.
        let tilt = |x: &[f32]| -> f64 {
            let hf: f64 = x[480..12_000]
                .windows(2)
                .map(|d| (d[1] as f64 - d[0] as f64).powi(2))
                .sum::<f64>()
                / (12_000 - 480 - 1) as f64;
            hf / v136_power(x, 480, 12_000)
        };
        for (note, name) in [(42u8, "hat"), (37u8, "clap")] {
            let rel = v136_drums_render(&reg, note, Some((note, 0)));
            let at = v136_drums_render(&reg, note, Some((note, 127)));
            let (tp, ta) = (tilt(&rel), tilt(&at));
            eprintln!(
                "v136 at-bright {name}: tilt {tp:.4} -> {ta:.4} ratio {:.3}",
                ta / tp
            );
            assert!(tp > 1e-6, "{name} control must carry HF energy: {tp}");
            assert!(
                ta / tp > 1.2,
                "poly-AT 127 must brighten the {name} (HF tilt must climb): \
                 {tp:.4} -> {ta:.4}"
            );
        }
    }

    /// R3: pressure is per-note. AT 127 on a NON-held note must be byte-
    /// identical to NO events at all (drums is sample-exact, so block
    /// splits at the event ticks are audio-irrelevant), and the val-0 twin
    /// on the held note must also be byte-identical — a released pressure
    /// is the normal kit, never silence and never a retrigger. The held-
    /// note 127 render must differ (targeting is not a no-op).
    #[test]
    fn v136_poly_at_targets_notes_and_release_is_never_silence() {
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry();
        let plain = v136_drums_render(&reg, 46, None);
        let rel = v136_drums_render(&reg, 46, Some((46, 0)));
        let wrong = v136_drums_render(&reg, 46, Some((49, 127)));
        assert!(
            plain.iter().any(|x| x.abs() > 0.01),
            "open hat control render must actually sound"
        );
        assert_eq!(
            plain, rel,
            "poly-AT val 0 must not alter the sound (released pressure = normal kit)"
        );
        assert_eq!(
            plain, wrong,
            "poly-AT on a NON-held note must not touch the kit (byte-identity vs no-AT)"
        );
        let at = v136_drums_render(&reg, 46, Some((46, 127)));
        assert_ne!(plain, at, "the held voice's pressure must be heard (targeting is not a no-op)");
    }

    // ---- v137 (card t_3bd30160): the retire budgets hard-gated voices
    // mid-tail (CRASH|RIDE 2.0*dec+0.5 vs tau 1.5*dec = a crash silenced
    // at 1.47*tau ~ -13 dB, instant zero, no fade). The bundle now retires
    // at 7 time constants of each kind's slowest envelope component with
    // an 8 ms linear fade to exact zero. Pins below use the absolute-window
    // dBFS method (dsp-audio-probe); HEAD is the negative control for R1+R2.

    /// One drums render of a HELD note (no note_off — a cymbal release
    /// chokes in 20 ms and would mask the retire behavior), chosen decay,
    /// `secs` long. params positional: gain, tune, decay (rest defaults).
    fn v137_drums_held(reg: &Registry, note: u8, decay: f32, secs: f64) -> Vec<f32> {
        let inst = reg
            .create_instance("drums", 48_000.0, &[0.9, 0.0, decay])
            .expect("bundled drums instance");
        let mut ev: Vec<(u64, u8, u8, u8, u8)> = vec![(0u64, 3u8, 0u8, note, 110u8)];
        let mut out = vec![0f32; (48_000.0 * secs) as usize];
        crate::audio::render_midi_events(&inst, &mut ev, 0, out.len(), &mut out);
        out
    }

    /// R1: at the decay slider's TOP (2.5) the old budget (2.0*dec+0.5 =
    /// 5.5 s, while tau = 1.5*dec = 3.75 s) zeroed a held crash mid-ring.
    /// The tail must still AUDIBLY ring at the old gate's window, and be
    /// below an absolute floor only past the new 7*tau budget (26.258 s).
    /// HEAD control: silent at 5.5 s (gate already fired) -> this pin fails.
    #[test]
    fn v137_crash_tail_survives_old_retire_gate() {
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry();
        let x = v137_drums_held(&reg, 55, 2.5, 27.5);
        let sr = 48_000usize;
        let p_ctl = v136_power(&x, sr / 2, sr);
        // Window STRICTLY after the old hard gate (2.0*dec+0.5 = 5.508 s):
        // HEAD's voice is already zero there -> this assertion fails on HEAD,
        // the negative control. The new budget rings on through it.
        let p_old = v136_power(&x, (5.6 * sr as f64) as usize, (5.8 * sr as f64) as usize);
        eprintln!(
            "v137 crash dec=2.5: body power {p_ctl:.3e}, post-old-gate window (5.6..5.8 s) {p_old:.3e}"
        );
        assert!(p_ctl > 1e-4, "control body must actually sound: {p_ctl:.3e}");
        assert!(
            p_old > 1e-6,
            "crash at max decay must still ring AFTER the OLD retire gate t=5.508 s \
             (HEAD hard-silenced it there: budget 2.0*dec+0.5 = 1.47*tau, a -13 dB chop): \
             {p_old:.3e}"
        );
        // |x| < 1e-3 past budget+7 ms (budget = 7*3.75 s + 8 ms = 26.258 s;
        // index math EXPLICIT: 26.4 s * 48000, never a bare sample literal).
        let tail = &x[(26.4 * 48_000.0) as usize..];
        let pk = tail.iter().fold(0f32, |m, v| m.max(v.abs()));
        assert!(
            pk < 1e-3,
            "past the new retire budget (7*3.75 s + 8 ms) the render must be \
             |x| < 1e-3, got tail peak {pk:.2e}"
        );
    }

    /// R2: retirement is a faded exit for EVERY class, never a gate: for
    /// each representative at default decay, at the retire boundary (last
    /// loud sample) the local sample-to-sample step must stay < 1e-3.
    /// HEAD fails this for crash (step ~2e-1), ohat and ride (~1e-2):
    /// their budgets were 1.5-2.4 tau — audible chops inside the ring.
    #[test]
    fn v137_retire_is_faded_not_stepped() {
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry();
        let sr = 48_000usize;
        // (note, name, render secs = kind budget at dec 1.0 + margin)
        for (note, name, secs) in [
            (36u8, "kick", 3.2f64),
            (38, "snare", 2.0),
            (37, "clap", 1.8),
            (41, "tom", 3.2),
            (46, "ohat", 4.4),
            (51, "ride", 5.8),
            (55, "crash", 11.4),
        ] {
            let x = v137_drums_held(&reg, note, 1.0, secs);
            let last = x.iter().rposition(|v| v.abs() > 1e-4).unwrap_or(0);
            assert!(
                last > sr / 10,
                "{name}: render went quiet suspiciously early (t={:.3} s) — body regression?",
                last as f64 / sr as f64
            );
            let (a, b) = (last.saturating_sub(sr / 10), (last + sr / 10).min(x.len() - 2));
            let step = x[a..b]
                .windows(2)
                .fold(0f64, |m, w| m.max((w[1] as f64 - w[0] as f64).abs()));
            eprintln!(
                "v137 {name} note {note}: retire boundary t={:.3} s, local max step {step:.2e}",
                last as f64 / sr as f64
            );
            assert!(
                step < 1e-3,
                "{name}: retire must be a faded exit (max local step {step:.2e} >= 1e-3 — \
                 a hard gate cuts the tail like HEAD did)"
            );
        }
    }

    /// R3 guard: 7*tau discipline must not make short drums eternal — the
    /// closed hat (tau 0.045*dec) budget at default decay is 7*0.045 + 8 ms
    /// ~ 0.32 s; be fully silent (|x| < 1e-4) by 0.50 s.
    #[test]
    fn v137_chat_retires_promptly() {
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry();
        let x = v137_drums_held(&reg, 42, 1.0, 1.0);
        assert!(
            x[..9_600].iter().any(|v| v.abs() > 0.01),
            "closed hat control body must sound (instantaneous peak in first 0.2 s)"
        );
        let pk = x[(48_000 / 2)..].iter().fold(0f32, |m, v| m.max(v.abs()));
        assert!(pk < 1e-4, "closed hat must be silent (1e-4) by 0.50 s, got {pk:.2e}");
    }

    #[test]
    fn v149_synth_api_folder_copy_is_the_single_source() {
        // v149: the old src/synth_api.rs twin is gone — the repo folder copy
        // is embedded (API_SRC) AND compiled as the crate module (lib.rs
        // #[path]), so text, module and seeded user copy are one file. These
        // asserts hold by construction today; they FAIL loudly if the
        // include/module path is ever rewired to a divergent twin, or if the
        // deleted twin creeps back (the drift class this pin guards).
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        assert!(
            !root.join("src").join("synth_api.rs").exists(),
            "src/synth_api.rs twin is back — synths/synth_api.rs is the single source"
        );
        let lib = std::fs::read_to_string(root.join("src").join("lib.rs")).unwrap();
        assert!(
            lib.contains(r#"#[path = "../synths/synth_api.rs"]"#),
            "the synth_api crate module must stay rooted at the synths/ folder copy"
        );
        assert_eq!(
            std::fs::read_to_string(root.join("synths").join("synth_api.rs")).unwrap(),
            API_SRC,
            "embedded ABI drifted from the repo copy"
        );
    }

    // ==== v148: the shipped load_map contract must teach the live packing ====
    //
    // The contract file (synths/synth_api.rs — the single source since
    // v149) is embedded in the binary and re-written into every user's
    // synths/ folder on boot (content-diff seeding) — it is the ONLY
    // documentation of the key-map ABI third-party samplers copy from.
    // Until v148 it still taught the pre-v52 `<< 8` slot packing while
    // the live ABI (see host_load_map above; v52 R2) packs asset |
    // velocity | root across three fields: scripts written to the shipped
    // text read the velocity byte as the asset id and silently play wrong
    // samples. Docs-only pins — the packing BEHAVIOR is covered by the
    // v51/v52 render pins; these keep the contract text and the internal
    // map doc from rotting again. (The original third pin here — a
    // sync check between the src/ twin and the synths/ copy — was retired
    // in the v149 rebase: with one file left it would compare the file
    // with itself, and v149_synth_api_folder_copy_is_the_single_source
    // guards the drift class structurally.)

    /// The exact packing expression every contract doc must now state.
    /// Split with concat! so the literal cannot satisfy the self-file
    /// `own.contains(...)` check below (a joined literal here would make
    /// that polarity permanently vacuous — sabotage-proven 2026-11-24).
    const V148_PACKING: &str = concat!("(asset_id << 16)", " | (velocity << 8) | root_note");

    #[test]
    fn v148_api_doc_teaches_the_v52_slot_packing() {
        // Positive polarity: the shipped contract text (embedded API_SRC —
        // the bytes that land in the user's synths/ folder) carries the
        // live packing, the unpack recipe, and the velocity-layer
        // semantics the bundled sampler actually implements.
        assert!(
            API_SRC.contains(V148_PACKING),
            "synth_api.rs load_map doc does not state the live packing {V148_PACKING:?} — \
             samplers written to the shipped text index wrong assets"
        );
        for needle in [
            "slot >> 16",
            "(slot >> 8) & 0xFF",
            "slot & 0xFF",
            "velocity layers",
            "at/below",
            "bracket",
            "127 answers every note",
        ] {
            assert!(
                API_SRC.contains(needle),
                "load_map doc lacks {needle:?} — the unpack/velocity-layer contract went undocumented again"
            );
        }
        // Negative polarity: the pre-v52 expression must be GONE from the
        // file users copy. Split literal (vacuity rule: a needle must not
        // be satisfyable by this test's own text, and the concat keeps
        // the stale form out of greppable source too).
        assert!(
            !API_SRC.contains(concat!("(asset_id << 8)", " |")),
            "the pre-v52 << 8 packing crept back into the shipped synth_api.rs contract"
        );
    }

    #[test]
    fn v148_instance_map_doc_packing_is_v52() {
        // Same doc-rot class, INTERNAL side: the Instance.map comment
        // above once taught the pre-v52 packing too. Reads OUR OWN file,
        // so BOTH polarity literals are split with concat! — neither can
        // be satisfied (nor tripped) by this test's own text.
        let own = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join("synth.rs"),
        )
        .expect("own source readable")
        .replace("\r\n", "\n");
        assert!(
            own.contains(concat!("(asset_id << 16)", " | (velocity << 8) |")),
            "the Instance.map doc lost the live v52 packing"
        );
        assert!(
            !own.contains(concat!("(asset_id << 8)", " | root_note")),
            "the pre-v52 << 8 packing crept back into a src/synth.rs doc comment"
        );
    }

    // ==== v151 (card t_0c4df02a): script headers describe real DSP ======
    //
    // The bundled scripts are embedded and content-diff-seeded into every
    // user's synths/ folder, so a header claim IS user documentation.
    // Three copy-paste lies shipped: the drums soft() doc promised bus-sum
    // headroom the per-voice curve cannot give (the engine clipper is what
    // bounds the mix), the drums tmul comment claimed all "metallics"
    // ignore tune (hats follow tmul; only crash/ride ignore it), and
    // pluck's v100 bend header copied the oscillator-sibling line claiming
    // live re-pitch of HELD notes (the Karplus-Strong loop length is
    // frozen at strike, so the value only reaches new note_on's). The
    // other six copies of that boilerplate are TRUE (bend_ratio is
    // computed per block in their process()) and must survive: every pin
    // is scoped to its own file, and the pluck pin carries a positive
    // control on tri_osc. Docs-only tripwires — the DSP behaviors are
    // pinned by the v100/v136/v137 suites. Both polarities are concat!-
    // split so neither the stale wording nor a marker lives greppable in
    // this file.

    fn v151_script(name: &str) -> &'static str {
        BUNDLED
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, src)| *src)
            .expect("bundled script present")
    }

    #[test]
    fn v151_drums_soft_doc_states_per_voice_reality() {
        let d = v151_script("drums.rs");
        assert!(
            d.contains(concat!("Per-voice soft ", "saturation")),
            "soft()'s doc must state it shapes each VOICE's own peaks"
        );
        assert!(
            !d.contains(concat!("keeps summed hits from blowing ", "past unity")),
            "soft() cannot bound the bus sum — the engine output clipper does"
        );
    }

    #[test]
    fn v151_drums_tune_doc_matches_branches() {
        let d = v151_script("drums.rs");
        assert!(
            d.contains(concat!("melodic voices AND the ", "hats")),
            "the tmul comment must name the hat branch as tune-following"
        );
        assert!(
            !d.contains(concat!("metallics ", "ignore tune")),
            "false both ways: hats follow tmul, crash/ride do not"
        );
    }

    #[test]
    fn v151_pluck_bend_doc_is_trigger_time() {
        let p = v151_script("pluck.rs");
        assert!(
            p.contains(concat!("TRIGGER ", "frequency")),
            "pluck's bend header must say the value lands at note_on"
        );
        assert!(
            !p.contains(concat!("baked glide bends ", "HELD notes live")),
            "the KS loop is frozen at strike — held notes never re-pitch"
        );
        // Positive control: the wording is TRUE for the oscillator
        // siblings; the fix must not have glob-scrubbed it out of them.
        assert!(
            v151_script("tri_osc.rs")
                .contains(concat!("baked glide bends ", "HELD notes live")),
            "oscillator siblings legitimately keep the live-bend wording"
        );
    }

    #[test]
    fn v151_api_bend_doc_covers_loop_models() {
        // The shipped ABI contract doc must not demand per-block re-pitch
        // without acknowledging the delay-loop class (pluck ships both).
        assert!(
            API_SRC.contains(concat!("delay-loop ", "models")),
            "the bend contract lost its Karplus-Strong qualifier"
        );
    }

    // ---- v399 (card t_c0136f03): granular keys follow the EDO tuning ----
    // The bundled granular maps each held key to a playhead position in
    // the clip; it used the raw MIDI number, so at non-12 EDO the keys
    // landed on the wrong pitch slots. Now `slooper_vnote(note)`.

    /// Granular render of ONE held key at the live tuning: ramp asset
    /// (value = position in the clip, so the cloud's level IS the
    /// playhead), scan 0 / spray 0 / scatter 0 so nothing but the key
    /// moves the read position. FRESH instance => same RNG stream.
    fn v399_render(reg: &Registry, note: u8) -> Vec<f32> {
        let ramp: Arc<[f32]> = (0..120_000).map(|i| 0.05 + 0.9 * i as f32 / 120_000.0).collect();
        set_host_assets(Arc::new(vec![ramp]), 48_000);
        // asset, gain, grain ms, density, spray, pitch, scatter, scan, shape
        let params = [0.0, 0.8, 40.0, 30.0, 0.0, 0.0, 0.0, 0.0, 1.0];
        let inst = reg.create_instance("granular", 48_000.0, &params).expect("granular instance");
        let mut ev: Vec<(u64, u8, u8, u8, u8)> =
            vec![(0u64, 3u8, 0u8, note, 110u8), (47_000, 0, 0, note, 0)];
        let mut out = vec![0f32; 48_000];
        crate::audio::render_midi_events(&inst, &mut ev, 0, out.len(), &mut out);
        out
    }

    #[test]
    fn v399_granular_playhead_follows_edo_tuning() {
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry();
        let back = crate::tune::get();
        crate::tune::set(12, 60);
        let n79_12 = v399_render(&reg, 79);
        let n72_12 = v399_render(&reg, 72);
        crate::tune::set(19, 60);
        // 19-EDO, root C4: 19 steps = one octave = +12 st over the root,
        // so key 79 sits on 12-EDO slot 72.
        let n79_19 = v399_render(&reg, 79);
        crate::tune::set(back.0, back.1);
        let pw = |x: &[f32]| v134_power(x, 14_400, 48_000);
        let (p72, p79, p79e) = (pw(&n72_12), pw(&n79_12), pw(&n79_19));
        eprintln!("v399 granular power: 12edo@72 {p72:.6} 12edo@79 {p79:.6} 19edo@79 {p79e:.6}");
        assert!(p72 > 1e-4 && p79 > 1e-4, "ramp control renders must sound");
        // negative control: the ramp makes the two 12-EDO playheads differ.
        assert!(
            (p79 / p72 - 1.0).abs() > 0.05,
            "control: keys 72 and 79 must sit at distinguishable clip positions"
        );
        let dmax = n79_19
            .iter()
            .zip(&n72_12)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(
            dmax < 1e-4,
            "19-EDO key 79 must read the clip where 12-EDO key 72 does (max diff {dmax})"
        );
        assert!(
            (p79e / p79 - 1.0).abs() > 0.05,
            "19-EDO key 79 must NOT read the raw-note position (p {p79e} vs raw {p79})"
        );
    }

    #[test]
    fn v399_granular_header_states_edo_behavior() {
        let src = include_str!("../synths/granular.rs");
        assert!(src.contains("EDO (v399)"), "header lost the EDO behavior paragraph");
        assert!(
            src.lines()
                .any(|l| !l.trim_start().starts_with("//") && l.contains("slooper_vnote(v.note)")),
            "the playhead map must call slooper_vnote on an active line"
        );
    }

    // ---- v490 (card t_22b41d99): granular grain scheduling is block-size
    // invariant. The v448 comment sweep measured "lag 0 / RMS 0.5%" on the
    // MIXED cloud, which conflated spawn timing with what the grains READ.
    // Clean measurement (isolated grains: density 12 / 30 ms -> no overlap,
    // exact-zero silence between bursts -> onset = first |x|>1e-9 run start,
    // no threshold on mixed grains): spawn timing was already invariant
    // (+/-1 sample = ceil quantization of `pre`), but the scan playhead
    // advanced once per block AFTER the spawn loop, so every grain of a long
    // block read the block-head position (pre-fix: 3.3% relative-energy diff
    // between 1 s and 256-sample blocks at scan 0.1). v490 samples the
    // playhead at each grain's exact spawn offset. These pins drive the REAL
    // bundled script through Instance::process_into at different block sizes
    // (fresh instance per render: the grain RNG re-seeds at create).

    /// Isolated-grain asset: pure LCG noise (no tone), so a burst never dips
    /// below the onset threshold mid-grain (a windowed sine crosses zero).
    fn v490_noise_asset() -> Arc<[f32]> {
        let mut s: u32 = 12345;
        (0..120_000)
            .map(|_| {
                s = s.wrapping_mul(1_103_515_245).wrapping_add(12_345) & 0x7FFF_FFFF;
                ((s as f64 / 0x3FFF_FFFF as f64) * 2.0 - 1.0) as f32
            })
            .collect()
    }

    /// One granular render: FRESH instance, one held note, `block`-sized
    /// process_into calls (the engine's own drive path, primed like
    /// render_midi_events). Returns the render, its onset list (first index
    /// of each |x| > 1e-9 run) and the f64 total energy.
    fn v490_render(
        reg: &Registry,
        params: &[f32],
        block: usize,
        total: usize,
    ) -> (Vec<f32>, Vec<usize>, f64) {
        let inst = reg
            .create_instance("granular", 48_000.0, params)
            .expect("granular instance");
        let mut p = [0f32; crate::synth::MAX_PARAMS];
        inst.read_params(&mut p);
        unsafe { inst.process_into(&mut [], &p) }; // prime, like render_midi_events
        inst.note_on(0, 60, 127);
        let mut out = vec![0f32; total];
        for chunk in out.chunks_mut(block) {
            unsafe { inst.process_into(chunk, &p) };
        }
        inst.note_off(0, 60);
        inst.all_off();
        let (mut ons, mut run, mut e) = (Vec::new(), false, 0f64);
        for (i, &v) in out.iter().enumerate() {
            let a = v.abs() as f64;
            e += a * a;
            if a > 1e-9 {
                if !run {
                    ons.push(i);
                    run = true;
                }
            } else {
                run = false;
            }
        }
        (out, ons, e)
    }

    /// Per-burst peak amplitude — shift-invariant: a +-1-sample onset jitter
    /// moves samples, not values.
    fn v490_peaks(x: &[f32], ons: &[usize]) -> Vec<f64> {
        ons.iter()
            .map(|&o| {
                let (mut pk, mut run) = (0f64, false);
                for &v in &x[o..] {
                    let a = v.abs() as f64;
                    if a > 1e-9 {
                        run = true;
                        pk = pk.max(a);
                    } else if run {
                        break;
                    }
                }
                pk
            })
            .collect()
    }

    /// Onset-count + timing + content equality of two renders of one cloud.
    fn v490_assert_same_cloud(
        label: &str,
        (xa, oa, ea): &(Vec<f32>, Vec<usize>, f64),
        (xb, ob, eb): &(Vec<f32>, Vec<usize>, f64),
    ) {
        assert_eq!(ob.len(), oa.len(), "{label}: onset count differs");
        let dmax = ob
            .iter()
            .zip(oa)
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap_or(0);
        assert!(
            dmax <= 1,
            "{label}: spawn onsets diverge by {dmax} samples (> 1 breaks the ceil quantization of `pre`)"
        );
        let rel = (eb - ea).abs() / ea.max(*eb).max(1e-30);
        assert!(rel < 1e-9, "{label}: total energy rel diff {rel:.3e} >= 1e-9");
        let (pa, pb) = (v490_peaks(xa, oa), v490_peaks(xb, ob));
        let pk = pa
            .iter()
            .zip(&pb)
            .map(|(a, b)| (a - b).abs() / a.max(*b).max(1e-30))
            .fold(0f64, f64::max);
        assert!(pk < 1e-9, "{label}: per-grain peak rel diff {pk:.3e} >= 1e-9");
    }

    #[test]
    fn v490_granular_scheduling_block_size_invariance() {
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry();
        set_host_assets(Arc::new(vec![v490_noise_asset()]), 48_000);
        // asset, gain, grain ms, density, spray, pitch, scatter, scan, shape
        let iso = [0.0f32, 0.8, 30.0, 12.0, 0.0, 0.0, 0.0, 0.0, 1.0];

        // (A) spawn timing: every block size gives the SAME onsets (+/-1
        // sample ceil quantization) and the SAME grain content. This leg held
        // pre-v490 too; it keeps the `pre` mechanism honest.
        let big = v490_render(&reg, &iso, 48_000, 96_000);
        assert!(big.2 > 1e-6, "control render must actually sound: {}", big.2);
        assert_eq!(big.1.len(), 24, "2 s at 12 grains/s = 24 spawns");
        for &blk in &[1024usize, 512, 256] {
            let x = v490_render(&reg, &iso, blk, 96_000);
            v490_assert_same_cloud(&format!("A scan=0 block {blk}"), &big, &x);
        }

        // (B) the v490 fix: with scan, the playhead is sampled per spawn, so
        // block size no longer changes WHAT the grains read. Embedded control:
        // scan must actually move the cloud (else this leg is vacuous).
        // Pre-fix measurement: 3.3% rel-energy / 6.6% peak diff between the
        // two block sizes — reverting the fix turns this leg red.
        let scan = [0.0f32, 0.8, 30.0, 12.0, 0.0, 0.0, 0.0, 0.1, 1.0];
        let s_big = v490_render(&reg, &scan, 48_000, 96_000);
        let s_small = v490_render(&reg, &scan, 256, 96_000);
        let ctrl = (s_big.2 - big.2).abs() / big.2.max(1e-30);
        assert!(
            ctrl > 1e-3,
            "control: scan=0.1 must move the cloud vs scan=0 (rel {ctrl:.3e} <= 1e-3 — leg vacuous)"
        );
        v490_assert_same_cloud("B scan=0.1 block 256 vs 48000", &s_big, &s_small);

        // (C) v551: the 32-grain pool no longer caps spawns per host block.
        // density 120 + 2 ms grains keep bursts isolated (spacing 400
        // samples >> len <= 125), so the onset count IS the spawn count.
        // Pre-v551 a 1 s block capped at 32 vs 120 in 256-sample blocks;
        // the dedicated pin v551_granular_long_block_pool_not_starved owns
        // the full contract (equal counts, identical RNG stream, control).
        let starv = [0.0f32, 0.8, 2.0, 120.0, 0.0, 0.0, 0.0, 0.0, 1.0];
        let c_big = v490_render(&reg, &starv, 48_000, 48_000);
        let c_small = v490_render(&reg, &starv, 256, 48_000);
        assert_eq!(c_small.1.len(), 120, "256-sample blocks spawn the full 120/s");
        assert_eq!(c_big.1.len(), c_small.1.len(), "a 1 s block must spawn as many grains");
    }

    // v551 (card t_3418e71d): spawn count + RNG stream independent of block
    // length. Pre-fix: 1 s block -> 32 grains vs 120 (pool starved, skipped
    // spawns drew no RNG).
    #[test]
    fn v551_granular_long_block_pool_not_starved() {
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry();
        set_host_assets(Arc::new(vec![v490_noise_asset()]), 48_000);
        // asset, gain, grain ms, density, spray, pitch, scatter, scan, shape
        let starv = [0.0f32, 0.8, 2.0, 120.0, 5.0, 0.0, 2.0, 0.0, 1.0];
        let small = v490_render(&reg, &starv, 256, 48_000);
        assert_eq!(small.1.len(), 120, "reference: 256-sample blocks spawn 120/s");
        assert!(small.2 > 1e-6, "reference render must sound");
        // Long blocks, aligned and ragged: equal onset counts.
        for &blk in &[48_000usize, 24_000, 4096, 777] {
            let x = v490_render(&reg, &starv, blk, 48_000);
            assert_eq!(x.1.len(), 120, "block {blk}: onset count {} != 120", x.1.len());
            let dmax = x.1.iter().zip(&small.1).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
            assert!(dmax <= 1, "block {blk}: onsets diverge by {dmax} samples");
        }
        // Spans are 256-aligned inside a block, so 256-multiples draw the
        // SAME RNG stream: the render is bit-identical, spray/scatter/len/amp
        // jitter included (a starved block skipped draws and desynced it).
        for &blk in &[48_000usize, 1024] {
            let x = v490_render(&reg, &starv, blk, 48_000);
            assert!(x.0 == small.0, "block {blk} is not bit-identical to 256-sample blocks");
        }
        // Negative control: the counter tracks density (half the density =
        // half the onsets), so "equal to 120" is not a vacuous count.
        let half = [0.0f32, 0.8, 2.0, 60.0, 5.0, 0.0, 2.0, 0.0, 1.0];
        let h = v490_render(&reg, &half, 48_000, 48_000);
        assert_eq!(h.1.len(), 60, "control: density 60 must count 60 onsets");
    }

    // v164 (card t_0c73850c): the script-facing host callback answers at
    // the LIVE tuning, and the default tuning is bit-exact pre-v164 math.
    #[test]
    fn v164_host_tune_key_tracks_atomic() {
        let back = crate::tune::get();
        crate::tune::set(12, 60);
        for k in [0u8, 36, 60, 69, 90, 127] {
            assert_eq!(
                host_tune_key(k).to_bits(),
                (k as f64 - 69.0).to_bits(),
                "N=12 host_tune_key({k}) drifted from the old literal"
            );
        }
        crate::tune::set(24, 60);
        assert_eq!(host_tune_key(61), -8.5); // root C4 ladder
        assert_eq!(host_tune_key(84), 3.0); // one EDO octave = +12 st
        crate::tune::set(back.0, back.1);
    }

    // ---- v167 (card t_879a77ef): "as far and as fast as they want" ----

    /// v101 harness shape, ±2-octave dome: (-12 st) -> (+24 st) -> (-12 st)
    /// across the note. The MID window sits on the +24 st peak — a carrier
    /// that clamps at ±12 st (the retired roll law) tops out at 2x here,
    /// the unclamped curve must approach 4x.
    fn v167_2oct_render(
        reg: &crate::synth::Registry,
        synth: &str,
        note: u8,
        curved: bool,
    ) -> Vec<f32> {
        let mut pat = crate::midipat::Pattern::new(120);
        if curved {
            pat.note_bends.push(crate::midipat::NoteBend::new(vec![
                (0.0, -1200.0),
                (0.5, 2400.0),
                (1.0, -1200.0),
            ]));
        }
        pat.notes.push(crate::midipat::Note {
            ch: 0,
            note,
            vel: 110,
            press: 0,
            start: 0,
            len: 960,
            bend: if curved { Some(0) } else { None },
        });
        pat.bake_bends();
        assert!(pat.lane_bends().next().is_none(), "owned curves never re-enter the audible lane");
        let inst = reg
            .create_instance(
                synth,
                48_000.0,
                if synth == "sampler" { &[0.0, 48.0, 1.0] } else { &[] },
            )
            .expect("scripted instance");
        let mut ev: Vec<(u64, u8, u8, u8, u8)> = vec![(0u64, 3u8, 0u8, note, 110u8)];
        if curved {
            ev.extend(crate::audio::pattern_curve_events(&pat, 48_000));
        }
        ev.push((47_000, 0, 0, note, 0));
        let mut out = vec![0f32; 48_000];
        crate::audio::render_midi_events(&inst, &mut ev, 0, out.len(), &mut out);
        out
    }

    #[test]
    fn v167_curve_2oct_sampler() {
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry();
        let sine: Arc<[f32]> = (0..96_000)
            .map(|i| (i as f64 * std::f64::consts::TAU * 200.0 / 48_000.0).sin() as f32 * 0.5)
            .collect();
        set_host_assets(Arc::new(vec![sine]), 48_000);
        let flat = v167_2oct_render(&reg, "sampler", 48, false);
        let curve = v167_2oct_render(&reg, "sampler", 48, true);
        assert_ne!(flat, curve);
        let win = |x: &[f32], a: usize, b: usize| v100_cycles(&x[a..b]) as f64;
        // MID (t .40-.60): +24 st peak -> ~4x flat (roll-law clamp fails at 2x).
        let (mf, mc) = (win(&flat, 19_200, 28_800), win(&curve, 19_200, 28_800));
        // END (t .80-1.0): back at -12 st -> below flat.
        let (ef, ec) = (win(&flat, 38_400, 48_000), win(&curve, 38_400, 48_000));
        eprintln!(
            "v167 2oct sampler: mid {mf} -> {mc} ({:.3}x), end {ef} -> {ec} ({:.3}x)",
            mc / mf,
            ec / ef
        );
        assert!(mf >= 30.0, "flat control must carry cycles: {mf}");
        assert!(mc / mf > 3.4, "MID must climb toward 4x (±24 st): got {:.3}", mc / mf);
        assert!(mc / mf < 4.8, "MID cannot overshoot 4x: got {:.3}", mc / mf);
        assert!(ec / ef < 0.85, "END must fall below flat: got {:.3}", ec / ef);
    }

    #[test]
    fn v167_curve_2oct_piano() {
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry();
        let flat = v167_2oct_render(&reg, "piano", 57, false);
        let curve = v167_2oct_render(&reg, "piano", 57, true);
        assert_ne!(flat, curve, "±2 st curve never reached the bundled piano");
        // NEGATIVE CONTROL = the clamped world: the same dome at +-12 st
        // (what the retired roll law delivered). The piano is multi-partial,
        // so absolute cycle ratios run under the ideal 4x (measured 2.67x) —
        // what must hold is that the UNCLAMPED dome beats the clamped one.
        let mut pat = crate::midipat::Pattern::new(120);
        pat.note_bends
            .push(crate::midipat::NoteBend::new(vec![(0.0, -1200.0), (0.5, 1200.0), (1.0, -1200.0)]));
        pat.notes.push(crate::midipat::Note {
            ch: 0,
            note: 57,
            vel: 110,
            press: 0,
            start: 0,
            len: 960,
            bend: Some(0),
        });
        let inst = reg.create_instance("piano", 48_000.0, &[]).expect("piano");
        let mut ev: Vec<(u64, u8, u8, u8, u8)> = vec![(0u64, 3u8, 0u8, 57, 110u8)];
        ev.extend(crate::audio::pattern_curve_events(&pat, 48_000));
        ev.push((47_000, 0, 0, 57, 0));
        let mut clamped = vec![0f32; 48_000];
        crate::audio::render_midi_events(&inst, &mut ev, 0, 48_000, &mut clamped);
        let win = |x: &[f32], a: usize, b: usize| v100_cycles(&x[a..b]) as f64;
        let (mf, mc) = (win(&flat, 19_200, 28_800), win(&curve, 19_200, 28_800));
        let mcl = win(&clamped, 19_200, 28_800);
        eprintln!("v167 2oct piano: mid {mf} -> {mc} ({:.3}x) | clamped-dome {mcl} ({:.3}x)", mc / mf, mcl / mf);
        assert!(mf >= 20.0, "piano must sound in the measure window: {mf}");
        assert!(mc / mf > 2.3, "curve must bend the piano ~2 octaves: got {:.3}", mc / mf);
        assert!(
            mc > mcl * 1.20,
            "beyond-+-12 st must ADD pitch (clamp-free carrier): {mc} vs clamped {mcl}"
        );
    }

    /// "AS FAST as they want": a full 0 -> +2400¢ sweep inside the first
    /// 100 ms of the note, then hold. Consecutive 50 ms windows INSIDE the
    /// ramp must climb in the ideal-sweep ladder (avg 2^u: A≈1.44x, B≈2.89x)
    /// and the hold window must sit near 4x — a ±12 st clamp flattens the
    /// B/A ratio (~1.05x) and the hold (2x), failing both assertions.
    #[test]
    fn v167_curve_fast_ramp_tracks() {
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry();
        let sine: Arc<[f32]> = (0..96_000)
            .map(|i| (i as f64 * std::f64::consts::TAU * 200.0 / 48_000.0).sin() as f32 * 0.5)
            .collect();
        set_host_assets(Arc::new(vec![sine]), 48_000);
        let mut pat = crate::midipat::Pattern::new(120);
        pat.note_bends.push(crate::midipat::NoteBend::new(vec![
            (0.0, 0.0),
            (0.1, 2400.0),
            (1.0, 2400.0),
        ]));
        pat.notes.push(crate::midipat::Note {
            ch: 0,
            note: 48,
            vel: 110,
            press: 0,
            start: 0,
            len: 960,
            bend: Some(0),
        });
        let inst = reg
            .create_instance("sampler", 48_000.0, &[0.0, 48.0, 1.0])
            .expect("sampler");
        let mut ev: Vec<(u64, u8, u8, u8, u8)> = vec![(0u64, 3u8, 0u8, 48, 110u8)];
        ev.extend(crate::audio::pattern_curve_events(&pat, 48_000));
        let mut out = vec![0f32; 48_000];
        crate::audio::render_midi_events(&inst, &mut ev, 0, 48_000, &mut out);
        let flat = v167_2oct_render(&reg, "sampler", 48, false);
        let win = |x: &[f32], a: usize, b: usize| v100_cycles(&x[a..b]) as f64;
        let (a, b, c) = (win(&out, 0, 2400), win(&out, 2400, 4800), win(&out, 19_200, 21_600));
        let f = |x: &[f32], r: std::ops::Range<usize>| win(x, r.start, r.end);
        let flat_w = f(&flat, 19_200..21_600);
        eprintln!(
            "v167 fast ramp: A {a} B {b} C {c} (ideals ~1.44x 2.89x 4x); flat {flat_w} C/flat {:.3} B/A {:.3}",
            c / flat_w.max(1.0),
            b / a.max(1.0)
        );
        assert!(a >= 6.0 && b > a && c > b, "windows must climb inside the ramp: A{a} B{b} C{c}");
        let ba = b / a.max(1.0);
        assert!(ba > 1.6 && ba < 2.6, "B/A must track the ideal ~2.0 ladder ratio: {ba:.3}");
        let cf = c / flat_w.max(1.0);
        assert!(cf > 3.0, "hold sits near 4x — a ±12 st clamp gives 2x: {cf:.3}");
    }

    /// PROBE-SCRIPT pin: the recorder synth logs every bend() call it
    /// receives (order, value) to a file — proving the full dispatch
    /// (staging events → render_midi_events → apply_script_event → ABI
    /// bend) delivers one call per moving sample with per-sample value
    /// fidelity, unclamped to ±24 st. The retired 8-tick bake law would
    /// log ~12 calls across the same window.
    const V167_PROBE_REC: &str = r#"
use std::sync::atomic::{AtomicU64, Ordering};
static CALLS: AtomicU64 = AtomicU64::new(0);
extern "C" fn bd(_s: *mut c_void, _c: u8, st: f32) {
    let n = CALLS.fetch_add(1, Ordering::Relaxed) + 1;
    if let Ok(path) = std::env::var("V167_PROBE_OUT") {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
            let _ = writeln!(f, "{} {:.6}", n, st);
        }
    }
}
extern "C" fn po(s: *mut c_void, out: *mut f32, n: usize, _p: *const f32) {
    let _ = s;
    let out = unsafe { core::slice::from_raw_parts_mut(out, n) };
    for o in out.iter_mut() {
        *o = 0.0;
    }
}
pub static DESC: SynthInfoV1 = SynthInfoV1 {
    abi: SLOOPER_SYNTH_ABI,
    name: b"v167-probe-rec\0".as_ptr() as *const core::ffi::c_char,
    author: core::ptr::null(),
    description: core::ptr::null(),
    n_params: 0, params: core::ptr::null(),
    create: cr, destroy: de, note_on: no, note_off: nf, all_off: ao,
    cc: cc, press: pr, process: po,
};
#[no_mangle]
pub extern "C" fn slooper_synth_info() -> *const SynthInfoV1 { &DESC }
static DESC_V2: SynthInfoV2 = SynthInfoV2 { abi: SLOOPER_SYNTH_ABI_V2, bend: bd };
#[no_mangle]
pub extern "C" fn slooper_synth_info_v2() -> *const SynthInfoV2 { &DESC_V2 }
"#;

    #[test]
    #[ignore = "slow-tier: compiles a probe recorder synth with rustc (~10 s)"]
    fn v167_curve_sample_accurate() {
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry();
        std::fs::write(
            reg.dir().join("v167_probe_rec.rs"),
            format!("{V106_PROBE_HEAD}{V167_PROBE_REC}"),
        )
        .unwrap();
        let logfile = std::env::temp_dir().join("v167-probe-calls.txt");
        let _ = std::fs::remove_file(&logfile);
        std::env::set_var("V167_PROBE_OUT", &logfile);
        let reg = Registry::open(reg.dir().to_path_buf());
        let inst = reg
            .create_instance("v167_probe_rec", 48_000.0, &[])
            .expect("probe instance");
        // Full-span ramp 0 -> +2400 cents across 4800 samples (100 ms).
        let nb = crate::midipat::NoteBend::new(vec![(0.0, 0.0), (1.0, 2400.0)]);
        let mut ev: Vec<(u64, u8, u8, u8, u8)> = vec![(0, 3, 0, 60, 110)];
        // v214: the hand-back at sample 4800 is emitted (allow=true) but
        // render_midi_events filters events at/past the buffer end, so the
        // probe still logs exactly the 4800 in-span moving samples.
        crate::audio::note_curve_events(&nb, 0, 0, 4800, 0, u64::MAX, true, |s, ch, lo, hi| {
            ev.push((s, crate::audio::KIND_CURVE, ch, lo, hi));
        });
        let mut audio = vec![0f32; 4800];
        crate::audio::render_midi_events(&inst, &mut ev, 0, 4800, &mut audio);
        std::env::remove_var("V167_PROBE_OUT");
        let txt = std::fs::read_to_string(&logfile).expect("probe file");
        let rows: Vec<(u64, f32)> = txt
            .lines()
            .filter_map(|l| {
                let mut it = l.split(' ');
                Some((it.next()?.parse().ok()?, it.next()?.parse().ok()?))
            })
            .collect();
        // One call per moving sample — a ramp moves EVERY sample: the
        // "no zipper quantization" acceptance, at the callback itself.
        assert_eq!(rows.len(), 4800, "bend() must fire on every moving sample");
        assert_eq!(rows.first().unwrap().0, 1);
        assert_eq!(rows.last().unwrap().0, 4800, "calls strictly ordered, no gaps");
        // Per-sample value fidelity to the hand-derived linear law;
        // tuple carrier quantum 0.001 st -> floor 5e-4.
        for (i, (_n, st)) in rows.iter().enumerate() {
            let ideal = 24.0 * (i as f32 / 4800.0);
            assert!((st - ideal).abs() <= 1.1e-3, "call {i}: {st} vs {ideal}");
        }
        assert!(rows.last().unwrap().1 > 23.9, "bend reaches +23.99 st — UNCLAMPED");
    }

    // ---- v214 (card t_924382a8): bends are PER-NOTE — no leak past note end ----
    //
    // The v101 hold-last law says a curve HOLDS its end value while the
    // note sounds (808 slides stay put). It never said the CHANNEL may keep
    // that value once the note has ENDED: channel bend is latching currency
    // on every consumer, so a following note WITHOUT a curve used to play
    // at the previous note's end pitch. These pins render the exact user
    // report — bent note A, then plain/bent note B — through the real
    // carrier (pattern_curve_events → kind-7 → ABI bend) and A/B the
    // cycle counts, same idiom as the v101 pins above.

    /// Two consecutive quarter notes at 120 BPM over 1 s @48 k:
    /// A = [0, 24000), B = [24000, 48000); `a_pts`/`b_pts` are optional
    /// per-note curve control points (None = plain note, no carrier).
    fn v214_pair_render(
        reg: &crate::synth::Registry,
        a_pts: Option<Vec<(f32, f32)>>,
        b_pts: Option<Vec<(f32, f32)>>,
    ) -> Vec<f32> {
        let mut pat = crate::midipat::Pattern::new(120);
        if let Some(p) = a_pts.as_ref() {
            pat.note_bends.push(crate::midipat::NoteBend::new(p.clone()));
        }
        if let Some(p) = b_pts.as_ref() {
            pat.note_bends.push(crate::midipat::NoteBend::new(p.clone()));
        }
        pat.notes.push(crate::midipat::Note {
            ch: 0,
            note: 48,
            vel: 110,
            press: 0,
            start: 0,
            len: 480,
            bend: if a_pts.is_some() { Some(0) } else { None },
        });
        pat.notes.push(crate::midipat::Note {
            ch: 0,
            note: 48,
            vel: 110,
            press: 0,
            start: 480,
            len: 480,
            bend: b_pts.map(|_| if a_pts.is_some() { 1 } else { 0 }),
        });
        pat.bake_bends();
        assert!(pat.lane_bends().next().is_none(), "owned curves never re-enter the audible lane");
        let inst = reg
            .create_instance("sampler", 48_000.0, &[0.0, 48.0, 1.0])
            .expect("sampler");
        let mut ev: Vec<(u64, u8, u8, u8, u8)> = vec![
            (0, 3, 0, 48, 110),
            (24_000, 0, 0, 48, 0),
            (24_000, 3, 0, 48, 110),
            (47_000, 0, 0, 48, 0),
        ];
        ev.extend(crate::audio::pattern_curve_events(&pat, 48_000));
        let mut out = vec![0f32; 48_000];
        crate::audio::render_midi_events(&inst, &mut ev, 0, out.len(), &mut out);
        out
    }

    #[test]
    fn v214_bent_note_does_not_leak_into_plain_note() {
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry();
        let sine: Arc<[f32]> = (0..96_000)
            .map(|i| (i as f64 * std::f64::consts::TAU * 200.0 / 48_000.0).sin() as f32 * 0.5)
            .collect();
        set_host_assets(Arc::new(vec![sine]), 48_000);
        let win = |x: &[f32], a: usize, b: usize| v100_cycles(&x[a..b]) as f64;
        // Control: two plain notes — every window at base pitch.
        let flat = v214_pair_render(&reg, None, None);
        let fb = win(&flat, 42_000, 46_000);
        assert!(fb >= 15.0, "plain B must carry cycles late: {fb}");
        // User report: A ramps 0 -> +12 st and ENDS there; B is plain.
        let ab = v214_pair_render(&reg, Some(vec![(0.0, 0.0), (1.0, 1200.0)]), None);
        let fa = win(&flat, 19_200, 24_000);
        let aa = win(&ab, 19_200, 24_000);
        let bb = win(&ab, 42_000, 46_000);
        eprintln!(
            "v214 leak A/B: A-window {fa} -> {aa} ({:.3}x), B-window {fb} -> {bb} ({:.3}x)",
            aa / fa, bb / fb
        );
        // Carrier sanity: A's own late window IS bent (~ramp avg >= 1.2x);
        // if this fails the curve never played and B's flatness is vacuous.
        assert!(aa / fa > 1.2, "A must still bend its own note: got {:.3}", aa / fa);
        // THE fix: B stays at BASE pitch — the latched +12 st leak measured
        // ~2x here before v214.
        assert!(
            (bb / fb - 1.0).abs() < 0.25,
            "plain note B retained note A's bend: {:.3}x of flat",
            bb / fb
        );
    }

    #[test]
    fn v214_two_bent_notes_each_hear_their_own_curve() {
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry();
        let sine: Arc<[f32]> = (0..96_000)
            .map(|i| (i as f64 * std::f64::consts::TAU * 200.0 / 48_000.0).sin() as f32 * 0.5)
            .collect();
        set_host_assets(Arc::new(vec![sine]), 48_000);
        let win = |x: &[f32], a: usize, b: usize| v100_cycles(&x[a..b]) as f64;
        let flat = v214_pair_render(&reg, None, None);
        let fb = win(&flat, 42_000, 46_000);
        let fb0 = win(&flat, 26_000, 29_000);
        // A ramps 0 -> +12 st; B's OWN curve is a CONSTANT -12 st hold —
        // it emits exactly one carrier event at its onset, so ANY bend
        // state landing on the channel after that event (a misplaced or
        // late re-center, a leaked latch with the wrong order) permanently
        // stabs B off its own curve.
        let pair = v214_pair_render(
            &reg,
            Some(vec![(0.0, 0.0), (1.0, 1200.0)]),
            Some(vec![(0.0, -1200.0), (1.0, -1200.0)]),
        );
        // Early B window: A's release tail may still add base-pitch
        // cycles, so the -12 st signature is proven by the LATE window;
        // the leak (~2x flat) must not appear early either.
        let b0 = win(&pair, 26_000, 29_000);
        // Late B window: B holds -12 st = ~0.5x flat. A stomp (channel
        // re-centered after B's single hold event) or a leak (~2x) both
        // leave the (0.35, 0.85) band.
        let b1 = win(&pair, 42_000, 46_000);
        eprintln!(
            "v214 pair B: early {fb0} -> {b0} ({:.3}x), late {fb} -> {b1} ({:.3}x)",
            b0 / fb0, b1 / fb
        );
        assert!(b0 / fb0 < 1.1, "B's early window must not sit at A's +12 st leak: {:.3}x", b0 / fb0);
        let r = b1 / fb;
        assert!(
            r > 0.35 && r < 0.85,
            "B must hold ITS OWN -12 st (~0.5x flat): got {:.3}x — stomped or leaked",
            r
        );
    }

    // ===================== v183 acceptance pins (SAMP-NOTE-1) =====================
    //
    // The bundled sampler used to ignore note_off entirely ("one-shots
    // ring out"), so with several keys held EVERY note rang to buffer end
    // — releasing one key changed nothing (card t_a5130261). These pins
    // render the REAL script and assert per-note release: releasing note A
    // decays A's voices (exponential gain ramp, tau = 50 ms, silence at
    // rel < 1e-3 ≈ 345 ms) while B sustains untouched; voice identity is
    // (ch, note) + a per-note_on press id, so a retrigger's off releases
    // the OLDEST press of that key and never the newest one.

    /// Long host tones (2.5 s) so a late window can only go quiet via a
    /// release — buffer end would need 2.5 s (v51_tones are 100 ms).
    fn v183_tones() {
        let mk = |f: f64| -> Arc<[f32]> {
            (0..120_000)
                .map(|i| (i as f64 * std::f64::consts::TAU * f / 48000.0).sin() as f32 * 0.5)
                .collect()
        };
        set_host_assets(Arc::new(vec![mk(200.0), mk(800.0)]), 48_000);
    }

    fn v183_render(inst: &Arc<Instance>, ev: &mut [(u64, u8, u8, u8, u8)], len: usize) -> Vec<f32> {
        let mut out = vec![0f32; len];
        crate::audio::render_midi_events(inst, ev, 0, len, &mut out);
        out
    }

    #[test]
    fn v183_sampler_note_off_releases_only_that_note() {
        let reg = v51_registry();
        v183_tones();
        let inst = v51_sampler(&reg);
        inst.set_map_curve(&[(0, 60, 127), (1, 64, 127)], 0, 0);
        let mut ev: Vec<(u64, u8, u8, u8, u8)> = vec![
            (0, 3, 0, 60, 110),
            (0, 3, 0, 64, 110),
            (9_600, 0, 0, 60, 0), // release A at 200 ms
        ];
        let x = v183_render(&inst, &mut ev, 48_000);
        let lp = |f: f64, a: usize, b: usize| line_power(&x, f, 48000.0, a, b);
        // Before the off both zones sound.
        let (a1, b1) = (lp(200.0, 4_800, 9_600), lp(800.0, 4_800, 9_600));
        assert!(a1 > 5e4 && b1 > 5e4, "both notes must sound before the off: {a1} {b1}");
        // 150–250 ms after the off: B unchanged, A decaying hard.
        let (a2, b2) = (lp(200.0, 16_800, 21_600), lp(800.0, 16_800, 21_600));
        assert!(b2 > b1 / 2.0 && b2 < b1 * 2.0, "B must sustain unaffected: {b1} -> {b2}");
        assert!(a2 < a1 / 20.0 && a2 < b2 / 25.0, "A must release while B sustains: {a1} -> {a2} (b {b2})");
        // 500–600 ms after the off: A's release envelope is over.
        let (a3, b3) = (lp(200.0, 36_000, 40_800), lp(800.0, 36_000, 40_800));
        assert!(b3 > 5e4, "B still sounds late (it never offs): {b3}");
        assert!(a3 < b3 / 100.0 && a3 < 50.0, "A must be gone within its release: {a3} vs {b3}");
    }

    #[test]
    fn v183_sampler_retrigger_off_keeps_newest_voice() {
        let reg = v51_registry();
        v183_tones();
        let inst = v51_sampler(&reg);
        // One key (ch 0, note 60) pressed twice; velocity layers give the
        // presses distinct FREQUENCIES (vel 64 -> 200 Hz, vel 112 -> 800
        // Hz), so the probe windows read exactly which press the first
        // key-up released — energy-only windows are blind to a LIFO bug
        // (the released voice's fade tail masks the wrong survivor).
        inst.set_map_curve(&[(0, 60, 64), (1, 60, 112)], 0, 0);
        let mut ev: Vec<(u64, u8, u8, u8, u8)> = vec![
            (0, 3, 0, 60, 64),      // press 1 -> 200 Hz
            (4_800, 3, 0, 60, 112), // press 2 (retrigger, no off between) -> 800 Hz
            (14_400, 0, 0, 60, 0),  // first key-up -> releases press 1 ONLY
            (45_600, 0, 0, 60, 0),  // second key-up -> releases press 2
        ];
        let x = v183_render(&inst, &mut ev, 72_000);
        let lp = |f: f64, a: usize, b: usize| line_power(&x, f, 48000.0, a, b);
        let p2 = lp(200.0, 7_200, 9_600);
        let p8 = lp(800.0, 7_200, 9_600);
        assert!(p2 > 5e4 && p8 > 5e4, "both presses must sound before the offs: {p2} {p8}");
        // Probe starts 19.2k frames after the first off (its release
        // floor kills the dead press by 16.6k): press 2 (800 Hz) still
        // plays at FULL level, press 1 (200 Hz) is gone. A LIFO release
        // would show the exact opposite — the defect this criterion bans.
        let q2 = lp(200.0, 33_600, 38_400);
        let q8 = lp(800.0, 33_600, 38_400);
        assert!(q8 > 5e4, "the retriggered press must survive the first key-up: {q8}");
        assert!(q2 < 50.0, "the first key-up must release the OLDEST press of the key: {q2}");
        // Second key-up ends the newest press; after the full ramp, gone.
        let r8 = lp(800.0, 64_800, 69_600);
        assert!(r8 < 50.0, "second key-up must end the newest voice: {r8}");
    }

    #[test]
    fn v183_sampler_note_off_tracks_channel() {
        let reg = v51_registry();
        v183_tones();
        let inst = v51_sampler(&reg);
        // Same root key, two velocity LAYERS: ch-0 plays with vel 64 ->
        // the 200 Hz asset; ch-1 plays with vel 112 -> the 800 Hz asset.
        // Frequency identity survives release tails: which LINE died
        // says exactly which press the key-up released.
        inst.set_map_curve(&[(0, 60, 64), (1, 60, 112)], 0, 0);
        let mut ev: Vec<(u64, u8, u8, u8, u8)> = vec![
            (0, 3, 0, 60, 64),     // ch 0 press -> 200 Hz
            (4_800, 3, 1, 60, 112), // ch 1 press -> 800 Hz (same note!)
            (14_400, 0, 1, 60, 0), // release the ch-1 key (NEWER press)
            (45_600, 0, 0, 60, 0), // release the ch-0 key
        ];
        let x = v183_render(&inst, &mut ev, 72_000);
        let lp = |f: f64, a: usize, b: usize| line_power(&x, f, 48000.0, a, b);
        let p2 = lp(200.0, 7_200, 9_600);
        let p8 = lp(800.0, 7_200, 9_600);
        assert!(p2 > 5e4 && p8 > 5e4, "both layers must sound before the offs: {p2} {p8}");
        // Window starts 18.2k frames after the ch-1 off (release floor
        // kills that voice by 16.6k): the 800 Hz LINE is gone while the
        // 200 Hz line — SAME note, other channel — still plays at full
        // level. A ch-blind matcher would have released the OLDEST
        // press (ch 0!) and read the opposite.
        let q2 = lp(200.0, 33_600, 38_400);
        let q8 = lp(800.0, 33_600, 38_400);
        assert!(q2 > 5e4, "the ch-0 voice (same note!) must live through the ch-1 off: {q2}");
        assert!(q8 < 50.0, "the ch-1 voice must be released by its own key: {q8}");
        // After the ch-0 off (+ its full release ramp) everything is gone.
        let r2 = lp(200.0, 64_800, 69_600);
        let r8 = lp(800.0, 64_800, 69_600);
        assert!(r2 < 50.0 && r8 < 50.0, "both offs must end the instrument: {r2} {r8}");
    }

    // ===================== v187 acceptance pins (SAMP-LP-1) =====================
    //
    // Sample loop: the sample-edit loop region (SampleEdit.loop_*)
    // reaches the bundled sampler through SynthHostV1::load_loop —
    // frames into the load_asset buffer, end EXCLUSIVE, clamped here
    // (MIN_LOOP_FRAMES floor, no backwards spans). Looping voices wrap
    // while they live, past the sample end; OFF (the default) is
    // byte-identical to the one-shot render (card t_d1583352).
    //
    // HOST_TABLE/HOST_LOOPS are process globals like the asset table the
    // v51/v183 pins already swap: every v187 pin publishes BOTH tables
    // it depends on up front and resets the loop table to empty when it
    // ends, so no pin inherits a stale region.

    /// The loop host-query, as a script would call it.
    fn v187_query(id: u32) -> Option<(f64, f64)> {
        let (mut a, mut b) = (f64::NAN, f64::NAN);
        if (HOST.load_loop)(id, &mut a, &mut b) == 1 {
            Some((a, b))
        } else {
            None
        }
    }

    #[test]
    fn v187_host_loop_ms_to_frames_and_clamps() {
        let table = |n: usize| -> Arc<Vec<Arc<[f32]>>> {
            Arc::new(vec![Arc::from(vec![0.0f32; n])])
        };
        let q = |on: bool, s: f32, e: f32| {
            set_host_loops(Arc::new(vec![HostLoop { on, start_ms: s, end_ms: e, ..Default::default() }]));
            v187_query(0)
        };
        set_host_assets(table(4801), 48_000); // 100 ms + 1 frame
        // OFF and unknown ids answer 0.
        assert_eq!(q(false, 10.0, 20.0), None, "loop_on=false must answer OFF");
        set_host_loops(Arc::new(vec![]));
        assert_eq!(v187_query(0), None, "missing entry must answer OFF");
        assert_eq!(q(true, 10.0, 20.0), Some((480.0, 960.0)), "10/20 ms @48k = 480/960 frames");
        // Sentinel: end_ms 0 = to buffer end; the exclusive boundary is
        // capped at len-1 so a wrapped voice can always interpolate.
        assert_eq!(q(true, 0.0, 0.0), Some((0.0, 4800.0)), "sentinel = len-1");
        // Past-the-end and negative inputs fold into [0, len-1].
        assert_eq!(q(true, -50.0, 500.0), Some((0.0, 4800.0)), "clamped both ends");
        // A backwards span is GUARDED (never negative/zero), never a
        // silent pass-through.
        let r = q(true, 100.0, 10.0).expect("backwards span must be guarded, not rejected");
        assert!(
            r.0 < r.1 && r.1 - r.0 >= MIN_LOOP_FRAMES && r.1 <= 4800.0,
            "backwards span guard: {r:?}"
        );
        // Degenerate spans widen to exactly the floor...
        let r = q(true, 10.0, 10.1).unwrap();
        assert!((r.1 - r.0 - MIN_LOOP_FRAMES).abs() < 1e-9, "tiny span widened to floor: {r:?}");
        // ...pulled back at the tail so it never leaves the buffer.
        let r = q(true, 99.9, 100.0).unwrap();
        assert!(
            (r.1 - 4800.0).abs() < 1e-9 && (r.1 - r.0 - MIN_LOOP_FRAMES).abs() < 1e-9,
            "tail widen: {r:?}"
        );
        // Non-finite regions degrade to a clamped sane loop, not NaN.
        set_host_loops(Arc::new(vec![HostLoop { on: true, start_ms: f32::NAN, end_ms: f32::INFINITY, ..Default::default() }]));
        let r = v187_query(0).expect("NaN region must be clamped, not rejected");
        assert!((r.0 - 0.0).abs() < 1e-9 && (r.1 - 4800.0).abs() < 1e-9, "NaN/inf fold: {r:?}");
        // Buffers shorter than the floor (plus the interp frame) loop
        // at the exact boundary and refuse below it.
        set_host_assets(table(33), 48_000);
        assert_eq!(q(true, 0.0, 0.0), Some((0.0, 32.0)), "len 33 sits at the floor");
        set_host_assets(table(32), 48_000);
        assert_eq!(q(true, 0.0, 0.0), None, "len 32 cannot loop");
        set_host_assets(table(0), 48_000);
        assert_eq!(q(true, 0.0, 0.0), None, "empty buffer cannot loop");
        set_host_loops(Arc::new(vec![]));
    }

    /// The sampler rendering 240 ms of a held note on a 100 ms asset,
    /// through a FRESH instance (voices + cache start clean).
    fn v187_render_held(reg: &Registry) -> Vec<f32> {
        let inst = reg
            .create_instance("sampler", 48_000.0, &[0.0, 48.0, 1.0])
            .expect("sampler instance");
        inst.set_map_curve(&[(0, 60, 127)], 0, 0);
        let mut ev = vec![(0u64, 3u8, 0u8, 60u8, 110u8), (40_000, 0, 0, 60, 0)];
        let mut out = vec![0f32; 24_000];
        crate::audio::render_midi_events(&inst, &mut ev, 0, out.len(), &mut out);
        out
    }

    fn v187_tone(freq: f64, n: usize) -> Arc<[f32]> {
        (0..n)
            .map(|i| (i as f64 * std::f64::consts::TAU * freq / 48_000.0).sin() as f32 * 0.5)
            .collect()
    }

    #[test]
    fn v187_sampler_loop_sounds_past_sample_end() {
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry();
        set_host_assets(Arc::new(vec![v187_tone(200.0, 4800)]), 48_000);
        set_host_loops(Arc::new(vec![]));
        // OFF control: the voice dies at the 100 ms buffer end and the
        // rest of the render is silent.
        let off = v187_render_held(&reg);
        set_host_loops(Arc::new(vec![HostLoop { on: true, start_ms: 0.0, end_ms: 0.0, ..Default::default() }]));
        let on = v187_render_held(&reg);
        set_host_loops(Arc::new(vec![]));
        let p = |x: &[f32], a: usize| line_power(x, 200.0, 48000.0, a, a + 9_600);
        assert!(p(&off, 14_400) < 1.0, "OFF render must still end at the sample end");
        assert!(p(&on, 14_400) > 5e4, "looped voice must still sound at t = 5x sample length");
        // Still going 15 s of region later in the same render? (10x the
        // sample length — one continuous render, no retrigger.)
        assert!(p(&on, 24_000 - 4_800) > 5e4, "loop sustains to the very end of the render");
    }

    #[test]
    fn v187_sampler_loop_wrap_math_is_sample_exact() {
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry();
        // 217 Hz vs a 960-frame region: 4.34 periods per span, so a
        // one-frame wrap error is audible in the periodicity check.
        set_host_assets(Arc::new(vec![v187_tone(217.0, 4800)]), 48_000);
        set_host_loops(Arc::new(vec![]));
        let one = v187_render_held(&reg);
        set_host_loops(Arc::new(vec![HostLoop { on: true, start_ms: 10.0, end_ms: 30.0, ..Default::default() }]));
        let lp = v187_render_held(&reg);
        set_host_loops(Arc::new(vec![]));
        // Region = [480, 1440); rate 1.0 (map root == note == 60, asset
        // rate == instance rate) so positions are exact integers.
        // (a) the pre-region head plays unchanged before the first wrap;
        for k in 100..480 {
            assert_eq!(lp[k], one[k], "head before loop_start must play once, unchanged @{k}");
        }
        // (b) the wrap lands EXACTLY on loop_start (no drift, no copy of
        // the region tail): frame 1440 repeats frame 480's value.
        assert!((lp[1440] - one[480]).abs() < 1e-6, "first wrap must land on loop_start");
        // (c) strict periodicity at the span once looping (two full
        // wraps in): the signal repeats every 960 frames, sample-exact.
        for k in 2500..4400 {
            let d = (lp[k] - lp[k + 960]).abs();
            assert!(d < 1e-6, "loop period broken at {k}: {d}");
        }
        // (d) non-vacuity: past the (wrapped) end, the looped render is
        // NOT the one-shot render — a pin that passed with looping dead
        // would compare equal here.
        let (mut maxd, mut cnt) = (0.0f32, 0usize);
        for k in 1440..2400 {
            maxd = maxd.max((lp[k] - one[k]).abs());
            cnt += 1;
        }
        assert!(maxd > 0.05, "looped past-end audio must differ from the one-shot ({cnt} samples)");
    }

    #[test]
    fn v187_sampler_loop_off_bit_exact() {
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry();
        set_host_assets(Arc::new(vec![v187_tone(200.0, 4800)]), 48_000);
        set_host_loops(Arc::new(vec![]));
        let none = v187_render_held(&reg);
        // OFF with POPULATED region values: the `on` flag alone decides.
        set_host_loops(Arc::new(vec![HostLoop { on: false, start_ms: 10.0, end_ms: 30.0, ..Default::default() }]));
        let off = v187_render_held(&reg);
        set_host_loops(Arc::new(vec![]));
        assert_eq!(off, none, "loop OFF must be byte-identical to no region at all");
        assert!(
            line_power(&off, 200.0, 48000.0, 9_600, 24_000) < 1.0,
            "OFF voice must still be a one-shot (silent past the buffer end)"
        );
    }

    #[test]
    fn v187_api_contract_load_loop_documented() {
        // The contract file must ship the exact callable signature and
        // the sampler must actually consult it (doc-pins are code-form,
        // read from the SCRIPT files, so no self-matching literals).
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let api = std::fs::read_to_string(root.join("synths").join("synth_api.rs")).unwrap();
        let script = std::fs::read_to_string(root.join("synths").join("sampler.rs")).unwrap();
        assert!(
            api.contains("pub load_loop: extern \"C\" fn(id: u32, start: *mut f64, end: *mut f64) -> u8"),
            "synth_api.rs lost the load_loop field declaration"
        );
        assert!(api.contains("end EXCLUSIVE"), "load_loop contract must state boundary semantics");
        assert!(
            script.contains("(host.load_loop)(id, &mut ls, &mut le)"),
            "the bundled sampler no longer polls load_loop"
        );
    }


    // ===================== v190 acceptance pins (SAMP-LP-2) =====================
    //
    // Attack/tail trim: the per-asset trim window (SampleEdit.attack_offset_ms
    // / tail_cut_ms) reaches the bundled sampler through
    // SynthHostV1::load_trim — start frame inclusive, stop frame EXCLUSIVE,
    // clamped ONCE by `trim_window` (single authority). A voice starts at
    // `start`, dies when its position reaches `end`, and the loop region
    // is folded INTO the window (`host_load_loop`), so a loop can never
    // reach into the cut tail. The default (offsets 0 / table missing)
    // renders byte-identical to the pre-v190 sampler (card t_22ddd221).
    //
    // HOST_TRIMS is a process global like v187's HOST_LOOPS: every pin
    // publishes BOTH tables it reads up front and resets them to empty
    // when it ends, so no pin inherits a stale window.

    /// The trim host-query, as a script would call it.
    fn v190_trim_query(id: u32) -> Option<(f64, f64)> {
        let (mut a, mut b) = (f64::NAN, f64::NAN);
        if (HOST.load_trim)(id, &mut a, &mut b) == 1 {
            Some((a, b))
        } else {
            None
        }
    }

    #[test]
    fn v190_host_trim_ms_to_frames_and_clamps() {
        let table = |n: usize| -> Arc<Vec<Arc<[f32]>>> {
            Arc::new(vec![Arc::from(vec![0.0f32; n])])
        };
        let q = |atk: f32, tail: f32| {
            set_host_trims(Arc::new(vec![HostTrim { attack_ms: atk, tail_ms: tail }]));
            v190_trim_query(0)
        };
        set_host_assets(table(4801), 48_000); // 100 ms + 1 frame
        // Defaults answer untouched (the branch-skip that keeps the
        // render byte-identical), explicit and table-missing alike.
        assert_eq!(q(0.0, 0.0), None, "zero trims must answer untouched");
        set_host_trims(Arc::new(vec![]));
        assert_eq!(v190_trim_query(0), None, "missing entry must answer untouched");
        assert_eq!(v190_trim_query(9), None, "unknown id must answer untouched");
        // 5/10 ms @48k = frames 240/480: window = [240, 4800-480).
        assert_eq!(q(5.0, 10.0), Some((240.0, 4320.0)), "ms->frames at table rate");
        // Negative offsets fold to untouched, never to a wrap-around.
        assert_eq!(q(-50.0, -5.0), None, "negative trims fold to untouched");
        // Attack past the buffer end leaves the floor window at the tail...
        assert_eq!(q(1000.0, 0.0), Some((4768.0, 4800.0)), "attack clamps to window floor");
        // ...and a tail cut past it leaves the floor window at the head.
        assert_eq!(q(0.0, 1000.0), Some((0.0, 32.0)), "tail clamps to window floor");
        // A non-finite field folds to 0 (that offset inactive) while the
        // finite field still applies — never NaN, never total rejection.
        set_host_trims(Arc::new(vec![HostTrim { attack_ms: f32::NAN, tail_ms: 10.0 }]));
        let r = v190_trim_query(0).expect("NaN attack must be folded, not rejected");
        assert_eq!(r, (0.0, 4320.0), "NaN attack folds to 0, tail applies: {r:?}");
        set_host_trims(Arc::new(vec![HostTrim { attack_ms: 5.0, tail_ms: f32::INFINITY }]));
        let r = v190_trim_query(0).expect("inf tail must be folded, not rejected");
        assert_eq!(r, (240.0, 4800.0), "inf tail folds to 0, attack applies: {r:?}");
        // A buffer that cannot hold MIN_LOOP_FRAMES + the interp frame is
        // never trimmed.
        set_host_assets(table(33), 48_000);
        assert_eq!(q(0.0, 0.1), None, "len 33 has no trim room beyond the floor");
        set_host_assets(table(32), 48_000);
        assert_eq!(q(0.0, 0.1), None, "len 32 cannot be trimmed");
        set_host_assets(table(0), 48_000);
        assert_eq!(q(1.0, 1.0), None, "empty buffer cannot be trimmed");
        set_host_trims(Arc::new(vec![]));
    }

    #[test]
    fn v190_host_loop_clamped_into_trim_window() {
        let table = |n: usize| -> Arc<Vec<Arc<[f32]>>> {
            Arc::new(vec![Arc::from(vec![0.0f32; n])])
        };
        set_host_assets(table(4801), 48_000);
        // Attack 20 ms + tail 40 ms @48k -> window [960, 2880).
        set_host_trims(Arc::new(vec![HostTrim { attack_ms: 20.0, tail_ms: 40.0 }]));
        // A whole-buffer loop (sentinel end) folds into the window: the
        // loop neither starts inside the attack nor reaches the cut tail.
        set_host_loops(Arc::new(vec![HostLoop { on: true, start_ms: 0.0, end_ms: 0.0, ..Default::default() }]));
        assert_eq!(
            v187_query(0),
            Some((960.0, 2880.0)),
            "loop must not extend into attack region or cut tail"
        );
        // A loop sitting entirely past the cut tail is pulled onto the
        // window tail (floor span, inside the window).
        set_host_loops(Arc::new(vec![HostLoop { on: true, start_ms: 90.0, end_ms: 100.0, ..Default::default() }]));
        let r = v187_query(0).expect("out-of-window loop must be guarded, not rejected");
        assert!(
            r.0 >= 960.0 && r.1 <= 2880.0 && r.1 - r.0 >= MIN_LOOP_FRAMES && r.1 > r.0,
            "out-of-window loop folds into window: {r:?}"
        );
        assert_eq!(r, (2848.0, 2880.0), "exact window-tail fold");
        // A loop starting inside the attack region starts at the window
        // head (the skipped head can never be looped back to).
        set_host_loops(Arc::new(vec![HostLoop { on: true, start_ms: 10.0, end_ms: 25.0, ..Default::default() }]));
        assert_eq!(v187_query(0), Some((960.0, 1200.0)), "loop start lifted to attack start");
        // Loop OFF still answers OFF — the trim is orthogonal to looping.
        set_host_loops(Arc::new(vec![HostLoop { on: false, start_ms: 0.0, end_ms: 0.0, ..Default::default() }]));
        assert_eq!(v187_query(0), None, "loop OFF must stay OFF despite the trim");
        // No trim: every pre-v190 loop value is byte-identical.
        set_host_trims(Arc::new(vec![]));
        set_host_loops(Arc::new(vec![HostLoop { on: true, start_ms: 0.0, end_ms: 0.0, ..Default::default() }]));
        assert_eq!(v187_query(0), Some((0.0, 4800.0)), "no-trim sentinel unchanged");
        set_host_loops(Arc::new(vec![HostLoop { on: true, start_ms: 10.0, end_ms: 25.0, ..Default::default() }]));
        assert_eq!(v187_query(0), Some((480.0, 1200.0)), "no-trim region unchanged");
        set_host_loops(Arc::new(vec![]));
    }

    /// Asset 0 = a ramp whose frame k holds value k: at rate 1.0 EVERY
    /// output sample names the frame it played, so start-frame selection
    /// and the effective end are frame-exact assertions, no DSP stats.
    fn v190_ramp(n: usize) -> Arc<[f32]> {
        (0..n).map(|i| i as f32).collect()
    }

    /// Render 240 ms of a held note (60 @127) over the ramp asset in a
    /// FRESH instance: map root 60 + asset rate == instance rate + gain
    /// param 1.0 => voice rate exactly 1.0 and output exactly the frame
    /// value (no gain math touched).
    fn v190_render_held(reg: &Registry) -> Vec<f32> {
        // v445: the frame-index ramp (0..4800) does not end near 0, so the
        // AUTO declick would ramp its tail; these pins own the FRAME law,
        // so they run under the explicit 0 ms attack/release override.
        set_host_envs(Arc::new(vec![HostEnv { attack_ms: Some(0.0), release_ms: Some(0.0), ..Default::default() }]));
        let out = v190_render_held_env(reg);
        set_host_envs(Arc::new(vec![]));
        out
    }

    fn v190_render_held_env(reg: &Registry) -> Vec<f32> {
        let inst = reg
            .create_instance("sampler", 48_000.0, &[0.0, 48.0, 1.0])
            .expect("sampler instance");
        inst.set_map_curve(&[(0, 60, 127)], 0, 0);
        let mut ev = vec![(0u64, 3u8, 0u8, 60u8, 127u8), (40_000, 0, 0, 60, 0)];
        let mut out = vec![0f32; 24_000];
        crate::audio::render_midi_events(&inst, &mut ev, 0, out.len(), &mut out);
        out
    }

    /// Today's default render, stated independently of the code under
    /// test: frame k sounds at sample k, the voice dies at `len - 1`
    /// (the interpolation-pair bound), then silence.
    fn v190_assert_baseline(x: &[f32]) {
        for (k, &v) in x.iter().enumerate().take(4800) {
            assert_eq!(v, k as f32, "untouched render must play frame {k}");
        }
        for (k, &v) in x.iter().enumerate().skip(4800) {
            assert_eq!(v, 0.0, "untouched one-shot must be silent past {k}");
        }
    }

    #[test]
    fn v190_sampler_trim_start_and_end_are_frame_exact() {
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry();
        set_host_assets(Arc::new(vec![v190_ramp(4801)]), 48_000);
        set_host_trims(Arc::new(vec![]));
        let full = v190_render_held(&reg);
        v190_assert_baseline(&full);
        // Attack 10 ms + tail 20 ms @48k = window [480, 3840).
        set_host_trims(Arc::new(vec![HostTrim { attack_ms: 10.0, tail_ms: 20.0 }]));
        let cut = v190_render_held(&reg);
        set_host_trims(Arc::new(vec![]));
        // Start-frame selection: the voice's FIRST sample is frame 480 —
        // the attack region never sounds (full[0] is frame 0: non-vacuity).
        assert_eq!(cut[0], 480.0, "voice must start at the attack frame");
        for (k, &v) in cut.iter().enumerate().take(3840 - 480) {
            assert_eq!(v, (480 + k) as f32, "trimmed render must play window frame {}", 480 + k);
        }
        // Effective end: frame 3840 (the first cut frame) NEVER sounds.
        for (k, &v) in cut.iter().enumerate().skip(3840 - 480) {
            assert_eq!(v, 0.0, "tail cut must silence past frame 3840 @{k}");
        }
        assert_ne!(full[3840], 0.0, "non-vacuity: the untouched render reaches that frame");
    }

    #[test]
    fn v190_sampler_trim_zero_table_bit_exact() {
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry();
        set_host_assets(Arc::new(vec![v190_ramp(4801)]), 48_000);
        set_host_trims(Arc::new(vec![]));
        let none = v190_render_held(&reg);
        v190_assert_baseline(&none);
        // Populated table, zero entries: must render byte-identical to
        // an empty table (the host answers untouched).
        set_host_trims(Arc::new(vec![HostTrim { attack_ms: 0.0, tail_ms: 0.0 }]));
        let zero = v190_render_held(&reg);
        // Negative entries fold to untouched the same way.
        set_host_trims(Arc::new(vec![HostTrim { attack_ms: -5.0, tail_ms: -2.0 }]));
        let neg = v190_render_held(&reg);
        set_host_trims(Arc::new(vec![]));
        assert_eq!(zero, none, "zero trims must be byte-identical to no table entry");
        assert_eq!(neg, none, "negative trims must be byte-identical to no table entry");
    }

    #[test]
    fn v190_sampler_loop_wraps_inside_trim_window() {
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry();
        set_host_assets(Arc::new(vec![v190_ramp(4801)]), 48_000);
        // Window [480, 3840): span 3360. Loop ON with the sentinel
        // region — the host folds it into the window, so every wrap
        // lands exactly on 480.
        set_host_trims(Arc::new(vec![HostTrim { attack_ms: 10.0, tail_ms: 20.0 }]));
        set_host_loops(Arc::new(vec![HostLoop { on: true, start_ms: 0.0, end_ms: 0.0, ..Default::default() }]));
        let out = v190_render_held(&reg);
        set_host_loops(Arc::new(vec![]));
        set_host_trims(Arc::new(vec![]));
        for (k, &v) in out.iter().enumerate() {
            assert_eq!(v, (480 + (k % 3360)) as f32, "loop must wrap inside [480,3840) @{k}");
        }
        // The frame values PROVE the loop never reached into the cut
        // tail: no output sample ever played frame 3840 or beyond.
        assert!(out.iter().all(|&v| (480.0..3840.0).contains(&v)), "loop frames stay inside the window");
    }

    #[test]
    fn v190_api_contract_load_trim_documented() {
        // The contract file must ship the exact callable signature and
        // the sampler must actually poll it AND apply the stop gate
        // (doc-pins are code-form, read from the SCRIPT files, so no
        // self-matching literals).
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let api = std::fs::read_to_string(root.join("synths").join("synth_api.rs")).unwrap();
        let script = std::fs::read_to_string(root.join("synths").join("sampler.rs")).unwrap();
        assert!(
            api.contains("pub load_trim: extern \"C\" fn(id: u32, start: *mut f64, end: *mut f64) -> u8"),
            "synth_api.rs lost the load_trim field declaration"
        );
        assert!(
            script.contains("(host.load_trim)(id, &mut tstart, &mut tend)"),
            "the bundled sampler no longer polls load_trim"
        );
        assert!(
            script.contains("v.te > 0.0 && v.pos >= v.te"),
            "the bundled sampler no longer applies the trim stop gate"
        );
    }


    // ===================== v442 pins (sampler env model, card t_64880107) =====================

    fn v442_env_query(id: u32) -> Option<SynthEnvV1> {
        let mut o = SynthEnvV1 { mask: 0xDEAD, curve: 77, attack_ms: -9.0, decay_ms: -9.0, sustain: -9.0, release_ms: -9.0 };
        if (HOST.load_env)(id, &mut o) == 1 {
            Some(o)
        } else {
            assert_eq!(o.mask, 0xDEAD, "answer 0 must leave *out untouched");
            None
        }
    }

    #[test]
    fn v442_host_env_clamps_and_unset_is_representable() {
        set_host_envs(Arc::new(vec![]));
        assert_eq!(v442_env_query(0), None, "missing table entry = all auto");
        set_host_envs(Arc::new(vec![HostEnv::default()]));
        assert_eq!(v442_env_query(0), None, "all-None entry = all auto");
        assert_eq!(v442_env_query(5), None, "unknown id = all auto");
        assert_eq!((HOST.load_env)(0, std::ptr::null_mut()), 0, "null out is safe");
        set_host_envs(Arc::new(vec![HostEnv {
            attack_ms: Some(2.0),
            decay_ms: None,
            sustain: Some(0.5),
            release_ms: Some(30.0),
            curve: Some(2),
        }]));
        let e = v442_env_query(0).expect("set fields answer 1");
        assert_eq!(e.mask, 1 | 4 | 8 | 16, "mask names exactly the SET fields");
        assert_eq!((e.attack_ms, e.sustain, e.release_ms, e.curve), (2.0, 0.5, 30.0, 2));
        assert_eq!(e.decay_ms, 0.0, "unset slot is zero");
        set_host_envs(Arc::new(vec![HostEnv {
            attack_ms: Some(-5.0),
            decay_ms: Some(1.0e9),
            sustain: Some(7.0),
            release_ms: Some(0.0),
            curve: Some(200),
        }]));
        let e = v442_env_query(0).unwrap();
        assert_eq!((e.attack_ms, e.decay_ms, e.sustain, e.release_ms), (0.0, ENV_MAX_MS, 1.0, 0.0));
        assert_eq!(e.curve, 0, "unknown curve id folds to linear");
        set_host_envs(Arc::new(vec![HostEnv { sustain: Some(-3.0), curve: Some(255), ..Default::default() }]));
        let e = v442_env_query(0).unwrap();
        assert_eq!((e.sustain, e.curve), (0.0, 255), "negative sustain -> 0; custom id kept");
        set_host_envs(Arc::new(vec![HostEnv {
            attack_ms: Some(f32::NAN),
            decay_ms: Some(f32::INFINITY),
            sustain: Some(f32::NEG_INFINITY),
            release_ms: Some(4.0),
            curve: None,
        }]));
        let e = v442_env_query(0).unwrap();
        assert_eq!(e.mask, 8, "only the finite field survives");
        assert!(e.attack_ms == 0.0 && e.decay_ms == 0.0 && e.sustain == 0.0);
        set_host_envs(Arc::new(vec![HostEnv { attack_ms: Some(f32::NAN), ..Default::default() }]));
        assert_eq!(v442_env_query(0), None, "all-non-finite = all auto");
        set_host_envs(Arc::new(vec![]));
    }

    // v444 (card t_534717e9) RETARGET of the v442 pin: v442 proved the env
    // table was inert while no voice read it. The engine now honours it, so
    // the contract splits in two - an all-unset entry is still byte-identical
    // (the identity law), a SET entry must change the render (non-vacuity;
    // the shape pins are the v444_ family below).
    #[test]
    fn v442_sampler_render_byte_identical_with_env_table() {
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry();
        set_host_assets(Arc::new(vec![v190_ramp(4801)]), 48_000);
        set_host_trims(Arc::new(vec![]));
        set_host_envs(Arc::new(vec![]));
        let base = v190_render_held(&reg); // explicit 0/0 override = the v442 identity
        v190_assert_baseline(&base);
        let none = v190_render_held_env(&reg); // no table: the v445 AUTO path
        set_host_envs(Arc::new(vec![HostEnv::default()]));
        let unset = v190_render_held_env(&reg);
        assert_eq!(unset, none, "an all-unset env entry must not change the sampler output");
        assert_ne!(none, base, "v445: the auto path ramps this non-zero-ended ramp asset's tail");
        set_host_envs(Arc::new(vec![HostEnv {
            attack_ms: Some(5.0),
            decay_ms: Some(10.0),
            sustain: Some(0.3),
            release_ms: Some(40.0),
            curve: Some(1),
        }]));
        assert!(v442_env_query(0).is_some(), "non-vacuity: the table answers");
        let with = v190_render_held_env(&reg);
        set_host_envs(Arc::new(vec![]));
        assert_ne!(with, base, "v444: a set envelope must now shape the sampler output");
    }

    #[test]
    fn v442_api_contract_load_env_documented() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let api = std::fs::read_to_string(root.join("synths").join("synth_api.rs")).unwrap();
        let script = std::fs::read_to_string(root.join("synths").join("sampler.rs")).unwrap();
        assert!(
            api.contains("pub load_env: extern \"C\" fn(id: u32, out: *mut SynthEnvV1) -> u8"),
            "synth_api.rs lost the load_env field declaration"
        );
        assert!(api.contains("pub struct SynthEnvV1"), "SynthEnvV1 record missing");
        assert!(
            script.contains("(host.load_env)(id, &mut env)"),
            "the bundled sampler no longer polls load_env"
        );
    }

    // ===================== v444 pins (sampler env engine, card t_534717e9) =====================
    // Rig: ONE slot (root 60, vel 127), note 60 @127, gain param 1.0 =>
    // voice rate exactly 1.0 and output = buffer value x envelope level.

    fn v444_render(reg: &Registry, buf: Arc<[f32]>, env: Option<HostEnv>, off: u64, n: usize) -> Vec<f32> {
        set_host_assets(Arc::new(vec![buf]), 48_000);
        set_host_envs(Arc::new(env.into_iter().collect()));
        let inst = v51_sampler(reg);
        inst.set_map_curve(&[(0, 60, 127)], 0, 0);
        let mut ev = vec![(0u64, 3u8, 0u8, 60u8, 127u8), (off, 0, 0, 60, 0)];
        let mut out = vec![0f32; n];
        crate::audio::render_midi_events(&inst, &mut ev, 0, n, &mut out);
        set_host_envs(Arc::new(vec![]));
        out
    }

    fn v444_ones(len: usize) -> Arc<[f32]> {
        vec![1.0f32; len].into()
    }

    /// A DC-offset buffer: starts AND ends at 0.5 (never at 0).
    fn v444_dc(len: usize) -> Arc<[f32]> {
        vec![0.5f32; len].into()
    }

    fn v444_max_step(x: &[f32]) -> f32 {
        let mut prev = 0.0f32;
        let mut m = 0.0f32;
        for &v in x {
            m = m.max((v - prev).abs());
            prev = v;
        }
        m
    }

    fn v444_near(x: f32, want: f32, tol: f32, what: &str) {
        assert!((x - want).abs() <= tol, "{what}: got {x}, want {want} +- {tol}");
    }

    #[test]
    fn v444_repro_dc_buffer_clicks_without_env_and_is_smooth_with_it() {
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry();
        // Pre-change behaviour (explicit 0 ms pair; v445 made unset = AUTO): a DC buffer steps 0 -> 0.5 at
        // the note start AND 0.5 -> 0 at the buffer end.
        let off = HostEnv { attack_ms: Some(0.0), release_ms: Some(0.0), ..Default::default() };
        let raw = v444_render(&reg, v444_dc(4801), Some(off), 40_000, 8_000);
        assert!(raw[0] > 0.2, "repro: the first sample steps from silence: {}", raw[0]);
        let last = raw.iter().rposition(|&v| v != 0.0).unwrap();
        assert!(raw[last] > 0.2 && raw[last + 1] == 0.0, "repro: the buffer-end hard stop steps from {}", raw[last]);
        assert!(v444_max_step(&raw) > 0.2, "repro: max adjacent step > 0.2 pre-change");
        // Stated threshold after: max adjacent step < 0.02 (a 2 ms attack of
        // a 0.5 buffer is <= 0.0053/sample linear) at start, buffer end.
        let env = HostEnv { attack_ms: Some(2.0), release_ms: Some(3.0), ..Default::default() };
        let held = v444_render(&reg, v444_dc(4801), Some(env), 40_000, 8_000);
        let m = v444_max_step(&held);
        assert!(m < 0.02, "start + buffer-end max step {m} must be < 0.02");
        assert!(held[0].abs() < 0.02, "note starts from ~0: {}", held[0]);
        let lastn = held.iter().rposition(|&v| v != 0.0).unwrap();
        assert!(held[lastn].abs() < 0.02, "buffer end fades to ~0: {}", held[lastn]);
        // Note-off mid-buffer (release ramp) and the tail-cut path.
        let off = v444_render(&reg, v444_dc(4801), Some(env), 2_000, 8_000);
        assert!(v444_max_step(&off) < 0.02, "note-off max step {}", v444_max_step(&off));
        let t = HostTrim { attack_ms: 0.0, tail_ms: 20.0 };
        set_host_trims(Arc::new(vec![t]));
        let cut = v444_render(&reg, v444_dc(4801), Some(env), 40_000, 8_000);
        set_host_trims(Arc::new(vec![]));
        assert!(v444_max_step(&cut) < 0.02, "tail-cut max step {}", v444_max_step(&cut));
        let lastc = cut.iter().rposition(|&v| v != 0.0).unwrap();
        assert!(lastc < lastn, "non-vacuity: the tail cut ends earlier ({lastc} < {lastn})");
    }

    #[test]
    fn v444_attack_shape_linear_and_curve() {
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry();
        // 10 ms attack = 480 frames, linear: level k/480.
        let x = v444_render(&reg, v444_ones(4801), Some(HostEnv { attack_ms: Some(10.0), ..Default::default() }), 40_000, 4_000);
        v444_near(x[0], 0.0, 1e-6, "linear attack @0");
        v444_near(x[120], 0.25, 1e-4, "linear attack @120");
        v444_near(x[240], 0.5, 1e-4, "linear attack @240");
        v444_near(x[479], 479.0 / 480.0, 1e-4, "linear attack @479");
        v444_near(x[480], 1.0, 1e-6, "attack done @480");
        v444_near(x[3000], 1.0, 1e-6, "held at 1.0");
        // Sine (id 1): the rising arm is sin(pi/2 t).
        let y = v444_render(&reg, v444_ones(4801), Some(HostEnv { attack_ms: Some(10.0), curve: Some(1), ..Default::default() }), 40_000, 4_000);
        v444_near(y[240], (std::f32::consts::FRAC_PI_4).sin(), 1e-3, "sine attack @240");
        v444_near(y[480], 1.0, 1e-6, "sine attack done");
        assert!((y[240] - x[240]).abs() > 0.1, "non-vacuity: the curve id changes the shape");
    }

    #[test]
    fn v444_decay_to_sustain_shape() {
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry();
        // No attack, decay 10 ms (480) to sustain 0.4, linear.
        let env = HostEnv { attack_ms: Some(0.0), decay_ms: Some(10.0), sustain: Some(0.4), ..Default::default() };
        let x = v444_render(&reg, v444_ones(4801), Some(env), 40_000, 4_000);
        v444_near(x[0], 1.0, 1e-6, "decay starts at 1");
        v444_near(x[240], 0.7, 1e-4, "decay midpoint");
        v444_near(x[480], 0.4, 1e-4, "decay lands on sustain");
        v444_near(x[3000], 0.4, 1e-6, "sustain holds while the key is down");
        // Attack THEN decay: 5 ms attack (240) then the 480-frame decay.
        let env = HostEnv { attack_ms: Some(5.0), decay_ms: Some(10.0), sustain: Some(0.4), ..Default::default() };
        let y = v444_render(&reg, v444_ones(4801), Some(env), 40_000, 4_000);
        v444_near(y[120], 0.5, 1e-4, "attack half");
        v444_near(y[240], 1.0, 1e-4, "attack peak");
        v444_near(y[240 + 240], 0.7, 1e-4, "decay midpoint after the attack");
        v444_near(y[240 + 480 + 100], 0.4, 1e-6, "sustain after attack+decay");
    }

    #[test]
    fn v444_release_ramp_runs_from_the_held_level() {
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry();
        // Release 20 ms (960) linear, off at 3000 from sustain 1.0.
        let env = HostEnv { release_ms: Some(20.0), ..Default::default() };
        let x = v444_render(&reg, v444_ones(9_000), Some(env), 3_000, 6_000);
        v444_near(x[2_999], 1.0, 1e-6, "held until the off");
        v444_near(x[3_000 + 480], 0.5, 2e-3, "release midpoint");
        v444_near(x[3_000 + 960 + 50], 0.0, 1e-6, "voice off after the ramp");
        // Off mid-decay: the ramp starts from the FROZEN level (0.7), not 1.
        let env = HostEnv { attack_ms: Some(0.0), decay_ms: Some(10.0), sustain: Some(0.4), release_ms: Some(20.0), ..Default::default() };
        let y = v444_render(&reg, v444_ones(9_000), Some(env), 240, 3_000);
        v444_near(y[240], 0.7, 2e-3, "release starts at the frozen decay level");
        v444_near(y[240 + 480], 0.35, 3e-3, "release midpoint from the frozen level");
        v444_near(y[240 + 960 + 50], 0.0, 1e-6, "silent after");
    }

    #[test]
    fn v444_tail_ramp_out_before_buffer_end_and_tail_cut() {
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry();
        // release 10 ms (480) doubles as the tail ramp. Buffer 4801 frames:
        // the hard stop is frame 4800 (interpolation-pair bound).
        let env = HostEnv { release_ms: Some(10.0), ..Default::default() };
        let x = v444_render(&reg, v444_ones(4801), Some(env), 40_000, 6_000);
        v444_near(x[4_000], 1.0, 1e-6, "full level before the ramp-out");
        v444_near(x[4_800 - 480], 1.0, 1e-4, "ramp-out starts 480 frames before the end");
        v444_near(x[4_800 - 240], 0.5, 3e-3, "ramp-out midpoint");
        assert!(x[4_799] < 0.01, "last sound is ~0: {}", x[4_799]);
        assert_eq!(x[4_800], 0.0, "silent after the stop");
        // Tail cut (trim tail 20 ms): the ramp-out lands on the cut frame.
        set_host_trims(Arc::new(vec![HostTrim { attack_ms: 0.0, tail_ms: 20.0 }]));
        let c = v444_render(&reg, v444_ones(4801), Some(env), 40_000, 6_000);
        set_host_trims(Arc::new(vec![]));
        let last = c.iter().rposition(|&v| v != 0.0).unwrap();
        assert!(last < 4_000, "non-vacuity: the cut ends the voice early ({last})");
        assert!(c[last] < 0.01, "ramp ends ~0 at the cut: {}", c[last]);
        v444_near(c[last - 240], 0.5, 4e-3, "cut ramp midpoint");
    }

    #[test]
    fn v444_unset_fields_keep_v183_release_and_one_shot_identity() {
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry();
        v183_tones();
        let inst = v51_sampler(&reg);
        inst.set_map_curve(&[(0, 60, 127)], 0, 0);
        let mut ev = vec![(0u64, 3u8, 0u8, 60u8, 110u8), (9_600, 0, 0, 60, 0)];
        set_host_envs(Arc::new(vec![]));
        let base = v183_render(&inst, &mut ev, 30_000);
        // Only the ATTACK set: past the 5 ms ramp the output is bit-identical
        // to the untouched render, release (exponential v183) included.
        set_host_envs(Arc::new(vec![HostEnv { attack_ms: Some(5.0), ..Default::default() }]));
        let inst2 = v51_sampler(&reg);
        inst2.set_map_curve(&[(0, 60, 127)], 0, 0);
        let mut ev2 = vec![(0u64, 3u8, 0u8, 60u8, 110u8), (9_600, 0, 0, 60, 0)];
        let with = v183_render(&inst2, &mut ev2, 30_000);
        set_host_envs(Arc::new(vec![]));
        assert_ne!(with[..240], base[..240], "non-vacuity: the attack changed the start");
        assert_eq!(with[240..], base[240..], "unset release/decay/sustain must stay byte-identical");
    }

    #[test]
    fn v444_envelope_is_per_note_never_retriggered_at_the_loop_seam() {
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry();
        // Loop 10..30 ms of a constant-1.0 buffer: ~25 wraps in 24 000
        // frames. Attack 10 ms + release 20 ms (the release doubles as the
        // tail ramp, which a looping voice must NOT take).
        v195_loop(true, 10.0, 30.0, 0);
        let env = HostEnv { attack_ms: Some(10.0), release_ms: Some(20.0), ..Default::default() };
        let x = v444_render(&reg, v444_ones(4801), Some(env), 20_000, 24_000);
        v195_loop(true, 10.0, 30.0, 0);
        let nolp = {
            set_host_loops(Arc::new(vec![]));
            v444_render(&reg, v444_ones(4801), Some(env), 20_000, 24_000)
        };
        set_host_loops(Arc::new(vec![]));
        assert_eq!(nolp[10_000], 0.0, "non-vacuity: without the loop the one-shot is over");
        for (k, &v) in x.iter().enumerate().take(20_000).skip(480) {
            assert!(v > 0.999, "level must stay 1.0 across every seam (re-trigger dips) @{k}: {v}");
        }
        v444_near(x[20_000 + 480], 0.5, 3e-3, "release ramp still runs on the looping voice");
        v444_near(x[20_000 + 960 + 100], 0.0, 1e-6, "and ends it");
    }

    // ===================== v445 pins (sampler AUTO declick, card t_82558bb7) =====================
    // `slooper_auto_env` rule: edge excess = |edge sample| - local mean
    // slope; <= 1e-3 -> 0 ms; else excess / 0.25-per-ms, capped 5 ms
    // (attack) / 10 ms (release). Explicit env_* always overrides.

    use crate::synth_api::{slooper_auto_env, AUTO_ATTACK_CAP_MS, AUTO_RELEASE_CAP_MS};

    /// A sine of `len` frames starting at phase `ph0` (radians).
    fn v445_sine(len: usize, ph0: f64, f: f64, amp: f32) -> Arc<[f32]> {
        (0..len)
            .map(|i| ((ph0 + i as f64 * std::f64::consts::TAU * f / 48_000.0).sin() as f32) * amp)
            .collect()
    }

    #[test]
    fn v445_auto_env_zero_edges_get_zero_ms() {
        // A buffer that starts AND ends at 0 keeps its transient untouched.
        let z: Vec<f32> = (0..4800).map(|i| if i == 0 || i == 4799 { 0.0 } else { 0.8 }).collect();
        assert_eq!(slooper_auto_env(&z, 48_000.0), (0.0, 0.0));
        // Near-zero (|x| < 1e-3) is also inaudible: no ramp.
        let q: Vec<f32> = (0..4800).map(|i| if i == 0 || i == 4799 { 5e-4 } else { 0.8 }).collect();
        assert_eq!(slooper_auto_env(&q, 48_000.0), (0.0, 0.0));
        // A sine from phase 0: starts at 0 and its edge is explained by its slope.
        let s = v445_sine(4800, 0.0, 100.0, 0.9);
        let (a, _) = slooper_auto_env(&s, 48_000.0);
        assert_eq!(a, 0.0, "starts at 0");
        // Degenerate inputs fold to (0, 0).
        assert_eq!(slooper_auto_env(&[], 48_000.0), (0.0, 0.0));
        assert_eq!(slooper_auto_env(&[0.9; 4], 48_000.0), (0.0, 0.0));
        assert_eq!(slooper_auto_env(&[0.9; 100], 0.0), (0.0, 0.0));
        assert_eq!(slooper_auto_env(&[f32::NAN; 100], 48_000.0), (0.0, 0.0));
    }

    #[test]
    fn v445_auto_env_offset_buffer_ramps_within_caps() {
        let dc = vec![0.5f32; 4800];
        let (a, r) = slooper_auto_env(&dc, 48_000.0);
        assert!((a - 2.0).abs() < 1e-9, "0.5 offset -> 2 ms (0.25/ms law): {a}");
        assert!((r - 2.0).abs() < 1e-9, "same at the end: {r}");
        assert!(a > 0.0 && a <= AUTO_ATTACK_CAP_MS && r > 0.0 && r <= AUTO_RELEASE_CAP_MS);
        // Monotone: a bigger step never asks for a SHORTER ramp.
        let small = slooper_auto_env(&vec![0.05f32; 4800], 48_000.0).0;
        let big = slooper_auto_env(&vec![0.9f32; 4800], 48_000.0).0;
        assert!(small > 0.0 && small < a && a < big, "monotone: {small} < {a} < {big}");
        // The cap holds even for a full-scale offset.
        let full = slooper_auto_env(&vec![1.0f32; 4800], 48_000.0);
        assert!(full.0 <= AUTO_ATTACK_CAP_MS && full.1 <= AUTO_RELEASE_CAP_MS, "{full:?}");
        assert_eq!((AUTO_ATTACK_CAP_MS, AUTO_RELEASE_CAP_MS), (5.0, 10.0), "documented caps");
        // Sample-rate independent.
        assert_eq!(slooper_auto_env(&dc, 96_000.0), slooper_auto_env(&dc, 44_100.0));
    }

    #[test]
    fn v445_auto_env_retains_a_sharp_attack() {
        // Drum-like: opens at 0.3 and slams up to 0.9 within 20 samples
        // (0.03/sample), then decays (tau = 20 ms).
        let drum: Vec<f32> = (0..9_600usize)
            .map(|i| {
                let rise = (0.3 + 0.03 * i as f64).min(0.9);
                let dec = if i > 20 { (-((i - 20) as f64) / 960.0).exp() } else { 1.0 };
                (rise * dec) as f32
            })
            .collect();
        let (a, _) = slooper_auto_env(&drum, 48_000.0);
        assert!(a > 0.0, "a 0.3 opening step still needs a ramp: {a}");
        assert!(a < 1.5, "but a SHORT one (the slope pays for part of the step): {a} ms");
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry();
        let peak_in = drum.iter().take(240).cloned().fold(0.0f32, f32::max);
        let out = v444_render(&reg, drum.clone().into(), None, 40_000, 2_000);
        let peak_out = out.iter().take(240).cloned().fold(0.0f32, f32::max);
        assert!(peak_out >= 0.8 * peak_in, "retain >= 80% of the first-5ms peak: {peak_out} vs {peak_in}");
        // Negative control: an explicit 5 ms ramp (the cap) retains less.
        let capped = v444_render(&reg, drum.into(), Some(HostEnv { attack_ms: Some(5.0), ..Default::default() }), 40_000, 2_000);
        let peak_cap = capped.iter().take(240).cloned().fold(0.0f32, f32::max);
        assert!(peak_cap < peak_out, "control: an explicit 5 ms ramp retains less ({peak_cap} < {peak_out})");
    }

    #[test]
    fn v445_engine_auto_removes_the_click_on_a_mid_cycle_cut_sine() {
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry();
        // 220 Hz sine starting at phase 1.2 rad (~0.93 of peak), cut
        // mid-cycle at 4801 frames: it steps at BOTH ends.
        let sine = || v445_sine(4801, 1.2, 220.0, 0.8);
        // Pre-v445 behaviour = the explicit off pair (attack 0, release 0).
        let off = HostEnv { attack_ms: Some(0.0), release_ms: Some(0.0), ..Default::default() };
        let raw = v444_render(&reg, sine(), Some(off), 40_000, 8_000);
        let auto = v444_render(&reg, sine(), None, 40_000, 8_000);
        let (mr, ma) = (v444_max_step(&raw), v444_max_step(&auto));
        assert!(mr > 0.4, "repro: the cut sine steps hard without the ramp: {mr}");
        assert!(ma < 0.1, "auto removes the click (same step metric): {ma}");
        assert!(auto[0].abs() < 0.05, "starts from ~0: {}", auto[0]);
        let last = auto.iter().rposition(|&v| v != 0.0).unwrap();
        assert!(auto[last].abs() < 0.05, "ends at ~0: {}", auto[last]);
        // The ramp is SHORT: the body of the note is bit-identical.
        assert_eq!(auto[480..4_000], raw[480..4_000], "the middle of the note is untouched");
    }

    #[test]
    fn v445_explicit_env_overrides_auto() {
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry();
        // Explicit attack 0 beats the auto ramp: the DC buffer opens at 0.5.
        let ex0 = v444_render(&reg, v444_dc(4801), Some(HostEnv { attack_ms: Some(0.0), ..Default::default() }), 40_000, 8_000);
        v444_near(ex0[0], 0.5, 1e-6, "explicit attack 0 -> no auto ramp");
        // Explicit 10 ms attack: the v444 linear shape, not auto's 2 ms.
        let ex10 = v444_render(&reg, v444_dc(4801), Some(HostEnv { attack_ms: Some(10.0), ..Default::default() }), 40_000, 8_000);
        v444_near(ex10[240], 0.25, 1e-4, "explicit 10 ms attack is honoured (240/480 * 0.5)");
        // The auto path alone: 0.5 opening -> 2 ms = 96 frames linear.
        let auto = v444_render(&reg, v444_dc(4801), None, 40_000, 8_000);
        v444_near(auto[0], 0.0, 1e-6, "auto starts at 0");
        v444_near(auto[48], 0.25, 2e-3, "auto 2 ms ramp midpoint");
        v444_near(auto[96], 0.5, 1e-6, "auto ramp done at 96 frames");
        // Explicit release replaces the auto tail ramp (1 ms, not 2).
        let rel = v444_render(&reg, v444_dc(4801), Some(HostEnv { release_ms: Some(1.0), ..Default::default() }), 40_000, 8_000);
        v444_near(rel[4_800 - 48], 0.5, 1e-4, "tail ramp starts 48 frames (1 ms) before the end");
        v444_near(auto[4_800 - 96], 0.5, 1e-4, "auto tail ramp starts 96 frames (2 ms) before the end");
    }

    #[test]
    fn v445_auto_is_recomputed_when_the_asset_content_changes() {
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry();
        // ONE live instance: note 1 over an offset buffer (auto ramp), the
        // asset is then REPLACED under the same id (v10 re-read) by a
        // zero-start buffer: note 2 must open untouched at once.
        set_host_envs(Arc::new(vec![]));
        set_host_assets(Arc::new(vec![v444_dc(4801)]), 48_000);
        let inst = v51_sampler(&reg);
        inst.set_map_curve(&[(0, 60, 127)], 0, 0);
        let mut ev = vec![(0u64, 3u8, 0u8, 60u8, 127u8)];
        let mut a = vec![0f32; 2_000];
        crate::audio::render_midi_events(&inst, &mut ev, 0, 2_000, &mut a);
        v444_near(a[0], 0.0, 1e-6, "offset content: auto ramp starts at 0");
        v444_near(a[48], 0.25, 2e-3, "offset content: 2 ms ramp midpoint");
        let mut z = vec![0.9f32; 4801];
        z[0] = 0.0;
        set_host_assets(Arc::new(vec![z.into()]), 48_000);
        let mut ev2 = vec![(0u64, 3u8, 0u8, 60u8, 127u8)];
        let mut b = vec![0f32; 2_000];
        crate::audio::render_midi_events(&inst, &mut ev2, 0, 2_000, &mut b);
        v444_near(b[1], 0.9, 1e-6, "zero-start content: auto is 0 ms, the transient is untouched");
        set_host_assets(Arc::new(vec![]), 48_000);
    }

    // ---- v188 (SAMP-XF-1): curve-driven crossfade engine pins -------
    //
    // Golden = FNV-1a over the rendered buffer + peak bits + 6 sample-
    // spot bits. Recorded (2026-11-29, scratch v188/golden-record.log)
    // by rendering the PRE-SERIES sampler script (main's
    // synths/sampler.rs at the branch base) through this rig: two LCG
    // noise assets, one fixed note-event pair, 8192 samples @48 kHz.
    // The default-selection pins assert the new script reproduces them
    // BIT-FOR-BIT (docs/SAMPLER-XFADE.md § 6). Every recorded leg is
    // cross-OS exact BY CONSTRUCTION — the linear arm returns `(1−t, t)`
    // verbatim and roots 48/72 with note 60 make the playback rates
    // exactly powf(2,±1) = 2.0/0.5 — so no inexact libm output ever
    // reaches an assert. The sine/exp legs compare INEQUALITY only
    // (Windows and glibc libm differ in the last bit; § 6 law).

    fn v188_noise(seed: u64) -> Arc<[f32]> {
        let mut x = seed;
        (0..4800usize)
            .map(|_| {
                x = x
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                let u = (x >> 40) as f32; // 24-bit
                (u / 8388608.0 - 0.5) * 0.6
            })
            .collect()
    }

    /// Fresh sampler instance over the noise assets (None when rustc is
    /// unavailable — script pins self-skip, same law as the v51 pins).
    fn v188_xf_inst() -> Option<Arc<Instance>> {
        if !crate::fx::rustc_available() {
            return None;
        }
        set_host_assets(Arc::new(vec![v188_noise(12345), v188_noise(98765)]), 48_000);
        v51_registry().create_instance("sampler", 48_000.0, &[0.0, 48.0, 1.0])
    }

    fn v188_xf_render(inst: &Instance, note: u8, vel: u8) -> Vec<f32> {
        let mut ev = vec![(0u64, 3u8, 0u8, note, vel), (40_000, 0, 0, note, 0)];
        let mut out = vec![0f32; 8192];
        crate::audio::render_midi_events(inst, &mut ev, 0, out.len(), &mut out);
        out
    }

    type XfGold = (u64, u32, [u32; 6]); // (hash, peak bits, spot bits)

    fn v188_xf_fp(x: &[f32]) -> XfGold {
        let mut h: u64 = 0xcbf29ce484222325;
        for b in x {
            for byte in b.to_le_bytes() {
                h ^= byte as u64;
                h = h.wrapping_mul(0x100000001b3);
            }
        }
        let peak = x.iter().fold(0f32, |m, s| m.max(s.abs()));
        let spots = [100usize, 1000, 2000, 4000, 6000, 8000].map(|i| x[i].to_bits());
        (h, peak.to_bits(), spots)
    }

    const G1_VEL_AXIS: XfGold = (0x9a3ef2f0b6f7515a, 0x3f8b46b7,
        [0x3f233726, 0x3ec2d8a9, 0x3f4fb60c, 0x3d5716b3, 0x00000000, 0x00000000]);
    const G2_ROOT_AXIS: XfGold = (0x49f2ebc3e1955d91, 0x3f30f1b9,
        [0x3e81e2b1, 0x3f1c11f4, 0xbda341c0, 0x3d19882a, 0x3e96af9c, 0xbc9cfac6]);
    const G3_CUTOFF: XfGold = (0x2d8addd22d820932, 0x3fc9980a,
        [0x3f46ff69, 0x3f755f9c, 0x3fc72e35, 0x3e0e6edc, 0x00000000, 0x00000000]);
    const G4_HI_LAYER: XfGold = (0xb49428d439dc2040, 0x3f924a3e,
        [0x3f67333d, 0xbeb75761, 0x3df7a1b0, 0xbd7d313f, 0x00000000, 0x00000000]);

    #[test]
    fn v188_xf_default_bit_exact() {
        // Acceptance: the DEFAULT selection (linear = id 0) reproduces the
        // pre-series crossfade output bit-exact on a fixed buffer (§ 6).
        // Legs run in the capture run's exact order on one instance.
        let Some(inst) = v188_xf_inst() else { return };
        // G1: velocity-axis crossfade t=0.5 (vel 70 between layers 40 and
        // 100), note AT the shared root -> rate 1.0, pure arithmetic.
        inst.set_map_curve(&[(0, 60, 40), (1, 60, 100)], 1, 0);
        assert_eq!(v188_xf_fp(&v188_xf_render(&inst, 60, 70)), G1_VEL_AXIS, "G1 vel axis");
        // G2: root-axis crossfade t=0.5, roots 48/72, note 60 -> playback
        // rates exactly 2.0 / 0.5 (powf(2, ±1) — exact, cross-OS stable).
        inst.set_map_curve(&[(0, 48, 127), (1, 72, 127)], 1, 0);
        assert_eq!(v188_xf_fp(&v188_xf_render(&inst, 60, 100)), G2_ROOT_AXIS, "G2 root axis");
        // G3: hard cutoff (mode 0) — the curve never touches this axis.
        inst.set_map_curve(&[(0, 60, 40), (1, 60, 100)], 0, 0);
        assert_eq!(v188_xf_fp(&v188_xf_render(&inst, 60, 70)), G3_CUTOFF, "G3 cutoff");
        // G4: hi layer only (vel 127 over every layer) — weight-1.0 leg.
        inst.set_map_curve(&[(0, 60, 40), (1, 60, 100)], 1, 0);
        assert_eq!(v188_xf_fp(&v188_xf_render(&inst, 60, 127)), G4_HI_LAYER, "G4 hi layer");
    }

    #[test]
    fn v188_xf_degradation_and_inertness() {
        // § 4 + § 7 laws, each leg on its OWN fresh instance (the goldens
        // were captured as first renders; render_midi_events ends with
        // all_off(), so legs stay isolated):
        //   * hard cutoff is bit-exact REGARDLESS of the curve bits,
        //   * custom (255) with NO node table published and unknown ids
        //     evaluate as the linear crossfade exactly — the § 4
        //     degradation law. (v193/SAMP-XF-3: 255 WITH a table now
        //     evaluates through the nodes — see v193_script_custom_audible.)
        let goldens: [(&str, u8, bool, XfGold); 4] = [
            ("mode0 curve=4", 4, true, G3_CUTOFF),
            ("mode0 curve=255", 255, true, G3_CUTOFF),
            ("xfade curve=255 (no table -> linear)", 255, false, G1_VEL_AXIS),
            ("xfade curve=7 (unknown -> linear)", 7, false, G1_VEL_AXIS),
        ];
        for (tag, curve, cutoff, want) in goldens {
            let inst = v188_xf_inst().expect("sampler instance");
            inst.set_map_curve(
                &[(0, 60, 40), (1, 60, 100)],
                if cutoff { 0 } else { 1 },
                curve,
            );
            let kind = if cutoff { "cutoff" } else { "linear" };
            assert_eq!(
                v188_xf_fp(&v188_xf_render(&inst, 60, 70)),
                want,
                "{tag}: render must equal the {kind} golden"
            );
        }
    }

    #[test]
    fn v188_xf_curves_audible() {
        // Acceptance: the selection drives BOTH blend axes end-to-end
        // (bits 8..15 -> script -> weights on BOTH note-on axes), and the
        // full-word change-detect re-pushes state when ONLY the curve
        // changes. Inequality asserts only — § 6 cross-OS law.
        let Some(inst) = v188_xf_inst() else { return };
        // Velocity axis: sine at t=0.5 weighs (0.7071, 0.7071) != (0.5, 0.5).
        inst.set_map_curve(&[(0, 60, 40), (1, 60, 100)], 1, 1);
        let sin_vel = v188_xf_fp(&v188_xf_render(&inst, 60, 70));
        assert_ne!(sin_vel, G1_VEL_AXIS, "sine must differ from the linear vel-axis golden");
        // Same curve, same map: deterministic (the script re-synced ONCE,
        // not a drifting state machine).
        assert_eq!(
            v188_xf_fp(&v188_xf_render(&inst, 60, 70)),
            sin_vel,
            "same curve renders identically twice"
        );
        // Root axis: sine on roots 48/72, note 60 (t=0.5) — different mix.
        inst.set_map_curve(&[(0, 48, 127), (1, 72, 127)], 1, 1);
        let sin_root = v188_xf_fp(&v188_xf_render(&inst, 60, 100));
        assert_ne!(sin_root, G2_ROOT_AXIS, "sine must differ from the linear root-axis golden");
        // exp-in leads LOW on the vel axis — differs from linear AND sine.
        inst.set_map_curve(&[(0, 60, 40), (1, 60, 100)], 1, 3);
        let ein = v188_xf_fp(&v188_xf_render(&inst, 60, 70));
        assert_ne!(ein, G1_VEL_AXIS, "exp-in must differ from linear");
        assert_ne!(ein, sin_vel, "exp-in must differ from sine (curve change = bits-only re-push)");
        // exp-OUT on the same axis differs from both as well.
        inst.set_map_curve(&[(0, 60, 40), (1, 60, 100)], 1, 4);
        let eout = v188_xf_fp(&v188_xf_render(&inst, 60, 70));
        assert_ne!(eout, G1_VEL_AXIS);
        assert_ne!(eout, ein, "exp-out must differ from exp-in");
        // Back to curve 0 the vel axis is the golden again — on a FRESH
        // instance (first render == capture order).
        let fresh = v188_xf_inst().expect("fresh instance");
        fresh.set_map_curve(&[(0, 60, 40), (1, 60, 100)], 1, 0);
        assert_eq!(
            v188_xf_fp(&v188_xf_render(&fresh, 60, 70)),
            G1_VEL_AXIS,
            "curve 0 re-selects the bit-exact linear blend"
        );
    }

    #[test]
    fn v188_map_bits_transport() {
        // § 3 transport law: bits 0..7 mode, 8..15 curve id (0..=4, 255),
        // 16..30 stay ZERO, bit 31 keeps MAP_EXISTS. The legacy entry
        // point publishes curve 0 (version-free: old scripts mask 0xFF).
        let Some(inst) = v188_xf_inst() else { return };
        assert_eq!(inst.map_bits() & 0x8000_0000, 0, "no map before first publish");
        inst.set_map_curve(&[(0, 60, 127)], 1, 0);
        assert_eq!(inst.map_bits(), 0x8000_0001, "legacy set_map = mode 1 + curve 0");
        inst.set_map_curve(&[(0, 60, 127)], 1, 4);
        assert_eq!(inst.map_bits(), 0x8000_0401, "curve id 4 rides bits 8..15");
        inst.set_map_curve(&[(0, 60, 127)], 1, 255);
        assert_eq!(inst.map_bits(), 0x8000_FF01, "custom id 255");
        inst.set_map_curve(&[(0, 60, 127)], 0, 0);
        assert_eq!(inst.map_bits(), 0x8000_0000, "mode 0 + curve 0 + exists");
        inst.clear_map();
        assert_eq!(inst.map_bits() & 0x8000_0000, 0, "clear_map drops MAP_EXISTS");
    }

    // ===================== v195 acceptance pins (SAMP-LP-3) =====================
    //
    // Loop-seam crossfade: SampleEdit.loop_xf_curve -> HostLoop.xf_curve
    // -> SynthHostV1::load_loop_xf -> the script's per-sample seam
    // blend (docs/SAMPLER-XFADE.md § 7). Region for the render legs is
    // [480, 1440) frames @48k (span 960, auto-sized xf = 240 = span/4,
    // under the 40 ms cap), a single vel-127 slot at the played root
    // (rate exactly 1.0, weight exactly 1.0 — the seam is the only
    // non-arithmetic factor). Inequality/tolerance asserts only where
    // sine/exp math is involved (§ 6 cross-OS law); bit-exact equalities
    // only between two hard-wrap renders (pure arithmetic).

    fn v195_hash(x: &[f32]) -> u64 {
        let mut h: u64 = 0xcbf29ce484222325;
        for b in x {
            for byte in b.to_le_bytes() {
                h ^= byte as u64;
                h = h.wrapping_mul(0x100000001b3);
            }
        }
        h
    }

    /// Max |sample-to-sample jump| in the output window [a, b).
    fn v195_max_jump(x: &[f32], a: usize, b: usize) -> f32 {
        (a..b - 1).map(|k| (x[k + 1] - x[k]).abs()).fold(0.0f32, f32::max)
    }

    fn v195_loop(on: bool, s: f32, e: f32, curve: u8) {
        set_host_loops(Arc::new(vec![HostLoop { on, start_ms: s, end_ms: e, xf_curve: curve }]));
    }

    /// Fresh sampler instance, one vel-127 slot at root 60, note 60 held
    /// for the whole 24 000-sample render (rate 1.0, mix weight 1.0).
    fn v195_render(mode: u8, reg: &Registry) -> Vec<f32> {
        let inst = reg
            .create_instance("sampler", 48_000.0, &[0.0, 48.0, 1.0])
            .expect("sampler instance");
        inst.set_map_curve(&[(0, 60, 127)], mode, 0);
        let mut ev = vec![(0u64, 3u8, 0u8, 60u8, 127u8), (40_000, 0, 0, 60, 0)];
        let mut out = vec![0f32; 24_000];
        crate::audio::render_midi_events(&inst, &mut ev, 0, out.len(), &mut out);
        out
    }

    #[test]
    fn v195_host_loop_xf_transport() {
        // The pure-host leg (no rustc needed): the query echoes the
        // published id ONLY while the loop is ON; off/unknown answer 0
        // (linear, and inert anyway behind the OFF region). Unknown ids
        // pass through — the § 4 degradation law lives in the script.
        set_host_assets(Arc::new(vec![Arc::from(vec![0.0f32; 4801])]), 48_000);
        let q = |on: bool, curve: u8| {
            v195_loop(on, 10.0, 30.0, curve);
            (HOST.load_loop_xf)(0)
        };
        for id in [0u8, 1, 2, 3, 4, 7, 255] {
            assert_eq!(q(true, id), id as u32, "curve {id} must pass through verbatim");
        }
        assert_eq!(q(false, 3), 0, "loop OFF answers linear");
        v195_loop(true, 10.0, 30.0, 3);
        assert_eq!((HOST.load_loop_xf)(1), 0, "unknown asset id answers 0");
        set_host_loops(Arc::new(vec![]));
        assert_eq!((HOST.load_loop_xf)(0), 0, "missing table entry answers 0");
    }

    #[test]
    fn v195_api_contract_load_loop_xf_documented() {
        // Code-form doc-pins read from the SCRIPT files (no
        // self-matching literals): the vtable ships the exact callable
        // signature, and the bundled sampler actually polls it.
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let api = std::fs::read_to_string(root.join("synths").join("synth_api.rs")).unwrap();
        let script = std::fs::read_to_string(root.join("synths").join("sampler.rs")).unwrap();
        assert!(
            api.contains("pub load_loop_xf: extern \"C\" fn(id: u32) -> u32"),
            "synth_api.rs lost the load_loop_xf field declaration"
        );
        assert!(
            script.contains("(host.load_loop_xf)(id)"),
            "the bundled sampler no longer polls load_loop_xf"
        );
        // The seam sizing rule is documented at its single home.
        assert!(
            script.contains("const SEAM_XF_FRAC: f64 = 0.25;"),
            "the seam auto-size rule lost its documented constant"
        );
    }

    #[test]
    fn v195_seam_energy_continuity() {
        // Acceptance AC2: no discontinuity spike and no gap at the seam.
        // The § 7 mode-0 law makes the hard-wrap render available under
        // the SAME map/region/curve fields — it doubles as the negative
        // control: 217 Hz vs a 960-frame region puts a ~0.44 jump
        // exactly at the hard wrap (frame 1440).
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry();
        set_host_assets(Arc::new(vec![v187_tone(217.0, 4800)]), 48_000);
        v195_loop(true, 10.0, 30.0, 1); // sine (the shipped default)
        let seam = v195_render(1, &reg);
        v195_loop(true, 10.0, 30.0, 1);
        let hard = v195_render(0, &reg); // seam inert by law
        set_host_loops(Arc::new(vec![]));
        // Negative control: the hard wrap IS a spike (else the pin is
        // vacuous — a silent asset would also show "continuity").
        assert!(
            v195_max_jump(&hard, 1420, 1460) > 0.35,
            "hard wrap must jump at the seam (control) — got {}",
            v195_max_jump(&hard, 1420, 1460)
        );
        // Seam render: every adjacent step across the whole seam span
        // (blend in + wrap landing + settle) stays tone-sized.
        let j = v195_max_jump(&seam, 1150, 1500);
        assert!(j <= 0.12, "seam crossfade must be step-continuous — got {j}");
        // No energy gap: blend-window tone power within a band of the
        // steady-state power one region-earlier (equal-power sine holds
        // the seam flat; a real gap would collapse this ratio).
        let blend = line_power(&seam, 217.0, 48_000.0, 1200, 1440);
        let steady = line_power(&seam, 217.0, 48_000.0, 600, 840);
        let ratio = blend / steady;
        assert!(ratio > 0.6 && ratio < 1.6, "seam energy drifted: ratio {ratio}");
    }

    #[test]
    fn v195_seam_honors_curve() {
        // AC1: the selection drives the seam end-to-end (HostLoop ->
        // load_loop_xf -> per-sample seam weights), and the shipped
        // DEFAULT selection is the sine render (§ 7 equal-power default
        // via SampleEdit::default's serde fn, proven through transport).
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry();
        set_host_assets(Arc::new(vec![v187_tone(217.0, 4800)]), 48_000);
        let mut hs = [0u64; 4];
        for (i, curve) in [0u8, 1, 2].iter().enumerate() {
            v195_loop(true, 10.0, 30.0, *curve);
            hs[i] = v195_hash(&v195_render(1, &reg));
        }
        // SampleEdit's shipped default must render EXACTLY the sine leg
        // (id 1) and not the linear one: the serde default reaches the
        // seam through the real field, not just the table.
        v195_loop(true, 10.0, 30.0, crate::sample_edit::SampleEdit::default().loop_xf_curve);
        hs[3] = v195_hash(&v195_render(1, &reg));
        set_host_loops(Arc::new(vec![]));
        assert_ne!(hs[0], hs[1], "linear vs sine seam renders must differ");
        assert_ne!(hs[1], hs[2], "sine vs cosine seam renders must differ");
        assert_ne!(hs[0], hs[2], "linear vs cosine seam renders must differ");
        assert_eq!(hs[3], hs[1], "the shipped default must be the sine (equal-power) seam");
    }

    #[test]
    fn v195_seam_mode0_inert() {
        // § 7 law, pinned: hard-cutoff maps never crossfade ANYWHERE —
        // mode 0 renders bit-exact regardless of the seam curve fields
        // (this is also the v187 non-regression: hard-wrap loop renders
        // survive the feature untouched).
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry();
        set_host_assets(Arc::new(vec![v187_tone(217.0, 4800)]), 48_000);
        let mut hs = [0u64; 3];
        for (i, curve) in [0u8, 1, 255].iter().enumerate() {
            v195_loop(true, 10.0, 30.0, *curve);
            hs[i] = v195_hash(&v195_render(0, &reg));
        }
        set_host_loops(Arc::new(vec![]));
        assert_eq!(hs[0], hs[1], "mode 0: sine field must not perturb the render");
        assert_eq!(hs[1], hs[2], "mode 0: custom field must not perturb the render");
    }

    #[test]
    fn v195_seam_short_region_noop() {
        // AC3: a region too short to carry the crossfade degrades to
        // the plain v187 hard wrap — bit-exact (pure arithmetic, so the
        // equality is cross-OS safe): curve choice is inert, and the
        // render equals the mode-0 hard wrap of the same region.
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry();
        set_host_assets(Arc::new(vec![v187_tone(217.0, 4800)]), 48_000);
        // 0.1 ms span -> the host widens to exactly MIN_LOOP_FRAMES (32),
        // below SEAM_XF_MIN_SPAN (64) -> seam off.
        let mut hs = [0u64; 3];
        for (i, (mode, curve)) in [(1u8, 1u8), (1, 0), (0, 1)].iter().enumerate() {
            v195_loop(true, 10.0, 10.1, *curve);
            hs[i] = v195_hash(&v195_render(*mode, &reg));
        }
        set_host_loops(Arc::new(vec![]));
        assert_eq!(hs[0], hs[1], "short region: the curve must be inert");
        assert_eq!(hs[1], hs[2], "short region equals the hard wrap bit-exact");
    }

    /// v449 (card t_33832842): a seam id of 255 evaluates the TRACK's
    /// published custom table (the v193 `load_xf` feed) - it is NOT a
    /// permanent linear fallback. Empty table = linear bit-exact (4);
    /// a published S-curve must change the render. Unknown ids are linear.
    #[test]
    fn v449_seam_255_evaluates_the_track_custom_table() {
        if !crate::fx::rustc_available() {
            return;
        }
        let reg = v51_registry();
        set_host_assets(Arc::new(vec![v187_tone(217.0, 4800)]), 48_000);
        let render = |curve: u8, nodes: &[crate::xfcurve::XfNode]| {
            v195_loop(true, 10.0, 30.0, curve);
            let inst = reg
                .create_instance("sampler", 48_000.0, &[0.0, 48.0, 1.0])
                .expect("sampler instance");
            inst.set_map_curve(&[(0, 60, 127)], 1, 0);
            inst.set_map_nodes(nodes);
            let mut ev = vec![(0u64, 3u8, 0u8, 60u8, 127u8), (40_000, 0, 0, 60, 0)];
            let mut out = vec![0f32; 24_000];
            crate::audio::render_midi_events(&inst, &mut ev, 0, out.len(), &mut out);
            v195_hash(&out)
        };
        let linear = render(0, &[]);
        let empty255 = render(255, &[]);
        let s255 = render(255, &v193_s_curve());
        let unknown = render(7, &[]);
        set_host_loops(Arc::new(vec![]));
        assert_eq!(empty255, linear, "255 + empty table degrades to linear bit-exact");
        assert_ne!(s255, linear, "255 + a published table must follow the table");
        assert_eq!(unknown, linear, "unknown ids must degrade to linear bit-exact");
    }

    /// v449 (card t_33832842): the outgoing asset table is freed AFTER the
    /// HOST_TABLE write guard is released (the audio thread's
    /// `host_load_asset` read blocked 18 ms behind a 256 MiB free).
    #[test]
    fn v449_set_host_assets_frees_old_table_outside_guard() {
        let src = include_str!("synth.rs");
        let code: String = src
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        let i = code.find(concat!("pub fn ", "set_host_assets(")).expect("anchor");
        let body = &code[i..i + code[i..].find("\n}\n").expect("end")];
        assert!(
            body.contains(concat!(".replace(", "(assets, rate))")),
            "swap must take the old value out"
        );
        assert!(body.contains(concat!("drop(", "old)")), "old table dropped after the guard");
        assert!(
            !body.contains(concat!("*t = ", "Some((assets")),
            "assigning under the guard drops the old table inside it"
        );
    }

    /// v193 (SAMP-XF-3): the SAMPLER-XFADE § 4 doc-example S-curve —
    /// `normalize` is a no-op on it (already endpoint-exact).
    fn v193_s_curve() -> Vec<crate::xfcurve::XfNode> {
        vec![
            crate::xfcurve::XfNode { t: 0.0, v: 0.0, c: 0.0 },
            crate::xfcurve::XfNode { t: 0.62, v: 0.25, c: 0.8 },
            crate::xfcurve::XfNode { t: 1.0, v: 1.0, c: 0.0 },
        ]
    }

    #[test]
    fn v193_load_xf_transport() {
        // § 5 transport: the publish path is the SINGLE normalization
        // point, host_load_xf answers the normalized table (capped at
        // max), empty table = 0 = degrade signal, and the respawn path
        // (audition/preview) carries the table exactly like the map.
        let Some(inst) = v188_xf_inst() else { return };
        let mut buf = [crate::synth_api::XfNodeV1::default(); 64];
        // Nothing published -> 0 (never panic, § 4 degradation signal).
        assert_eq!(unsafe { inst.load_xf_into(buf.as_mut_ptr(), 64) }, 0);
        assert!(inst.map_nodes_snapshot().is_empty());
        // The bare host fn outside any instance callback = 0, null out = 0.
        assert_eq!(host_load_xf(buf.as_mut_ptr(), 64), 0);
        assert_eq!(host_load_xf(std::ptr::null_mut(), 64), 0);
        // Publish RAW (interior-only node): the setter normalizes once.
        inst.set_map_nodes(&[crate::xfcurve::XfNode { t: 0.62, v: 0.25, c: 0.8 }]);
        let snap = inst.map_nodes_snapshot();
        assert_eq!(snap.len(), 3, "publish normalizes: both endpoints inserted");
        assert_eq!((snap[0].t, snap[0].v, snap[0].c), (0.0, 0.0, 0.0));
        assert_eq!((snap[2].t, snap[2].v), (1.0, 1.0));
        let n = unsafe { inst.load_xf_into(buf.as_mut_ptr(), 64) };
        assert_eq!(n, 3, "the script sees the SAME normalized table");
        assert_eq!((buf[1].t, buf[1].v, buf[1].c), (0.62, 0.25, 0.8));
        // `max` caps the copy (defensive — script buffers are larger).
        assert_eq!(unsafe { inst.load_xf_into(buf.as_mut_ptr(), 2) }, 2);
        // Empty publish CLEARS the table.
        inst.set_map_nodes(&[]);
        assert_eq!(unsafe { inst.load_xf_into(buf.as_mut_ptr(), 64) }, 0);
        // Respawn (spawn_fresh, the v51 audition path) carries the table
        // AND the curve bits — a preview bounce plays the SAME curve.
        inst.set_map_curve(&[(0, 60, 40), (1, 60, 100)], 1, 255);
        inst.set_map_nodes(&v193_s_curve());
        let fresh = inst.spawn_fresh().expect("respawn");
        assert_eq!(fresh.map_nodes_snapshot(), inst.map_nodes_snapshot());
        assert_eq!(fresh.map_bits(), inst.map_bits());
    }

    #[test]
    fn v193_script_custom_audible() {
        // Acceptance R3: the sampler consumes a custom preset END-TO-END
        // (set_map_curve 255 + set_map_nodes -> load_xf -> xf_custom in
        // the script), and a node-defined S-curve measurably differs
        // from linear between the SAME endpoints. Hash INEQUALITY law
        // (§ 6 cross-OS); the degradation legs are bit-exact.
        let vel_map = [(0u32, 60u8, 40u8), (1, 60, 100)];
        // Leg A: curve 255 with NO table published on a fresh instance =
        // the bit-exact linear golden, end-to-end (the § 4 degradation).
        let inst = v188_xf_inst().expect("sampler instance");
        inst.set_map_curve(&vel_map, 1, 255);
        let lin = v188_xf_fp(&v188_xf_render(&inst, 60, 70));
        assert_eq!(lin, G1_VEL_AXIS, "255 without a table must render the linear golden");
        // Leg B: publish the S-curve — map bits UNCHANGED, table-only
        // change: the script's pre-fast-path poll must pick it up (the
        // v188 full-word compare alone would not).
        inst.set_map_nodes(&v193_s_curve());
        let sc = v188_xf_fp(&v188_xf_render(&inst, 60, 70));
        assert_ne!(sc, lin, "S-curve must differ from linear on the vel axis (same endpoints)");
        assert_eq!(
            v188_xf_fp(&v188_xf_render(&inst, 60, 70)),
            sc,
            "same table renders identically twice (synced once, not drifting)"
        );
        // Leg C: the root axis consumes it too (differs from the linear
        // root-axis golden; S-curve mid-weight != 0.5).
        inst.set_map_curve(&[(0, 48, 127), (1, 72, 127)], 1, 255);
        let scr = v188_xf_fp(&v188_xf_render(&inst, 60, 100));
        assert_ne!(scr, G2_ROOT_AXIS, "custom must differ from linear on the root axis");
        // Leg D: a DIFFERENT table under identical map bits = an
        // in-place library edit — audible (change-detect covers the
        // table, not just the bits).
        inst.set_map_curve(&vel_map, 1, 255);
        inst.set_map_nodes(&[
            crate::xfcurve::XfNode { t: 0.0, v: 0.0, c: 0.0 },
            crate::xfcurve::XfNode { t: 0.38, v: 0.75, c: -0.8 },
            crate::xfcurve::XfNode { t: 1.0, v: 1.0, c: 0.0 },
        ]);
        assert_ne!(
            v188_xf_fp(&v188_xf_render(&inst, 60, 70)),
            sc,
            "bits identical + table edited = the edit must be audible"
        );
        // Leg E: un-publish (dangling name -> empty table) degrades to
        // linear EXACTLY again on the same instance (§ 4).
        inst.set_map_nodes(&[]);
        assert_eq!(
            v188_xf_fp(&v188_xf_render(&inst, 60, 70)),
            lin,
            "dangling custom -> bit-exact linear, even after custom played"
        );
    }

    /// v345 (card t_096e194e) dead-pub-surface pin: `map_nodes_snapshot`
    /// stays private — the v193 normalization + spawn_fresh carry-over pins
    /// read through it; nothing in production does. Needles concat!-split
    /// (vacuity doctrine).
    #[test]
    fn v345_dead_surface_synth() {
        let src = include_str!("synth.rs");
        assert!(
            !src.contains(concat!("pub fn ", "map_nodes_snapshot(")),
            "map_nodes_snapshot must stay private (v345)"
        );
        assert!(src.contains(concat!("fn ", "map_nodes_snapshot(&self")));
    }

    /// v454 (card t_779adb5b, synth debt sweep) dead/duplicate-code pin:
    /// (a) the curve-less `set_map` wrapper is GONE (zero production call
    /// sites; the 36 pin sites moved to `set_map_curve(.., 0)`, same word);
    /// (b) `map_bits` / `map_snapshot` are test-gated (no production
    /// reader); (c) the table-rate lookup has ONE home (`host_rate`).
    /// Needles concat!-split + prod-prefix scan (vacuity doctrine).
    #[test]
    fn v454_synth_dead_wrapper_and_rate_dup_retired() {
        let src = include_str!("synth.rs");
        let prod = &src[..src.find(concat!("#[cfg(test)]\n", "mod tests {")).unwrap()];
        assert!(
            !src.contains(concat!("pub fn ", "set_map(")) && !src.contains(concat!(".set_", "map(")),
            "the curve-less set_map wrapper must stay retired (v454)"
        );
        for f in ["pub fn map_bits(", "pub fn map_snapshot("] {
            let at = prod.find(f).unwrap_or_else(|| panic!("{f} missing"));
            let above = prod[..at].trim_end();
            assert!(
                above.ends_with(concat!("#[cfg(", "test)]")),
                "{f} must stay #[cfg(test)]-gated (v454)"
            );
        }
        assert_eq!(
            prod.matches(concat!("unwrap_or(48", "_000)")).count(),
            1,
            "table-rate lookup must have exactly one home (host_rate)"
        );
        assert_eq!(prod.matches(concat!("host_rate", "()")).count(), 3, "def + 2 callers");
        // the retargeted call keeps the bit-exact default word (mode | curve 0 | EXISTS)
        let reg = Registry::open(
            std::env::temp_dir().join(format!("sp-v454-{}", std::process::id())),
        );
        let inst = reg.create_instance("sampler", 48_000.0, &[]).expect("sampler");
        inst.set_map_curve(&[(0, 60, 127)], 1, 0);
        assert_eq!(inst.map_bits(), 0x8000_0001);
    }
    /// v489 (card t_079965f2) tri_osc low-pass gain sweep, measured through
    /// the real SynthInfoV1 process(): a sustained pure sine (sine wave, sub 0,
    /// detune 0 -> both oscillators in phase, env pinned at 0.75) at each
    /// MIDI key; amplitude by Hann-windowed single-bin DFT at the exact key
    /// frequency, referred to the unfiltered level (1.7 * 0.75 * vel * 0.22).
    /// The pre-fix chain (4 identical Chamberlin stages at Q = 0.5 + 7.5 res)
    /// measured +23.8 dB at the 4 kHz default cutoff, +50 dB at res 0.5 and
    /// leaked back UP above 16 kHz (-24.7 dB at 16k, +0.3 at 20k).
    fn v489_gain_db(
        inst: &Arc<Instance>,
        p: &[f32; MAX_PARAMS],
        note: u8,
        oct: i32,
    ) -> f64 {
        let sr = 48_000.0f64;
        inst.all_off();
        inst.note_on(0, note, 100);
        let (settle, win) = (9_600usize, 9_600usize);
        let mut out = vec![0.0f32; settle + win];
        let mut at = 0usize;
        while at < out.len() {
            let end = (at + 1024).min(out.len());
            let mut blk = vec![0.0f32; end - at];
            unsafe { inst.process_into(&mut blk, p) };
            out[at..end].copy_from_slice(&blk);
            at = end;
        }
        inst.all_off();
        let f = 440.0 * 2.0f64.powf((note as f64 - 69.0) / 12.0) * 2.0f64.powi(oct);
        let (mut re, mut im, mut ws) = (0.0f64, 0.0f64, 0.0f64);
        for n in 0..win {
            let w = 0.5 - 0.5 * (std::f64::consts::TAU * n as f64 / win as f64).cos();
            let ph = std::f64::consts::TAU * f * (settle + n) as f64 / sr;
            let x = out[settle + n] as f64;
            re += x * w * ph.cos();
            im += x * w * ph.sin();
            ws += w;
        }
        let amp = 2.0 * (re * re + im * im).sqrt() / ws;
        let vel = (100.0f64 / 127.0).powf(0.7);
        let unity = 1.7 * 0.75 * vel * 0.22 * p[0] as f64;
        20.0 * (amp / unity).max(1e-12).log10()
    }

    fn v489_params(inst: &Arc<Instance>, cutoff: f32, res: f32, fenv: f32, oct: f32) -> [f32; MAX_PARAMS] {
        let reg_desc = inst.n_params;
        assert_eq!(reg_desc, 11, "tri_osc param layout moved: re-derive the v489 sweep indices");
        let mut p = [0.0f32; MAX_PARAMS];
        // gain, waveform(sine), octave, sub, detune, cutoff, res, fenv, attack, release, glide
        p[..11].copy_from_slice(&[0.8, 0.0, oct, 0.0, 0.0, cutoff, res, fenv, 0.001, 0.35, 0.0]);
        p
    }

    #[test]
    fn v489_tri_osc_filter_is_a_lowpass_no_resonant_blowup() {
        if !crate::fx::rustc_available() {
            return; // no compiler on this machine: nothing to exercise (W3 rule)
        }
        let back = crate::tune::get();
        crate::tune::set(12, 60);
        let reg = test_registry("v489tri");
        let inst = reg
            .create_instance("tri_osc", 48_000.0, &[])
            .unwrap_or_else(|| panic!("tri_osc — errors: {:?}", reg.errors()));
        let desc = reg.desc("tri_osc").unwrap().clone();

        // (1) DEFAULTS (every param at its default incl. cutoff 4000, res 0.2,
        // filter env 0.5), sine for a clean measurement: passband ~0 dB and
        // NO peak above +1 dB at any key (pre-fix: +23.8 dB at 4 kHz).
        let mut d = [0.0f32; MAX_PARAMS];
        for (k, pd) in desc.params.iter().enumerate() {
            d[k] = pd.default;
        }
        d[1] = 0.0; // sine
        d[3] = 0.0; // sub off
        d[4] = 0.0; // detune off
        let mut peak = f64::MIN;
        for note in (36u8..=119).step_by(1) {
            peak = peak.max(v489_gain_db(&inst, &d, note, 0));
        }
        assert!(peak <= 1.0, "default tri_osc low-pass peaks +{peak:.2} dB (a low-pass must not)");
        let pass = v489_gain_db(&inst, &d, 48, 0); // 130.8 Hz
        assert!(pass.abs() <= 0.5, "passband must sit ~0 dB, got {pass:.2} dB at 131 Hz");

        // (2) fixed cutoff (filter env off) 4000 Hz, default res 0.2: -3 dB
        // class at the cutoff, then strictly falling past it (notes 108..=127).
        let c4 = v489_params(&inst, 4000.0, 0.2, 0.0, 0.0);
        let mut prev = f64::MAX;
        let mut tail = Vec::new();
        for note in 108u8..=127 {
            let g = v489_gain_db(&inst, &c4, note, 0);
            assert!(g < prev - 0.05, "stopband must fall monotonically: note {note} {g:.2} dB !< {prev:.2}");
            prev = g;
            tail.push(g);
        }
        assert!(tail[0] < 1.0 && tail[tail.len() - 1] < -30.0, "past-cutoff roll-off too shallow: {tail:?}");

        // (3) the stopband must not LEAK UP near Nyquist (pre-fix: -24.7 dB
        // at 16 kHz, +0.3 dB at 20 kHz): cutoff 16 kHz, res 0, octave +1 =>
        // keys 119..=122 sit at 15.8 / 16.7 / 17.7 / 18.8 kHz.
        let c16 = v489_params(&inst, 16_000.0, 0.0, 0.0, 1.0);
        let mut prev = f64::MAX;
        for note in 119u8..=122 {
            let g = v489_gain_db(&inst, &c16, note, 1);
            assert!(g < prev - 0.05, "16 kHz-cutoff stopband leaks up: note {note} {g:.2} dB !< {prev:.2}");
            prev = g;
        }
        assert!(prev < -3.0, "18.8 kHz must be well below passband at a 16 kHz cutoff, got {prev:.2}");

        // (4) the resonance knob must stay MEANINGFUL but bounded: res 0.5
        // peaks a few dB (pre-fix +50 dB), res 1 peaks well above res 0.
        let peak_of = |res: f32| -> f64 {
            let q = v489_params(&inst, 4000.0, res, 0.0, 0.0);
            (96u8..=112).map(|n| v489_gain_db(&inst, &q, n, 0)).fold(f64::MIN, f64::max)
        };
        let (p0, p5, p10) = (peak_of(0.0), peak_of(0.5), peak_of(1.0));
        assert!(p0 <= 0.5, "res 0 is the flat Butterworth: peak {p0:.2}");
        assert!(p5 <= 4.0, "res 0.5 must not blow up (was +50 dB): {p5:.2}");
        assert!(p10 > p5 + 6.0 && p10 < 20.0, "res 1 must resonate audibly yet bounded: {p10:.2} vs {p5:.2}");
        crate::tune::set(back.0, back.1);
    }


    /// v485 (t_6df255ae): `prune_stale("piano")` must only reap artifacts
    /// of EXACTLY the stem `piano` — a hyphenated sibling stem `piano-2`
    /// shares the `piano-` prefix and its fresh `.so` was being deleted.
    #[test]
    fn v485_synth_prune_stale_spares_hyphen_sibling_stem() {
        let dir = std::env::temp_dir().join(format!("sp-v485-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ext = crate::paths::dylib_ext();
        let mk = |n: String| {
            let p = dir.join(n);
            std::fs::write(&p, b"x").unwrap();
            p
        };
        let keep = mk(format!("piano-0000000000000002.{ext}"));
        let stale = mk(format!("piano-0000000000000001.{ext}"));
        let stale_tmp = mk(format!("piano-0000000000000001.{ext}.tmp"));
        let legacy = mk(format!("piano.{ext}"));
        let sibling = mk(format!("piano-2-0000000000000003.{ext}"));
        let sibling_tmp = mk(format!("piano-2-0000000000000003.{ext}.tmp"));
        let other = mk(format!("pianoforte-0000000000000004.{ext}"));
        prune_stale(&dir, "piano", &keep);
        assert!(keep.exists(), "kept artifact survives");
        assert!(!stale.exists(), "older stamp of the same stem is pruned");
        assert!(!stale_tmp.exists(), "same-stem sidecar is pruned");
        assert!(!legacy.exists(), "pre-W14 legacy fixed-name file is pruned");
        assert!(sibling.exists(), "hyphen-sibling stem piano-2 must survive");
        assert!(sibling_tmp.exists(), "hyphen-sibling sidecar must survive");
        assert!(other.exists(), "unrelated stem must survive");
        // and the sibling's own prune still reaps ITS stale stamp, not piano's
        let sib_stale = mk(format!("piano-2-0000000000000001.{ext}"));
        prune_stale(&dir, "piano-2", &sibling);
        assert!(!sib_stale.exists());
        assert!(sibling.exists() && keep.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// v546 (card t_f6309b03) pad low-pass gain sweep through the real
    /// SynthInfoV1 process(): sustained in-phase sine pair (detune 0; env
    /// settled at 0.8 after a 10 ms attack), Hann-windowed single-bin DFT at
    /// the key frequency, referred to the unfiltered level (1.7 * 0.8 * vel *
    /// 0.35 * gain). Pre-fix (two identical Chamberlin stages at Q 1.8):
    /// +10 dB at the cutoff.
    fn v546_pad_gain_db(inst: &Arc<Instance>, p: &[f32; MAX_PARAMS], note: u8) -> f64 {
        let sr = 48_000.0f64;
        inst.all_off();
        inst.note_on(0, note, 100);
        let (settle, win) = (9_600usize, 9_600usize);
        let mut out = vec![0.0f32; settle + win];
        let mut at = 0usize;
        while at < out.len() {
            let end = (at + 1024).min(out.len());
            let mut blk = vec![0.0f32; end - at];
            unsafe { inst.process_into(&mut blk, p) };
            out[at..end].copy_from_slice(&blk);
            at = end;
        }
        inst.all_off();
        let f = 440.0 * 2.0f64.powf((note as f64 - 69.0) / 12.0);
        let (mut re, mut im, mut ws) = (0.0f64, 0.0f64, 0.0f64);
        for n in 0..win {
            let w = 0.5 - 0.5 * (std::f64::consts::TAU * n as f64 / win as f64).cos();
            let ph = std::f64::consts::TAU * f * (settle + n) as f64 / sr;
            let x = out[settle + n] as f64;
            re += x * w * ph.cos();
            im += x * w * ph.sin();
            ws += w;
        }
        let amp = 2.0 * (re * re + im * im).sqrt() / ws;
        let vel = (100.0f64 / 127.0).powf(0.8);
        let unity = 1.7 * 0.8 * vel * 0.35 * p[0] as f64;
        20.0 * (amp / unity).max(1e-12).log10()
    }

    #[test]
    fn v546_pad_filter_is_a_lowpass_no_resonant_blowup() {
        if !crate::fx::rustc_available() {
            return; // no compiler on this machine: nothing to exercise (W3 rule)
        }
        let back = crate::tune::get();
        crate::tune::set(12, 60);
        let reg = test_registry("v546pad");
        let inst = reg
            .create_instance("pad", 48_000.0, &[])
            .unwrap_or_else(|| panic!("pad - errors: {:?}", reg.errors()));
        let desc = reg.desc("pad").unwrap().clone();
        assert_eq!(desc.params.len(), 6, "pad param layout moved: re-derive the v546 indices");
        // gain, attack, release, cutoff, detune, bright
        let mk = |cutoff: f32| -> [f32; MAX_PARAMS] {
            let mut p = [0.0f32; MAX_PARAMS];
            p[..6].copy_from_slice(&[0.8, 0.01, 1.4, cutoff, 0.0, 0.6]);
            p
        };
        // actual swept cutoff at env 0.8, vel(100), bright 0.6 (mirrors process())
        let vel = (100.0f64 / 127.0).powf(0.8);
        let fc_of = |c: f64| c * (0.25 + 0.75 * 0.8) * (0.6 + 0.4 * vel * 0.6) + 120.0;
        let key_hz = |n: u8| 440.0 * 2.0f64.powf((n as f64 - 69.0) / 12.0);

        // (1) defaults + a spread of cutoffs: no key peaks above +3 dB.
        let mut d = [0.0f32; MAX_PARAMS];
        for (k, pd) in desc.params.iter().enumerate() {
            d[k] = pd.default;
        }
        d[4] = 0.0; // detune off (keep the pair in phase)
        for p in [d, mk(800.0), mk(2400.0), mk(4000.0), mk(9000.0)] {
            let peak = (36u8..=115).map(|n| v546_pad_gain_db(&inst, &p, n)).fold(f64::MIN, f64::max);
            assert!(peak <= 3.0, "pad low-pass peaks +{peak:.2} dB (a low-pass must not)");
        }
        let pass = v546_pad_gain_db(&inst, &mk(4000.0), 48);
        assert!(pass.abs() <= 0.5, "passband must sit ~0 dB, got {pass:.2} dB at 131 Hz");

        // (2) cutoff 2400: -3 dB class at the cutoff, strictly falling past it.
        let c = mk(2400.0);
        let fc = fc_of(2400.0);
        let first = (36u8..=127).find(|&n| key_hz(n) > fc * 1.0).unwrap();
        let mut prev = f64::MAX;
        let mut tail = Vec::new();
        for note in first..=127 {
            let g = v546_pad_gain_db(&inst, &c, note);
            assert!(g < prev + 0.05, "stopband must fall monotonically: note {note} {g:.2} dB !< {prev:.2}");
            prev = g;
            tail.push(g);
        }
        assert!(tail[0] > -8.0 && tail[0] < 1.0, "gain just past the cutoff should be a few dB down: {tail:?}");
        assert!(prev < -30.0, "past-cutoff roll-off too shallow: {tail:?}");
        crate::tune::set(back.0, back.1);
    }

    /// v1293 (card t_198b00cb): the FM sub is a real sine an octave below
    /// the note. Reading it as `cph * 0.5` off the TAU-wrapped carrier phase
    /// gave a half-wave at the NOTE frequency with a DC offset. The sub is
    /// added after the feedback path and the output tilt is linear, so
    /// `render(sub) - render(0)` is the sub alone.
    #[test]
    fn v1293_fm_sub_sounds_an_octave_below_without_dc() {
        if !crate::fx::rustc_available() {
            return; // no compiler on this machine: nothing to exercise (W3 rule)
        }
        let _g = V1055RefGuard::new();
        let tune_back = crate::tune::get();
        crate::tune::set(12, 60);
        let reg = test_registry("v1293fm");
        let inst = reg
            .create_instance("fm", 48_000.0, &[])
            .unwrap_or_else(|| panic!("fm instance — errors: {:?}", reg.errors()));
        let desc = reg.desc("fm").unwrap().clone();
        let mut defaults = [0.0f32; MAX_PARAMS];
        for (k, pd) in desc.params.iter().enumerate() {
            defaults[k] = pd.default;
        }
        assert!(defaults[8] > 0.0, "factory sub is on: {}", defaults[8]);
        let sr = 48_000.0f64;
        let render = |note: u8, sub: f32| -> Vec<f32> {
            let mut p = defaults;
            p[8] = sub;
            inst.all_off();
            inst.note_on(0, note, 127);
            let mut out = vec![0.0f32; 24_000];
            for blk in out.chunks_mut(1024) {
                unsafe { inst.process_into(blk, &p) };
            }
            out
        };
        // 0.2 s..0.4 s holds a whole number of periods of every f and f/2 here.
        let (a, b) = (9_600usize, 19_200usize);
        for (note, f) in [(45u8, 110.0f64), (57, 220.0), (69, 440.0)] {
            let dry = render(note, 0.0);
            for sub in [defaults[8], 1.0] {
                let only: Vec<f32> = render(note, sub).iter().zip(&dry).map(|(w, d)| w - d).collect();
                // sub * 0.8 (sub level) * default gain 0.8 * 0.35 output trim.
                let want = sub as f64 * 0.8 * defaults[0] as f64 * 0.35;
                let amp = |hz: f64| 2.0 * v332_tone_power(&only, sr, a, b, hz).sqrt() / (b - a) as f64;
                let (below, at_note) = (amp(f * 0.5), amp(f));
                let dc = only[a..b].iter().map(|x| *x as f64).sum::<f64>() / (b - a) as f64;
                assert!(
                    (below - want).abs() < want * 0.05,
                    "note {note} sub {sub}: {below:.4} at {} Hz, want {want:.4}",
                    f * 0.5
                );
                assert!(at_note < want * 0.05, "note {note} sub {sub}: {at_note:.4} at the note itself");
                assert!(dc.abs() < want * 0.01, "note {note} sub {sub}: DC offset {dc:.4}");
            }
        }
        crate::tune::set(tune_back.0, tune_back.1);
    }
}
