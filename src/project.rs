//! Project save format — the `.slooper` file.
//!
//! A project is a small JSON document (custom, versioned, first field is the
//! magic `format` string) that captures everything needed to rebuild a
//! session: tempo/grid, quantize + snap settings, per-track mixer levels,
//! effects chains, the track/lane/clip arrangement, and the asset table.
//!
//! Audio is never embedded: every asset references a WAV file by path.
//! Absolute paths survive directly; a vanished file is re-resolved by file
//! name against the project's own `audio/` folder and the rack folders
//! (see [`resolve_asset`]). The GUI writes derived/edited assets into
//! `<project dir>/<project name> audio/` at save time.
//!
//! Layout on disk: `<project dir>/<name>.slooper`, one file per project.
//! [`list_projects`] enumerates them for the Load window.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::TrackFxSave;

/// Magic value of the `format` field.
pub const FORMAT: &str = "slooper-project";
/// Format version written by this build. v2 (0.3.0) moved the mixer volume
/// to the -inf..=+6 dB MIDI scale (115 = 0 dB, was 127 = 0 dB); v1 files are
/// migrated on load. v3 (0.6.0) adds non-destructive clip trims
/// (`cut`/`play_len`, defaulted when absent) and the configured track count.
///
/// v407 (card t_f9fc30c5, docs/TEMPO-MAP-DESIGN.md § 5): `VERSION` is the
/// newest format this build can READ (4 = a multi-section tempo map);
/// [`BASE_VERSION`] is what a single-section project WRITES — byte-identical
/// to every pre-v407 save. [`Project::file_version`] picks between them.
pub const VERSION: u32 = 4;
/// Version stamped on a project whose tempo map has ONE section (today's
/// format, unchanged).
pub const BASE_VERSION: u32 = 3;

/// v34 R8: the folder a picker should open at, remembered per picker
/// ("export", "rack", ...). Stored as pairs so an old file simply has
/// none (`serde(default)`).
pub type ProjDirs = Vec<(String, String)>;
/// File extension (no dot) of project files.
pub const EXT: &str = "slooper";

/// One asset in the table; array index == asset id used by the clips.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProjAsset {
    pub name: String,
    /// Stored path (usually absolute; re-resolved by name when missing).
    pub file: String,
    /// v339 (card t_5aa12cff): project membership travels with the
    /// project — a committed take/bounce/merge stays pinned in the
    /// "project assets" section across save+load instead of being
    /// re-inferred from `dirty` + rack absence (which dropped it the
    /// moment the rack poll absorbed its file). `serde(default)`:
    /// project files written before v339 load as `false` — their old
    /// takes' membership is not reconstructible from disk.
    #[serde(default)]
    pub project: bool,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct ProjClip {
    pub asset: u32,
    /// Timeline start in samples at the engine rate.
    pub pos: u64,
    /// Source samples skipped at the start (left trim; v3, default 0).
    #[serde(default)]
    pub cut: u64,
    /// Silence prepended at the clip start (v34 R14; absent = 0).
    #[serde(default)]
    pub pre_pad: u64,
    /// Played length in samples; null/absent = rest of the source (v3).
    #[serde(default)]
    pub play_len: Option<u64>,
    /// Per-clip gain, linear (v8; absent = 1.0 — never serde-default 0!).
    #[serde(default = "unity_gain")]
    pub gain: f32,
    /// Fade-in / fade-out lengths in samples (v8; absent = 0).
    #[serde(default)]
    pub fade_in: u64,
    #[serde(default)]
    pub fade_out: u64,
    /// v58: clip color palette index (absent = follow the track default,
    /// then the kind default). The palette lives with the painters.
    #[serde(default)]
    pub color: Option<u8>,
    /// v422: tempo-section behavior (absent = `Time`; `Time` is never
    /// written, so legacy files re-save byte-identical).
    #[serde(default, skip_serializing_if = "crate::tempo::Follow::is_time")]
    pub follow: crate::tempo::Follow,
}

fn unity_gain() -> f32 {
    1.0
}

fn chain_on_default() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProjTrack {
    pub vol: u8,
    pub gain: u8,
    pub pan: u8,
    /// Per-track play/stop ("armed to sound while the transport runs").
    pub on: bool,
    /// v215 (card t_0a148554): per-track SOLO. Additive multi-solo; only
    /// the master mix mirrors it (solo law in audio/mod.rs) — explicit
    /// per-track renders ignore it like the play flag. `serde(default)`:
    /// pre-v215 files load with no solos.
    #[serde(default)]
    pub solo: bool,
    /// v402 (card t_baf9fa60): whole-chain enable for this track's mixer
    /// chain (false = the chain is bypassed as a unit; slots + plugin
    /// state stay). `serde(default = true)`: pre-v402 files load with
    /// every chain enabled.
    #[serde(default = "chain_on_default", rename = "chain_on")]
    pub chain_on: bool,
    #[serde(default)]
    pub fx: Vec<TrackFxSave>,
    /// Full mixer chain (scripts + plugins). Preferred over `fx` when
    /// present; old files (fx only) still load.
    #[serde(default)]
    pub chain: Vec<crate::config::ChainSave>,
    /// Lane 0 = the track itself, lanes 1.. = child tracks.
    pub lanes: Vec<Vec<ProjClip>>,
    /// v46: per-track mono/poly synth mode (absent = false: every child
    /// lane feeds the track's ONE synth). True = each child lane renders
    /// through its own copy of the configured synth.
    #[serde(default)]
    pub poly: bool,
    /// v34 R4: the track's grid-block height in points as the user left
    /// it (`0` = automatic). A project's own heights used to be dropped
    /// on load while the SESSION heights from config leaked in, so a
    /// single old drag made track 1 load MASSIVE forever.
    #[serde(default)]
    pub h: f32,
    /// v58: the track's default clip color (palette index; absent =
    /// built-in kind colors).
    #[serde(default)]
    pub color: Option<u8>,
    /// v1282: the user's track name. Absent = unnamed (every older file);
    /// an unnamed track writes no key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// v219 (CLIP-XF): curve applied to SAME-LANE clip overlaps on this
    /// track — the `xfcurve` transport id (0 linear, 1 sine, 2 cosine,
    /// 3 exp in, 4 exp out, 5 log, 255 = Custom named preset). serde
    /// default = sine: pre-v219 files load with overlap crossfades ON
    /// (equal power is the new normal — card t_9fa8e8ad AC1).
    #[serde(default = "default_clip_xf")]
    pub clip_xf: u8,
    /// v219: the named crossfade preset when `clip_xf` = 255 (resolved
    /// against the track's crossfade preset store at publish; a dangling
    /// name degrades to linear — the SAMPLER-XFADE § 4 law).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub clip_xf_name: String,
}

