//! Asset model + rack folder scanning.
//!
//! An *asset* is a decoded mono audio buffer at the engine sample rate plus
//! the file it came from. The GUI owns the mutable list (drag-and-drop, the
//! asset rack and recordings all flow through it) and pushes
//! `Arc<Vec<Arc<[f32]>>>` snapshots (indexed by asset id) into the audio
//! engine — the realtime path only ever reads those Arcs.
//!
//! The rack scans *rack folders* (the first entry is the primary folder that
//! recordings are written to). Scanning only lists candidate files (no
//! decode) but is NOT free: measured 2026-12-15, `scan_folder` over the
//! 16.7k-file `~/.local/share/slooper/samples` tree takes ~260 ms cold /
//! ~85 ms warm. Decoding happens once per file the first time it is needed
//! and the data is then cached in the asset list.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::audio_io::IMPORT_EXTENSIONS;
use crate::automation::Automation;
use crate::midipat::Pattern;

/// One decoded audio asset. `path` is where it is stored (or will be stored:
/// a fresh recording with no folder yet has an empty path and `dirty = true`).
pub struct Asset {
    pub id: u32,
    /// Display name (file stem).
    pub name: String,
    pub path: PathBuf,
    pub data: Arc<[f32]>,
    /// In-memory content no longer matches `path` (trim/derive): the next
    /// save writes it out before anything references the old file.
    pub dirty: bool,
    /// MIDI patterns live here (`data` stays empty); audio assets are None.
    pub pattern: Option<Arc<Pattern>>,
    /// Automation curves live here (v0.11); audio/MIDI assets are None.
    pub automation: Option<Arc<Automation>>,
    /// v339 (card t_5aa12cff): FIRST-CLASS project membership — this asset
    /// was committed by THIS project (take, MIDI take, piano-roll bounce,
    /// merge, automation bounce/render) or restored from a project file
    /// that recorded it. The pinned "project assets" section lists these
    /// forever: a rack rescan can NEVER drop them (t_f8d94d5c's law —
    /// the pre-v339 filter inferred membership from `dirty` + rack
    /// absence, so the v286 fingerprint poll silently un-pinned every
    /// committed take ~2 s after it landed: the user's "project assets
    /// empty themselves" report). Set at birth via [`Asset::mark_project`]
    /// (or at load from `ProjAsset::project`); cleared only by the
    /// explicit project-side removes (RackDeleteFile /
    /// RemoveAssetFromProject), both of which REMOVE the asset from the
    /// table — there is no un-pin-in-place path. Library files imported
    /// from a rack folder keep `false` and follow the rack's membership.
    pub project: bool,
    /// v2120: the project's asset file could not be loaded. Holds the file
    /// string exactly as the project stored it, so a save writes it back and
    /// the next load finds the file again. `path` stays empty meanwhile:
    /// sampler slots and pads match on `path`, and must not take this empty
    /// placeholder for a loaded sample.
    pub missing: Option<String>,
}

impl Asset {
    pub fn samples(&self) -> u64 {
        self.data.len() as u64
    }

    /// Timeline length of this asset as the arrangement model sees it:
    /// MIDI patterns are measured at the project `sample_rate`, automation
    /// curves carry their length in samples, audio is the decoded buffer.
    /// `App::asset_len` and every `place_auto`/occupancy alen closure
    /// resolve through this one dispatch so lane logic can never disagree
    /// with what the grid paints (v112).
    pub fn timeline_len(&self, sample_rate: u32) -> u64 {
        match (&self.pattern, &self.automation) {
            (Some(pat), _) => pat.len_samples(sample_rate.max(1)),
            (None, Some(auto)) => auto.len_samples.max(0) as u64,
            (None, None) => self.data.len() as u64,
        }
    }

    /// Mono audio asset bound to a file (fresh imports / recordings).
    pub fn audio(id: u32, name: String, path: PathBuf, data: Arc<[f32]>, dirty: bool) -> Asset {
        Asset {
            id,
            name,
            path,
            data,
            dirty,
            pattern: None,
            automation: None,
            project: false,
            missing: None,
        }
    }