/// v219: the pre-v219-file default — equal power (sine), id 1.
fn default_clip_xf() -> u8 {
    crate::xfcurve::XfCurve::Sine.id()
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct ProjMetro {
    pub bpm: u32,
    /// Beats per measure (time-signature numerator).
    pub num: u32,
    /// Metronome click subdivision (clicks per beat).
    pub sub: u32,
}

/// v407: the persisted tempo map (`Project.tempo`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjTempo {
    /// Saved sections; EMPTY = "one section from `metro`" (the object is
    /// then present only to carry `follow_default`).
    #[serde(default)]
    pub sections: Vec<crate::tempo::TempoSection>,
    /// v422: the project default tempo-follow mode new clips inherit (the
    /// visible toggle). Absent = `Time`, never written when `Time`.
    #[serde(default, skip_serializing_if = "crate::tempo::Follow::is_time")]
    pub follow_default: crate::tempo::Follow,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct ProjQuantize {
    /// Quantize grid: evenly-spaced steps per beat (SUBDIVISIONS table).
    pub q_sub: u32,
    /// Drag/drop snap grid.
    pub snap_sub: u32,
    /// Auto-quantize fresh recordings.
    pub auto: bool,
    /// Timeline loop toggle.
    pub loop_tl: bool,
    /// v920: the custom `1/N` quantize pick riding the project (None =
    /// the built-in `q_sub` row is the grid). Absent in every older file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub q_custom: Option<u32>,
    /// v920: the custom `1/N` snap pick riding the project (see `q_custom`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snap_custom: Option<u32>,
}

/// The full `.slooper` document.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Project {
    pub format: String,
    pub version: u32,
    pub name: String,
    /// Section 0's tempo — ALWAYS mirrors `tempo`'s first section so a
    /// reader that ignores `tempo` still sees a coherent single tempo.
    pub metro: ProjMetro,
    /// v407 (docs/TEMPO-MAP-DESIGN.md § 5): the multi-section tempo map.
    /// Written ONLY when the map has more than one section (absent = one
    /// section from `metro` = every pre-v407 file, byte-identical on
    /// re-save). A multi-section file is stamped version 4 so an older build
    /// refuses it instead of silently dropping the sections on re-save.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tempo: Option<ProjTempo>,
    pub quantize: ProjQuantize,
    /// v34 R8: last-opened folder per picker, saved with the project.
    #[serde(default)]
    pub dirs: ProjDirs,
    /// Saved playhead position (samples).
    pub playhead: u64,
    pub tracks: Vec<ProjTrack>,
    pub assets: Vec<ProjAsset>,
    /// Configured number of tracks (v3; absent on older files → default).
    #[serde(default)]
    pub n_tracks: Option<usize>,
    /// Per-track synth stems + slider values (index = track).
    #[serde(default)]
    pub track_synths: Vec<Option<String>>,
    #[serde(default)]
    pub track_synth_params: Vec<Vec<f32>>,
    /// Per-track synth state chunk (base64; index = track).
    #[serde(default)]
    pub track_synth_states: Vec<Option<String>>,
    /// v62: per-track selected VST2 factory program (-1 = none).
    #[serde(default)]
    pub track_synth_programs: Vec<i32>,
    /// v103: per-track pitch-bend range in semitones (0 = off);
    /// absent entries take the app default (±2). See config.rs twin.
    #[serde(default)]
    pub track_bend_ranges: Vec<u8>,
    /// v164 (card t_0c73850c): program EDO (divisions per octave, clamp
    /// [1,128], default 12) + root note (MIDI 0..=127, default C4 = 60).
    /// Per-project on top of the Settings default: loading a project
    /// re-publishes the tuning, saving writes what the app currently
    /// plays. See config.rs twin.
    #[serde(default = "crate::config::default_edo_n")]
    pub edo_n: u32,
    #[serde(default = "crate::config::default_edo_root")]
    pub edo_root: u8,
    /// v1055 (card t_fbce4948): the program's A4 reference in Hz
    /// (default 440.0 — the shipped standard). Per-project on top of the
    /// Settings default, like the EDO pair: loading re-publishes the
    /// reference, saving writes what the app currently plays. See the
    /// config.rs twin.
    #[serde(default = "crate::config::default_a4_ref")]
    pub a4_ref: f64,
    /// v29 R7: MIDI bindings to values (mixer / plugin controls) —
    /// per-project, managed from the automation manager's bindings rack.
    #[serde(default)]
    pub value_binds: Vec<crate::config::ValueBind>,
    /// v29 R5: the drum machine (pads + velocity grid) of this project.
    #[serde(default)]
    pub drum: Option<crate::config::DrumSave>,
    /// v30 R1: per-track drum kits (empty entry = the stock kit).
    #[serde(default)]
    pub drum_kits: Vec<Vec<crate::config::DrumPadSave>>,
    /// v51: per-track sampler key maps (None = legacy sampler params).
    #[serde(default)]
    pub sampler_maps: Vec<Option<crate::config::SamplerMapSave>>,
    /// v50 R1: per-asset "Edit sample" settings, keyed by asset file
    /// path; re-rendered over the pristine audio whenever the project
    /// loads, so the source wavs stay untouched.
    #[serde(default)]
    pub sample_edits: std::collections::BTreeMap<String, crate::sample_edit::SampleEdit>,
    /// v186 (MIX-RT-1, docs/MIXER-ROUTING.md § 8): per-track DESTINATION
    /// SETS — index = track, inner = u8 destinations (`255` = MASTER,
    /// `0..=127` = track, `128..=254` reserved). Absent (every pre-feature
    /// file) => every track {MASTER}: the default, the back-compat story
    /// and the migration target, all one thing; VERSION stays 3 — field
    /// defaults, not version gates, are this repo's compatibility law.
    /// Save writes every track explicitly, so round-trip is byte-stable.
    #[serde(default)]
    pub track_routes: Vec<Vec<u8>>,
    /// v1670: `[source, destination]` track pairs: the source's plugin plays
    /// its generated notes on the destination's instrument.
    #[serde(default)]
    pub note_routes: Vec<[usize; 2]>,
    /// v272 (card t_caf1b643, docs/MIXER-ROUTING.md § 13): the MASTER
    /// channel's own chain — the bus every track routed to MASTER feeds
    /// post-FX (§ 13.1). Absent (every pre-v272 file) = empty chain =
    /// bit-exact legacy migration (§ 13.4). v272 law: SCRIPT slots
    /// only; a Vst row (a future format) is skipped on load with an
    /// honest status echo. Save writes the field always, so the
    /// round-trip is byte-stable.
    #[serde(default)]
    pub master_chain: Vec<crate::config::ChainSave>,
}

impl Project {
    /// v407: the project's tempo map — the saved sections (repaired, never
    /// rejected: clamped, sorted, section 0 pinned to bar 0) or, when the
    /// file carries none, ONE section built from `metro` (today's behavior).
    pub fn tempo_map(&self) -> crate::tempo::TempoMap {
        let base = crate::tempo::TempoSection {
            start_bar: 0,
            bpm: self.metro.bpm,
            num: self.metro.num,
            den: 4,
            sub: self.metro.sub,
        }
        .clamped();
        match &self.tempo {
            Some(t) if !t.sections.is_empty() => {
                crate::tempo::TempoMap::from_sections(t.sections.clone(), base)
            }
            _ => crate::tempo::TempoMap::from_sections(vec![base], base),
        }
    }

    /// v407: store `map` — `metro` mirrors section 0, `tempo` is written only
    /// for >1 section or (v1380) a non-quarter beat, and `version` follows
    /// [`Self::file_version`].
    pub fn set_tempo_map(&mut self, map: &crate::tempo::TempoMap) {
        let s0 = map.sections()[0];
        self.metro = ProjMetro {
            bpm: s0.bpm,
            num: s0.num,
            sub: s0.sub,
        };
        let follow_default = self.follow_default();
        self.tempo = Self::pack_tempo(
            if map.is_plain() { Vec::new() } else { map.sections().to_vec() },
            follow_default,
        );
        self.version = self.file_version();
    }

    /// v422: `tempo` is present iff it carries something — a multi-section
    /// map or a non-default follow mode — so legacy-shaped projects stay
    /// byte-identical.
    pub(crate) fn pack_tempo(
        sections: Vec<crate::tempo::TempoSection>,
        follow_default: crate::tempo::Follow,
    ) -> Option<ProjTempo> {
        (!sections.is_empty() || !follow_default.is_time()).then_some(ProjTempo {
            sections,
            follow_default,
        })
    }