    /// v339: the ONE setter for project membership — chainable so every
    /// project-side commit site reads as `Asset::audio(...).mark_project()`
    /// (a chain, not a stray `= true` at an arbitrary call site; the
    /// sibling `Asset { .. }` literals are test rigs). Load-time restore
    /// writes the field directly from `ProjAsset::project` (the one
    /// legitimate non-birth writer — see apply_load).
    pub fn mark_project(mut self) -> Asset {
        self.project = true;
        self
    }

    /// v3460: change the curve in memory. From here on it is the project's own:
    /// a curve loaded from a library folder lets go of that file, which keeps
    /// its bytes, and the next project save gives it one in the project folder.
    pub fn set_curve(&mut self, curve: Arc<Automation>) {
        if !self.project {
            self.project = true;
            self.path = PathBuf::new();
        }
        self.automation = Some(curve);
        self.dirty = true;
    }

    /// v3460: write a changed curve to the project's own file, if it has one.
    /// On an error it lets go of that file and waits for the next project save.
    pub fn keep_curve(&mut self) -> Result<(), String> {
        let Some(curve) = self.automation.as_ref().filter(|_| self.dirty && !self.path.as_os_str().is_empty()) else {
            return Ok(());
        };
        match curve.to_json().and_then(|json| std::fs::write(&self.path, json).map_err(|e| e.to_string())) {
            Ok(()) => {
                self.dirty = false;
                Ok(())
            }
            Err(e) => {
                self.path = PathBuf::new();
                Err(e)
            }
        }
    }

    /// v2120: silent stand-in for a project asset whose file is gone or
    /// unreadable. It keeps the asset id, so the clips keep their target.
    pub fn missing(id: u32, name: String, file: String) -> Asset {
        let mut a = Asset::audio(id, name, PathBuf::new(), Arc::from(vec![]), false);
        a.missing = Some(file);
        a
    }

    /// MIDI pattern asset (imported .mid, MIDI recording, piano roll).
    pub fn midi(id: u32, name: String, path: PathBuf, pattern: Arc<Pattern>, dirty: bool) -> Asset {
        Asset {
            id,
            name,
            path,
            data: Arc::from(Vec::new().into_boxed_slice()),
            dirty,
            pattern: Some(pattern),
            automation: None,
            project: false,
            missing: None,
        }
    }

    /// Automation asset (v0.11): a curve + target, stored as `.slauto` JSON.
    pub fn automation_asset(
        id: u32,
        name: String,
        path: PathBuf,
        curve: Arc<Automation>,
        dirty: bool,
    ) -> Asset {
        Asset {
            id,
            name,
            path,
            data: Arc::from(Vec::new().into_boxed_slice()),
            dirty,
            pattern: None,
            automation: Some(curve),
            project: false,
            missing: None,
        }
    }

    /// The name this asset's sample edits are stored under: its file, or its
    /// table slot while no file holds exactly this audio (unsaved merges,
    /// takes and trims), so two of them never share one set of edits.
    pub fn edit_key(&self, index: usize) -> String {
        if self.dirty || self.path.as_os_str().is_empty() {
            format!("unsaved:{index}")
        } else {
            self.path.to_string_lossy().into_owned()
        }
    }

    pub fn is_midi(&self) -> bool {
        self.pattern.is_some()
    }

    pub fn is_auto(&self) -> bool {
        self.automation.is_some()
    }
}

/// A decoded sample buffer shared between GUI and engine.
pub type AssetData = Arc<[f32]>;

/// One file offered by a rack folder.
#[derive(Clone, Debug, PartialEq)]
pub struct RackFile {
    pub name: String,
    pub path: PathBuf,
    /// v28: sub-folder relative to the rack folder root, "/"-separated
    /// (e.g. `"pearl-rock/kick"`). `""` = directly in the rack folder.
    pub dir: String,
    /// True for .mid/.midi entries (the rack's MIDI section).
    pub is_midi: bool,
    /// True for `.slauto` automation assets (v0.11).
    pub is_auto: bool,
}