    /// v422: the project default tempo-follow mode (`Time` when the file
    /// carries none — every pre-v422 project).
    pub fn follow_default(&self) -> crate::tempo::Follow {
        self.tempo.as_ref().map(|t| t.follow_default).unwrap_or_default()
    }

    /// v422: set the project default tempo-follow mode, keeping the sections.
    /// v730: test-only (zero production callers — the UI sets follow per clip).
    #[cfg(test)]
    pub fn set_follow_default(&mut self, f: crate::tempo::Follow) {
        let secs = self.tempo.take().map(|t| t.sections).unwrap_or_default();
        self.tempo = Self::pack_tempo(secs, f);
    }

    /// v407: the version a save must stamp — 4 iff sections are saved (or,
    /// v422, any non-default follow mode), else the unchanged [`BASE_VERSION`].
    pub fn file_version(&self) -> u32 {
        // v422: a non-default follow mode (project default or any clip) is
        // new state an older build would silently drop on re-save, so it
        // stamps 4 too; an all-`Time` single-section project stays 3.
        let sections = matches!(&self.tempo, Some(t) if !t.sections.is_empty());
        let follows = !self.follow_default().is_time()
            || self
                .tracks
                .iter()
                .any(|t| t.lanes.iter().flatten().any(|c| !c.follow.is_time()));
        if sections || follows {
            VERSION
        } else {
            BASE_VERSION
        }
    }

    /// Magic + version check (v1 is accepted and migrated by [`load`]).
    fn validate(&self) -> Result<(), String> {
        if self.format != FORMAT {
            return Err("not a slooper project file".into());
        }
        if self.version == 0 || self.version > VERSION {
            return Err(format!("unsupported project version {}", self.version));
        }
        Ok(())
    }
}

/// True for characters the Win32 file API rejects in a name on NTFS:
/// `< > : " | ? *` (the separators `/` `\` are handled by the callers —
/// Windows treats them as path delimiters, not fold candidates). NTFS has
/// no escape hatch for these while POSIX does, so folding them on BOTH
/// OSes is deliberate: the same name then names the same file on every
/// machine, whereas OS-gated folding would let Linux create projects that
/// are unopenable on Windows.
pub fn is_windows_reserved(c: char) -> bool {
    matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*')
}

/// Strip characters that would be hostile in a file name: separators and
/// control chars fold to '-', every NTFS-reserved char folds to '-'
/// (v121 — both-OS saves), trailing/leading dots and spaces trim.
pub fn sanitize_name(raw: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .map(|c| {
            if c.is_control() || c == '/' || c == '\\' || is_windows_reserved(c) {
                '-'
            } else {
                c
            }
        })
        .collect();
    let cleaned = cleaned.trim_matches(|c| c == '.' || c == ' ').to_string();
    if cleaned.is_empty() {
        "project".into()
    } else {
        cleaned
    }
}

/// `<project dir>/<name>.slooper`.
pub fn project_path(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{}.{}", sanitize_name(name), EXT))
}

pub fn save(path: &Path, pr: &Project) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    // v407: the stamped version always follows the tempo map (a hand-built
    // `Project` cannot write a v3 file that holds a v4 section list).
    let s = if pr.version == pr.file_version() || pr.version < BASE_VERSION {
        serde_json::to_string_pretty(pr)
    } else {
        let mut fixed = pr.clone();
        fixed.version = fixed.file_version();
        serde_json::to_string_pretty(&fixed)
    }
    .map_err(|e| e.to_string())?;
    crate::paths::write_atomic(path, s.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn load(path: &Path) -> Result<Project, String> {
    let s = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut pr: Project = serde_json::from_str(&s)
        .map_err(|e| format!("{}: invalid project file ({e})", path.display()))?;
    pr.validate()?;
    if pr.version == 1 {
        // v1 volumes were MIDI-linear (127 = 0 dB); convert to the dB scale.
        for t in &mut pr.tracks {
            t.vol = crate::config::vol_midi_from_legacy(t.vol);
        }
    }
    Ok(pr)
}

/// All project files in `dir` (newest first); empty when the dir is missing.
pub fn list_projects(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, std::time::SystemTime, PathBuf)> = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) == Some(EXT) {
            let name = p
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let mtime = e
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(std::time::UNIX_EPOCH);
            out.push((name, mtime, p));
        }
    }
    out.sort_by_key(|x| std::cmp::Reverse(x.1));
    out.into_iter().map(|(n, _, p)| (n, p)).collect()
}

/// Re-resolve an asset file: the stored path if it exists, otherwise the
/// file *name* searched in `extra_dirs` (project audio dir, rack folders).
/// The basename fallback is what keeps a project working when the asset
/// folders moved between sessions.
pub fn resolve_asset(file: &str, extra_dirs: &[PathBuf]) -> Option<PathBuf> {
    let p = PathBuf::from(file);
    if p.exists() {
        return Some(p);
    }
    let name = p.file_name()?;
    for d in extra_dirs {
        let cand = d.join(name);
        if cand.exists() {
            return Some(cand);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::SamplerMapSave;

    #[test]
    fn v740_project_save_replaces_and_loads() {
        let dir = std::env::temp_dir().join(format!("slooper-v740-roundtrip-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("project.slooper");
        std::fs::write(&path, b"old content").unwrap();
        save(&path, &sample()).unwrap();
        assert_eq!(load(&path).unwrap().name, "demo");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn v740_project_save_injected_failure_preserves_previous_file() {
        let dir = std::env::temp_dir().join(format!("slooper-v740-fail-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("existing.slooper");
        let original = b"previous project bytes";
        std::fs::write(&path, original).unwrap();
        let err = crate::paths::write_atomic_with(&path, b"new bytes", || {
            Err(std::io::Error::new(std::io::ErrorKind::StorageFull, "injected ENOSPC"))
        });
        assert!(err.is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "tmp must be cleaned up");
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn sample() -> Project {
        Project {
            n_tracks: Some(16),
            master_chain: Vec::new(),
            format: FORMAT.into(),
            version: BASE_VERSION,
            tempo: None,
            name: "demo".into(),
            metro: ProjMetro {
                bpm: 96,
                num: 6,
                sub: 3,
            },
            quantize: ProjQuantize {
                q_sub: 4,
                snap_sub: 2,
                auto: true,
                loop_tl: false,
                q_custom: None,
                snap_custom: None,
            },
            playhead: 12_345,
            dirs: Vec::new(),
            sample_edits: Default::default(),
            track_routes: Vec::new(),
            note_routes: Vec::new(),
            tracks: vec![ProjTrack {
                h: 0.0,
                vol: 100,
                gain: 80,
                pan: 64,
                on: true,
                solo: false, // v215 field (fixture default)
                chain_on: true, // v402 field (fixture default)
                poly: false,
                color: None,
                name: None,
                clip_xf: 1,          // v219 field (fixture default: sine)
                clip_xf_name: String::new(),
                fx: vec![TrackFxSave {
                    stem: "template".into(),
                    params: vec![1.0],
                }],
                chain: Vec::new(),
                lanes: vec![
                    vec![ProjClip {
                        asset: 0,
                        pos: 0,
                        cut: 0,
                        pre_pad: 0,
                        play_len: None,
                        gain: 1.0,
                        fade_in: 0,
                        fade_out: 0,
                        color: None,
                        follow: crate::tempo::Follow::Time,
                    }],
                    vec![],
                ],
            }],
            assets: vec![ProjAsset {
                name: "kick".into(),
                file: "/x/kick.wav".into(),
                project: false,
            }],
            track_synths: vec![Some("piano".into())],
            track_synth_params: vec![vec![0.5]],
            track_synth_states: vec![],
            track_synth_programs: vec![],
            track_bend_ranges: vec![],
            edo_n: crate::tune::EDO_DEFAULT_N,
            edo_root: crate::tune::EDO_DEFAULT_ROOT,
            a4_ref: crate::tune::A4_DEFAULT_HZ,

            value_binds: Vec::new(),
            drum: None,
            drum_kits: Vec::new(),
            sampler_maps: vec![Some(SamplerMapSave {
                slots: vec![crate::config::SamplerSlotSave {
                    asset: "/x/kick.wav".into(),
                    root: 48,
                    vel: 127,
                }],
                mode: 1,
                xf_curve: 0, xf_custom_name: String::new(), xf_curves: Vec::new(),
            })],
        }
    }

    #[test]
    fn v09_project_roundtrip_keeps_clip_properties() {
        // Old files (no clip-property keys) must load at UNITY gain — a
        // plain serde default of 0.0 would silently mute every legacy clip.
        let json = r#"{"asset": 3, "pos": 10, "cut": 5, "play_len": null}"#;
        let pc: ProjClip = serde_json::from_str(json).unwrap();
        assert_eq!(pc.gain, 1.0);
        assert_eq!((pc.fade_in, pc.fade_out), (0, 0));
        // Round trip keeps the properties.
        let mut pc = pc;
        pc.gain = 0.25;
        pc.fade_in = 4800;
        pc.fade_out = 9600;
        let back: ProjClip = serde_json::from_str(&serde_json::to_string(&pc).unwrap()).unwrap();
        assert_eq!((back.gain, back.fade_in, back.fade_out), (0.25, 4800, 9600));
        // Full document with properties in it still loads.
        let mut p = sample();
        p.tracks[0].lanes[0][0].gain = 0.5;
        p.tracks[0].lanes[0][0].fade_in = 100;
        let s = serde_json::to_string(&p).unwrap();
        let back: Project = serde_json::from_str(&s).unwrap();
        assert_eq!(back.tracks[0].lanes[0][0].gain, 0.5);
        assert_eq!(back.tracks[0].lanes[0][0].fade_in, 100);
    }

    #[test]
    fn v402_chain_on_defaults_true_and_round_trips() {
        let dir = std::env::temp_dir().join(format!("sp-v402-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // Old file: no chain_on key -> enabled (back-compat).
        let old = dir.join("old.slooper");
        std::fs::write(
            &old,
            r#"{"format":"slooper-project","version":1,"name":"old",
            "metro":{"bpm":120,"num":4,"sub":3},
            "quantize":{"q_sub":3,"snap_sub":3,"auto":false,"loop_tl":true},
            "playhead":0,
            "tracks":[{"vol":100,"gain":80,"pan":64,"on":true,"fx":[],"lanes":[[],[]]}],
            "n_tracks":null,"assets":[]}"#,
        )
        .unwrap();
        let loaded = load(&old).unwrap();
        assert!(loaded.tracks[0].chain_on, "pre-v402 file loads chain-enabled");
        // Explicit false survives a save/load round trip; true stays true.
        let mut proj = loaded;
        proj.tracks[0].chain_on = false;
        let out = dir.join("new.slooper");
        save(&out, &proj).unwrap();
        let txt = std::fs::read_to_string(&out).unwrap();
        assert!(txt.contains("\"chain_on\": false"), "the file carries the flag");
        assert!(!load(&out).unwrap().tracks[0].chain_on, "false round-trips");
        proj.tracks[0].chain_on = true;
        save(&out, &proj).unwrap();
        assert!(load(&out).unwrap().tracks[0].chain_on, "true round-trips");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v1_project_volumes_migrate_on_load() {
        // v1 saved 127 = 0 dB (MIDI-linear); the loader converts to the
        // dB scale where 115 = 0 dB.
        let dir = std::env::temp_dir().join(format!("sp-v1-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("old.slooper");
        std::fs::write(
            &p,
            r#"{"format":"slooper-project","version":1,"name":"old",
            "metro":{"bpm":120,"num":4,"sub":3},
            "quantize":{"q_sub":3,"snap_sub":3,"auto":false,"loop_tl":true},
            "playhead":0,
            "tracks":[{"vol":127,"gain":80,"pan":64,"on":true,"fx":[],"lanes":[[],[]]}],
            "n_tracks":null,"assets":[]}"#,
        )
        .unwrap();
        let loaded = load(&p).unwrap();
        assert_eq!(
            loaded.tracks[0].vol,
            crate::ui::VOL_UNITY_MIDI,
            "127 -> 0 dB"
        );
        assert_eq!(loaded.tracks[0].gain, 80, "gain domain unchanged");
        assert_eq!(loaded.tracks[0].pan, 64);
        // Future versions are still refused.
        let bad = p.with_file_name("future.slooper");
        std::fs::write(&bad, r#"{"format":"slooper-project","version":99,"name":"x","metro":{"bpm":120,"num":4,"sub":3},"quantize":{"q_sub":3,"snap_sub":3,"auto":false,"loop_tl":true},"playhead":0,"tracks":[],"n_tracks":null,"assets":[]}"#).unwrap();
        assert!(load(&bad).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn roundtrip_and_magic_check() {
        let dir = std::env::temp_dir().join(format!("sp-proj-{}", std::process::id()));
        let p = project_path(&dir, "my song/2");
        let pr = sample();
        save(&p, &pr).expect("save");
        let back = load(&p).expect("load");
        assert_eq!(back.name, "demo");
        assert_eq!(back.metro.bpm, 96);
        assert!(back.quantize.auto && !back.quantize.loop_tl);
        assert_eq!(back.playhead, 12_345);
        assert_eq!(back.tracks[0].lanes[0][0].pos, 0);
        assert_eq!(back.tracks[0].fx[0].stem, "template");
        assert_eq!(back.assets[0].file, "/x/kick.wav");
        assert_eq!(back.n_tracks, Some(16));
        assert_eq!(back.track_synths, vec![Some("piano".into())]);
        // v51: sampler key maps survive the round trip.
        assert_eq!(
            back.sampler_maps,
            vec![Some(SamplerMapSave {
                slots: vec![crate::config::SamplerSlotSave {
                    asset: "/x/kick.wav".into(),
                    root: 48,
                    vel: 127,
                }],
                mode: 1,
                xf_curve: 0, xf_custom_name: String::new(), xf_curves: Vec::new(),
            })]
        );
        // v51: files written before the field existed must still load.
        let older = dir.join("older.slooper");
        let s = serde_json::to_string(&pr).unwrap();
        let mut j: serde_json::Value = serde_json::from_str(&s).unwrap();
        j.as_object_mut().unwrap().remove("sampler_maps");
        std::fs::write(&older, serde_json::to_string(&j).unwrap()).unwrap();
        let legacy = load(&older).expect("pre-v51 file loads");
        assert!(legacy.sampler_maps.is_empty());
        // Wrong magic is rejected with a clear message.
        let bad = dir.join("bad.slooper");
        std::fs::write(&bad, r#"{"format":"nope","version":1}"#).unwrap();
        assert!(load(&bad).is_err());
        // Corrupt JSON is rejected too.
        let worse = dir.join("worse.slooper");
        std::fs::write(&worse, "{").unwrap();
        assert!(load(&worse).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v186_project_track_routes_roundtrip() {
        // R6 (MIX-RT-1): destination sets save and load unchanged — the
        // save side writes every slot explicitly (master-only = [255]), so
        // the round-trip is exact, cycles included (the breaker runs at
        // LOAD, so the file is a faithful mirror of what was saved).
        let dir = std::env::temp_dir().join(format!("sp-rt186-{}", std::process::id()));
        let mut pr = sample();
        pr.track_routes = vec![vec![1u8], vec![255u8], vec![0u8, 255u8]];
        let p = dir.join("rt.slooper");
        save(&p, &pr).unwrap();
        let back = load(&p).expect("routes file loads");
        assert_eq!(back.track_routes, pr.track_routes);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v186_project_legacy_files_default_master() {
        // R6 migration: EVERY pre-feature file (field absent entirely)
        // loads with an empty routes vec, and normalize_routes turns the
        // missing rows into {MASTER} — the legacy default IS the new
        // default (docs/MIXER-ROUTING.md § 7).
        let dir = std::env::temp_dir().join(format!("sp-lg186-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut pr = sample();
        pr.track_routes = vec![vec![3u8]];
        let s = serde_json::to_string(&pr).unwrap();
        let mut j: serde_json::Value = serde_json::from_str(&s).unwrap();
        j.as_object_mut().unwrap().remove("track_routes");
        let legacy = dir.join("legacy.slooper");
        std::fs::write(&legacy, serde_json::to_string(&j).unwrap()).unwrap();
        let loaded = load(&legacy).expect("pre-v186 file loads");
        assert!(loaded.track_routes.is_empty(), "absent field -> empty");
        let (rows, dropped) = crate::audio::routing::normalize_routes(&[], 4);
        assert!(rows.is_empty() && dropped == 0, "loader fills missing rows");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn names_paths_and_listing() {
        assert_eq!(sanitize_name("my song/2"), "my song-2");
        assert_eq!(sanitize_name("   "), "project");
        assert_eq!(sanitize_name("../../etc/passwd"), "-..-etc-passwd");
        let p = project_path(Path::new("/p"), "two words");
        assert_eq!(
            p.file_name().unwrap().to_str().unwrap(),
            "two words.slooper"
        );

        // list_projects: only .slooper files, and a missing dir is empty.
        let dir = std::env::temp_dir().join(format!("sp-list-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.slooper"), "{}").unwrap();
        std::fs::write(dir.join("b.txt"), "{}").unwrap();
        let list = list_projects(&dir);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].0, "a");
        assert!(list_projects(&dir.join("nope")).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn asset_resolution_falls_back_to_name() {
        let dir = std::env::temp_dir().join(format!("sp-res-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("kick.wav"), b"RIFF").unwrap();
        // Missing absolute path -> found by name in the extra dir.
        let r = resolve_asset("/gone/kick.wav", std::slice::from_ref(&dir)).expect("found");
        assert_eq!(r, dir.join("kick.wav"));
        assert!(resolve_asset("/gone/nope.wav", std::slice::from_ref(&dir)).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// v58: clip and track colors survive save/load; a legacy file
    /// without the fields loads uncolored (serde defaults).
    #[test]
    fn v58_project_colors_round_trip_and_legacy() {
        let clip = ProjClip {
            asset: 0,
            pos: 0,
            cut: 0,
            pre_pad: 0,
            play_len: None,
            gain: 1.0,
            fade_in: 0,
            fade_out: 0,
            color: Some(7),
            follow: crate::tempo::Follow::Time,
        };
        let pr = Project {
            format: FORMAT.into(),
            version: BASE_VERSION,
            tempo: None,
            name: "colors".into(),
            master_chain: Vec::new(),
            metro: ProjMetro {
                bpm: 120,
                num: 4,
                sub: 4,
            },
            quantize: ProjQuantize {
                q_sub: 4,
                snap_sub: 4,
                auto: false,
                loop_tl: false,
                q_custom: None,
                snap_custom: None,
            },
            dirs: Vec::new(),
            playhead: 0,
            tracks: vec![ProjTrack {
                vol: 100,
                gain: 80,
                pan: 64,
                on: true,
                solo: false, // v215 field (fixture default)
                chain_on: true, // v402 field (fixture default)
                fx: Vec::new(),
                chain: Vec::new(),
                lanes: vec![vec![clip]],
                poly: false,
                h: 0.0,
                color: Some(3),
                name: None,
                clip_xf: 1, // v219 field (fixture default: sine)
                clip_xf_name: String::new(),
            }],
            assets: vec![ProjAsset {
                name: "kick".into(),
                file: "/x/kick.wav".into(),
                project: false,
            }],
            n_tracks: Some(16),
            track_synths: Vec::new(),
            track_synth_params: Vec::new(),
            track_synth_states: Vec::new(),
            track_synth_programs: Vec::new(),
            track_bend_ranges: Vec::new(),
            edo_n: crate::tune::EDO_DEFAULT_N,
            edo_root: crate::tune::EDO_DEFAULT_ROOT,
            a4_ref: crate::tune::A4_DEFAULT_HZ,
            value_binds: Vec::new(),
            drum: None,
            drum_kits: Vec::new(),
            sampler_maps: Vec::new(),
            sample_edits: Default::default(),
            track_routes: Vec::new(),
            note_routes: Vec::new(),
        };
        let dir = std::env::temp_dir().join(format!("slooper-v58-col-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("colors.slooper");
        save(&p, &pr).expect("save");
        let back = load(&p).expect("load");
        assert_eq!(back.tracks[0].color, Some(3), "track color survives");
        assert_eq!(
            back.tracks[0].lanes[0][0].color,
            Some(7),
            "clip color survives"
        );
        // Legacy file: strip both color keys -> the pre-v58 shape loads.
        let s = serde_json::to_string(&pr).unwrap();
        let mut j: serde_json::Value = serde_json::from_str(&s).unwrap();
        j["tracks"][0].as_object_mut().unwrap().remove("color");
        j["tracks"][0]["lanes"][0][0]
            .as_object_mut()
            .unwrap()
            .remove("color");
        let older = dir.join("older.slooper");
        std::fs::write(&older, j.to_string()).unwrap();
        let legacy = load(&older).expect("pre-v58 file loads");
        assert_eq!(legacy.tracks[0].color, None);
        assert_eq!(legacy.tracks[0].lanes[0][0].color, None);
        let _ = std::fs::remove_dir_all(&dir);
    }

/// v62 R1/R7: the project document carries the per-track factory
    /// programs (additive key): save/load round-trip keeps the table, a
    /// pre-v62 file (key stripped) loads empty — load() must not complain.
    #[test]
    fn v62_project_program_roundtrip() {
        let pr = Project {
            format: FORMAT.into(),
            version: BASE_VERSION,
            tempo: None,
            name: "programs".into(),
            master_chain: Vec::new(),
            metro: ProjMetro {
                bpm: 120,
                num: 4,
                sub: 4,
            },
            quantize: ProjQuantize {
                q_sub: 4,
                snap_sub: 4,
                auto: false,
                loop_tl: false,
                q_custom: None,
                snap_custom: None,
            },
            dirs: Vec::new(),
            playhead: 0,
            tracks: Vec::new(),
            assets: Vec::new(),
            n_tracks: Some(16),
            track_synths: Vec::new(),
            track_synth_params: Vec::new(),
            track_synth_states: Vec::new(),
            track_synth_programs: vec![-1, 4],
            track_bend_ranges: vec![0, 5],
            edo_n: 19,
            edo_root: 62,
            a4_ref: crate::tune::A4_DEFAULT_HZ,
            value_binds: Vec::new(),
            drum: None,
            drum_kits: Vec::new(),
            sampler_maps: Vec::new(),
            sample_edits: Default::default(),
            track_routes: Vec::new(),
            note_routes: Vec::new(),
        };
        let dir = std::env::temp_dir().join(format!("slooper-v62-prg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("prg.slooper");
        save(&p, &pr).expect("save");
        let back = load(&p).expect("load");
        assert_eq!(back.track_synth_programs, vec![-1, 4], "programs survive save/load");
        // v103 (card t_62c5a14e): same round-trip law for bend ranges —
        // an EXPLICIT 0 (bend off) must never collapse to "absent".
        assert_eq!(
            back.track_bend_ranges,
            vec![0, 5],
            "v103: bend ranges survive save/load (explicit 0 kept)"
        );
        // Pre-v62 file: strip the key -> the project still loads, empty table.
        let s = serde_json::to_string(&pr).unwrap();
        let mut j: serde_json::Value = serde_json::from_str(&s).unwrap();
        j.as_object_mut().unwrap().remove("track_synth_programs");
        j.as_object_mut().unwrap().remove("track_bend_ranges");
        let older = dir.join("older.slooper");
        std::fs::write(&older, j.to_string()).unwrap();
        let legacy = load(&older).expect("pre-v62 file loads");
        assert!(legacy.track_synth_programs.is_empty(), "legacy loads empty");
        assert!(
            legacy.track_bend_ranges.is_empty(),
            "v103: legacy bend ranges load empty (app default fills)"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// v103 (card t_62c5a14e): named acceptance pin for PROJECT-file
    /// persistence through the real save/load path (the v62 test twin
    /// above covers the same round trip on its literal; this one names
    /// the requirement and adds the >12-value table shape).
    #[test]
    fn v103_bend_ranges_persist_project_file() {
        let dir = std::env::temp_dir().join(format!(
            "v103proj-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("bend.slooper");
        let mut pr = sample();
        pr.track_bend_ranges = vec![0, 5, 12, 2, 2, 24];
        save(&p, &pr).expect("save");
        let back = load(&p).expect("load");
        assert_eq!(
            back.track_bend_ranges,
            vec![0, 5, 12, 2, 2, 24],
            "bend ranges survive the project file (explicit 0 kept)"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v121_sanitize_folds_windows_reserved() {
        // Polarity A (v121): every character the Win32 file API rejects
        // on NTFS must fold to '-'. The folding is UNCONDITIONAL — no
        // cfg(windows) — so the same project name names the same file on
        // both OSes; OS-gated folding would let Linux create projects
        // that are unopenable on Windows.
        for c in ['<', '>', ':', '"', '|', '?', '*'] {
            assert_eq!(
                sanitize_name(&format!("Mix{c} master")),
                "Mix- master",
                "reserved char {c:?} must fold to '-'"
            );
        }
        assert_eq!(sanitize_name("take? final"), "take- final");
        assert_eq!(sanitize_name("Mix: master? *hard*"), "Mix- master- -hard-");
        // The component that reaches fs::write / create_dir_all must be
        // NTFS-legal, or Windows save fails with os error 123.
        let p = project_path(Path::new("/p"), "Mix: master");
        assert_eq!(p.file_name().unwrap().to_str().unwrap(), "Mix- master.slooper");
    }

    #[test]
    fn v121_sanitize_keeps_safe_names_untouched() {
        // Polarity B (v121): ONLY hostile chars fold — everything NTFS
        // accepts passes byte-identically (unicode names, spaces,
        // internal dots, dashes, percents, parens).
        for ok in [
            "Mix master",
            "song-v2_final",
            "ep.1 mix",
            "Ünïcode 88 音",
            "40% duck",
            "it's (final)",
        ] {
            assert_eq!(sanitize_name(ok), ok, "safe name {ok:?} must pass through");
        }
        // The pre-existing contract is unchanged: separators and control
        // chars fold, edge dots/spaces trim, empty falls back.
        assert_eq!(sanitize_name("my song/2"), "my song-2");
        assert_eq!(sanitize_name("a\\b"), "a-b");
        assert_eq!(sanitize_name("../../etc/passwd"), "-..-etc-passwd");
        assert_eq!(sanitize_name("  trim me.  "), "trim me");
        assert_eq!(sanitize_name("   "), "project");
    }

    /// v164 (card t_0c73850c): the tuning survives the project file, and
    /// a pre-v164 file (keys stripped) loads the standard defaults.
    #[test]
    fn v164_edo_persist_project_file() {
        let dir = std::env::temp_dir().join(format!(
            "v164proj-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("edo.slooper");
        let mut pr = sample();
        pr.edo_n = 19;
        pr.edo_root = 62;
        save(&p, &pr).expect("save");
        let back = load(&p).expect("load");
        assert_eq!((back.edo_n, back.edo_root), (19, 62), "EDO round-trip");
        let s = serde_json::to_string(&pr).unwrap();
        let mut j: serde_json::Value = serde_json::from_str(&s).unwrap();
        j.as_object_mut().unwrap().remove("edo_n");
        j.as_object_mut().unwrap().remove("edo_root");
        let older = dir.join("older.slooper");
        std::fs::write(&older, j.to_string()).unwrap();
        let legacy = load(&older).expect("pre-v164 file loads");
        assert_eq!(
            (legacy.edo_n, legacy.edo_root),
            (crate::tune::EDO_DEFAULT_N, crate::tune::EDO_DEFAULT_ROOT),
            "legacy project defaults to standard tuning"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// v1055 (card t_fbce4948): the A4 reference rides the project file —
    /// save/load round-trips it; a pre-v1055 project (key stripped)
    /// defaults to the 440 standard.
    #[test]
    fn v1055_ref_persist_project_file() {
        let dir = std::env::temp_dir().join(format!("v1055-a4proj-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("a4.slooper");
        let mut pr = sample();
        pr.a4_ref = 415.0;
        save(&p, &pr).expect("save");
        let back = load(&p).expect("load");
        assert_eq!(back.a4_ref.to_bits(), 415.0f64.to_bits(), "A4 round-trip");
        let s = serde_json::to_string(&pr).unwrap();
        let mut j: serde_json::Value = serde_json::from_str(&s).unwrap();
        j.as_object_mut().unwrap().remove("a4_ref");
        let older = dir.join("older.slooper");
        std::fs::write(&older, j.to_string()).unwrap();
        let legacy = load(&older).expect("pre-v1055 file loads");
        assert_eq!(
            legacy.a4_ref.to_bits(),
            crate::tune::A4_DEFAULT_HZ.to_bits(),
            "legacy project defaults to the 440 standard"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v985_edo_serde_defaults_only_the_missing_field() {
        for (missing, expected) in [
            ("edo_n", (crate::tune::EDO_DEFAULT_N, 69)),
            ("edo_root", (19, crate::tune::EDO_DEFAULT_ROOT)),
        ] {
            // An explicit root round-trips: the same fixture minus a field
            // cannot hide an unrelated field behind a skipped test.
            for root in [0, 69, 60] {
                let cfg = crate::config::Config { edo_n: 19, edo_root: root, ..Default::default() };
                let mut pr = sample();
                (pr.edo_n, pr.edo_root) = (19, root);
                let cfg: crate::config::Config =
                    serde_json::from_value(serde_json::to_value(cfg).unwrap()).unwrap();
                let pr: Project =
                    serde_json::from_value(serde_json::to_value(pr).unwrap()).unwrap();
                assert_eq!((cfg.edo_n, cfg.edo_root), (19, root), "Config root {root}");
                assert_eq!((pr.edo_n, pr.edo_root), (19, root), "Project root {root}");
            }
            let cfg = crate::config::Config { edo_n: 19, edo_root: 69, ..Default::default() };
            let mut pr = sample();
            (pr.edo_n, pr.edo_root) = (19, 69);
            let mut cfg_json = serde_json::to_value(cfg).unwrap();
            let mut pr_json = serde_json::to_value(pr).unwrap();
            assert!(cfg_json.as_object_mut().unwrap().remove(missing).is_some());
            assert!(pr_json.as_object_mut().unwrap().remove(missing).is_some());
            let cfg: crate::config::Config = serde_json::from_value(cfg_json).unwrap();
            let pr: Project = serde_json::from_value(pr_json).unwrap();
            assert_eq!((cfg.edo_n, cfg.edo_root), expected, "Config without {missing}");
            assert_eq!((pr.edo_n, pr.edo_root), expected, "Project without {missing}");
        }
    }

    /// v219 (CLIP-XF, card t_9fa8e8ad AC2): a pre-v219 file (no fields)
    /// loads with the equal-power default; an explicit arm + custom name
    /// round-trips through the file bytes.
    #[test]
    fn v219_clip_xf_fields_roundtrip_and_legacy_default() {
        let pr = sample();
        let txt = serde_json::to_string_pretty(&pr).unwrap();
        assert!(txt.contains("\"clip_xf\": 1"), "fixture serializes the arm");
        // Legacy file: drop the field from every track via the JSON tree
        // (string surgery would dangle a comma when it serializes last).
        let mut v: serde_json::Value = serde_json::from_str(&txt).unwrap();
        if let Some(arr) = v.get_mut("tracks").and_then(|t| t.as_array_mut()) {
            for tr in arr {
                if let Some(o) = tr.as_object_mut() {
                    o.remove("clip_xf");
                    o.remove("clip_xf_name");
                }
            }
        }
        let legacy = v.to_string();
        assert!(!legacy.contains("clip_xf"), "both fields gone");
        let back: Project = serde_json::from_str(&legacy).unwrap();
        for t in &back.tracks {
            assert_eq!(
                t.clip_xf,
                crate::xfcurve::XfCurve::Sine.id(),
                "pre-v219 files crossfade overlaps equal-power by default"
            );
            assert!(t.clip_xf_name.is_empty());
        }
        // Explicit values round-trip (name travels even when the store
        // that resolves it lives in the sampler-map record).
        let mut pr2 = sample();
        pr2.tracks[0].clip_xf = crate::xfcurve::XF_CUSTOM_ID;
        pr2.tracks[0].clip_xf_name = "soft hold".into();
        let back: Project =
            serde_json::from_str(&serde_json::to_string(&pr2).unwrap()).unwrap();
        assert_eq!(back.tracks[0].clip_xf, crate::xfcurve::XF_CUSTOM_ID);
        assert_eq!(back.tracks[0].clip_xf_name, "soft hold");
        // A default-valued track skips nothing (compact saves carry the
        // sine default; only the empty name is skipped).
        assert!(serde_json::to_string(&sample())
            .unwrap()
            .contains("\"clip_xf\":1"));
    }

    /// v407 (card t_f9fc30c5, docs/TEMPO-MAP-DESIGN.md § 5): a pre-v407 file
    /// (no `tempo` key, version 3) loads as ONE section built from `metro`,
    /// and re-saves BYTE-IDENTICAL: no `tempo`, still version 3.
    #[test]
    fn v407_legacy_project_loads_as_one_section_and_resaves_identical() {
        let dir = std::env::temp_dir().join(format!("v407-legacy-{}", std::process::id()));
        let pth = project_path(&dir, "legacy");
        let pr = sample();
        save(&pth, &pr).unwrap();
        let before = std::fs::read_to_string(&pth).unwrap();
        assert!(!before.contains("\"tempo\""), "single section writes no tempo key");
        assert!(before.contains("\"version\": 3"));
        let back = load(&pth).unwrap();
        assert!(back.tempo.is_none());
        let m = back.tempo_map();
        assert_eq!(m.len(), 1);
        let s = m.sections()[0];
        assert_eq!((s.start_bar, s.bpm, s.num, s.den, s.sub), (0, 96, 6, 4, 3));
        save(&pth, &back).unwrap();
        assert_eq!(std::fs::read_to_string(&pth).unwrap(), before, "byte-identical re-save");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// v407: a multi-section map round-trips through the file bytes, stamps
    /// version 4, `metro` mirrors section 0 — and the version guard of an
    /// OLDER reader (max 3) refuses it rather than dropping the sections.
    #[test]
    fn v407_multi_section_roundtrip_stamps_v4_and_old_reader_refuses() {
        use crate::tempo::{TempoMap, TempoSection};
        let mut pr = sample();
        let mut m = TempoMap::single(120, 4, 3);
        let i = m.insert(16).unwrap();
        m.set(i, 90, 6, 8, 2).unwrap();
        m.insert(32).unwrap();
        pr.set_tempo_map(&m);
        assert_eq!(pr.version, 4);
        assert_eq!((pr.metro.bpm, pr.metro.num, pr.metro.sub), (120, 4, 3), "metro mirrors section 0");
        let dir = std::env::temp_dir().join(format!("v407-multi-{}", std::process::id()));
        let pth = project_path(&dir, "multi");
        // Even a stale hand-stamped version cannot write a v3 multi file.
        pr.version = BASE_VERSION;
        save(&pth, &pr).unwrap();
        let txt = std::fs::read_to_string(&pth).unwrap();
        assert!(txt.contains("\"version\": 4"), "save re-stamps v4: {txt}");
        let back = load(&pth).unwrap();
        assert_eq!(back.version, 4);
        assert_eq!(back.tempo_map(), m, "map round-trips");
        assert_eq!(
            back.tempo_map().sections()[1],
            TempoSection { start_bar: 16, bpm: 90, num: 6, den: 8, sub: 2 }
        );
        // Old reader: the unchanged guard with a ceiling of BASE_VERSION.
        assert!(back.version > BASE_VERSION, "an old build's `version > VERSION` guard fires");
        // Collapsing back to one section returns to the legacy shape.
        let mut one = back.clone();
        one.set_tempo_map(&TempoMap::single(120, 4, 3));
        assert!(one.tempo.is_none());
        assert_eq!(one.version, 3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// v407: an invalid `tempo` object is repaired on read, never rejected
    /// (unsorted, section 0 off bar 0, out-of-range fields).
    #[test]
    fn v407_invalid_tempo_object_repairs() {
        let pr = sample();
        let mut v: serde_json::Value = serde_json::to_value(&pr).unwrap();
        v["version"] = serde_json::json!(4);
        v["tempo"] = serde_json::json!({"sections": [
            {"start_bar": 12, "bpm": 5000, "num": 0},
            {"start_bar": 3, "bpm": 80, "num": 5, "den": 3, "sub": 99}
        ]});
        let back: Project = serde_json::from_value(v).unwrap();
        back.validate().unwrap();
        let m = back.tempo_map();
        assert_eq!(m.len(), 2);
        let s = m.sections();
        assert_eq!((s[0].start_bar, s[0].bpm, s[0].num, s[0].den, s[0].sub), (0, 80, 5, 4, 16));
        assert_eq!((s[1].start_bar, s[1].bpm, s[1].num, s[1].den, s[1].sub), (12, 300, 1, 4, 1));
        // An empty section list falls back to metro.
        let mut v2: serde_json::Value = serde_json::to_value(&pr).unwrap();
        v2["tempo"] = serde_json::json!({"sections": []});
        let b2: Project = serde_json::from_value(v2).unwrap();
        assert_eq!(b2.tempo_map().len(), 1);
        assert_eq!(b2.tempo_map().sections()[0].bpm, 96);
    }

    /// v272 (card t_caf1b643, docs/MIXER-ROUTING.md § 13.4): the master
    /// channel's chain is an ADDITIVE key — a pre-v272 file (no
    /// `master_chain`) loads with the EMPTY chain (the bit-exact legacy
    /// migration: the engine's master stage skips on empty, so the audio
    /// is untouched); an explicit chain round-trips through the file
    /// bytes. VERSION stays 3 — field defaults, not version gates, are
    /// this repo's compatibility law (the track_routes precedent).
    #[test]
    fn v272_master_chain_roundtrip_and_legacy_default() {
        // Legacy file: drop the field from the JSON tree (the v219
        // precedent — string surgery would dangle a comma).
        let pr = sample();
        let txt = serde_json::to_string(&pr).unwrap();
        let mut v: serde_json::Value = serde_json::from_str(&txt).unwrap();
        v.as_object_mut().unwrap().remove("master_chain");
        let legacy = v.to_string();
        assert!(!legacy.contains("master_chain"), "key gone");
        let back: Project = serde_json::from_str(&legacy).unwrap();
        assert!(
            back.master_chain.is_empty(),
            "a pre-v272 file loads with the EMPTY master chain (§ 13.4)"
        );
        // Explicit rows round-trip (script form — the v272 master law).
        let mut pr2 = sample();
        pr2.master_chain = vec![crate::config::ChainSave::Fx {
            stem: "parametric_eq".into(),
            params: vec![0.0, -3.0],
            bypass: false,
            sc_srcs: Vec::new(),
            sc_duck_amount: 0.0,
            sc_last_amount: 0.0,
        }];
        let txt2 = serde_json::to_string(&pr2).unwrap();
        let back2: Project = serde_json::from_str(&txt2).unwrap();
        assert_eq!(back2.master_chain.len(), 1, "the master chain rides the file");
        match &back2.master_chain[0] {
            crate::config::ChainSave::Fx { stem, params, .. } => {
                assert_eq!(stem, "parametric_eq");
                assert_eq!(params, &vec![0.0, -3.0]);
            }
            other => panic!("expected a scripted master row, got {other:?}"),
        }
    }

    /// v422 (card t_fca05c83, docs/TEMPO-MAP-DESIGN.md D7): the default is
    /// `Time` everywhere (= today's behavior), and a project with no
    /// non-default state writes NO follow key and stays version 3.
    #[test]
    fn v422_follow_default_is_time_and_writes_nothing() {
        use crate::tempo::Follow;
        assert_eq!(Follow::default(), Follow::Time);
        assert_eq!(crate::arrange::Clip::new(0, 0).follow, Follow::Time);
        let pr = sample();
        assert_eq!(pr.follow_default(), Follow::Time);
        let txt = serde_json::to_string_pretty(&pr).unwrap();
        assert!(!txt.contains("follow"), "all-Time project writes no follow key");
        assert_eq!(pr.file_version(), BASE_VERSION);
    }

    /// v422: a pre-v422 file (no `follow` anywhere, version 3) loads with
    /// every clip `Time` and the project default `Time`, and re-saves
    /// byte-identical.
    #[test]
    fn v422_legacy_project_loads_with_time_defaults() {
        use crate::tempo::Follow;
        let dir = std::env::temp_dir().join(format!("v422-legacy-{}", std::process::id()));
        let pth = project_path(&dir, "legacy");
        let mut pr = sample();
        pr.tracks[0].lanes = vec![vec![ProjClip {
            asset: 0,
            pos: 10,
            cut: 0,
            pre_pad: 0,
            play_len: None,
            gain: 1.0,
            fade_in: 0,
            fade_out: 0,
            color: None,
            follow: Follow::Time,
        }]];
        save(&pth, &pr).unwrap();
        let before = std::fs::read_to_string(&pth).unwrap();
        assert!(!before.contains("follow") && before.contains("\"version\": 3"));
        let back = load(&pth).unwrap();
        assert_eq!(back.follow_default(), Follow::Time);
        assert_eq!(back.tracks[0].lanes[0][0].follow, Follow::Time);
        save(&pth, &back).unwrap();
        assert_eq!(std::fs::read_to_string(&pth).unwrap(), before, "byte-identical re-save");
        // A hand-written legacy clip object without the key parses to Time.
        let pc: ProjClip = serde_json::from_str(r#"{"asset":1,"pos":5}"#).unwrap();
        assert_eq!(pc.follow, Follow::Time);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// v422: Rhythm survives a save/load for BOTH the project default and a
    /// single clip, independently of the section count; the stamped version
    /// becomes 4 (an older build refuses instead of dropping the mode), the
    /// sections of a multi-section map are untouched, and flipping back to
    /// `Time` returns to the byte-identical v3 shape.
    #[test]
    fn v422_follow_roundtrip_default_and_clip_stamps_v4() {
        use crate::tempo::{Follow, TempoMap, TempoSection};
        let dir = std::env::temp_dir().join(format!("v422-rt-{}", std::process::id()));
        let pth = project_path(&dir, "rt");
        let clip = |f| ProjClip {
            asset: 0,
            pos: 10,
            cut: 0,
            pre_pad: 0,
            play_len: None,
            gain: 1.0,
            fade_in: 0,
            fade_out: 0,
            color: None,
            follow: f,
        };
        // (a) project default only, single section.
        let mut pr = sample();
        let v3 = serde_json::to_string_pretty(&pr).unwrap();
        pr.set_follow_default(Follow::Rhythm);
        assert_eq!(pr.file_version(), VERSION);
        pr.version = pr.file_version();
        save(&pth, &pr).unwrap();
        let back = load(&pth).unwrap();
        assert_eq!(back.follow_default(), Follow::Rhythm);
        assert_eq!(back.version, VERSION);
        assert_eq!(back.tempo_map().len(), 1, "no sections invented");
        assert_eq!(back.tempo_map().sections()[0].bpm, 96, "section 0 still from metro");
        // (b) back to Time: the exact legacy bytes.
        let mut pr_b = back.clone();
        pr_b.set_follow_default(Follow::Time);
        pr_b.version = pr_b.file_version();
        assert!(pr_b.tempo.is_none());
        assert_eq!(serde_json::to_string_pretty(&pr_b).unwrap(), v3);
        // (c) one Rhythm clip, default Time.
        let mut pc = sample();
        pc.tracks[0].lanes = vec![vec![clip(Follow::Time), clip(Follow::Rhythm)]];
        assert_eq!(pc.file_version(), VERSION);
        pc.version = pc.file_version();
        save(&pth, &pc).unwrap();
        let back = load(&pth).unwrap();
        assert_eq!(back.tracks[0].lanes[0][0].follow, Follow::Time);
        assert_eq!(back.tracks[0].lanes[0][1].follow, Follow::Rhythm);
        assert_eq!(back.follow_default(), Follow::Time);
        // (d) multi-section map + Rhythm default keep each other intact.
        let mut pm = sample();
        let mut m = TempoMap::single(96, 6, 3);
        m.insert(8).unwrap();
        pm.set_tempo_map(&m);
        pm.set_follow_default(Follow::Rhythm);
        save(&pth, &pm).unwrap();
        let back = load(&pth).unwrap();
        assert_eq!(back.follow_default(), Follow::Rhythm);
        assert_eq!(back.tempo_map(), m);
        // set_tempo_map back to one section keeps the follow default.
        let mut p1 = back.clone();
        let s0 = TempoSection { start_bar: 0, bpm: 90, num: 4, den: 4, sub: 1 };
        p1.set_tempo_map(&TempoMap::from_sections(vec![s0], s0));
        assert_eq!(p1.follow_default(), Follow::Rhythm);
        assert_eq!(p1.version, VERSION);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// v422: wire names are lowercase ("time"/"rhythm"), and a `tempo`
    /// object carrying only `follow_default` (no sections) parses.
    #[test]
    fn v422_follow_wire_names() {
        use crate::tempo::Follow;
        assert_eq!(serde_json::to_string(&Follow::Rhythm).unwrap(), "\"rhythm\"");
        assert_eq!(serde_json::from_str::<Follow>("\"time\"").unwrap(), Follow::Time);
        let t: ProjTempo = serde_json::from_str(r#"{"follow_default":"rhythm"}"#).unwrap();
        assert!(t.sections.is_empty() && t.follow_default == Follow::Rhythm);
    }
}