/// True when a file's extension is a format the import pipeline decodes.
/// v42: additive audio merge for the rack: two mono takes summed sample
/// by sample; the longer asset sets the length (the shorter is silence
/// past its end). Nothing is replaced — this is a MIX, not an append.
pub fn mix_audio(a: &[f32], b: &[f32]) -> Vec<f32> {
    let n = a.len().max(b.len());
    let mut out = vec![0.0f32; n];
    for (i, o) in out.iter_mut().enumerate() {
        let x = if i < a.len() { a[i] } else { 0.0 };
        let y = if i < b.len() { b[i] } else { 0.0 };
        *o = x + y;
    }
    out
}

pub fn is_audio_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| IMPORT_EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

/// True when a file is a slooper automation asset (`.slauto` JSON).
pub fn is_auto_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("slauto"))
}

/// True when a file is a Standard MIDI File the pattern decoder accepts.
pub fn is_midi_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("mid") || e.eq_ignore_ascii_case("midi"))
}

/// Max sub-folder nesting `scan_folder` descends into. Deep trees are
/// almost always app internals (`foo.vst3/Contents/...`-style layouts) or
/// archiving junk; four levels already covers pack/kit/voice/variant.
const MAX_DEPTH: usize = 4;

/// List the audio/MIDI/automation files in `dir` INCLUDING sub-folders
/// (v28 recursive scan), sorted by sub-folder then name, case-insensitive;
/// root-level files come first. Hidden entries (dot-prefix) are skipped.
/// A missing/unreadable `dir` is an error the rack shows inline instead of
/// silently disappearing — the folder may simply not exist right now.
/// Unreadable SUB-folders are skipped quietly (one broken branch must not
/// blank the whole folder's list).
pub(crate) fn scan_folder(dir: &Path) -> Result<Vec<RackFile>, String> {
    let mut files: Vec<RackFile> = Vec::new();
    let mut batch: Vec<RackFile> = Vec::new();
    scan_into(dir, "", 0, &mut files, &mut batch, None)?;
    files.sort_by_key(|f| (f.dir.to_lowercase(), f.name.to_lowercase()));
    Ok(files)
}

/// v286 (card t_8fc836c2): one message from a rack-index worker to the UI
/// thread. Scans STREAM (`Batch` chunks while the walk proceeds, then a
/// terminal `Done` with the authoritative display-sorted list); fingerprint
/// jobs answer with a single `Fp` verdict.
pub enum IndexMsg {
    /// Files found so far (progressive rack counts).
    Batch(Vec<RackFile>),
    /// Scan finished: `Ok` = the full sorted listing, `Err` = root
    /// unreadable (the same error string `scan_folder` would return).
    Done(Result<Vec<RackFile>, String>),
    /// Fingerprint walk finished; `None` = root unreadable.
    Fp(Option<u64>),
}

/// What a rack-index worker walks.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum IndexKind {
    Scan,
    Fingerprint,
}

/// Files per streamed batch. Pins key off this (one permit = one batch).
pub const RACK_SCAN_BATCH: usize = 256;

/// v286: cfg(test) worker controls — the frame-loop pin gates a worker
/// mid-walk and releases it ONE batch at a time to prove the index flies
/// off-thread and the counts land progressively. Production compiles the
/// waits away entirely (`#[cfg(not(test))]` no-op twins below).
#[cfg(test)]
pub static RACK_WORKER_GATE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
#[cfg(test)]
pub static RACK_WORKER_BATCH_PERMITS: std::sync::atomic::AtomicI64 =
    std::sync::atomic::AtomicI64::new(-1);

#[cfg(test)]
fn rack_worker_gate_wait() {
    while RACK_WORKER_GATE.load(std::sync::atomic::Ordering::Relaxed) {
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}
#[cfg(not(test))]
fn rack_worker_gate_wait() {}

#[cfg(test)]
fn rack_worker_wait_batch_permit() {
    loop {
        let p = RACK_WORKER_BATCH_PERMITS.load(std::sync::atomic::Ordering::Relaxed);
        if p < 0 {
            return; // unlimited (default)
        }
        if p == 0 {
            std::thread::sleep(std::time::Duration::from_millis(1));
            continue;
        }
        RACK_WORKER_BATCH_PERMITS.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
        return;
    }
}
#[cfg(not(test))]
fn rack_worker_wait_batch_permit() {}

/// Run ONE rack-index job to completion on the CURRENT thread — the caller
/// ([`crate::ui`]'s `rack_index_start`) spawns it on a worker thread, so
/// the walk never rides the frame loop. Channel sends ignore a dropped
/// receiver (the rack folder may have left the table while the worker
/// walked); the thread then simply ends.
pub fn run_index_job(path: &Path, kind: IndexKind, tx: std::sync::mpsc::Sender<IndexMsg>) {
    rack_worker_gate_wait();
    match kind {
        IndexKind::Fingerprint => {
            let _ = tx.send(IndexMsg::Fp(folder_fingerprint(path)));
        }
        IndexKind::Scan => {
            let mut out: Vec<RackFile> = Vec::new();
            let mut batch: Vec<RackFile> = Vec::new();
            match scan_into(path, "", 0, &mut out, &mut batch, Some(&tx)) {
                Ok(()) => {
                    // Same display order the synchronous home produces.
                    out.sort_by_key(|f| (f.dir.to_lowercase(), f.name.to_lowercase()));
                    let _ = tx.send(IndexMsg::Done(Ok(out)));
                }
                Err(e) => {
                    let _ = tx.send(IndexMsg::Done(Err(e)));
                }
            }
        }
    }
}

fn scan_into(
    dir: &Path,
    rel: &str,
    depth: usize,
    out: &mut Vec<RackFile>,
    batch: &mut Vec<RackFile>,
    tx: Option<&std::sync::mpsc::Sender<IndexMsg>>,
) -> Result<(), String> {
    let rd = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for entry in rd.flatten() {
        let fname = entry.file_name().to_string_lossy().into_owned();
        if fname.starts_with('.') {
            continue; // hidden files and folders never clutter a rack
        }
        let p = entry.path();
        if p.is_dir() {
            if depth < MAX_DEPTH {
                let sub = if rel.is_empty() {
                    fname.clone()
                } else {
                    format!("{rel}/{fname}")
                };
                let _ = scan_into(&p, &sub, depth + 1, out, batch, tx);
            }
            continue;
        }
        let is_midi = p.is_file() && is_midi_file(&p);
        let is_auto = p.is_file() && is_auto_file(&p);
        if p.is_file() && (is_audio_file(&p) || is_midi || is_auto) {
            let name = p
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let rf = RackFile {
                name,
                path: p,
                dir: rel.to_string(),
                is_midi,
                is_auto,
            };
            out.push(rf.clone());
            // v286: stream the walk — every RACK_SCAN_BATCH files the
            // worker thread hands a batch to the UI thread, so a 16k-file
            // rack shows progressive counts instead of one frozen pause.
            if let Some(tx) = tx {
                batch.push(rf);
                if batch.len() >= RACK_SCAN_BATCH {
                    rack_worker_wait_batch_permit();
                    let taken = std::mem::take(batch);
                    let _ = tx.send(IndexMsg::Batch(taken));
                }
            }
        }
    }
    Ok(())
}

/// v211 (card t_e2a4aebd): cheap content fingerprint of a rack folder for
/// the rack's live refresh — `App::rack_live_tick` runs it per folder on a
/// throttled poll and rescans only when the value changed. The walk mirrors
/// `scan_into` (same depth cap; hidden entries are invisible to both, so
/// neither can cause flicker), and per-entry (name, kind, size, mtime) is
/// folded into the hash ORDER-INDEPENDENTLY so a mere read_dir shuffle
/// never fakes a change. `None` means the folder root itself is unreadable
/// — also a meaningful transition worth one rescan (surfaces
/// `RackFolder::err`). Unreadable SUB-folders are skipped quietly, exactly
/// like `scan_into`.
pub fn folder_fingerprint(dir: &Path) -> Option<u64> {
    #[cfg(test)]
    FINGERPRINT_WALKS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut h: u64 = FNV_OFF;
    fp_into(dir, 0, &mut h).map(|()| h).ok()
}

/// Counts `folder_fingerprint` calls; test-only (the throttle pin asserts
/// polls stay a small count vs the frame count).
#[cfg(test)]
pub static FINGERPRINT_WALKS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

const FNV_OFF: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

fn fp_bytes(h: &mut u64, bytes: &[u8]) {
    for b in bytes {
        *h ^= *b as u64;
        *h = h.wrapping_mul(FNV_PRIME);
    }
}

fn fp_into(dir: &Path, depth: usize, h: &mut u64) -> Result<(), ()> {
    let rd = std::fs::read_dir(dir).map_err(|_| ())?;
    for entry in rd.flatten() {
        let fname = entry.file_name().to_string_lossy().into_owned();
        if fname.starts_with('.') {
            continue; // hidden entries never enter a scan either
        }
        let Ok(md) = entry.metadata() else {
            continue; // vanished mid-walk: the next poll settles it
        };
        let mt = md
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(-1i128, |d| d.as_nanos() as i128);
        // Per-entry hash, folded additively => order-independent.
        let mut eh: u64 = FNV_OFF;
        fp_bytes(&mut eh, fname.as_bytes());
        for v in [md.len(), md.is_dir() as u64, mt as u64, (mt >> 64) as u64] {
            fp_bytes(&mut eh, &v.to_le_bytes());
        }
        if md.is_dir() && depth < MAX_DEPTH {
            let _ = fp_into(&entry.path(), depth + 1, h);
        }
        *h = h.wrapping_add(eh);
    }
    Ok(())
}

/// v29: the display-order algorithm over a file slice (v237: split out of
/// `RackFolder::dirs_in_order` so the rack tree-cache builder shares ONE
/// home). Pref-listed dirs first in `pref` order (duplicates ignored), then
/// every remaining present dir alphabetically; root (dir "") never included.
pub fn dirs_in_order_list(files: &[RackFile], pref: &[String]) -> Vec<String> {
    let mut present: std::collections::BTreeSet<&str> = files
        .iter()
        .map(|f| f.dir.as_str())
        .filter(|d| !d.is_empty())
        .collect();
    let mut out: Vec<String> = Vec::new();
    for p in pref {
        if present.remove(p.as_str()) {
            out.push(p.clone());
        }
    }
    out.extend(present.into_iter().map(|d| d.to_string()));
    out
}

/// A rack folder entry: the path plus its last scan result.
pub struct RackFolder {
    pub path: String,
    pub files: Vec<RackFile>,
    /// Populated when the folder could not be read.
    pub err: Option<String>,
}

impl RackFolder {
    pub fn new(path: impl Into<String>) -> Self {
        RackFolder {
            path: path.into(),
            files: Vec::new(),
            err: None,
        }
    }

    /// v29: sub-folders that exist in this scan, in DISPLAY order: the ones
    /// in `pref` first (in `pref` order, ignoring vanished dirs), then any
    /// new one alphabetically. Does NOT include the root (dir "").
    /// v237: body moved to `dirs_in_order_list` (one home; the v237 tree
    /// cache builder computes it from a file slice, not a scanned folder).
    pub fn dirs_in_order(&self, pref: &[String]) -> Vec<String> {
        dirs_in_order_list(&self.files, pref)
    }

    /// Re-scan this folder in place.
    pub fn rescan(&mut self) {
        let p = self.path.trim();
        if p.is_empty() {
            self.files.clear();
            self.err = None;
            return;
        }
        match scan_folder(Path::new(p)) {
            Ok(f) => {
                self.files = f;
                self.err = None;
            }
            Err(e) => {
                self.files.clear();
                self.err = Some(e);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// v42: mix_audio sums overlap and extends with the longer tail.
    #[test]
    fn v42_mix_audio_is_additive_with_tail() {
        let out = mix_audio(&[1.0, 2.0, 3.0], &[0.5, 0.5]);
        assert_eq!(out.len(), 3);
        assert_eq!(&out[..], &[1.5, 2.5, 3.0][..]);
    }

    #[test]
    fn extension_filter() {
        assert!(is_audio_file(Path::new("/x/y.WAV")));
        assert!(is_audio_file(Path::new("/x/y.flac")));
        assert!(!is_audio_file(Path::new("/x/y.rs")));
        assert!(!is_audio_file(Path::new("/x/noext")));
        assert!(is_midi_file(Path::new("/x/p.MID")));
        assert!(is_midi_file(Path::new("/x/p.midi")));
        assert!(!is_midi_file(Path::new("/x/p.wav")));
    }

    #[test]
    fn scan_sorts_filters_and_errors() {
        let dir = std::env::temp_dir().join(format!("sp-assets-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["beta.wav", "Alpha.mp3", "notes.txt", "sub"] {
            let p = dir.join(name);
            if name == "sub" {
                std::fs::create_dir(&p).unwrap();
            } else {
                std::fs::write(&p, b"x").unwrap();
            }
        }
        let files = scan_folder(&dir).unwrap();
        assert_eq!(
            files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(),
            vec!["Alpha", "beta"],
            "only audio files, sorted case-insensitively"
        );
        // A missing folder is an inline error, not a panic.
        let missing = dir.join("nope");
        assert!(scan_folder(&missing).is_err());
        let mut rf = RackFolder::new(dir.join("nope").display().to_string());
        rf.rescan();
        assert!(rf.err.is_some());
        rf.path = dir.display().to_string();
        rf.rescan();
        assert!(rf.err.is_none() && rf.files.len() == 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// v28 R1/A1: the rack scan descends into sub-folders — a pack tree
    /// like `kit/kick/hit.wav` must surface, carry its relative dir for
    /// group rendering, sort dir-then-name with root files first, skip
    /// hidden folders and files, and stop at the depth limit.
    #[test]
    fn v28_scan_recurses_subfolders() {
        let dir = std::env::temp_dir().join(format!("sp-assets-v28-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mk = |rel: &str| {
            let p = dir.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, b"x").unwrap();
        };
        mk("top.wav");
        mk("kit/alpha.wav");
        mk("kit/snare/beta.wav");
        mk("kit/notes.mid");
        mk("kit/readme.txt"); // not an importable type
        mk(".hidden/sneaky.wav");
        mk("top/.dotfile.wav");
        mk("a/b/c/d/maxok.wav"); // 4 path segments == MAX_DEPTH, scanned
        mk("a/b/c/d/e/deep.wav"); // 5 segments > MAX_DEPTH, not scanned
        mk("a/b/c/ok.wav");

        let files = scan_folder(&dir).unwrap();
        let got: Vec<(String, String)> = files
            .iter()
            .map(|f| (f.dir.clone(), f.name.clone()))
            .collect();
        assert_eq!(
            got,
            vec![
                ("".into(), "top".into()),
                ("a/b/c".into(), "ok".into()),
                ("a/b/c/d".into(), "maxok".into()),
                ("kit".into(), "alpha".into()),
                ("kit".into(), "notes".into()),
                ("kit/snare".into(), "beta".into()),
            ],
            "recursive, dir-then-name sorted, root first, hidden + junk skipped, depth-bounded"
        );
        // Kind flags survive the recursion (the MIDI section needs them).
        let mid = files.iter().find(|f| f.name == "notes").unwrap();
        assert!(mid.is_midi && !mid.is_auto && mid.dir == "kit");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
