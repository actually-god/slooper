//! slooper effect framework: runtime-compiled Rust effects per loop.
//!
//! Every `*.rs` file in the effects folder is a self-contained effect script
//! (contract: [`effect_api.rs`], embedded below and also written next to the
//! scripts as `effect_api.rs`, which the scripts `include!`). The registry
//! enumerates the folder, compiles each script with `rustc --crate-type
//! cdylib` into a `.build/` cache (recompiling only when the artifact stamped
//! with the source's size+mtime hash is absent), loads the result with
//! libloading and validates the
//! exported `slooper_effect_info` description.
//!
//! Instances ([`Instance`]) are created on the GUI thread, ref-counted with
//! Arc and handed to the audio engine through `Cmd::SetTrackEffects`. The
//! realtime thread only clones Arcs and calls the C-ABI `process` callback;
//! slider values ride on per-instance atomics bumped through a generation
//! counter, so live param edits never take a lock on the audio path.

use std::collections::hash_map::DefaultHasher;
use std::ffi::{CStr, OsStr};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;

// The C-ABI contract. Compiled twice: once into slooper (this include)
// and once into every effect script (via its `include!("effect_api.rs")`),
// so both sides agree on the layout by construction. Single source: the
// repo copy under effects/ (v149).
mod api {
    #![allow(dead_code)]
    include!("../effects/effect_api.rs");
}
pub use api::{
    EffectGuiV1, EffectInfoV1, EffectInfoV2, EffectInfoV3, EffectInfoV4, EffectParamV1, GuiApiV1,
    GuiFrameV1, ParamMetaV1, SyncInfoV1, SLOOPER_EFFECT_ABI, SLOOPER_EFFECT_ABI_V2,
    SLOOPER_EFFECT_ABI_V3, SLOOPER_EFFECT_ABI_V4, SLOOPER_EFFECT_GUI_ABI, SLOOPER_MAX_PARAMS,
    SLOOPER_SYNC_ABI, SLOOPER_UNIT_BEATS, SLOOPER_UNIT_DB, SLOOPER_UNIT_HZ, SLOOPER_UNIT_MS,
    SLOOPER_UNIT_PERCENT, SLOOPER_UNIT_SAMPLES, SLOOPER_UNIT_SEMITONES, SLOOPER_UNIT_SECONDS,
    SLOOPER_UNIT_TIMES, SLOOPER_GUI_HOST_WHEEL,
};
#[cfg(test)]
pub(crate) use api::{gui_use_wheel, gui_wheel};

/// Param count cap mirrors the ABI (RT param snapshots are fixed-size).
pub const MAX_PARAMS: usize = SLOOPER_MAX_PARAMS;
/// Effects per loop chain (bounds the RT snapshot arrays).
pub const MAX_FX_PER_TRACK: usize = 8;

/// ABI version this build speaks.
pub const ABI_VERSION: u32 = SLOOPER_EFFECT_ABI;
/// v32 R5: sidechain-capable ABI generation this build also accepts.
pub const ABI_VERSION_V2: u32 = SLOOPER_EFFECT_ABI_V2;
/// Tier-3 R: stereo-pair ABI generation this build also accepts.
pub const ABI_VERSION_V3: u32 = SLOOPER_EFFECT_ABI_V3;
/// Tier-6 R: transport-sync + param-metadata ABI generation.
pub const ABI_VERSION_V4: u32 = SLOOPER_EFFECT_ABI_V4;
/// Child-GUI ABI version this build speaks.
pub const GUI_ABI_VERSION: u32 = SLOOPER_EFFECT_GUI_ABI;

impl SyncInfoV1 {
    /// Frozen pre-transport snapshot (the RT seed before the first block;
    /// never pushed — it exists so `Proc` can own a plain value).
    pub fn idle() -> Self {
        Self {
            abi: SLOOPER_SYNC_ABI,
            playing: 0,
            sample_rate: 0.0,
            bpm: 0.0,
            beats_per_bar: 4.0,
            pos_samples: 0,
            pos_beats: 0.0,
        }
    }
    /// v420: the tempo-map push — `pos_beats` is the map's CONTINUOUS
    /// quarter position (`CompiledMap::samples_to_q`), `bpm` the playing
    /// section's tempo and `beats_per_bar` its bar length in quarters.
    pub fn block_at(
        pos_samples: i64,
        playing: bool,
        bpm: f64,
        beats_per_bar: f64,
        sample_rate: f64,
        pos_beats: f64,
    ) -> Self {
        let mut s = Self::block(pos_samples, playing, bpm, beats_per_bar, sample_rate);
        s.pos_beats = if pos_samples >= 0 { pos_beats.max(0.0) } else { 0.0 };
        s
    }
    /// One block push. `pos_samples` is the block/pass start on the
    /// timeline; beats derive from it exactly as documented in the ABI.
    pub fn block(
        pos_samples: i64,
        playing: bool,
        bpm: f64,
        beats_per_bar: f64,
        sample_rate: f64,
    ) -> Self {
        let pos_beats = if sample_rate > 0.0 && bpm > 0.0 && pos_samples >= 0 {
            pos_samples as f64 * bpm / (60.0 * sample_rate)
        } else {
            0.0
        };
        Self {
            abi: SLOOPER_SYNC_ABI,
            playing: playing as u32,
            sample_rate,
            bpm,
            beats_per_bar: beats_per_bar.max(1.0),
            pos_samples: pos_samples.max(0),
            pos_beats,
        }
    }
}

/// The generated shared-contract file every script includes.
pub const API_FILE: &str = "effect_api.rs";
/// The contract text. The repo copy under effects/ is the single source
/// (v149): embedded from there, so the compiled `mod api` above and the
/// seeded text can never drift.
pub const API_SRC: &str = include_str!("../effects/effect_api.rs");
/// The documented starter effect, offered by the "Add template" button.
pub const TEMPLATE_SRC: &str = include_str!("../effects/template.rs");
/// File name the template is written under.
pub const TEMPLATE_FILE: &str = "template.rs";
/// Bundled stock + example effects (parametric EQ with a response graph,
/// delay+reverb with an animated canvas, the v19 compressor and chorus).
/// Files already present are content-compared and updated in place (with a
/// `.bak`) on every release; files missing from an existing folder are added
/// — these names are ours by construction, so shipping a new stock effect
/// means every install gets it, not just fresh ones.
pub const EXAMPLES: &[(&str, &str)] = &[
    (
        "parametric_eq.rs",
        include_str!("../effects/parametric_eq.rs"),
    ),
    ("space_echo.rs", include_str!("../effects/space_echo.rs")),
    ("compressor.rs", include_str!("../effects/compressor.rs")),
    ("chorus.rs", include_str!("../effects/chorus.rs")),
    (
        "sidechain_comp.rs",
        include_str!("../effects/sidechain_comp.rs"),
    ),
    // Native suite tier 1 (docs/EFFECT-SUITE.md), added 2026-11-05.
    ("overdrive.rs", include_str!("../effects/overdrive.rs")),
    ("waveshaper.rs", include_str!("../effects/waveshaper.rs")),
    ("crush.rs", include_str!("../effects/crush.rs")),
    ("enhancer.rs", include_str!("../effects/enhancer.rs")),
    ("limiter.rs", include_str!("../effects/limiter.rs")),
    ("multiband.rs", include_str!("../effects/multiband.rs")),
    ("vfilter.rs", include_str!("../effects/vfilter.rs")),
    ("phaser.rs", include_str!("../effects/phaser.rs")),
    ("flanger.rs", include_str!("../effects/flanger.rs")),
    ("gater.rs", include_str!("../effects/gater.rs")),
    ("delay.rs", include_str!("../effects/delay.rs")),
    ("shifter.rs", include_str!("../effects/shifter.rs")),
    ("transient.rs", include_str!("../effects/transient.rs")),
    ("pitchshft.rs", include_str!("../effects/pitchshft.rs")),
    ("spread.rs", include_str!("../effects/spread.rs")),
    ("autopan.rs", include_str!("../effects/autopan.rs")),
    ("vocoder.rs", include_str!("../effects/vocoder.rs")),
    ("convolver.rs", include_str!("../effects/convolver.rs")),
];

/// Symbol every effect library must export (NUL-terminated: libloading 0.8
/// takes the raw name bytes).
const ENTRY: &[u8] = b"slooper_effect_info\0";
/// v32 R5: optional symbol exporting the sidechain-capable v2 vtable.
const ENTRY_V2: &[u8] = b"slooper_effect_info_v2\0";
/// Tier-3: optional symbol exporting the stereo-pair-capable v3 vtable.
const ENTRY_V3: &[u8] = b"slooper_effect_info_v3\0";
/// Tier-6: optional symbol exporting the sync/metadata-capable v4 vtable.
const ENTRY_V4: &[u8] = b"slooper_effect_info_v4\0";
/// Optional symbol exporting the custom child-GUI vtable. Absent = the
/// effect gets the auto slider window; the audio ABI does not care.
const GUI_ENTRY: &[u8] = b"slooper_effect_gui\0";
const VIZ_ENTRY: &[u8] = b"slooper_effect_viz\0";

// ---------------------------------------------------------------------------
// Directory handling
// ---------------------------------------------------------------------------

/// The folder effects live in when nothing was configured: next to the
/// installed package. Exes under a `bin/` directory use the FHS-style
/// sibling (`../share/slooper/effects` → `/usr/share/...` or
/// `~/.local/share/...`); dev builds get `effects/` beside the binary
/// (repo checkout). Falls back to `$XDG_DATA_HOME/slooper/effects` when
/// the first choice cannot be created.
pub fn default_effects_dir() -> PathBuf {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."));
    let under_bin = exe_dir.file_name() == Some(std::ffi::OsStr::new("bin"));
    let primary = if under_bin {
        exe_dir
            .parent()
            .map(|root| root.join("share").join("slooper").join("effects"))
            .unwrap_or_else(|| exe_dir.join("effects"))
    } else {
        exe_dir.join("effects")
    };
    if std::fs::create_dir_all(&primary).is_ok() {
        return primary;
    }
    default_effects_fallback_dir()
}

/// The `bin/`-sibling rule's fallback: `paths::data_dir()/effects`
/// (`$XDG_DATA_HOME/slooper/effects` or `~/.local/share/slooper/effects`
/// on Linux, `%LOCALAPPDATA%\slooper\effects` on Windows — WINDOWS-PORT
/// W2). Created best-effort, returned even when creation fails (a missing
/// folder reads as "no bundled effects yet", same as before).
pub fn default_effects_fallback_dir() -> PathBuf {
    let fallback = crate::paths::data_dir().join("effects");
    let _ = std::fs::create_dir_all(&fallback);
    fallback
}

/// Resolve the effects folder and make it usable: create it when missing,
/// refresh the generated `effect_api.rs` when it differs (silently skipping
/// read-only folders that already ship a matching copy). `SLOOPER_EFFECTS_DIR`
/// overrides everything (used by tests and for quick experimentation).
pub fn prepare_effects_dir(cfg_dir: Option<&str>) -> PathBuf {
    let env_dir = std::env::var("SLOOPER_EFFECTS_DIR")
        .ok()
        .filter(|p| !p.trim().is_empty());
    let dir = match env_dir.as_deref().or(cfg_dir.map(str::trim)) {
        Some(d) if !d.is_empty() => {
            let p = PathBuf::from(d);
            let _ = std::fs::create_dir_all(&p);
            p
        }
        _ => default_effects_dir(),
    };
    seed_api(&dir);
    // The user-preset folder lives beside the scripts and is (re)created at
    // every launch — plugins find it ready-made the first time they save.
    let _ = ensure_user_presets_dir(&dir);
    // v0.13: factory presets are part of that folder now — write the ones
    // the user does not have (existing files are never touched).
    seed_builtin_presets(&dir);
    dir
}

// ---------------------------------------------------------------------------
// User presets
// ---------------------------------------------------------------------------
//
// Users save the current settings of any effect as a named preset. Files
// live in `<effects>/user presets/` and are named
// `{plugin stem}-{preset name}.json` — the stem prefix is the ownership
// marker: a plugin lists and reads ONLY files starting with its own
// `{stem}-`, so one folder serves every effect. Content is flat JSON:
// `{"plugin": stem, "name": preset, "params": {"label": value, …}}`.
//
// Since v0.13 the BUILT-IN presets live in this same folder too: they are
// ordinary JSON files seeded once at first launch
// (`seed_builtin_presets`), so one list, one loader and one delete path
// cover factory and user presets alike. Writers' guide: `docs/USAGE.md`
// (section "Presets").

/// Folder name (fixed by convention) inside the effects location.
pub const USER_PRESET_DIR: &str = "user presets";

pub fn user_presets_dir(fx_dir: &Path) -> PathBuf {
    fx_dir.join(USER_PRESET_DIR)
}

/// Create the user-preset folder if missing and return its path.
pub fn ensure_user_presets_dir(fx_dir: &Path) -> std::io::Result<PathBuf> {
    let d = user_presets_dir(fx_dir);
    std::fs::create_dir_all(&d)?;
    Ok(d)
}

/// Filesystem-safe preset name for EFFECT/AUTOMATION presets: keep
/// letters/digits/space/dot/underscore (UTF-8 aware so accented names
/// survive), collapse runs of rejected chars to a single dash, trim.
/// Empty result becomes "preset". NO length cap.
///
/// v142 (t_b5eb2cf3): intentional twin of [`crate::presetbar::sanitize`]
/// (the v77 bar-surface slugger: ASCII-only, spaces→'-', cap 48, can
/// return empty). The fork is load-bearing, NOT drift: every effect and
/// automation preset file on existing disks — user presets AND the
/// seeded built-ins — embeds these lenient rules in its file name
/// ("Warm Room.json"), so re-routing through the bar sanitizer would
/// rename or orphan them; the five bar surfaces conversely already wrote
/// slug-form names. Both twins keep the same safety floor (single path
/// component, no traversal, no hidden dot-names) and the byte-level fork
/// table is pinned by `presetbar::tests::v142_sanitizers_fork_table` +
/// `v142_preset_names_disk_roundtrip`. Do not "unify" without a
/// migration story.
pub fn sanitize_preset_name(raw: &str) -> String {
    let mut out = String::new();
    let mut pending_dash = false;
    for ch in raw.trim().chars() {
        if ch.is_alphanumeric() || ch == ' ' || ch == '.' || ch == '_' {
            if pending_dash && !out.is_empty() {
                out.push('-');
            }
            pending_dash = false;
            out.push(ch);
        } else {
            pending_dash = true;
        }
    }
    while out.ends_with(' ') || out.ends_with('-') || out.ends_with('.') {
        out.pop();
    }
    // No hidden files, no confusion with relative paths: a preset name never
    // starts with a dot or a separator.
    while out.starts_with(' ') || out.starts_with('-') || out.starts_with('.') {
        out.remove(0);
    }
    if out.is_empty() {
        out.push_str("preset");
    }
    out
}

/// The preset file for (stem, name) — exact round-trip of `list_user_presets`.
pub fn user_preset_path(fx_dir: &Path, stem: &str, name: &str) -> PathBuf {
    user_presets_dir(fx_dir).join(format!("{stem}-{}.json", sanitize_preset_name(name)))
}

/// Preset names owned by `stem`, sorted. Only `{stem}-{name}.json` files.
pub fn list_user_presets(fx_dir: &Path, stem: &str) -> Vec<String> {
    let mut out = Vec::new();
    let prefix = format!("{stem}-");
    if let Ok(rd) = std::fs::read_dir(user_presets_dir(fx_dir)) {
        for e in rd.flatten() {
            let Some(n) = e.file_name().to_str().map(str::to_string) else {
                continue;
            };
            if let Some(rest) = n.strip_prefix(&prefix) {
                if let Some(name) = rest.strip_suffix(".json") {
                    if !name.is_empty() {
                        out.push(name.to_string());
                    }
                }
            }
        }
    }
    out.sort();
    out
}

/// Built-in ("factory") presets shipped with the program — SINCE v0.13
/// THESE ARE SEEDED INTO THE USER PRESET FOLDER as ordinary preset files
/// (`seed_builtin_presets`), so they appear in the same list as the user's
/// own presets and load/save/delete exactly like them. This table is the
/// seed source only; treat the seeded JSON files as the live copies.
///
/// Shape: `(preset name, [(param label, value)])` — labels must match the
/// effect script's `EffectParamV1` labels. Unknown labels are skipped by
/// the loader, so an effect re-compiled with renamed params can never be
/// bricked by a stale preset. Values are clamped to each param's declared
/// range on load. The full format + rules for writing your own:
/// `docs/USAGE.md` (section "Presets").
///
/// Seeding rule (same ownership discipline as effect scripts): a preset
/// file is written ONLY if absent — user edits always survive, a deleted
/// factory preset stays deleted, and a hand-written file that merely
/// shares a name is never touched.
pub fn builtin_presets(stem: &str) -> Vec<(&'static str, Vec<(&'static str, f32)>)> {
    // EQ band order: type 0 off, 1 low shelf, 2 high shelf, 3 peak,
    // 4 low pass, 5 high pass, 6 notch, 7 band pass.
    // v550: the band labels are a static table. This function used to
    // leak a fresh String per label per CALL, and the MCP
    // `plugin.preset.list` tool calls it on every request (measured: 6000
    // calls leaked 20.5 MB).
    const EQ_LABELS: [[&str; 4]; 6] = [
        ["B1 type", "B1 freq", "B1 gain", "B1 Q"],
        ["B2 type", "B2 freq", "B2 gain", "B2 Q"],
        ["B3 type", "B3 freq", "B3 gain", "B3 Q"],
        ["B4 type", "B4 freq", "B4 gain", "B4 Q"],
        ["B5 type", "B5 freq", "B5 gain", "B5 Q"],
        ["B6 type", "B6 freq", "B6 gain", "B6 Q"],
    ];
    fn eq(b: &[[f32; 4]], mix: f32, out: f32) -> Vec<(&'static str, f32)> {
        let mut v = Vec::with_capacity(26);
        for (band, labels) in b.iter().zip(EQ_LABELS) {
            for (label, val) in labels.into_iter().zip(*band) {
                v.push((label, val));
            }
        }
        v.push(("mix", mix));
        v.push(("out", out));
        v
    }
    // space_echo params in PARAMS order; labels are the script's:
    // time, feedback, tone, wobble, rate, decay, damp, mix, out, echo, verb,
    // width (tier 5 appended width — indices are sticky per script stem).
    fn se(v: [f32; 12]) -> Vec<(&'static str, f32)> {
        const L: [&str; 12] = [
            "time", "feedback", "tone", "wobble", "rate", "decay", "damp", "mix", "out", "echo",
            "verb", "width",
        ];
        L.into_iter().zip(v).collect()
    }
    match stem {
        // ---------------------------------------------------------------- EQ
        // Every preset sets ALL 26 params (6 bands x {type,freq,gain,Q} +
        // mix + out), so loading one is deterministic from any starting
        // point. Band types: 0 off, 1 low shelf, 2 high shelf, 3 peak,
        // 4 low pass, 5 high pass, 6 notch, 7 band pass.
        "parametric_eq" => vec![
            (
                // Old-radio bandwidth: high-pass at 300 Hz and a low-pass
                // at 3.5 kHz fence in everything, two presence peaks
                // (1.5/2.5 kHz) add the "talking-in-a-can" honk.
                "Radio filter",
                eq(
                    &[
                        [5.0, 300.0, 0.0, 0.7],
                        [3.0, 1500.0, 5.0, 1.1],
                        [3.0, 2500.0, 4.0, 1.1],
                        [4.0, 3500.0, 0.0, 0.71],
                        [0.0, 6000.0, 0.0, 1.1],
                        [0.0, 11000.0, 0.0, 0.71],
                    ],
                    1.0,
                    1.0,
                ),
            ),
            (
                // Venue curve for playback: warm shelf under 100 Hz, a
                // cut at 250 Hz to remove box, lift on the detail bands
                // (4k presence, 8k air) and a gentle high shelf.
                "Concert hall",
                eq(
                    &[
                        [1.0, 90.0, 3.0, 0.71],
                        [3.0, 250.0, -2.0, 0.9],
                        [3.0, 1000.0, 0.0, 1.0],
                        [3.0, 4000.0, 2.0, 1.0],
                        [3.0, 8000.0, 1.5, 1.2],
                        [2.0, 12000.0, 2.0, 0.71],
                    ],
                    1.0,
                    1.0,
                ),
            ),
            (
                // Voice chain: high-pass the rumble, -3 dB mud cut at
                // 200 Hz, two presence lifts (2.5/5 kHz) for intelligence,
                // slight de-esser at 8 kHz, low-pass at 90 Hz.
                "Podcast voice",
                eq(
                    &[
                        [5.0, 90.0, 0.0, 0.7],
                        [3.0, 200.0, -3.0, 1.2],
                        [3.0, 2500.0, 3.0, 1.3],
                        [3.0, 5000.0, 2.0, 1.4],
                        [3.0, 8000.0, -1.0, 1.2],
                        [0.0, 11000.0, 0.0, 0.71],
                    ],
                    1.0,
                    1.0,
                ),
            ),
            (
                // +6 dB low shelf at 120 Hz with a small upper-bass bump;
                // the mids stay honest, a light 10 kHz shelf keeps it from
                // going muddy.
                "Bass boost",
                eq(
                    &[
                        [1.0, 120.0, 6.0, 0.71],
                        [3.0, 250.0, 2.0, 1.0],
                        [0.0, 800.0, 0.0, 1.1],
                        [0.0, 2500.0, 0.0, 1.1],
                        [0.0, 6000.0, 0.0, 1.1],
                        [2.0, 10000.0, 1.0, 0.71],
                    ],
                    1.0,
                    1.0,
                ),
            ),
            (
                // Cracked cassette: low-passed at 150 Hz and high-passed
                // at 4 kHz (the shell), a +4 dB midrange honk at 1 kHz.
                "Lo-fi tape",
                eq(
                    &[
                        [5.0, 150.0, 0.0, 0.7],
                        [0.0, 250.0, 0.0, 1.1],
                        [3.0, 1000.0, 4.0, 1.0],
                        [4.0, 4000.0, 0.0, 0.71],
                        [0.0, 6000.0, 0.0, 1.1],
                        [0.0, 11000.0, 0.0, 0.71],
                    ],
                    1.0,
                    1.0,
                ),
            ),
            (
                // Air band only: +1.5 dB at 4 kHz, +4 dB at 9 kHz, +3 dB
                // shelf from 12 kHz; everything below untouched.
                "Treble sparkle",
                eq(
                    &[
                        [0.0, 80.0, 0.0, 0.71],
                        [0.0, 250.0, 0.0, 1.1],
                        [0.0, 800.0, 0.0, 1.1],
                        [3.0, 4000.0, 1.5, 1.0],
                        [3.0, 9000.0, 4.0, 1.0],
                        [2.0, 12000.0, 3.0, 0.71],
                    ],
                    1.0,
                    1.0,
                ),
            ),
        ],
        // ---------------------------------------------------- echo + reverb
        // Room presets run echo LOW and verb FULL so the FDN tail (not the
        // slap) carries the space; time/feedback shape the early slap,
        // decay/damp set tail length/colour, mix is the wet level.
        // (The effect's own canvas also draws these five as a preset row —
        // the script copy lives in effects/space_echo.rs `PRESETS`.)
        "space_echo" => vec![
            // The classic dub-style echo: 380 ms slap, moderate feedback,
            // no wobble; verb barely open. This was the pre-tier-5 default
            // tuning; today's descriptor defaults open verb (1.0) and width
            // (1.0) wider than this preset (0.5 / 0.6), so loading it is NOT
            // a reset-to-defaults.
            (
                "Echo",
                se([
                    0.38, 0.62, 3600.0, 0.0, 0.6, 0.84, 2800.0, 0.4, 1.0, 1.0, 0.5, 0.6,
                ]),
            ),
            // Tiny bright room: 70 ms first reflection, tight decay —
            // more "close walls" than an effect.
            (
                "Practice Hall",
                se([
                    0.07, 0.3, 8000.0, 0.05, 0.5, 0.82, 9000.0, 0.5, 0.95, 0.3, 1.0, 1.0,
                ]),
            ),
            // Medium hall, a touch of slap before the tail.
            (
                "Auditorium",
                se([
                    0.14, 0.38, 5200.0, 0.1, 0.35, 0.84, 4500.0, 0.55, 0.95, 0.25, 1.0, 1.0,
                ]),
            ),
            // The warm classic: 200 ms slap, longish damped tail.
            (
                "Opera House",
                se([
                    0.2, 0.42, 3800.0, 0.15, 0.25, 0.86, 2800.0, 0.6, 0.95, 0.22, 1.0, 1.0,
                ]),
            ),
            // Vast and dark: slow slap, 0.95 feedback, heavy air damping —
            // the tail outlives everything.
            (
                "Cathedral",
                se([
                    0.32, 0.5, 2200.0, 0.25, 0.14, 0.94, 1200.0, 0.7, 0.9, 0.18, 1.0, 1.0,
                ]),
            ),
        ],
        // v349: the compressor's drop-in for the deprecated Sidechain
        // Compressor script — key-only detector (ext sc 100%), that
        // script's defaults (-24 dB key threshold, 4:1, 5/180 ms) and its
        // 0.8 duck amount, unity makeup, full wet. KNEE 0: the two scripts
        // use different soft-knee laws (Compressor = W3C slope*(over-k/2),
        // the old script = over*slope), so a hard knee is the one setting
        // where the fold is numerically exact. Every param is set so
        // loading is deterministic from any start.
        "compressor" => vec![(
            "Sidechain duck",
            vec![
                ("threshold", -24.0),
                ("ratio", 4.0),
                ("attack ms", 5.0),
                ("release ms", 180.0),
                ("knee dB", 0.0),
                ("makeup", 1.0),
                ("mix", 1.0),
                ("ext sc", 1.0),
                ("duck", 0.8),
            ],
        )],
        _ => Vec::new(),
    }
}

/// Every stem that ships factory presets.
pub const BUILTIN_PRESET_STEMS: [&str; 3] = ["parametric_eq", "space_echo", "compressor"];

/// Marker file (inside the user-preset folder) recording that the factory
/// presets have already been seeded once. Its presence means "this folder
/// belongs to the user now": deletions stay deleted and edits stay edited
/// across launches and upgrades. Delete it (or the folder) to restore the
/// starter set — that is the documented recovery, see `docs/USAGE.md`
/// (section "Presets").
pub const FACTORY_SEED_MARKER: &str = ".factory-seeded";

/// Merge the factory presets into the USER preset folder (v0.13 — presets
/// are not a separate system any more, they are ordinary preset files).
///
/// The whole set is seeded ONCE, into a folder without the marker; from
/// then on the folder is user territory: files are never rewritten, a
/// deleted factory preset stays deleted, and foreign files are untouched.
/// Returns how many files were created (0 whenever the marker is present).
pub fn seed_builtin_presets(fx_dir: &Path) -> usize {
    let dir = match ensure_user_presets_dir(fx_dir) {
        Ok(d) => d,
        Err(_) => return 0,
    };
    let marker = dir.join(FACTORY_SEED_MARKER);
    if marker.exists() {
        return 0;
    }
    let mut written = 0usize;
    for stem in BUILTIN_PRESET_STEMS {
        for (name, pairs) in builtin_presets(stem) {
            let path = user_preset_path(fx_dir, stem, name);
            if path.exists() {
                continue; // a hand-made file under that name is the user's
            }
            let params: Vec<(String, f32)> =
                pairs.into_iter().map(|(l, v)| (l.to_string(), v)).collect();
            if let Ok(json) = preset_to_json(stem, name, &params) {
                if std::fs::write(dir.join(path.file_name().unwrap()), json).is_ok() {
                    written += 1;
                }
            }
        }
    }
    let _ = std::fs::write(
        &marker,
        "factory presets seeded once (slooper v0.13+). This file marks the\n\
         preset folder as user-owned: nothing rewrites or re-adds files any\n\
         more. Delete it (or the folder) and restart to restore the starter\n\
         set. Format of the preset files: see docs/USAGE.md (Presets).\n",
    );
    written
}

/// Delete a preset. Missing file counts as success (idempotent).
pub fn delete_user_preset(fx_dir: &Path, stem: &str, name: &str) -> Result<(), String> {
    let p = user_preset_path(fx_dir, stem, name);
    match std::fs::remove_file(&p) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("could not delete preset: {e}")),
    }
}

/// Minimal flat JSON writer for a preset. Labels come from effect metadata;
/// still escape the mandatory characters, and reject non-finite values —
/// JSON has no NaN and a poisoned file would load garbage later.
pub fn preset_to_json(stem: &str, name: &str, params: &[(String, f32)]) -> Result<String, String> {
    let mut s = format!(
        "{{\n  \"plugin\": \"{}\",\n  \"name\": \"{}\",\n  \"params\": {{\n",
        json_escape(stem),
        json_escape(name)
    );
    for (i, (label, v)) in params.iter().enumerate() {
        if !v.is_finite() {
            return Err(format!("parameter '{label}' is not a number"));
        }
        s.push_str(&format!(
            "    \"{}\": {}{}",
            json_escape(label),
            f64::from(*v),
            if i + 1 < params.len() { "," } else { "" }
        ));
        s.push('\n');
    }
    s.push_str("  }\n}\n");
    Ok(s)
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// v128: the ONE preset-pairs applier — positional order first, then label
/// matches (clamped to the declared range). Used by the fxgui editor's
/// user-preset load AND the MCP `plugin.preset.load` (via the ui.rs seam),
/// so the two entry points cannot drift (v59 doctrine: shared behavior =
/// shared function). Returns the (param, clamped value) pairs applied, in
/// application order (positionals then label hits — a param may be written
/// twice, the label value wins, exactly like the pre-v128 fxgui loop).
pub fn apply_preset_pairs(inst: &Instance, desc: &EffectDesc, pairs: &[(String, f64)]) -> Vec<(usize, f32)> {
    let mut applied = Vec::new();
    // Index order first…
    for (i, (_, v)) in pairs.iter().enumerate() {
        if let Some(p) = desc.params.get(i) {
            let v = (*v as f32).clamp(p.min.min(p.max), p.max.max(p.min));
            inst.set_param(i, v);
            applied.push((i, v));
        }
    }
    // …then label matches win over positional guesses.
    for (label, v) in pairs {
        if let Some((k, p)) = desc.params.iter().enumerate().find(|(_, p)| &p.label == label) {
            let v = (*v as f32).clamp(p.min.min(p.max), p.max.max(p.min));
            inst.set_param(k, v);
            applied.push((k, v));
        }
    }
    applied
}

/// Pull every `"label": number` pair out of a preset file. Deliberately
/// lenient (string values like "plugin"/"name" simply don't parse as
/// numbers and are skipped): a hand-tweaked preset should still load its
/// numbers. Garbage that yields no pairs at all is still an error.
pub fn preset_from_json(text: &str) -> Result<Vec<(String, f64)>, String> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < b.len() {
        if b[i] != b'"' {
            i += 1;
            continue;
        }
        // Read one string literal starting at i (this position is a key
        // candidate; string VALUES fall through the colon test below).
        let mut j = i + 1;
        let mut key = String::new();
        let mut closed = false;
        while j < b.len() {
            if b[j] == b'\\' && j + 1 < b.len() {
                key.push(text[j + 1..].chars().next().unwrap_or(' '));
                j += 2;
            } else if b[j] == b'"' {
                closed = true;
                break;
            } else {
                let ch = text[j..].chars().next().unwrap();
                key.push(ch);
                j += ch.len_utf8();
            }
        }
        if !closed {
            break;
        }
        i = j + 1;
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= b.len() || b[i] != b':' {
            continue;
        }
        i += 1;
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        let start = i;
        while i < b.len() && matches!(b[i], b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9') {
            i += 1;
        }
        if let Ok(v) = text[start..i].parse::<f64>() {
            out.push((key, v));
        }
    }
    if out.is_empty() {
        return Err("no numeric parameters found in preset file".into());
    }
    Ok(out)
}

/// Stock effect names that were REPLACED under new names in an earlier
/// release (v0.22.0 de-brand: echo3→delay, panmatic→autopan,
/// goodizer→enhancer). They are no longer part of `EXAMPLES`, but old
/// copies survive in upgraded installs: the effect scanner loads any
/// `*.rs`, so the retired names reappear in the +Effect menu beside their
/// replacements — branded duplicates in a de-branded product, and a hit
/// for the release data-dir grep gate (release-build.md §1.6). `seed_api`
/// purges OUR copies of these names (and their `.build` artifacts).
const RETIRED_EXAMPLES: &[&str] = &["echo3", "panmatic", "goodizer"];

/// v349: stock effects that are DEPRECATED, not retired. They stay in
/// `EXAMPLES` (seeded + compiled + loadable, so every saved chain and
/// project that stores the stem keeps working — removal would break
/// them), but the new-effect pickers no longer OFFER them: the stock
/// Compressor covers the role (`ext sc` + `duck`). Contrast
/// `RETIRED_EXAMPLES`, which are purged from the data dir outright.
pub const DEPRECATED_EXAMPLES: &[&str] = &["sidechain_comp"];

/// True when script content is one of OUR copies: every bundled script
/// (and every copy the seeder ever wrote) opens with the `slooper ==`
/// header banner; an unstamped file with a stock name is a user edit
/// (v0.12 seeding rule) and stays untouched.
fn seeded_copy_marker(cur: &str) -> bool {
    match cur.lines().next() {
        Some(first) => first.starts_with("// =") && first.contains("slooper =="),
        None => false,
    }
}

/// Write `effect_api.rs` next to the scripts when absent or stale.
fn seed_api(dir: &Path) {
    let p = dir.join(API_FILE);
    match std::fs::read_to_string(&p) {
        Ok(cur) if cur == API_SRC => {}
        _ => {
            let _ = std::fs::write(&p, API_SRC);
        }
    }
    // The template is written once for a brand-new folder.
    let fresh = !has_scripts(dir);
    let t = dir.join(TEMPLATE_FILE);
    if fresh && !t.exists() {
        let _ = std::fs::write(&t, TEMPLATE_SRC);
    }
    // Bundled examples are CONTENT-COMPARED on every app release, not just
    // seeded once: the previous write-only-if-absent rule meant plugin fixes
    // shipped in later releases never reached an existing install — users ran
    // the day-one scripts forever ("EQ still has all bugs" while the repo
    // copy was fixed). A file about to change is copied to `<name>.rs.bak`
    // (single generation) first, so nothing is lost; a user customization
    // that must survive updates belongs under its own file name. Files that
    // are missing are ADDED even to an existing folder: these names are the
    // stock set, owned by the app by construction, so a new stock effect
    // reaches every install the same way bundled synths always did.
    for (name, src) in EXAMPLES {
        let p = dir.join(name);
        match std::fs::read_to_string(&p) {
            Ok(cur) if cur == *src => {}
            Ok(cur) => {
                let _ = std::fs::write(p.with_extension("rs.bak"), cur.as_bytes());
                let _ = std::fs::write(&p, src);
            }
            Err(_) => {
                let _ = std::fs::write(&p, src);
            }
        }
    }
    // v88: retire renamed stock effects. These names are app-owned (the
    // loop above used to write them), so OUR copies are deleted outright —
    // keeping them (or a .bak of them) would ship branded duplicates of
    // delay/autopan/enhancer to every upgraded install and keep failing
    // the release data-dir sweep (release-build.md §1.6: a retired-name
    // hit in the data dir is a ship blocker). An old `<name>.rs.bak` was
    // written BY US from old stock content, so it goes too, as do the
    // `.build/<name>-*` compiled artifacts.
    for retired in RETIRED_EXAMPLES {
        let p = dir.join(format!("{retired}.rs"));
        let ours = std::fs::read_to_string(&p)
            .map(|cur| seeded_copy_marker(&cur))
            .unwrap_or(false);
        if !ours {
            continue; // absent, or a user file wearing the name — never touch
        }
        let _ = std::fs::remove_file(&p);
        let _ = std::fs::remove_file(p.with_extension("rs.bak"));
        if let Ok(rd) = std::fs::read_dir(dir.join(".build")) {
            for e in rd.flatten() {
                if is_artifact_of(&e.file_name().to_string_lossy(), retired) {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
    }
}

/// Any effect script in the folder (ignoring the API file and drafts)?
fn has_scripts(dir: &Path) -> bool {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return false;
    };
    for e in rd.flatten() {
        let path = e.path();
        if path.extension().and_then(|x| x.to_str()) != Some("rs") {
            continue;
        }
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        if stem != API_FILE.strip_suffix(".rs").unwrap_or(API_FILE)
            && !stem.starts_with('.')
            && !stem.starts_with('_')
        {
            return true;
        }
    }
    false
}

/// True when `rustc` can be launched (effects cannot compile without it).
///
/// v114: the answer used to latch on the FIRST probe for the whole session
/// (`OnceLock`), so installing or repairing Rust while slooper ran left
/// every scripted effect/synth stuck on the W3 hint until an app restart
/// (and a removed toolchain kept claiming availability forever). Now the
/// cache is self-healing: a NEGATIVE answer is re-probed at most once per
/// second (a miss is an instant exec failure, so the banner path costs
/// ~nothing; an install is picked up within a second, no restart), and a
/// POSITIVE answer is held until a compile attempt actually fails —
/// [`rustc_probe_stale()`] then forces the fresh probe, so a toolchain
/// that vanished mid-session is caught at the first failed compile.
pub fn rustc_available() -> bool {
    rustc_probe_cached(false)
}

/// Forget the cached [`rustc_available()`] answer, re-probe NOW, and
/// return the fresh verdict. The compile paths (fx + synth) call this on
/// every rustc failure leg: a spawn error or a non-zero exit contradicts
/// any cached "available", and the W3 banner should reflect the truth on
/// the very next frame.
pub fn rustc_probe_stale() -> bool {
    rustc_probe_cached(true)
}

fn rustc_probe_cached(force: bool) -> bool {
    static CACHE: std::sync::Mutex<Option<(std::time::Instant, bool)>> =
        std::sync::Mutex::new(None);
    let mut cache = CACHE.lock().unwrap_or_else(|p| p.into_inner());
    if !force {
        if let Some((at, ok)) = *cache {
            if ok || at.elapsed() < std::time::Duration::from_secs(1) {
                return ok;
            }
        }
    }
    let ok = Command::new("rustc")
        .arg("--version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    *cache = Some((std::time::Instant::now(), ok));
    ok
}

/// What to tell the user when `rustc` cannot be launched (W3). Linux
/// keeps the classic rustup advice; on Windows plain rustup is NOT
/// enough — the default `x86_64-pc-windows-msvc` toolchain needs the
/// Microsoft C linker/headers, so the hint names MSVC Build Tools.
pub fn rustc_install_hint() -> &'static str {
    if cfg!(windows) {
        "install Rust via rustup AND the MSVC Build Tools (Visual Studio \
         Build Tools > \"Desktop development with C++\"; rustc needs the MSVC \
         linker to build cdylibs)"
    } else {
        "install Rust (rustup)"
    }
}

// ---------------------------------------------------------------------------
// Descriptors & instances
// ---------------------------------------------------------------------------

/// Safe copy of one slider description.
#[derive(Clone, Debug, PartialEq)]
pub struct ParamDesc {
    pub label: String,
    pub min: f32,
    pub max: f32,
    pub default: f32,
    /// Tier-6 ABI v4: `SLOOPER_UNIT_*` display unit (0 for v1..v3 scripts
    /// and for v4 params with no declared unit).
    pub unit: u32,
    /// Tier-6: > 0 → the auto window snaps to `min + k*step` (ignored
    /// when `labels` is non-empty, which implies its own grid).
    pub step: f32,
    /// Tier-6: enum labels for equally spaced values min..max (empty =
    /// plain slider). The auto window shows the current label instead of
    /// a number.
    pub labels: Vec<String>,
}

impl ParamDesc {
    /// v500: automation / value-bind domain -> declared native units.
    /// Curves, value-binds and the Set-value dialog speak NORMALIZED
    /// 0..=1 for every `fx:<row>:<param>` target (what
    /// `automation::target_range` publishes); a script's param is stored in
    /// its declared units (Hz / dB / ms), so this maps `n` linearly onto
    /// `min..=max` (clamped; a degenerate range collapses to `min`).
    pub fn denorm(&self, n: f32) -> f32 {
        if !n.is_finite() || self.max.partial_cmp(&self.min) != Some(std::cmp::Ordering::Greater) {
            return self.min;
        }
        self.min + (self.max - self.min) * n.clamp(0.0, 1.0)
    }

    /// v500: inverse of [`ParamDesc::denorm`] - a native value to the
    /// normalized 0..=1 position a curve / value menu carries.
    pub fn norm(&self, v: f32) -> f32 {
        if !v.is_finite() || self.max.partial_cmp(&self.min) != Some(std::cmp::Ordering::Greater) {
            return 0.0;
        }
        ((v - self.min) / (self.max - self.min)).clamp(0.0, 1.0)
    }
}

/// Safe copy of the effect description shown in the GUI.
#[derive(Clone, Debug)]
pub struct EffectDesc {
    pub name: String,
    pub author: Option<String>,
    pub description: Option<String>,
    pub params: Vec<ParamDesc>,
    /// v32 R5: loaded through the ABI-v2 entry — the host feeds it the
    /// track's sidechain bus (mixer shows an "(SC)" tag on these).
    pub sidechain: bool,
    /// Tier-3: loaded through the ABI-v3 entry — the host feeds it the
    /// chain's stereo pair and carries its output pair to the track pan
    /// (mixer shows an "(ST)" tag on these).
    pub stereo: bool,
}

/// The live callbacks, copied out of the library (plain fn pointers —
/// Send + Sync by construction).
#[derive(Clone, Copy)]
struct EffectFns {
    /// Whether the script owns its key behavior, distinct from the exact-v2
    /// UI flag in `EffectDesc` (e.g. delay and vocoder read the stereo key).
    has_native_key: bool,
    create: extern "C" fn(sample_rate: f64) -> *mut core::ffi::c_void,
    destroy: extern "C" fn(state: *mut core::ffi::c_void),
    process: extern "C" fn(state: *mut core::ffi::c_void, input: f32, params: *const f32) -> f32,
    /// ABI v2 sidechain entry (None for v1 scripts — they never see `sc`).
    process_sc: Option<
        extern "C" fn(
            state: *mut core::ffi::c_void,
            input: f32,
            params: *const f32,
            sc: f32,
        ) -> f32,
    >,
    /// Tier-3 ABI v3 stereo-pair entry (None for v1/v2 scripts — they are
    /// fed the mid sample through `process_sc`/`process` instead).
    process_st: Option<
        extern "C" fn(
            state: *mut core::ffi::c_void,
            l: f32,
            r: f32,
            params: *const f32,
            sc: f32,
            out_r: *mut f32,
        ) -> f32,
    >,
    /// Tier-6 ABI v4 block-rate transport push (None for v1..v3 scripts).
    set_sync: Option<extern "C" fn(state: *mut core::ffi::c_void, sync: *const SyncInfoV1)>,
    /// Tier-6 display metadata table (NULL for v1..v3 scripts). Borrows
    /// the script's read-only image, which the leaked LibHandle keeps
    /// mapped for the process lifetime.
    param_meta: *const ParamMetaV1,
}

/// Safe typed view of one param's display metadata (tier 6). Produced by
/// [`Instance::param_meta`]; `labels` borrows the script's read-only image.
#[derive(Debug, Clone, PartialEq)]
pub struct ParamMetaView<'a> {
    /// `SLOOPER_UNIT_*` (0 = none / plain float).
    pub unit: u32,
    /// Non-zero: slider snaps to multiples of `step` (in raw units).
    pub step: f32,
    /// Non-empty: the param is an enumerated choice list.
    pub labels: Vec<&'a str>,
}

/// Owning wrapper for a loaded library (raw handle inside ⇒ manual impls;
/// only ever touched while building instances or dropping them).
struct LibHandle {
    _image: std::mem::ManuallyDrop<libloading::Library>,
    desc: Arc<EffectDesc>,
    gui: Option<GuiExport>,
}
// Intentional leak: dropping libloading::Library calls dlclose, and closing
// a plugin that embeds its own Rust std runtime frees that runtime's TLS
// entries and lazy pool bookkeeping while the process's own teardown
// destructors are still running — dangling references land as
// `corrupted size vs. prev_size` heap aborts at shutdown (reproduced in the
// headless EQ test). So every loaded artifact stays mapped until exit:
// re-scanning an UNCHANGED folder re-opens the same paths and adds nothing
// (pin `v461_rescan_unchanged_adds_no_mappings`), but each recompile of an
// EDITED script adds a new stamped artifact (measured 2026-12-14: +4
// mappings, ~324 KB per edit of one script) that lives for the session.
unsafe impl Send for LibHandle {}
unsafe impl Sync for LibHandle {}

/// The amount's shared wire/control range. Treat invalid values as off.
pub(crate) fn normalize_sc_duck_amount(amount: f32) -> f32 {
    if !amount.is_finite() || amount <= 0.0 { 0.0 } else { amount.min(1.0) }
}

/// Host-owned setting for keyless scripts (not a script parameter).
/// The amount is shared with the UI, but only the audio owner advances
/// the envelope, under the same safety contract as the script's state.
struct KeyDuck {
    amount: AtomicU32,
    env: std::cell::UnsafeCell<f32>,
    attack: f32,
    release: f32,
}

impl KeyDuck {
    fn new(sample_rate: f64) -> Self {
        let coeff = |seconds: f64| -(-1.0 / (sample_rate.max(1.0) * seconds)).exp_m1() as f32;
        Self {
            amount: AtomicU32::new(0),
            env: std::cell::UnsafeCell::new(0.0),
            attack: coeff(0.005),
            release: coeff(0.140),
        }
    }

    /// SAFETY: only the thread that owns the effect's DSP calls this.
    #[inline]
    unsafe fn mix(&self, dry: (f32, f32), wet: (f32, f32), key: f32) -> (f32, f32) {
        let amount = f32::from_bits(self.amount.load(Ordering::Relaxed));
        // SAFETY: same single-owner DSP contract as `call_sample_st`.
        let env = &mut *self.env.get();
        if amount == 0.0 {
            if *env != 0.0 {
                *env = 0.0;
            }
            return wet; // No arithmetic on the default output.
        }
        let target = if key.is_finite() { key.abs().min(1.0) } else { 0.0 };
        if target == 0.0 && *env < 1e-8 {
            *env = 0.0; // Stop processing the inaudible tail before denormals.
            return wet;
        }
        let k = if target > *env { self.attack } else { self.release };
        *env += (target - *env) * k;
        let mix = *env * amount;
        let lerp = |d, w| w * (1.0 - mix) + d * mix;
        (lerp(dry.0, wet.0), lerp(dry.1, wet.1))
    }
}

/// One live effect instance: created per (loop, chain slot), destroyed when
/// the last Arc drops. Slider values are atomics so the GUI can ride them
/// while the audio thread reads generation-stamped snapshots of them.
pub struct Instance {
    fns: EffectFns,
    key_duck: Option<KeyDuck>,
    state: *mut core::ffi::c_void,
    sample_rate: f64,
    n_params: usize,
    params: Box<[AtomicU32; MAX_PARAMS]>,
    param_gen: AtomicU64,
    _lib: Arc<LibHandle>,
}
// `state` is only dereferenced by the audio thread (or the render thread on
// a private instance); params are atomics; the library Arc keeps the code
// mapped for as long as any thread can call into it.
unsafe impl Send for Instance {}
unsafe impl Sync for Instance {}

/// v74: THE shared param-value formatter of the bridge kit — stock
/// scripts (via `Instance::fmt_param`) and hosted plugin rows (via
/// `fxgui::param_row`) read out through this one function, so a dB read
/// is a dB read everywhere. `unit` is a `SLOOPER_UNIT_*` code.
pub fn fmt_param_value(v: f32, unit: u32) -> String {
    match unit {
        SLOOPER_UNIT_HZ => {
            if v >= 1000.0 {
                format!("{:.2} kHz", v / 1000.0)
            } else {
                format!("{:.1} Hz", v)
            }
        }
        SLOOPER_UNIT_DB => format!("{:.1} dB", v),
        SLOOPER_UNIT_MS => format!("{:.1} ms", v),
        SLOOPER_UNIT_PERCENT => format!("{:.1} %", v),
        SLOOPER_UNIT_SEMITONES => format!("{:.1} st", v),
        SLOOPER_UNIT_TIMES => format!("{:.2}x", v),
        SLOOPER_UNIT_SECONDS => format!("{:.2} s", v),
        SLOOPER_UNIT_SAMPLES => format!("{:.0} smp", v),
        SLOOPER_UNIT_BEATS => format!("{:.2} beats", v),
        _ => format!("{:.3}", v),
    }
}

impl Instance {
    /// Create via the effect's `create`. `values` seeds the sliders
    /// (missing entries fall back to the defaults in `desc`).
    fn new(
        fns: EffectFns,
        lib: Arc<LibHandle>,
        desc: &EffectDesc,
        sample_rate: f64,
        values: &[f32],
    ) -> Option<Arc<Self>> {
        let state = (fns.create)(sample_rate);
        if state.is_null() {
            return None;
        }
        let params = core::array::from_fn(|k| {
            let d = desc.params.get(k);
            let v = values
                .get(k)
                .copied()
                .or(d.map(|p| p.default))
                .unwrap_or(0.0);
            // Clamp to the DECLARED range, never at 0: bipolar params
            // (EQ band gain -24..+24 dB) must survive loading a saved
            // negative value — the same trap `set_param` already fixed.
            let v = match d {
                Some(p) => v.clamp(p.min, p.max),
                None => v,
            };
            AtomicU32::new(v.to_bits())
        });
        Some(Arc::new(Self {
            fns,
            key_duck: (!fns.has_native_key).then(|| KeyDuck::new(sample_rate)),
            state,
            sample_rate,
            n_params: desc.params.len().min(MAX_PARAMS),
            params: Box::new(params),
            // Start at 1 so an RT snapshot that last saw 0 always picks the
            // seeded values up on its first block.
            param_gen: AtomicU64::new(1),
            _lib: lib,
        }))
    }

    pub fn sample_rate(&self) -> f64 {
        self.sample_rate
    }

    /// Set the host wet-to-dry sidechain amount without replacing the
    /// instance or touching its script parameter generation.
    pub fn set_sc_duck_amount(&self, amount: f32) -> bool {
        let Some(duck) = &self.key_duck else { return false };
        duck.amount.store(normalize_sc_duck_amount(amount).to_bits(), Ordering::Relaxed);
        true
    }

    pub(crate) fn sc_duck_amount(&self) -> Option<f32> {
        self.key_duck.as_ref().map(|duck| f32::from_bits(duck.amount.load(Ordering::Relaxed)))
    }

    pub(crate) fn editor_desc(&self) -> &EffectDesc {
        &self._lib.desc
    }

    /// Use the image that created this instance, not the registry's latest
    /// image for the same stem. After a rescan an instance can still be live.
    pub(crate) fn editor_gui(&self) -> Option<EffectGuiRef> {
        EffectGuiRef::from_image(&self._lib)
    }

    /// Raw pointer to the effect's per-instance state (what `create`
    /// returned). Only ever handed to a live child GUI's `draw` while the
    /// editor holds an `Arc<Instance>` clone — the instance (and its
    /// library) cannot be destroyed underneath the GUI.
    pub fn state_ptr(&self) -> *mut core::ffi::c_void {
        self.state
    }

    pub fn n_params(&self) -> usize {
        self.n_params
    }

    pub fn param(&self, k: usize) -> f32 {
        self.params
            .get(k)
            .map(|p| f32::from_bits(p.load(Ordering::Relaxed)))
            .unwrap_or(0.0)
    }

    /// Ride one slider (GUI thread; audio picks it up next block). Takes the
    /// param's NATIVE declared unit (Hz / dB / ms) - the automation and
    /// value-bind routes speak normalized 0..=1 and must go through
    /// `ParamDesc::denorm` first (v500; the RT route and the GUI apply seam
    /// both do).
    /// Values keep their sign — many params are bipolar (EQ band gain runs
    /// -24..+24 dB) — only non-finite writes are ignored. Range clamping is
    /// the caller's job: fxgui, `apply_preset_pairs` and the MCP
    /// `validate_value` clamp/validate to the declared bounds; the value-
    /// bind and automation routes (`apply_target_value`, `route_plugin_param`)
    /// write their value as-is.
    pub fn set_param(&self, k: usize, v: f32) {
        if let Some(p) = self.params.get(k) {
            if !v.is_finite() {
                return;
            }
            p.store(v.to_bits(), Ordering::Relaxed);
            self.param_gen.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// v500: write one param from the NORMALIZED 0..=1 automation domain
    /// (curve nodes, value-binds): maps onto the declared native range of
    /// `desc.params[k]` first. THE one seam the RT route and any
    /// automation-domain writer share; returns the native value written
    /// (None = param not declared in `desc`, nothing written).
    pub fn set_param_norm(&self, desc: &EffectDesc, k: usize, n: f32) -> Option<f32> {
        let v = desc.params.get(k)?.denorm(n);
        self.set_param(k, v);
        Some(v)
    }

    pub fn param_gen(&self) -> u64 {
        self.param_gen.load(Ordering::Relaxed)
    }

    /// Copy the slider values into `out` (used by the audio thread on
    /// generation change and by the render path).
    pub fn read_params(&self, out: &mut [f32; MAX_PARAMS]) {
        for (o, p) in out.iter_mut().zip(self.params.iter()) {
            *o = f32::from_bits(p.load(Ordering::Relaxed));
        }
    }

    /// Process one sample. ONLY from the audio thread (or with a private
    /// instance during offline render); `params` must hold current values.
    ///
    /// # Safety
    /// The caller must be the single thread that owns this instance's state
    /// (the RT thread for live chains, the render thread for private
    /// clones) and `params` must point at `MAX_PARAMS` live slider values.
    #[inline]
    pub unsafe fn call_sample(&self, input: f32, params: &[f32; MAX_PARAMS]) -> f32 {
        (self.fns.process)(self.state, input, params.as_ptr())
    }

    /// v32 R5: `call_sample` with this track's sidechain sample. v1
    /// scripts (no v2 entry) keep receiving `process` exactly as before.
    ///
    /// # Safety
    /// FFI into a loaded scripted-effect library: `self.state`/`self.fns`
    /// must come from a successfully opened effect whose owner lock is
    /// held by the caller, and `params` is the caller's frozen param set.
    #[cfg(test)] // v550: test-only (the live + offline paths ride call_sample_st)
    #[inline]
    pub unsafe fn call_sample_sc(&self, input: f32, params: &[f32; MAX_PARAMS], sc: f32) -> f32 {
        match self.fns.process_sc {
            Some(f) => f(self.state, input, params.as_ptr(), sc),
            None => (self.fns.process)(self.state, input, params.as_ptr()),
        }
    }

    /// Tier-3: true when this script exports the v3 stereo entry (the
    /// audio path may feed it a real L/R pair; every other slot is fed
    /// the mid sample and replaces both sides with its output).
    #[cfg(test)] // v550: test-only (prod reads `EffectDesc::stereo`)
    #[inline]
    pub fn is_stereo(&self) -> bool {
        self.fns.process_st.is_some()
    }

    /// Tier-6: push the block-start transport snapshot. Call ONCE per
    /// audio block per instance, BEFORE any process call of that block,
    /// from the thread that owns the instance (RT for live chains, the
    /// render thread for private offline copies). No-op for v1..v3
    /// scripts. The sync pointer is read synchronously — a stack value
    /// at the call site is fine.
    #[inline]
    pub fn push_sync(&self, sync: &SyncInfoV1) {
        if let Some(f) = self.fns.set_sync {
            f(self.state, sync as *const SyncInfoV1);
        }
    }

    /// Display meta for param `k` (tier 6): unit enum, log flag, snap
    /// step, and enum labels. An empty view (unit 0, no labels) means
    /// the script declared no meta — plain linear rendering. Label
    /// strings borrow script-owned statics and live exactly as long as
    /// this instance.
    pub fn param_meta(&self, k: usize) -> ParamMetaView<'_> {
        let mut v = ParamMetaView {
            unit: 0,
            step: 0.0,
            labels: Vec::new(),
        };
        if self.fns.param_meta.is_null() || k >= self.n_params {
            return v;
        }
        let m = unsafe { &*self.fns.param_meta.add(k) };
        v.unit = m.unit;
        v.step = m.step;
        if !m.labels.is_null() && m.n_labels > 0 {
            v.labels = (0..m.n_labels as usize)
                .map(|i| unsafe {
                    let p = *m.labels.add(i);
                    if p.is_null() {
                        ""
                    } else {
                        // SAFETY: label literals live in the script's
                        // read-only image for the instance's whole life.
                        std::ffi::CStr::from_ptr(p).to_str().unwrap_or("")
                    }
                })
                .collect();
        }
        v
    }

    /// Display string for param `k` honouring meta: enums -> the chosen
    /// label; declared units -> engineering value; plain -> 3 decimals.
    /// Declared dB ranges are read as absolute dB (scripts map to gain
    /// internally), Hz/ms ranges as physical values.
    #[cfg(test)] // v550: test-only; production formats through `fmt_param_value`
    pub fn fmt_param(&self, k: usize, norm: f32, lo: f32, hi: f32) -> String {
        let m = self.param_meta(k);
        if !m.labels.is_empty() {
            let t = ((norm - lo) / (hi - lo).max(1e-9)).clamp(0.0, 1.0);
            let i = (t * m.labels.len() as f32) as usize;
            return m.labels[i.min(m.labels.len() - 1)].to_string();
        }
        let v = lo + norm * (hi - lo);
        fmt_param_value(v, m.unit)
    }

    /// `call_sample_sc` for the stereo chain bus. v3 scripts receive the
    /// real pair; v1/v2 scripts are fed the mid exactly once (mono slot
    /// semantics) and their output stands for both sides.
    ///
    /// # Safety
    /// As `call_sample_sc`, plus: this thread owns the instance state.
    #[inline]
    pub unsafe fn call_sample_st(
        &self,
        l: f32,
        r: f32,
        params: &[f32; MAX_PARAMS],
        sc: f32,
    ) -> (f32, f32) {
        let wet = match self.fns.process_st {
            Some(f) => {
                let mut or = 0.0f32;
                let ol = f(self.state, l, r, params.as_ptr(), sc, &mut or);
                (ol, or)
            }
            None => {
                let y = match self.fns.process_sc {
                    Some(f) => f(self.state, (l + r) * 0.5, params.as_ptr(), sc),
                    None => (self.fns.process)(self.state, (l + r) * 0.5, params.as_ptr()),
                };
                (y, y)
            }
        };
        if let Some(duck) = &self.key_duck {
            duck.mix((l, r), wet, sc)
        } else {
            wet
        }
    }

    /// A brand-new instance of the same effect at the same rate, seeded with
    /// this instance's current slider values. For offline renders, which
    /// must never share mutable state with the live audio thread.
    pub fn spawn_fresh(&self, desc: &EffectDesc) -> Option<Arc<Self>> {
        let fresh = Self::new(
            self.fns,
            self._lib.clone(),
            desc,
            self.sample_rate,
            &self.snapshot_params(),
        )?;
        if let (Some(src), Some(dst)) = (&self.key_duck, &fresh.key_duck) {
            dst.amount.store(src.amount.load(Ordering::Relaxed), Ordering::Relaxed);
        }
        Some(fresh)
    }

    /// Process one sample with this instance's own current slider values.
    /// Call only from a single thread that owns the instance (offline
    /// renders); the live audio path uses the generation-stamped snapshot.
    #[cfg(test)] // v550: offline-DSP pin driver only (was allow(dead_code))
    fn process_private(&self, input: f32) -> f32 {
        let mut p = [0.0f32; MAX_PARAMS];
        self.read_params(&mut p);
        unsafe { self.call_sample(input, &p) }
    }

    /// `process_private` on the (typically mid, mid) pair for v3 scripts,
    /// whose REAL processing lives in `process_st` (the v1 `process` of a
    /// v3 script is only a fallback). No production caller: the offline
    /// chain pass uses `process_private_st_sc_frozen`; only the MCP plugin
    /// pins drive this one.
    #[cfg(test)] // v550: test-only (MCP plugin pins)
    pub fn process_private_st(&self, l: f32, r: f32) -> (f32, f32) {
        let mut p = [0.0f32; MAX_PARAMS];
        self.read_params(&mut p);
        unsafe { self.call_sample_st(l, r, &p, 0.0) }
    }

    /// v48: `process_private_st` with this render pass's sidechain sample.
    /// Offline chain passes that carry a routed send use this so v2+ scripts
    /// duck in the export exactly like on the live bus; `sc = 0.0` is the
    /// documented "no send routed" rule (identical to `process_private_st`).
    #[cfg(test)] // v550: test-only (the v239 bit-parity oracle)
    pub fn process_private_st_sc(&self, l: f32, r: f32, sc: f32) -> (f32, f32) {
        let mut p = [0.0f32; MAX_PARAMS];
        self.read_params(&mut p);
        unsafe { self.call_sample_st(l, r, &p, sc) }
    }

    /// v239 OPT-R2 (sweep finding #5): this pass's slider row, read ONCE
    /// for a whole offline render. A fresh private copy has a single owner
    /// and no slider rides mid-pass, so the render loop freezes the row
    /// once per slot and feeds every sample the same values — the retired
    /// per-sample read cost 32 relaxed atomic loads per sample on top of
    /// the effect itself.
    pub fn frozen_params(&self) -> [f32; MAX_PARAMS] {
        let mut p = [0.0f32; MAX_PARAMS];
        self.read_params(&mut p);
        p
    }

    /// `process_private_st_sc` driven by the pass's frozen row (see
    /// [`Self::frozen_params`]) — the offline chain hot loop. The
    /// per-call-read helper `process_private_st_sc` has no production
    /// caller left; it survives as the bit-parity oracle of
    /// `audio::tests::v239_frozen_params_snapshot_law`.
    ///
    /// # Safety
    /// Same contract as [`Self::call_sample_st`]: this thread owns the
    /// instance state and `params` holds this pass's frozen slider values.
    #[inline]
    pub unsafe fn process_private_st_sc_frozen(
        &self,
        l: f32,
        r: f32,
        sc: f32,
        params: &[f32; MAX_PARAMS],
    ) -> (f32, f32) {
        self.call_sample_st(l, r, params, sc)
    }

    /// v230 OPT-R2 fleet sweep: a RAW per-frame pass for the golden pins
    /// (bypasses the host bypass-gate — the pins exercise the DSP path
    /// itself with caller-supplied params). `sc` is the sidechain sample
    /// (meaningful only to SC-shape scripts, per the ABI rules). Shape
    /// dispatch (v1 mid / v2 sc / v3 stereo) is `call_sample_st`'s.
    ///
    /// # Safety
    /// Same contract as [`Self::call_sample_st`]: a live instance whose
    /// owner lock is held, caller-frozen params.
    #[cfg(test)] // v550: raw-stereo pin driver only (was allow(dead_code))
    #[inline]
    unsafe fn process_raw(&self, input: (f32, f32), sc: f32, params: &[f32; MAX_PARAMS]) -> (f32, f32) {
        self.call_sample_st(input.0, input.1, params, sc)
    }

    fn snapshot_params(&self) -> Vec<f32> {
        (0..MAX_PARAMS).map(|k| self.param(k)).collect()
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        (self.fns.destroy)(self.state);
    }
}

// ---------------------------------------------------------------------------
// Custom child GUI handles
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct GuiExport {
    v: &'static EffectGuiV1,
    visualizer: bool,
}

/// A validated child-GUI vtable from a loaded effect, plus the library ref
/// that keeps its code mapped. Cheap to clone; the editor window owns one.
#[derive(Clone)]
pub struct EffectGuiRef {
    export: GuiExport,
    _lib: Arc<LibHandle>,
}
// Same reasoning as LibHandle: the Arc keeps the dlopen'd library mapped
// while any clone exists, and the vtable static is read-only.
unsafe impl Send for EffectGuiRef {}
unsafe impl Sync for EffectGuiRef {}

impl EffectGuiRef {
    fn from_image(lib: &Arc<LibHandle>) -> Option<Self> {
        Some(Self { export: lib.gui?, _lib: lib.clone() })
    }

    pub(crate) fn is_visualizer(&self) -> bool {
        self.export.visualizer
    }

    /// Preferred canvas size (0/NaN hints fall back to a sane default).
    pub fn size_hint(&self) -> (f32, f32) {
        let w = self.export.v.want_width;
        let h = self.export.v.want_height;
        let w = if w.is_finite() && w >= 120.0 {
            w
        } else {
            480.0
        };
        let h = if h.is_finite() && h >= 90.0 { h } else { 320.0 };
        (w, h)
    }

    /// Open a per-window GUI state. Null = effect declined (auto window).
    pub fn create(&self, sample_rate: f64) -> *mut core::ffi::c_void {
        (self.export.v.create)(sample_rate)
    }

    /// Draw one frame. `state` is the audio instance state (valid while
    /// the editor's instance Arc lives); `api`/`frame` are per-call data.
    ///
    /// # Safety
    /// `gs` must come from `create` on this same handle (not yet destroyed)
    /// and `state` must belong to a live [`Instance`]; `frame`/`api` must
    /// stay valid for the duration of the call.
    pub unsafe fn draw(
        &self,
        gs: *mut core::ffi::c_void,
        state: *mut core::ffi::c_void,
        frame: &GuiFrameV1,
        api: &GuiApiV1,
    ) {
        (self.export.v.draw)(gs, state, frame, api)
    }

    /// Close the window's GUI state. The instance must still be alive.
    pub fn destroy(&self, gs: *mut core::ffi::c_void) {
        (self.export.v.destroy)(gs)
    }
}

// ---------------------------------------------------------------------------
// Registry
// ---------------------------------------------------------------------------

/// One script found in the effects folder. Exactly one of `fns`/`error` is
/// meaningful: valid effects carry descriptors + callbacks; everything else
/// is listed in the GUI with its rejection reason.
pub struct EffectEntry {
    /// File stem (display id + persistence key).
    pub stem: String,
    pub desc: Option<Arc<EffectDesc>>,
    fns: Option<EffectFns>,
    pub error: Option<String>,
    /// Keep the library mapped while instances may exist.
    _lib: Option<Arc<LibHandle>>,
}

/// The effects folder plus everything loaded from it. Lives on the GUI
/// thread only; the engine receives clones of its `Arc<Instance>`s, never
/// the registry (it carries no Send/Sync impl, and everything compiles
/// without one — checked 2026-12-14 with `cargo check --all-targets`).
pub struct Registry {
    dir: PathBuf,
    items: Vec<EffectEntry>,
    #[cfg(test)]
    build: BuildFn,
}

/// Compiles one script (first path) into one artifact (second path).
type BuildFn = fn(&Path, &Path) -> Result<(), String>;

#[cfg(test)]
mod shared_builds;

/// v1450: only paths and build results cross the startup thread boundary.
#[derive(Default)]
pub(crate) struct Prepared {
    planned: Vec<(String, PathBuf, Result<PathBuf, String>)>,
    done: std::collections::HashMap<usize, Result<(), String>>,
}

impl Registry {
    pub fn open(dir: PathBuf) -> Self {
        Registry {
            dir,
            items: Vec::new(),
            #[cfg(test)]
            build: shared_builds::build,
        }
    }

    /// For tests ABOUT compiling: run rustc for every script instead of
    /// reusing a build another test already made (see `shared_builds`).
    #[cfg(test)]
    pub(crate) fn real_builds(mut self) -> Self {
        self.build = compile_effect;
        self
    }

    fn build_fn(&self) -> BuildFn {
        #[cfg(test)]
        {
            self.build
        }
        #[cfg(not(test))]
        {
            compile_effect
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// All scripts, valid and invalid, in folder order (alphabetical stem).
    pub fn items(&self) -> &[EffectEntry] {
        &self.items
    }

    /// Valid effects in alphabetical stem order.
    pub fn stems(&self) -> Vec<String> {
        self.items
            .iter()
            .filter(|e| e.fns.is_some())
            .map(|e| e.stem.clone())
            .collect()
    }

    /// v349: the stems the new-effect pickers OFFER — [`Self::stems`]
    /// minus [`DEPRECATED_EXAMPLES`]. Deprecated scripts still load
    /// (`desc`/`create_instance`/saved chains are unaffected).
    pub fn pickable_stems(&self) -> Vec<String> {
        self.stems()
            .into_iter()
            .filter(|s| !DEPRECATED_EXAMPLES.contains(&s.as_str()))
            .collect()
    }

    /// Loadable entry by stem.
    fn find(&self, stem: &str) -> Option<&EffectEntry> {
        self.items
            .iter()
            .find(|e| e.stem == stem && e.fns.is_some())
    }

    pub fn desc(&self, stem: &str) -> Option<&EffectDesc> {
        self.find(stem).and_then(|e| e.desc.as_deref())
    }

    /// True for a loaded script that owns its key path. Unlike the older
    /// exact-v2 UI flag, this includes stereo key readers.
    pub fn has_native_key(&self, stem: &str) -> bool {
        self.find(stem).and_then(|e| e.fns).is_some_and(|f| f.has_native_key)
    }

    pub fn has_template(&self) -> bool {
        self.dir.join(TEMPLATE_FILE).is_file()
    }

    /// Write the starter template into the folder (never overwriting).
    /// Returns the file stem created.
    pub fn add_template(&mut self) -> Result<String, String> {
        if self.has_template() {
            return Err("template.rs already exists in the effects folder".into());
        }
        std::fs::write(self.dir.join(TEMPLATE_FILE), TEMPLATE_SRC)
            .map_err(|e| format!("could not write template: {e}"))?;
        self.rescan();
        Ok(TEMPLATE_FILE.trim_end_matches(".rs").to_string())
    }

    /// Re-point the registry at another folder (effects window "Apply").
    pub fn set_dir(&mut self, dir: PathBuf) {
        self.dir = dir;
        self.items.clear();
    }

    /// Compile stale scripts, (re)load and validate everything. Compile
    /// errors are per-file: a broken script never hides the healthy ones.
    /// Runs on the GUI thread; the rustc phase of a COLD folder runs on the
    /// bounded `scriptbuild` pool (v248, OPT-R2 #7) while loading stays
    /// sequential here. A warm folder pays no rustc at all (stamp reuse).
    pub fn rescan(&mut self) {
        self.install(self.prepare());
    }

    /// Only file I/O and the existing bounded rustc pool. At startup the
    /// worker uses an empty registry, never the live GUI registry.
    pub(crate) fn prepare(&self) -> Prepared {
        seed_api(&self.dir);
        let mut files: Vec<(String, PathBuf)> = Vec::new();
        if let Ok(rd) = std::fs::read_dir(&self.dir) {
            for ent in rd.flatten() {
                let path = ent.path();
                if !path.is_file() || path.extension().and_then(|e| e.to_str()) != Some("rs") {
                    continue;
                }
                let stem = match path.file_stem() {
                    Some(s) => s.to_string_lossy().into_owned(),
                    None => continue,
                };
                // Skip the generated contract and dot/underscore scratch files.
                if stem
                    == Path::new(API_FILE)
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or(API_FILE)
                    || stem.starts_with('_')
                    || stem.starts_with('.')
                {
                    continue;
                }
                files.push((stem, path));
            }
        }
        files.sort_by(|a, b| a.0.cmp(&b.0));
        if files.is_empty() {
            return Prepared::default();
        }
        // v248: rustc availability is ONE cached probe per rescan instead
        // of a per-file re-decision — same message, same entry order.
        if !rustc_available() {
            let e = format!(
                "rustc not found — {} to compile effects",
                rustc_install_hint()
            );
            return Prepared {
                planned: files.into_iter().map(|(stem, path)| (stem, path, Err(e.clone()))).collect(),
                ..Default::default()
            };
        }
        // Plan every artifact, then compile the MISSING ones on the bounded
        // pool. Stamped artifacts make the jobs independent; each artifact's
        // `.tmp` sidecar is guarded per-artifact inside compile_effect, so
        // no global serialization is needed. Only install() loads libraries.
        let mut planned: Vec<(String, PathBuf, Result<PathBuf, String>)> = Vec::new();
        for (stem, path) in files {
            let so = self.stamped_artifact(&stem, &path);
            planned.push((stem, path, so));
        }
        let mut jobs: Vec<usize> = Vec::new();
        for (i, (_, _, so)) in planned.iter().enumerate() {
            if let Ok(so) = so {
                if !so.is_file() {
                    jobs.push(i);
                }
            }
        }
        let build = self.build_fn();
        let built = crate::scriptbuild::run_bounded(&jobs, |&i| {
            // Jobs are only queued for artifacts that hashed successfully.
            let (_, src, so) = &planned[i];
            match so {
                Ok(so) => build(src, so),
                Err(e) => Err(e.clone()),
            }
        });
        Prepared { planned, done: jobs.into_iter().zip(built).collect() }
    }

    /// Only the GUI thread maps and validates the compiled libraries.
    pub(crate) fn install(&mut self, scan: Prepared) {
        self.items.clear();
        let Prepared { planned, mut done } = scan;
        for (i, (stem, src, so)) in planned.into_iter().enumerate() {
            let item = match so {
                Err(e) => rejected_effect(stem, e),
                Ok(so) => match done.remove(&i) {
                    Some(r) => match r {
                        Ok(()) => {
                            self.prune_stale(&stem, &so);
                            self.load_effect(&stem, &so)
                        }
                        Err(e) => rejected_effect(stem, e),
                    },
                    // Artifact was current at plan time — reuse it, or (it
                    // vanished mid-scan) compile it solo on this thread.
                    None if so.is_file() => self.load_effect(&stem, &so),
                    None => match self.build_fn()(&src, &so) {
                        Ok(()) => {
                            self.prune_stale(&stem, &so);
                            self.load_effect(&stem, &so)
                        }
                        Err(e) => rejected_effect(stem, e),
                    },
                },
            };
            self.items.push(item);
        }
    }

    /// Map/validate an already-built artifact into a registry entry.
    fn load_effect(&self, stem: &str, so: &Path) -> EffectEntry {
        let reject = |error| rejected_effect(stem.to_string(), error);
        let image = match unsafe { libloading::Library::new(so) } {
            Ok(l) => std::mem::ManuallyDrop::new(l),
            Err(e) => return reject(format!("could not load {}: {e}", so.display())),
        };
        match unsafe { validate(&image) } {
            Ok((desc, mut fns, gui)) => {
                // These bundled stereo effects export compatibility hooks
                // but ignore the key in their DSP. The registry seeds these
                // files by stem; a renamed/custom script uses the
                // conservative ABI-based default from validate().
                if matches!(stem, "autopan" | "chorus" | "enhancer" | "flanger" | "gater"
                    | "overdrive" | "phaser" | "pitchshft" | "shifter" | "space_echo" | "spread")
                {
                    fns.has_native_key = false;
                }
                let desc = Arc::new(desc);
                EffectEntry {
                    stem: stem.to_string(),
                    desc: Some(desc.clone()),
                    fns: Some(fns),
                    error: None,
                    _lib: Some(Arc::new(LibHandle { _image: image, desc, gui })),
                }
            }
            Err(e) => reject(e),
        }
    }

    /// `.build/<stem>-<stamp>.<dylib>` (`so` on Linux, `dll` on Windows);
    /// the stamp folds source mtime+size so an edited script builds to a
    /// fresh path (fresh dlopen, no in-place overwrites of mapped files).
    fn stamped_artifact(&self, stem: &str, src: &Path) -> Result<PathBuf, String> {
        let meta = std::fs::metadata(src).map_err(|e| format!("stat failed: {e}"))?;
        let mut h = DefaultHasher::new();
        stem.hash(&mut h);
        meta.len().hash(&mut h);
        meta.modified()
            .map(|t| format!("{t:?}"))
            .unwrap_or_default()
            .hash(&mut h);
        let stamp = h.finish();
        Ok(self
            .dir
            .join(".build")
            .join(format!("{stem}-{stamp:016x}.{}", crate::paths::dylib_ext())))
    }

    /// Delete older artifacts of the same stem (best-effort; deleting a
    /// still-mapped file is safe on Linux; on Windows the remove simply
    /// fails while the dll is still loaded and the stale file lingers
    /// until it unmaps — nothing looks it up by name). Matching is EXACT
    /// (`{stem}-{16 hex}.{ext}[.sidecar]`): a bare `{stem}-` prefix also
    /// matched the artifacts of a sibling stem `{stem}-b`, deleting its
    /// fresh build before it loaded (pin
    /// `v461_prune_stale_spares_hyphen_sibling_stem`).
    fn prune_stale(&self, stem: &str, keep: &Path) {
        let Some(dir) = keep.parent() else { return };
        if let Ok(rd) = std::fs::read_dir(dir) {
            for ent in rd.flatten() {
                let p = ent.path();
                let name = p
                    .file_name()
                    .unwrap_or_else(|| OsStr::new(""))
                    .to_string_lossy()
                    .into_owned();
                if is_artifact_of(&name, stem) && p != keep {
                    let _ = std::fs::remove_file(p);
                }
            }
        }
    }

    /// Create a live instance of a valid effect (null-create ⇒ None).
    pub fn create_instance(
        &self,
        stem: &str,
        sample_rate: f64,
        values: &[f32],
    ) -> Option<Arc<Instance>> {
        let e = self.find(stem)?;
        let fns = e.fns?;
        let desc = e.desc.as_deref()?;
        let lib = e._lib.as_ref()?.clone();
        Instance::new(fns, lib, desc, sample_rate, values)
    }

    /// Test probe for the legacy full-custom export (not an inline viz).
    #[cfg(test)]
    pub fn gui(&self, stem: &str) -> Option<EffectGuiRef> {
        EffectGuiRef::from_image(self.find(stem)?._lib.as_ref()?).filter(|g| !g.is_visualizer())
    }
}

/// rustc invocation shared by the loader and its tests. v248 (OPT-R2 #7):
/// builders of the SAME artifact are serialized by a per-artifact lock on
/// the `.tmp` staging sidecar (there was NO guard before — the "output
/// paths are unique" claim only holds across DIFFERENT stamps; two threads
/// racing the same stamp share one sidecar). Distinct artifacts compile
/// concurrently on the rescan pool.
fn compile_effect(src: &Path, out: &Path) -> Result<(), String> {
    let mu = crate::scriptbuild::compile_mutex_for(out);
    let _serial = mu.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(parent) = out.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("could not create build dir: {e}"))?;
    }
    let crate_name = sanitize_crate_name(
        out.file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("slooper_effect"),
    );
    let tmp = crate::paths::build_sidecar(out, "tmp");
    let output = Command::new("rustc")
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
            rustc_probe_stale();
            format!("could not run rustc: {e} — {}", rustc_install_hint())
        })?;
    if !output.status.success() {
        // v114: the toolchain ran but may itself be broken/gone — refresh
        // availability so a vanished rustc stops being claimed.
        rustc_probe_stale();
        let err = String::from_utf8_lossy(&output.stderr);
        let err = trim_head(err.trim(), 1800);
        std::fs::write(crate::paths::build_sidecar(out, "failed"), &err).ok();
        return Err(format!("compile failed:\n{err}"));
    }
    // W14 (WINDOWS-PORT, synth.rs twin): a concurrent instance may have
    // built the same artifact; on Windows renaming onto a dll it has mapped
    // fails. If the artifact exists now, it is exactly what we wanted.
    if let Err(e) = std::fs::rename(&tmp, out) {
        if !out.is_file() {
            return Err(format!("could not store {}: {e}", out.display()));
        }
        let _ = std::fs::remove_file(&tmp);
    }
    Ok(())
}

/// A script that failed to hash/build/load: entry shape shared by every
/// rejection leg of [`Registry::rescan`].
fn rejected_effect(stem: String, error: String) -> EffectEntry {
    EffectEntry {
        stem,
        desc: None,
        fns: None,
        error: Some(error),
        _lib: None,
    }
}

/// True when `name` is a stamped build artifact (or its `.tmp`/`.failed`
/// sidecar) of EXACTLY this stem: `{stem}-{16 hex}.{dylib ext}[.tag]`.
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

/// rustc crate names are `[a-z0-9_]`, cannot be empty or a keyword prefix
/// issue for our purposes — fold anything else to `_` and prefix so a stem
/// like `test` or `2s` still builds.
fn sanitize_crate_name(stem: &str) -> String {
    let mut s = String::from("fx_");
    for c in stem.chars() {
        s.push(if c.is_ascii_alphanumeric() || c == '_' {
            c.to_ascii_lowercase()
        } else {
            '_'
        });
    }
    s
}

/// Read + validate the exported description and optional editor vtable.
unsafe fn validate(
    lib: &libloading::Library,
) -> Result<(EffectDesc, EffectFns, Option<GuiExport>), String> {
    // v32 R5: v2 side symbol first (sidechain-capable scripts). A script
    // exporting both symbols lands here; v1-only scripts are unchanged.
    // The v2 struct's prefix is bit-identical to v1 (validated in the ABI
    // file), so the common path below reads it as a plain v1 description.
    // Tier-3: v3 side symbol takes priority over v2 — same prefix rule.
    let mut process_sc = None;
    let mut process_st = None;
    // Tier-6: v4-only captures (defaults = "not a v4 script").
    let mut set_sync = None;
    let mut stereo_decl: Option<bool> = None;
    let mut param_meta: *const ParamMetaV1 = std::ptr::null();
    let d: &EffectInfoV1 = match lib.get(ENTRY_V4) {
        Ok(s) => {
            let s: libloading::Symbol<extern "C" fn() -> *const EffectInfoV4> = s;
            let p = s();
            if p.is_null() {
                return Err("slooper_effect_info_v4 returned null".into());
            }
            let v4 = &*p;
            if v4.abi != ABI_VERSION_V4 {
                return Err(format!(
                    "effect ABI v4 version {} (this slooper speaks v4 = {ABI_VERSION_V4})",
                    v4.abi
                ));
            }
            process_sc = v4.process_sc;
            process_st = v4.process_st;
            set_sync = v4.set_sync;
            stereo_decl = Some(v4.stereo != 0);
            param_meta = v4.param_meta;
            std::mem::transmute::<*const EffectInfoV4, *const EffectInfoV1>(v4)
                .as_ref()
                .unwrap()
        }
        Err(_) => match lib.get(ENTRY_V3) {
            Ok(s) => {
                let s: libloading::Symbol<extern "C" fn() -> *const EffectInfoV3> = s;
                let p = s();
                if p.is_null() {
                    return Err("slooper_effect_info_v3 returned null".into());
                }
                let v3 = &*p;
                if v3.abi != ABI_VERSION_V3 {
                    return Err(format!(
                        "effect ABI v3 version {} (this slooper speaks v3 = {ABI_VERSION_V3})",
                        v3.abi
                    ));
                }
                process_sc = Some(v3.process_sc);
                process_st = Some(v3.process_st);
                std::mem::transmute::<*const EffectInfoV3, *const EffectInfoV1>(v3)
                    .as_ref()
                    .unwrap()
            }
            Err(_) => match lib.get(ENTRY_V2) {
                Ok(s) => {
                    let s: libloading::Symbol<extern "C" fn() -> *const EffectInfoV2> = s;
                    let p = s();
                    if p.is_null() {
                        return Err("slooper_effect_info_v2 returned null".into());
                    }
                    let v2 = &*p;
                    if v2.abi != ABI_VERSION_V2 {
                        return Err(format!(
                            "effect ABI v2 version {} (this slooper speaks v2 = {ABI_VERSION_V2})",
                            v2.abi
                        ));
                    }
                    process_sc = Some(v2.process_sc);
                    std::mem::transmute::<*const EffectInfoV2, *const EffectInfoV1>(v2)
                        .as_ref()
                        .unwrap()
                }
                Err(_) => {
                    let sym: libloading::Symbol<extern "C" fn() -> *const EffectInfoV1> =
                        lib.get(ENTRY).map_err(|_| {
                            "missing entry point slooper_effect_info — see template.rs".to_string()
                        })?;
                    let info = sym();
                    if info.is_null() {
                        return Err("slooper_effect_info returned null".into());
                    }
                    let d = &*info;
                    if d.abi != ABI_VERSION {
                        return Err(format!(
                            "effect ABI version {} (this slooper speaks {ABI_VERSION})",
                            d.abi
                        ));
                    }
                    d
                }
            },
        },
    };
    let name = read_cstr(d.name).ok_or("effect has no name — DESC.name must be text")?;
    let author = d.author.cast_non_null().and_then(read_cstr);
    let description = d.description.cast_non_null().and_then(read_cstr);
    if d.n_params as usize > MAX_PARAMS {
        return Err(format!(
            "effect declares {} params (max {MAX_PARAMS})",
            d.n_params
        ));
    }
    if d.n_params > 0 && d.params.is_null() {
        return Err("n_params > 0 but the params array is null".into());
    }
    let mut params = Vec::with_capacity(d.n_params as usize);
    for k in 0..d.n_params as usize {
        let p = &*d.params.add(k);
        let label = read_cstr(p.label).ok_or_else(|| format!("param {k} has no label"))?;
        let (min, max) = if p.min <= p.max {
            (p.min, p.max)
        } else {
            (p.max, p.min)
        };
        params.push(ParamDesc {
            label,
            min,
            max,
            default: p.default.clamp(min, max),
            unit: 0,
            step: 0.0,
            labels: Vec::new(),
        });
    }
    // Tier-6 ABI v4: per-param display metadata. Only v4 scripts get here
    // with a non-null table; every entry rides the already-validated
    // (label/min/max/default) param at the same index.
    if !param_meta.is_null() {
        if d.n_params == 0 {
            return Err("param_meta table without any params".into());
        }
        if d.n_params as usize > params.len() {
            return Err("param_meta table longer than the param list".into());
        }
        for (k, pd) in params.iter_mut().enumerate().take(d.n_params as usize) {
            let m = unsafe { &*param_meta.add(k) };
            pd.unit = m.unit;
            if m.step.is_finite() && m.step > 0.0 {
                pd.step = m.step;
            }
            if m.n_labels > 0 {
                if m.n_labels > 32 {
                    return Err(format!(
                        "param {k} declares {} enum labels (max 32)",
                        m.n_labels
                    ));
                }
                if m.labels.is_null() {
                    return Err(format!("param {k}: n_labels > 0 but labels is null"));
                }
                if m.n_labels > 1
                    && pd.max.partial_cmp(&pd.min) != Some(core::cmp::Ordering::Greater)
                {
                    return Err(format!("enum param {k} needs max > min"));
                }
                let mut ls = Vec::with_capacity(m.n_labels as usize);
                for i in 0..m.n_labels as usize {
                    let lp = unsafe { *m.labels.add(i) };
                    let s = read_cstr(lp)
                        .ok_or_else(|| format!("param {k} label {i} is null or not UTF-8"))?;
                    ls.push(s);
                }
                pd.labels = ls;
            }
        }
    }
    // Full custom takes precedence. A malformed selected export rejects
    // the script instead of silently hiding the author's error.
    let mut gui = None;
    for (symbol, name, visualizer) in [
        (GUI_ENTRY, "slooper_effect_gui", false),
        (VIZ_ENTRY, "slooper_effect_viz", true),
    ] {
        let Ok(entry) = lib.get::<extern "C" fn() -> *const EffectGuiV1>(symbol) else {
            continue;
        };
        let v = entry();
        if v.is_null() {
            return Err(format!("{name} returned null"));
        }
        // Read only the version prefix before accessing the V1 table.
        let abi = v.cast::<u32>().read();
        if abi != GUI_ABI_VERSION {
            return Err(format!(
                "{name}: child GUI ABI version {abi} (this slooper speaks {GUI_ABI_VERSION})"
            ));
        }
        gui = Some(GuiExport { v: &*v, visualizer });
        break;
    }
    Ok((
        EffectDesc {
            name,
            author,
            description,
            params,
            // A v3 script MUST export the v2 prefix, so `process_sc`
            // presence only proves sidechain INTENT on the exact v2
            // generation. v3 scripts that want the key signal read the
            // `sc` argument of process_st itself.
            sidechain: process_sc.is_some() && process_st.is_none(),
            // Tier-6: a v4 script DECLARES its stereo-ness (its required
            // process_st may be the documented mono fallback); v1..v3
            // scripts keep the structural rule (process_st == real pair).
            stereo: stereo_decl.unwrap_or(process_st.is_some()),
        },
        EffectFns {
            has_native_key: process_sc.is_some() || process_st.is_some(),
            create: d.create,
            destroy: d.destroy,
            process: d.process,
            process_sc,
            process_st,
            set_sync,
            param_meta,
        },
        gui,
    ))
}

/// `*const T` non-null helper (kept tiny; `Option::from` is for refs).
trait CastNonNull {
    fn cast_non_null(self) -> Option<*const core::ffi::c_char>;
}
impl CastNonNull for *const core::ffi::c_char {
    fn cast_non_null(self) -> Option<*const core::ffi::c_char> {
        (!self.is_null()).then_some(self)
    }
}

fn read_cstr(p: *const core::ffi::c_char) -> Option<String> {
    (!p.is_null())
        .then(|| {
            unsafe { CStr::from_ptr(p) }
                .to_str()
                .ok()
                .map(|s| s.to_string())
        })
        .flatten()
}

fn trim_head(s: &str, max: usize) -> String {
    if s.len() <= max {
        s.to_string()
    } else {
        let mut cut = max;
        while !s.is_char_boundary(cut) {
            cut -= 1;
        }
        format!("{}\n…", &s[..cut])
    }
}

// ---------------------------------------------------------------------------
// GUI-facing chain model (v550: only `seed_values` is left - the UiEntry /
// merge_entries list model had zero callers anywhere)
// ---------------------------------------------------------------------------

/// Values a chain slot should use: stored ones, padded with the descriptor
/// defaults.
pub fn seed_values(saved: &[f32], desc: &EffectDesc) -> Vec<f32> {
    desc.params
        .iter()
        .enumerate()
        .map(|(k, p)| {
            saved
                .get(k)
                .copied()
                .unwrap_or(p.default)
                .clamp(p.min, p.max)
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn temp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("slooper-fx-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn bundled_scripts_update_in_place_with_backup() {
        // A stale copy of a bundled script is refreshed on seed (app fixes
        // must reach existing installs), and the outgoing contents survive
        // as `<name>.rs.bak`.
        let dir = temp_dir("seedupdate");
        std::fs::write(dir.join(API_FILE), API_SRC).unwrap();
        let (name, src) = EXAMPLES[0];
        let p = dir.join(name);
        std::fs::write(&p, "// old stale copy\n").unwrap();
        seed_api(&dir);
        assert_eq!(
            std::fs::read_to_string(&p).unwrap(),
            *src,
            "{name} not refreshed"
        );
        assert_eq!(
            std::fs::read_to_string(p.with_extension("rs.bak")).unwrap(),
            "// old stale copy\n"
        );
        // A current copy is left untouched (and no spurious backup).
        let bak = p.with_extension("rs.bak");
        std::fs::remove_file(&bak).unwrap();
        seed_api(&dir);
        assert!(!bak.exists(), "unchanged script must not be re-backed-up");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn v88_banner_copy(name: &str) -> String {
        format!("// ============================================================ slooper ==\n// {name}.rs — old stock copy\nfn nope() {{}}\n")
    }

    #[test]
    fn v88_seed_purges_renamed_stock_effect_copies() {
        // v0.22.0 renamed echo3/panmatic/goodizer to delay/autopan/enhancer;
        // the scanner loads any *.rs, so surviving old copies reappear in
        // the +Effect menu as branded duplicates beside their replacements
        // and trip the release data-dir sweep. Seeding must purge OUR
        // copies, their .bak, and their .build artifacts.
        let dir = temp_dir("v88purge");
        std::fs::create_dir_all(dir.join(".build")).unwrap();
        for r in RETIRED_EXAMPLES {
            std::fs::write(dir.join(format!("{r}.rs")), v88_banner_copy(r)).unwrap();
            std::fs::write(dir.join(format!("{r}.rs.bak")), v88_banner_copy(r)).unwrap();
            std::fs::write(
                dir.join(".build").join(format!(
                    "{r}-00000000000000ff.{}",
                    crate::paths::dylib_ext()
                )),
                b"stub",
            )
            .unwrap();
        }
        seed_api(&dir);
        for r in RETIRED_EXAMPLES {
            assert!(!dir.join(format!("{r}.rs")).exists(), "{r}.rs must be purged");
            assert!(
                !dir.join(format!("{r}.rs.bak")).exists(),
                "{r}.rs.bak must be purged (retired-name data-dir hit)"
            );
            assert!(
                !std::fs::read_dir(dir.join(".build"))
                    .unwrap()
                    .flatten()
                    .any(|e| e.file_name().to_string_lossy().starts_with(&format!("{r}-"))),
                ".build artifact of {r} must be purged"
            );
        }
        // The stock refresh still happens in the same call.
        for (name, src) in EXAMPLES {
            assert_eq!(
                std::fs::read_to_string(dir.join(name)).unwrap(),
                *src,
                "{name} not refreshed"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v88_seed_keeps_unstamped_files_named_like_retired_effects() {
        // Unstamped with a retired name = a user file wearing the name
        // (v0.12 seeding rule): never touched, never backed up. Other user
        // scripts are irrelevant to the purge and stay untouched too.
        let dir = temp_dir("v88keep");
        std::fs::create_dir_all(dir.join(".build")).unwrap();
        let mine = dir.join("echo3.rs");
        let mine_txt = "// my hand-tuned delay, no slooper banner\nfn nope() {}\n";
        std::fs::write(&mine, mine_txt).unwrap();
        let foreign = dir.join("mydelay.rs");
        std::fs::write(&foreign, "// a user effect under its own name\n").unwrap();
        let user_art = format!("echo3-00000000000000aa.{}", crate::paths::dylib_ext());
        std::fs::write(dir.join(".build").join(&user_art), b"stub").unwrap();
        seed_api(&dir);
        assert_eq!(std::fs::read_to_string(&mine).unwrap(), mine_txt);
        assert_eq!(
            std::fs::read_to_string(&foreign).unwrap(),
            "// a user effect under its own name\n"
        );
        assert!(dir.join(".build").join(&user_art).exists());
        assert!(!dir.join("echo3.rs.bak").exists(), "user file must not be backed up");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bundled_files_stay_in_sync() {
        // v149 single-source policy: every bundled text is embedded from
        // the repo folder copy, so the equality asserts below are identity
        // by CONSTRUCTION — they are rewiring tripwires: if an include_str!
        // above is ever retargeted at a new twin, the mismatch fails here.
        // (The old user-facing claim that PKGBUILD installs these folders
        // was false — the app seeds the embedded text; the AUR package
        // installs binary + desktop entry + icon only.)
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        assert!(
            !root.join("src").join("effect_api.rs").exists(),
            "src/effect_api.rs twin is back — effects/effect_api.rs is the single source"
        );
        assert_eq!(
            std::fs::read_to_string(root.join("effects/effect_api.rs")).unwrap(),
            API_SRC
        );
        assert_eq!(
            std::fs::read_to_string(root.join("effects/template.rs")).unwrap(),
            TEMPLATE_SRC
        );
        for (name, src) in EXAMPLES {
            assert_eq!(
                std::fs::read_to_string(root.join("effects").join(name)).unwrap(),
                *src,
                "{name} out of sync"
            );
        }
    }

    #[test]
    fn v354_bundled_scripts_export_lean_desc_ladder() {
        // v354 (card t_76b8df67): the bundled scripts retired the dead
        // middle rungs. validate() probes ENTRY_V4 FIRST and reads
        // process_sc/process_st/set_sync/stereo/param_meta from the v4
        // table, so DESC2/DESC3 + slooper_effect_info_v2/_v3 were never
        // read by any current host: ~200 duplicated descriptor lines of
        // dead weight inside every shipped dylib — and worse, agents
        // copying a bundled script kept teaching the 3-table ladder.
        // The lean convention (crush.rs and friends) is DESC (v1
        // fallback for pre-v4 hosts) + DESC4 + the v1/v4 entry points.
        // THIRD-PARTY scripts may still export any rung: the host keeps
        // the v2/v3 probe legs + EffectInfoV2/V3 types, and effect_api.rs
        // still documents them. This pin binds the BUNDLED set only
        // (fx::EXAMPLES; template.rs is covered by the v144 family).
        for (name, src) in EXAMPLES {
            for dead in [
                "static DESC2",
                "static DESC3",
                "slooper_effect_info_v2",
                "slooper_effect_info_v3",
            ] {
                assert!(
                    !src.contains(dead),
                    "{name} still exports the dead {dead:?} rung — the loader probes v4 first and never reads it (v354 lean convention; third-party scripts keep the right to export it)"
                );
            }
            for need in [
                "static DESC:",
                "static DESC4:",
                "fn slooper_effect_info()",
                "fn slooper_effect_info_v4()",
            ] {
                assert!(
                    src.contains(need),
                    "{name} lacks {need:?} — every bundled script keeps the v1 fallback + the v4 table (v354 lean convention)"
                );
            }
        }
    }

    #[test]
    #[ignore = "slow-tier: wall-clock heavy (script-compile/render)"]
    fn bundled_examples_load_with_custom_guis() {
        // A fresh effects folder seeds template + examples; every one must
        // compile through the real loader, and the two examples must carry
        // a valid child GUI while the plain template must not.
        if !rustc_available() {
            return; // CI without rustc: nothing to verify
        }
        let dir = temp_dir("examples");
        let mut reg = Registry::open(dir.clone()).real_builds();
        reg.rescan();
        let want = ["template", "parametric_eq", "space_echo"];
        for name in want {
            let it = reg
                .items()
                .iter()
                .find(|e| e.stem == name)
                .unwrap_or_else(|| {
                    panic!(
                        "missing {name}: {:?}",
                        reg.items()
                            .iter()
                            .map(|e| (&e.stem, e.error.clone()))
                            .collect::<Vec<_>>()
                    )
                });
            assert!(
                it.error.is_none(),
                "{name} failed to load: {}",
                it.error.clone().unwrap_or_default()
            );
        }
        assert_eq!(reg.desc("parametric_eq").unwrap().params.len(), 26);
        // v32: the native EQ must reach +30 dB — through the REAL parsed
        // descriptor, not a source-grep. The ceiling moved from +6; both
        // the slider range and the graph axis moved with it.
        let gains: Vec<&crate::fx::ParamDesc> = reg
            .desc("parametric_eq")
            .unwrap()
            .params
            .iter()
            .filter(|p| p.label.contains("gain"))
            .collect();
        assert_eq!(gains.len(), 6, "six band gain params");
        for g in &gains {
            assert!(
                (g.max - 30.0).abs() < 1e-3 && (g.min + 120.0).abs() < 1e-3,
                "{} range {}..{}, want -120..30",
                g.label,
                g.min,
                g.max
            );
        }
        assert_eq!(reg.desc("space_echo").unwrap().params.len(), 12);
        // v32 R5: the stock sidechain compressor is the ABI-v2 reference.
        // It must load (both entry symbols present) and be recognized as
        // sidechain-capable; every v1 stock effect must not be.
        //
        // v207 (MIX-SC-3): the sweep moved the stock dynamics + wah onto the
        // SAME per-instance key row — compressor/limiter/multiband/vfilter
        // adopt the reference pure-v2 shape (process_sc, NO process_st), so
        // they flag sidechain (and the chain window's "listen" picker
        // reaches their slots). Delay keys its wet-duck through process_st's
        // sc arg (v3 shape, like vocoder): flags stereo, never sidechain.
        {
            let sc = reg
                .desc("sidechain_comp")
                .unwrap_or_else(|| panic!("sidechain_comp missing/failed"));
            assert!(sc.sidechain, "must load through the v2 entry");
            assert_eq!(sc.params.len(), 6);
            for stem in ["compressor", "limiter", "multiband", "vfilter"] {
                let d = reg
                    .desc(stem)
                    .unwrap_or_else(|| panic!("{stem} missing/failed"));
                assert!(d.sidechain, "{stem} must ride the per-instance SC feed (v207)");
                assert!(!d.stereo, "{stem} keeps the pure-v2 SC shape (v207)");
            }
            assert_eq!(reg.desc("compressor").unwrap().params.len(), 9);
            assert_eq!(reg.desc("limiter").unwrap().params.len(), 7);
            assert_eq!(reg.desc("multiband").unwrap().params.len(), 15);
            assert_eq!(reg.desc("vfilter").unwrap().params.len(), 11);
            let dl = reg.desc("delay").unwrap();
            assert!(
                dl.stereo && !dl.sidechain,
                "delay keys its duck via process_st's sc arg (v3 shape; \
                 the v189 picker is exact-v2-only — filed follow-up)"
            );
            assert_eq!(dl.params.len(), 11);
            assert!(!reg.desc("template").unwrap().sidechain);
        }
        assert!(
            reg.gui("parametric_eq").is_some(),
            "EQ must expose a child GUI"
        );
        assert!(
            reg.gui("space_echo").is_some(),
            "space echo must expose a child GUI"
        );
        assert!(
            reg.gui("template").is_none(),
            "template keeps the auto slider window"
        );
        // Native-suite tier: the waveshaper carries the draggable-curve GUI,
        // and the vocoder ships the full v1/v2/v3 export quartet (tier-5b
        // stereo). v3 flag semantics (tier-3b): `sidechain` is EXACT-v2
        // only — a v3 script reads the key through the `sc` argument of
        // process_st — so vocoder now flags stereo, never sidechain.
        assert!(
            reg.gui("waveshaper").is_some(),
            "waveshaper must expose its curve editor GUI"
        );
        let voc = reg.desc("vocoder").unwrap();
        assert!(voc.stereo, "vocoder must load through the v3 entry");
        assert!(
            !voc.sidechain,
            "vocoder sidechain flag is exact-v2-only (it keys off process_st's sc arg)"
        );
        assert!(!reg.desc("overdrive").unwrap().sidechain, "overdrive is v1");
        assert!(
            reg.gui("overdrive").is_none(),
            "auto slider window covers overdrive"
        );
        drop(reg);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore = "slow-tier: wall-clock heavy (script-compile/render)"]
    fn bipolar_params_survive_loading() {
        // Band gain on the EQ is bipolar (-24..+24 dB). Both the initial
        // seed (loading a saved chain) and live slider moves must keep
        // negative values — a `clamp(0, ..)` here made the EQ "do nothing"
        // for cuts, the original user complaint.
        if !rustc_available() {
            return;
        }
        let dir = temp_dir("bipolar");
        let mut reg = Registry::open(dir.clone());
        reg.rescan();
        let inst = reg
            .create_instance("parametric_eq", 48000.0, &[1.0, 1000.0, -12.0, 1.0])
            .expect("eq instance");
        assert_eq!(inst.param(2), -12.0, "saved -12 dB gain must load");
        inst.set_param(2, -6.5);
        assert_eq!(inst.param(2), -6.5, "live set must keep the sign");
        drop(reg);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore = "slow-tier: wall-clock heavy (script-compile/render)"]
    fn space_echo_holds_a_wet_tail() {
        // After a single impulse, a wet echo must keep producing decaying
        // output for at least one delay time — proof the effect state and
        // feedback run at the instance level (what the serial chain feeds
        // through to whatever slot comes next).
        if !rustc_available() {
            return;
        }
        let dir = temp_dir("echotail");
        let mut reg = Registry::open(dir.clone());
        reg.rescan();
        // time .25 s, fb .5, tone 8 k, wobble 0, rate 0, decay .5, damp 8 k, wet 1, out 1
        let inst = reg
            .create_instance(
                "space_echo",
                48000.0,
                &[0.25, 0.5, 8000.0, 0.0, 0.05, 0.5, 8000.0, 1.0, 1.0],
            )
            .expect("echo instance");
        let _ = inst.process_private(1.0);
        // Energy strictly after the impulse: the tail. Windows are wide
        // enough to bracket wherever the first tap lands (the delay line
        // reserves headroom beyond `time`).
        let win: Vec<f32> = (0..8)
            .map(|_| (0..4800).map(|_| inst.process_private(0.0).abs()).sum())
            .collect();
        let total: f32 = win.iter().sum();
        assert!(total > 1e-3, "wet echo produced no tail (sum {total})");
        let peak = win.iter().cloned().fold(0.0f32, f32::max);
        assert!(win[7] < peak, "tail must decay: {win:?}");
        drop(reg);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore = "slow-tier: wall-clock heavy (script-compile/render)"]
    fn space_echo_tail_modes_are_dense_not_metallic() {
        // Objective guard against the metallic "ping" on transients: after
        // an impulse, the LATE reverb tail must be a dense wash, not a
        // handful of knife-edge resonances. Method: impulse -> settle 0.4 s
        // -> Hann-windowed Goertzel of the next 0.4 s at 97 log-spaced
        // frequencies, count resonances standing out of the average floor.
        // Four bunched combs produced a handful of huge isolated peaks; the
        // eight-comb Freeverb bank must produce many more, much flatter
        // ones.
        if !rustc_available() {
            return;
        }
        let dir = temp_dir("echomodes");
        let probe = |dir: &Path, stem: &str| -> (usize, f64, f64, f64) {
            let mut reg = Registry::open(dir.to_path_buf());
            reg.rescan();
            // cathedral-ish: long decay, echo level 0 so the FDN alone is
            // measured. v133: damp 9000 keeps the pre-v133 EFFECTIVE loop
            // coefficient (one_c(9000)≈0.308 vs the old inverted
            // 1−one_c(2800)≈0.307) so the density/darkening calibration
            // carries across the damp-law fix unchanged.
            let inst = reg
                .create_instance(
                    stem,
                    48000.0,
                    &[
                        0.25, 0.5, 8000.0, 0.0, 0.0, 0.95, 9000.0, 1.0, 1.0, 0.0, 1.0,
                    ],
                )
                .expect("echo instance");
            let _ = inst.process_private(1.0);
            for _ in 0..24000 {
                let _ = inst.process_private(0.0);
            }
            // Goertzel magnitudes of one window at 161 log-spaced freqs.
            // 2 s windows give fine (0.5 Hz) resolution so INDIVIDUAL comb
            // modes resolve — that is exactly where sparse banks look
            // metallic and dense ones look like a wash.
            let window_mags = |x: &[f64]| -> Vec<f64> {
                let n = x.len();
                let mut mags = Vec::with_capacity(161);
                for k in 0..161 {
                    let f = 150.0f64 * (14000.0f64 / 150.0).powf(k as f64 / 160.0);
                    let w = core::f64::consts::TAU * f / 48000.0;
                    let cw = w.cos();
                    let (mut s1, mut s2) = (0.0f64, 0.0f64);
                    for (i, &v) in x.iter().enumerate() {
                        let h = 0.5
                            - 0.5 * (core::f64::consts::TAU * i as f64 / (n as f64 - 1.0)).cos();
                        let s0 = v * h + 2.0 * cw * s1 - s2;
                        s2 = s1;
                        s1 = s0;
                    }
                    mags.push((s1 * s1 + s2 * s2 - 2.0 * cw * s1 * s2).max(0.0).sqrt());
                }
                mags
            };
            const N: usize = 96000;
            let mut early = Vec::with_capacity(N);
            for _ in 0..N {
                early.push(inst.process_private(0.0) as f64);
            }
            let mags = window_mags(&early);
            // Late slice, ~1 s further in: where air absorption should have
            // eaten the treble (the thing that made the old tail "tinny").
            for _ in 0..48000 {
                let _ = inst.process_private(0.0);
            }
            let mut late = Vec::with_capacity(N);
            for _ in 0..N {
                late.push(inst.process_private(0.0) as f64);
            }
            let lmags = window_mags(&late);
            let band_mean = |m: &[f64], lo: usize, hi: usize| -> f64 {
                let s: f64 = m[lo..hi].iter().sum();
                s / (hi - lo) as f64
            };
            // hi (≈5.5–14 k) vs mid (≈1–4 k): natural tails darken.
            let hm_e = band_mean(&mags, 127, 161) / band_mean(&mags, 67, 116).max(1e-30);
            let hm_l = band_mean(&lmags, 127, 161) / band_mean(&lmags, 67, 116).max(1e-30);
            let mean = mags.iter().sum::<f64>() / mags.len() as f64;
            let mut peaks = 0usize;
            // Tilt-removed concentration: each bin over a ±4-bin moving
            // average of its neighbours. A dark high-frequency rolloff (what
            // a *good* tail does) cancels in the ratio; a lone ringing mode
            // does not. Raw neighbour ratios punish the shelf edge instead
            // (1000x drops across 290 Hz at 9 kHz on a deep tilt).
            let smooth: Vec<f64> = (0..mags.len())
                .map(|i| {
                    let lo = i.saturating_sub(4);
                    let hi = (i + 5).min(mags.len());
                    mags[lo..hi].iter().sum::<f64>() / (hi - lo) as f64
                })
                .collect();
            let mut conc = 1.0f64;
            for i in 1..mags.len() - 1 {
                if mags[i] > mags[i - 1] && mags[i] >= mags[i + 1] && mags[i] > mean * 2.0 {
                    peaks += 1;
                }
                conc = conc.max(mags[i] / smooth[i].max(1e-30));
            }
            drop(reg);
            (peaks, conc, hm_e, hm_l)
        };
        let (peaks, conc, hm_e, hm_l) = probe(&dir, "space_echo");
        println!(
            "MODEPROBE current: peaks={peaks} concentration={conc:.1} hi/mid {hm_e:.3}→{hm_l:.3}"
        );
        // Calibration (tilt-removed concentration): current bank ~7.5,
        // deliberately bunched combs through the same damping stack ~8.7,
        // the original unmodulated metallic bank (no damping, no diffusion)
        // far higher; density (peaks) and the hi/mid darkening below are
        // the primary guards — the tail must be a wash AND must lose
        // treble as it decays ("tinny" was the complaint).
        assert!(
            peaks >= 5,
            "late tail empty? only {peaks} resonances visible"
        );
        assert!(
            conc < 12.0,
            "late tail metallic: one mode {conc:.1}x over its local envelope"
        );
        assert!(
            hm_l < hm_e * 0.65,
            "tail stays tinny: hi/mid {hm_e:.3} → {hm_l:.3} barely darkens"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore = "slow-tier: diagnostic probe, not a gate"]
    fn diag_whine_probe() {
        // Hand-run diagnostic from the v0.1.1 whine report: prints SUSTAIN /
        // LATE / TONE numbers, asserts nothing, never a gate (slow-tier
        // ignored). The v0.1.1 fix is pinned by the asserting tests below.
        if !rustc_available() {
            return;
        }
        let dir = temp_dir("diagwhine");
        let mut reg = Registry::open(dir.clone());
        reg.rescan();
        let mut rng = 0x2545F491u64;
        let mut rnd = move || {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            ((rng as f64) / (u64::MAX as f64)) * 2.0 - 1.0
        };
        let window_mags = |x: &[f64]| -> Vec<(f64, f64)> {
            let n = x.len();
            let mut out = Vec::new();
            for k in 0..161 {
                let f = 150.0f64 * (16000.0f64 / 150.0).powf(k as f64 / 160.0);
                let w = core::f64::consts::TAU * f / 48000.0;
                let cw = w.cos();
                let (mut s1, mut s2) = (0.0f64, 0.0f64);
                for (i, &v) in x.iter().enumerate() {
                    let h =
                        0.5 - 0.5 * (core::f64::consts::TAU * i as f64 / (n as f64 - 1.0)).cos();
                    let s0 = v * h + 2.0 * cw * s1 - s2;
                    s2 = s1;
                    s1 = s0;
                }
                out.push((f, (s1 * s1 + s2 * s2 - 2.0 * cw * s1 * s2).max(0.0).sqrt()));
            }
            out
        };
        // (a) sustain test: noise burst, then silence; RMS every 100 ms.
        // A self-oscillating tone shows as an RMS PLATEAU instead of decay.
        let sets: [(&str, [f32; 11]); 4] = [
            (
                "default-Echo",
                [
                    0.38, 0.62, 3600.0, 0.0, 0.6, 0.84, 2800.0, 0.4, 1.0, 1.0, 1.0,
                ],
            ),
            (
                "cathedral",
                [
                    0.32, 0.5, 2200.0, 0.25, 0.14, 0.95, 1500.0, 0.7, 0.9, 0.18, 1.0,
                ],
            ),
            (
                "verb-only-hot",
                [
                    0.25, 0.5, 8000.0, 0.0, 0.0, 0.95, 16000.0, 1.0, 1.0, 0.0, 1.5,
                ],
            ),
            (
                "bright-damp-max",
                [
                    0.25, 0.5, 8000.0, 0.0, 0.0, 0.95, 16000.0, 1.0, 1.0, 1.0, 1.5,
                ],
            ),
        ];
        for (name, params) in sets {
            let inst = reg
                .create_instance("space_echo", 48000.0, &params)
                .expect("inst");
            for _ in 0..4800 {
                let _ = inst.process_private(rnd() as f32 * 0.3);
            }
            let mut rms = Vec::new();
            for _ in 0..40 {
                let e: f64 = (0..4800)
                    .map(|_| {
                        let y = inst.process_private(0.0) as f64;
                        y * y
                    })
                    .sum();
                rms.push((e / 4800.0).sqrt());
            }
            let head = rms[0].max(1e-12);
            let ratios: Vec<String> = rms
                .iter()
                .step_by(4)
                .map(|r| format!("{:.2}", r / head))
                .collect();
            println!("SUSTAIN {name}: ratios(0.4s steps) {ratios:?}");
            // late-window spectrum 1.6–2.6 s in: dominant peaks over local floor
            for _ in 0..28800 {
                let _ = inst.process_private(0.0);
            }
            let late: Vec<f64> = (0..48000)
                .map(|_| inst.process_private(0.0) as f64)
                .collect();
            let mags = window_mags(&late);
            let mm: Vec<f64> = mags.iter().map(|m| m.1).collect();
            let smooth: Vec<f64> = (0..mm.len())
                .map(|i| {
                    let lo = i.saturating_sub(3);
                    let hi = (i + 4).min(mm.len());
                    mm[lo..hi].iter().sum::<f64>() / (hi - lo) as f64
                })
                .collect();
            let mut peaks: Vec<(f64, f64)> = (1..mm.len() - 1)
                .filter(|&i| mm[i] > mm[i - 1] && mm[i] >= mm[i + 1])
                .map(|i| (mags[i].0, mm[i] / smooth[i].max(1e-30)))
                .collect();
            peaks.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap());
            let top: Vec<String> = peaks
                .iter()
                .take(6)
                .map(|(f, c)| format!("{f:.0}Hz x{c:.1}"))
                .collect();
            let late_peak = late.iter().fold(0.0f64, |m, v| m.max(v.abs()));
            println!("LATE {name}: peak={late_peak:.2e} top-peaks {top:?}");
            drop(inst);
        }
        // (b) tone sensitivity: echo tail hi/lo energy vs tone param.
        for tone in [200.0f32, 3600.0, 16000.0] {
            let inst = reg
                .create_instance(
                    "space_echo",
                    48000.0,
                    &[0.25, 0.9, tone, 0.0, 0.05, 0.5, 8000.0, 1.0, 1.0, 1.0, 0.0],
                )
                .expect("inst");
            for _ in 0..2400 {
                let _ = inst.process_private(rnd() as f32 * 0.5);
            }
            let tail: Vec<f64> = (0..48000)
                .map(|_| inst.process_private(0.0) as f64)
                .collect();
            let mags = window_mags(&tail);
            let mean = |lo: usize, hi: usize| -> f64 {
                mags[lo..hi].iter().map(|m| m.1).sum::<f64>() / (hi - lo) as f64
            };
            let hilo = mean(120, 161) / mean(20, 70).max(1e-30);
            let peak = tail.iter().fold(0.0f64, |m, v| m.max(v.abs()));
            println!("TONE {tone:.0}: tail peak={peak:.3} hi/lo={hilo:.4}");
            drop(inst);
        }
        drop(reg);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore = "slow-tier: diagnostic probe, not a gate"]
    fn diag_sine_adds_nothing() {
        // Hand-run diagnostic from the v0.1.1 whine report: sine in, anything
        // else out? (A whine is energy the plugin invents away from the
        // input.) Prints only, asserts nothing, never a gate.
        if !rustc_available() {
            return;
        }
        let dir = temp_dir("diagsine");
        let mut reg = Registry::open(dir.clone());
        reg.rescan();
        let goertzel = |x: &[f64], f: f64| -> f64 {
            let w = core::f64::consts::TAU * f / 48000.0;
            let cw = w.cos();
            let (mut s1, mut s2) = (0.0f64, 0.0f64);
            for &v in x {
                let s0 = v + 2.0 * cw * s1 - s2;
                s2 = s1;
                s1 = s0;
            }
            (s1 * s1 + s2 * s2 - 2.0 * cw * s1 * s2).max(0.0).sqrt()
        };
        let sets: [(&str, [f32; 11]); 4] = [
            (
                "user-opera",
                [
                    0.2, 0.42, 3800.0, 0.15, 0.25, 0.88, 3200.0, 0.6, 0.95, 0.22, 1.0,
                ],
            ),
            (
                "opera-no-wob",
                [
                    0.2, 0.42, 3800.0, 0.0, 0.25, 0.88, 3200.0, 0.6, 0.95, 0.22, 1.0,
                ],
            ),
            (
                "opera-no-verb",
                [
                    0.2, 0.42, 3800.0, 0.15, 0.25, 0.88, 3200.0, 0.6, 0.95, 0.22, 0.0,
                ],
            ),
            (
                "opera-no-echo",
                [
                    0.2, 0.42, 3800.0, 0.15, 0.25, 0.88, 3200.0, 0.6, 0.95, 0.0, 1.0,
                ],
            ),
        ];
        for (name, params) in sets {
            let inst = reg
                .create_instance("space_echo", 48000.0, &params)
                .expect("inst");
            for i in 0..144000u64 {
                let x = (core::f64::consts::TAU * 1000.0 * i as f64 / 48000.0).sin() * 0.4;
                let _ = inst.process_private(x as f32);
            }
            let win: Vec<f64> = (0..48000u64)
                .map(|i| {
                    let x = (core::f64::consts::TAU * 1000.0 * i as f64 / 48000.0).sin() * 0.4;
                    inst.process_private(x as f32) as f64
                })
                .collect();
            let norm = 2.0 / win.len() as f64; // single-bin amplitude from Goertzel
            let fund = goertzel(&win, 1000.0) * norm;
            let mut sum_out = 0.0f64;
            let mut hi_out = 0.0f64;
            let mut top = (0.0f64, 0.0f64);
            for k in 0..120 {
                let f = 60.0f64 * (16000.0f64 / 60.0).powf(k as f64 / 119.0);
                if (f - 1000.0).abs() < 30.0 {
                    continue; // skip the fundamental bin neighbourhood
                }
                let m = goertzel(&win, f) * norm;
                sum_out += m * m;
                if f > 4000.0 {
                    hi_out += m * m;
                }
                if m > top.1 {
                    top = (f, m);
                }
            }
            println!(
                "SINE {name}: fundAmp={fund:.4} out-of-band rms={:.4} hi-band rms={:.4} top={:.0}Hz amp={:.5} ratio-to-fund={:.4}",
                sum_out.sqrt(),
                hi_out.sqrt(),
                top.0,
                top.1,
                top.1 / fund.max(1e-12)
            );
            drop(inst);
        }
        drop(reg);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore = "slow-tier: wall-clock heavy (script-compile/render)"]
    fn space_echo_verb_and_echo_levels_are_independent() {
        // The two level params pick between the two effect halves:
        // with VERB at 0 nothing exists between the impulse and the first
        // echo tap (delay 250 ms = 12000 samples); with ECHO at 0 the FDN
        // still fills that window from the dry feed — a room with no slap.
        if !rustc_available() {
            return;
        }
        let dir = temp_dir("echoverb");
        let mut reg = Registry::open(dir.clone());
        reg.rescan();
        let mk = |echo: f32, verb: f32| {
            reg.create_instance(
                "space_echo",
                48000.0,
                &[
                    0.25, 0.5, 8000.0, 0.0, 0.05, 0.9, 8000.0, 1.0, 1.0, echo, verb,
                ],
            )
            .expect("echo instance")
        };
        let window_sum = |inst: &std::sync::Arc<Instance>| -> f32 {
            let _ = inst.process_private(1.0);
            // Samples 2800..11900: after the FDN fills (the diffuser chain's
            // group delay puts the first verb sample around 2700) and before
            // the first echo tap (0.25 s = 12000 samples).
            (0..11900)
                .skip(2800)
                .map(|_| inst.process_private(0.0).abs())
                .sum()
        };
        let echo_only = window_sum(&mk(1.0, 0.0));
        let verb_only = window_sum(&mk(0.0, 1.0));
        assert!(
            echo_only < 1e-6,
            "echo-only must be silent before the first tap (sum {echo_only})"
        );
        assert!(
            verb_only > 1e-3,
            "verb-only must fill the pre-echo window (sum {verb_only})"
        );
        drop(reg);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn eq_peaking_bands_are_stable_and_correct() {
        // The peaking (bell) denominator must be (1 + α/A, −2cos, 1 − α/A).
        // A sign swap there (1 − α/A … 1 + α/A) parks the poles OUTSIDE the
        // unit circle, so a peaking band self-oscillates to ±inf for ANY
        // nonzero alpha — even at 0 dB gain. With four peaking bands at the
        // EQ's defaults, enabling it pegged the output meter at inf.
        // Also covers the shelf-slope α: the shelf-SLOPE form goes
        // imaginary at high gain + high Q; clamped to 0 it parked shelf
        // poles exactly ON the unit circle (perpetual ringing).
        if !rustc_available() {
            return;
        }
        let dir = temp_dir("eqstab");
        let mut reg = Registry::open(dir.clone());
        reg.rescan();
        let flat_off = [0.0f32, 1000.0, 0.0, 1.0];
        let mut vals = Vec::new();
        vals.extend_from_slice(&flat_off); // band 1: off
        for _ in 1..6 {
            vals.extend_from_slice(&flat_off);
        }
        vals.extend_from_slice(&[1.0, 1.0]); // mix, out
                                             // 1) defaults-equivalent cascade + impulse: finite, near pass-through.
        let inst = reg
            .create_instance("parametric_eq", 48000.0, &vals)
            .expect("eq");
        // impulse + settle, then a sine; the pass-through must keep the
        // impulse energy at ~1 head, dead-silent tail, and unity sine gain.
        let head: f32 = (0..240)
            .map(|_| inst.process_private(1.0).abs())
            .fold(0.0, f32::max);
        let tail: f32 = (0..4560)
            .map(|_| inst.process_private(0.0).abs())
            .fold(0.0, f32::max);
        assert!(
            head > 0.5 && tail < 0.05,
            "flat EQ impulse head {head} tail {tail}"
        );
        let out: Vec<f32> = (0..48000)
            .map(|i| {
                let x = (2.0 * std::f32::consts::PI * 440.0 * i as f32 / 48000.0).sin() * 0.3;
                inst.process_private(x + if i % 7 == 0 { 0.05 } else { -0.05 })
            })
            .collect();
        assert!(out.iter().all(|y| y.is_finite()), "non-finite EQ output");
        let peak = out.iter().fold(0.0f32, |a, y| a.max(y.abs()));
        assert!(
            (0.25..0.5).contains(&peak),
            "flat EQ must pass ~unity, peak {peak}"
        );
        // 2) a +6 dB peaking band at 1 kHz must lift a 1 kHz sine by ~2×.
        let mut vals = vals.clone();
        vals[0] = 3.0; // peaking
        vals[2] = 6.0; // +6 dB
        let inst = reg
            .create_instance("parametric_eq", 48000.0, &vals)
            .unwrap();
        let mut sum = 0.0f64;
        let mut n = 0.0f64;
        for i in 0..48000u64 {
            let x = (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / 48000.0).sin();
            let y = inst.process_private(x) as f64;
            assert!(y.is_finite(), "peaking band produced {y}");
            if i > 9600 {
                sum += y * y;
                n += 1.0;
            }
        }
        let rms = (sum / n).sqrt() as f32;
        let want = 0.707 * 10.0f32.powf(6.0 / 20.0); // sine RMS × gain
        assert!(
            (rms / want - 1.0).abs() < 0.04,
            "peaking +6 dB: rms {rms}, expected ~{want}"
        );
        // 3) high-Q/high-gain shelves: impulse must DIE AWAY, not ring forever.
        let mut vals = vals.clone();
        vals[0] = 1.0; // low shelf
        vals[2] = 24.0;
        vals[3] = 8.0; // Q 8 — the shelf-S formula went imaginary here
        vals[20] = 2.0; // high shelf
        vals[22] = 24.0;
        vals[23] = 8.0;
        let inst = reg
            .create_instance("parametric_eq", 48000.0, &vals)
            .unwrap();
        // A resonant shelf peaks ~tens of ms after the impulse (band build-up
        // + coefficient glide); the OLD clamped-alpha shelf kept ringing
        // forever instead. Head = first 100 ms, tail = the next 2.5 s.
        let head: f32 = (0..4800)
            .map(|_| inst.process_private(1.0).abs())
            .fold(0.0, f32::max);
        let tail: f32 = (0..120000)
            .map(|_| inst.process_private(0.0).abs())
            .fold(0.0, f32::max);
        assert!(head > 1.0, "resonant shelf produced no response: {head}");
        assert!(
            tail < head * 0.01,
            "shelf ringing forever: tail {tail} vs head {head}"
        );
        drop(reg);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sanitize_keeps_crate_names_legal() {
        assert_eq!(sanitize_crate_name("my-effect 2"), "fx_my_effect_2");
        assert_eq!(sanitize_crate_name("api"), "fx_api");
        assert!(sanitize_crate_name("")
            .chars()
            .all(|c| c == '_' || c.is_alphanumeric()));
    }

    #[test]
    fn seed_values_pads_with_defaults() {
        let d = EffectDesc {
            name: "x".into(),
            author: None,
            description: None,
            params: vec![
                ParamDesc {
                    label: "a".into(),
                    min: 0.0,
                    max: 1.0,
                    default: 0.25,
                    unit: 0,
                    step: 0.0,
                    labels: vec![],
                },
                ParamDesc {
                    label: "b".into(),
                    min: 0.0,
                    max: 2.0,
                    default: 1.0,
                    unit: 0,
                    step: 0.0,
                    labels: vec![],
                },
            ],
            sidechain: false,
            stereo: false,
        };
        assert_eq!(seed_values(&[0.9, 1.5, 9.0], &d), vec![0.9, 1.5]);
        assert_eq!(seed_values(&[], &d), vec![0.25, 1.0]);
    }

    #[test]
    #[ignore = "slow-tier: wall-clock heavy (script-compile/render)"]
    fn template_compiles_and_runs() {
        // The whole pipeline the GUI relies on, on a real effect: write the
        // embedded API contract + template to a temp folder, compile, load,
        // validate, create, process, destroy.
        if !rustc_available() {
            eprintln!("skipping: rustc not on PATH");
            return;
        }
        let dir = temp_dir("template");
        std::fs::write(dir.join(API_FILE), API_SRC).unwrap();
        std::fs::write(dir.join(TEMPLATE_FILE), TEMPLATE_SRC).unwrap();
        let mut reg = Registry::open(dir.clone()).real_builds();
        reg.rescan();
        // Expected rows DERIVE from the bundle — a hard-coded list once
        // silently demanded an edit for every new stock effect.
        let mut want: Vec<String> = EXAMPLES
            .iter()
            .map(|(n, _)| n.trim_end_matches(".rs").to_string())
            .collect();
        want.push("template".to_string());
        want.sort();
        assert_eq!(
            reg.stems(),
            want,
            "errors: {:?}",
            reg.items().iter().map(|i| &i.error).collect::<Vec<_>>()
        );
        let desc = reg.desc("template").unwrap();
        assert_eq!(desc.name, "Template Tremolo");
        assert_eq!(desc.params.len(), 4);
        let inst = reg
            .create_instance("template", 48000.0, &[0.0, 4.0, 1.0, 1.0])
            .expect("create");
        let mut p = [0.0f32; MAX_PARAMS];
        inst.read_params(&mut p);
        assert_eq!(p[0], 0.0);
        // depth 0 => exact pass-through.
        unsafe {
            assert_eq!(inst.call_sample(0.5, &p), 0.5);
            assert_eq!(inst.call_sample(-0.25, &p), -0.25);
        }
        // Ride the depth slider: the generation bumps, a snapshot picks it
        // up, and a deep fast wobble actually wobbles.
        inst.set_param(0, 1.0);
        inst.set_param(1, 1000.0);
        inst.read_params(&mut p);
        let g = inst.param_gen();
        unsafe {
            let a = inst.call_sample(1.0, &p);
            let b = inst.call_sample(1.0, &p);
            assert!((a - b).abs() > 1e-6, "LFO must advance between samples");
            assert!((0.0..=1.0001).contains(&a) && (0.0..=1.0001).contains(&b));
        }
        assert!(g > 1);
        // Offline-render clone is independent but carries the values.
        let fresh = inst.spawn_fresh(desc).expect("spawn_fresh");
        fresh.read_params(&mut p);
        assert_eq!(p[0], 1.0);
        drop(fresh);
        drop(inst);
        std::fs::remove_dir_all(&dir).ok();
    }

    // ---- v144: the template must teach the REAL ABI (card t_2c24475e) ----

    /// Extract the fenced skeleton block (between the `// SKELETON-START`
    /// and `// SKELETON-END` lines; the fences themselves are excluded).
    /// Prose MENTIONS of the marker words must not match — only lines the
    /// comment prefix starts on do.
    fn v144_skeleton_block() -> Option<String> {
        let mut block: Vec<&str> = Vec::new();
        let mut inside = false;
        for l in TEMPLATE_SRC.lines() {
            if l.trim_start().starts_with("// SKELETON-START") {
                inside = true;
                continue;
            }
            if l.trim_start().starts_with("// SKELETON-END") {
                break;
            }
            if inside {
                block.push(l);
            }
        }
        if block.is_empty() {
            return None;
        }
        Some(block.join("\n"))
    }

    /// Inverse of the embedding: strip one `//` comment prefix (and one
    /// optional following space) per line to recover real Rust source.
    fn v144_uncommented_skeleton() -> Option<String> {
        let b = v144_skeleton_block()?;
        let mut out = String::new();
        for l in b.lines() {
            let t = l.trim_start();
            let rest = t
                .strip_prefix("//")
                .map(|r| r.strip_prefix(' ').unwrap_or(r))
                .unwrap_or(l);
            out.push_str(rest);
            out.push('\n');
        }
        Some(out)
    }

    #[test]
    fn v144_template_states_the_real_param_cap() {
        // Doc-honesty pin: the starter file every user copies must teach
        // the REAL param cap — SLOOPER_MAX_PARAMS (32) — never the stale
        // "8" claims (effects/template.rs once said "Up to 8 total" and
        // "n_params <= 8" while multiband shipped 14 params).
        assert_eq!(MAX_PARAMS, 32, "the engine cap moved — update the template text");
        assert!(
            TEMPLATE_SRC.contains("SLOOPER_MAX_PARAMS"),
            "template must name the cap constant, not just a number"
        );
        assert!(TEMPLATE_SRC.contains("(32)"), "template must state the numeric cap");
        for stale in ["Up to 8", "n_params <= 8", "8 total", "8 params"] {
            assert!(!TEMPLATE_SRC.contains(stale), "template still says {stale:?}");
        }
    }

    #[test]
    fn v144_template_documents_the_optional_ladder() {
        // The ABI surface the plugin lane keeps extending must be
        // DISCOVERABLE from the file users copy: every rung named.
        for needle in [
            "slooper_effect_info_v2",
            "slooper_effect_info_v3",
            "slooper_effect_info_v4",
            "process_sc",
            "process_st",
            "set_sync",
            "SyncInfoV1",
            "ParamMetaV1",
            "SLOOPER_UNIT_",
            "EffectInfoV4",
            "EffectGuiV1",
            "slooper_effect_gui",
        ] {
            assert!(
                TEMPLATE_SRC.contains(needle),
                "template never mentions {needle:?} — the v2/v3/v4/GUI ladder went undocumented again"
            );
        }
        assert!(
            TEMPLATE_SRC.contains("newest"),
            "template must explain the loader's newest-symbol probe"
        );
    }

    #[test]
    fn v144_template_skeleton_block_is_marker_clean() {
        // The slow compile pin below un-comments BETWEEN the fences; verify
        // the fence + comment-prefix contract and the uncomment inverse
        // here (cheap, always runs).
        let b = v144_skeleton_block().expect("SKELETON-START/END fenced block exists");
        assert!(b.lines().count() >= 80, "skeleton is {} lines — too short to cover v4+GUI", b.lines().count());
        assert!(
            b.lines().all(|l| l.trim_start().starts_with("//")),
            "every skeleton line must carry the comment prefix (the strip rule relies on it)"
        );
        let u = v144_uncommented_skeleton().expect("uncomment inverse");
        assert!(!u.contains("SKELETON"), "marker fences must stay OUTSIDE the fenced block");
        // Rung coverage inside the CODE, not just the prose above it.
        for needle in [
            "process_sc: Some(",
            "process_st: Some(",
            "set_sync: Some(",
            "param_meta: META4.as_ptr()",
            "stereo: 1,",
            "ParamMetaV1",
            "EffectGuiV1",
            "SLOOPER_UNIT_PERCENT",
        ] {
            assert!(u.contains(needle), "uncommented skeleton lacks {needle:?}");
        }
    }

    #[test]
    #[ignore = "slow-tier: wall-clock heavy (script-compile)"]
    fn v144_template_v4_skeleton_compiles_and_loads() {
        // Honesty pin against skeleton rot (the exact failure this card
        // documents): uncomment the ladder skeleton, append it to the
        // template, and push it through the REAL loader. A drifted
        // skeleton (renamed ABI field, wrong meta shape) reddens HERE,
        // not in a user's build three releases later.
        if !rustc_available() {
            eprintln!("skipping: rustc not on PATH");
            return;
        }
        let sk = v144_uncommented_skeleton().expect("skeleton block");
        let dir = temp_dir("v144skel");
        std::fs::write(dir.join(API_FILE), API_SRC).unwrap();
        std::fs::write(dir.join("template_v4.rs"), format!("{TEMPLATE_SRC}\n{sk}")).unwrap();
        let mut reg = Registry::open(dir.clone()).real_builds();
        reg.rescan();
        let it = reg
            .items()
            .iter()
            .find(|e| e.stem == "template_v4")
            .expect("template_v4 row");
        assert!(it.error.is_none(), "skeleton failed to load: {}", it.error.clone().unwrap_or_default());

        let d = reg.desc("template_v4").unwrap();
        assert_eq!(d.name, "Template Tremolo v4");
        assert!(d.stereo, "stereo: 1 must reach the descriptor");
        assert!(!d.sidechain, "a v4 table with BOTH sc+st is never flagged sidechain (EXACT-v2 rule)");
        assert_eq!(d.params.len(), 4);
        assert_eq!(d.params[0].unit, SLOOPER_UNIT_PERCENT, "depth carries the % unit");
        assert_eq!(d.params[2].labels, vec!["sine".to_string(), "tri".to_string()], "enum picker reaches the desc");
        assert_eq!(d.params[3].step, 0.25, "step snap reaches the desc");
        assert!(reg.gui("template_v4").is_some(), "the GUI skeleton must export a valid child window");

        // Runtime sanity through the loaded table: depth 0 passes through,
        // AND process step-quantizes the trim (1.1 snaps to 1.0) exactly
        // like the declared meta promises.
        let mut p = [0.0f32; MAX_PARAMS];
        p[0] = 0.0; // depth %
        p[1] = 4.0; // wob/beat
        p[2] = 0.0; // shape
        p[3] = 1.1; // out — snaps to 1.0
        let inst = reg
            .create_instance("template_v4", 48000.0, &p)
            .expect("create4");
        let y = unsafe { inst.call_sample(0.5, &p) };
        assert!((y - 0.5).abs() < 1e-6, "depth 0 must pass through after step snap, got {y}");

        // Stereo honesty: stopped transport pins the beat at 0, so the
        // LEFT LFO sits at its cosine peak and the RIGHT lags a quarter
        // cycle (cos(pi/2) = 0) — the pair is decorrelated, proving
        // `stereo: 1` claims only what process_st does.
        let mut p2 = [0.0f32; MAX_PARAMS];
        p2[0] = 100.0; // full depth
        p2[1] = 4.0;
        p2[2] = 0.0;
        p2[3] = 1.0;
        let inst2 = reg
            .create_instance("template_v4", 48000.0, &p2)
            .expect("create4 #2");
        let (l, r) = unsafe { inst2.call_sample_st(1.0, 1.0, &p2, 0.0) };
        assert!(
            (l - 1.0).abs() < 1e-4 && (r - 0.5).abs() < 1e-4,
            "quarter-cycle L/R offset must decorrelate: got l={l} r={r}"
        );
        drop(inst);
        drop(inst2);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn gui_symbol_optional_and_validated() {
        // Optional child GUI: a script exporting it loads with a handle;
        // one exporting a WRONG GUI ABI is rejected; scripts without the
        // symbol (template) load with gui() == None.
        if !rustc_available() {
            eprintln!("skipping: rustc not on PATH");
            return;
        }
        let minimal_audio = r#"
include!("effect_api.rs");
extern "C" fn create(_sr: f64) -> *mut core::ffi::c_void { core::ptr::null_mut() }
extern "C" fn destroy(_s: *mut core::ffi::c_void) {}
extern "C" fn process(_s: *mut core::ffi::c_void, i: f32, _p: *const f32) -> f32 { i }
pub static DESC: EffectInfoV1 = EffectInfoV1 {
    abi: SLOOPER_EFFECT_ABI, name: c"t".as_ptr(), author: core::ptr::null(),
    description: core::ptr::null(), n_params: 0, params: core::ptr::null(),
    create, destroy, process,
};
#[no_mangle]
pub extern "C" fn slooper_effect_info() -> *const EffectInfoV1 { &DESC }
"#;
        let gui_fns = r#"
extern "C" fn gcreate(_sr: f64) -> *mut core::ffi::c_void { core::ptr::null_mut() }
extern "C" fn gdraw(_g: *mut core::ffi::c_void, _s: *mut core::ffi::c_void,
    _f: *const GuiFrameV1, _a: *const GuiApiV1) {}
extern "C" fn gdestroy(_g: *mut core::ffi::c_void) {}
pub static GUI: EffectGuiV1 = EffectGuiV1 {
    abi: ABI_CONST, want_width: 100.0, want_height: 100.0,
    create: gcreate, draw: gdraw, destroy: gdestroy,
};
#[no_mangle]
pub extern "C" fn slooper_effect_gui() -> *const EffectGuiV1 { &GUI }
"#;
        let dir = temp_dir("gui");
        std::fs::write(dir.join(API_FILE), API_SRC).unwrap();
        std::fs::write(dir.join("plain.rs"), minimal_audio).unwrap();
        std::fs::write(
            dir.join("guied.rs"),
            format!("const ABI_CONST: u32 = SLOOPER_EFFECT_GUI_ABI;\n{minimal_audio}{gui_fns}"),
        )
        .unwrap();
        std::fs::write(
            dir.join("badgui.rs"),
            format!("const ABI_CONST: u32 = 99;\n{minimal_audio}{gui_fns}"),
        )
        .unwrap();
        let mut reg = Registry::open(dir.clone());
        reg.rescan();
        let stems = reg.stems();
        assert!(
            stems.contains(&"plain".to_string()) && stems.contains(&"guied".to_string()),
            "{:?}",
            reg.items()
                .iter()
                .map(|i| (&i.stem, &i.error))
                .collect::<Vec<_>>()
        );
        assert!(
            reg.gui("plain").is_none(),
            "no GUI symbol must mean auto window"
        );
        assert!(
            reg.gui("guied").is_some(),
            "valid GUI symbol must produce a handle"
        );
        let err = reg
            .items()
            .iter()
            .find(|i| i.stem == "badgui")
            .and_then(|i| i.error.clone())
            .unwrap();
        assert!(err.contains("GUI ABI"), "{err}");
        // Size hint falls back when the effect leaves it at zero.
        drop(reg);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn v19_seed_adds_missing_stock_effects_to_existing_folder() {
        // A user folder that predates the compressor/chorus drop must gain
        // them on next launch: stock names are app-owned, so seeding no
        // longer stops at "folder already has stuff".
        let dir = temp_dir("v19_seed");
        std::fs::write(dir.join("my_thing.rs"), "// user file\nfn main(){}\n").unwrap();
        seed_api(&dir);
        for name in ["compressor.rs", "chorus.rs", API_FILE] {
            assert!(
                dir.join(name).exists(),
                "{name} must be seeded into a pre-existing folder"
            );
        }
        assert!(
            dir.join("my_thing.rs").is_file(),
            "user files are untouched"
        );
        assert!(
            !dir.join("template.rs").exists(),
            "template stays fresh-folder-only"
        );
        // Second seed is a no-op: no .bak churn when content already matches.
        seed_api(&dir);
        assert!(!dir.join("compressor.rs.bak").exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn broken_scripts_are_reported_not_fatal() {
        let dir = temp_dir("broken");
        std::fs::write(dir.join("ok.rs"), TEMPLATE_SRC).unwrap();
        std::fs::write(dir.join("broken.rs"), "fn main() { this is not rust }").unwrap();
        std::fs::write(dir.join("noinfo.rs"), "// compiles, but exports nothing\n").unwrap();
        let mut reg = Registry::open(dir.clone()).real_builds();
        reg.rescan();
        // A missing compiler is an environment issue, not a code bug.
        if !rustc_available() {
            assert!(reg
                .items()
                .iter()
                .all(|i| i.error.as_deref().unwrap_or("").contains("rustc")));
            std::fs::remove_dir_all(&dir).ok();
            return;
        }
        let mut want: Vec<String> = EXAMPLES
            .iter()
            .map(|(n, _)| n.trim_end_matches(".rs").to_string())
            .collect();
        want.push("ok".to_string());
        want.sort();
        assert_eq!(reg.stems(), want);
        let errs: HashMap<_, _> = reg
            .items()
            .iter()
            .map(|i| (i.stem.clone(), i.error.clone().unwrap_or_default()))
            .collect();
        assert!(
            errs["broken"].contains("compile failed"),
            "{}",
            errs["broken"]
        );
        assert!(
            errs["noinfo"].contains("slooper_effect_info"),
            "{}",
            errs["noinfo"]
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// v13 R2 AC2.3: DC-carrying transients must not leave a wash. Drum
    /// impacts, finger snaps and fast note changes carry DC/sub-20 Hz
    /// energy; every comb in the FDN runs feedback up to 0.95 (≈20 dB gain
    /// at DC) and both wet feeds copy the dry signal, so before the wet-path
    /// DC blockers a click train left ~-43 dBFS of DC-heavy residue THREE
    /// SECONDS after the sound ended — the audible "static" users reported
    /// after abrupt input changes. Cathedral params, DC-biased half-sine
    /// clicks: the tail must return to silence.
    #[test]
    fn v13_space_echo_dc_transients_leave_no_wash() {
        if !rustc_available() {
            return;
        }
        let dir = temp_dir("v13dcwash");
        let mut reg = Registry::open(dir.clone());
        reg.rescan();
        // Cathedral: echo low, verb full, decay 0.95 (worst DC gain).
        let cath = [
            0.32f32, 0.5, 2200.0, 0.25, 0.14, 0.95, 1500.0, 0.7, 0.9, 0.18, 1.0,
        ];
        let inst = reg
            .create_instance("space_echo", 48000.0, &cath)
            .expect("echo instance");
        let mut out: Vec<f32> = Vec::with_capacity(8 * 48000);
        for s in 0..8 * 48000 {
            let mut x = 0.0f32;
            if s < 2 * 48000 {
                let off = (s % 12000) as f32; // one impact every 250 ms
                if off < 288.0 {
                    x = (-off / 38.0).exp()
                        * (2.0 * std::f32::consts::PI * 120.0 * off / 48000.0).sin();
                }
            }
            out.push(inst.process_private(x));
        }
        let win = |a: usize, b: usize| -> (f32, f32) {
            let t = &out[a * 48000..b * 48000];
            let n = t.len() as f32;
            let mean = t.iter().sum::<f32>() / n;
            let rms = (t.iter().map(|v| v * v).sum::<f32>() / n).sqrt();
            (mean, rms)
        };
        // The room must still be ALIVE just after the last click.
        let (_, alive) = win(2, 3);
        assert!(alive > 1e-4, "wet tail vanished too (rms {alive})");
        // 4 s after the sound ended: no DC, no wash. (Pre-fix this window
        // measured mean +0.0064 / rms 0.0070 — 30x over both bounds.)
        let (mean, rms) = win(4, 6);
        assert!(mean.abs() < 2e-4, "tail DC after transients: {mean}");
        assert!(rms < 5e-4, "tail wash after transients: rms {rms}");
        drop(reg);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// v14 user report: after v0.13 killed the DC wash, bright presets still
    /// answered every drum impact / snap with HIGH-PITCHED glitches around
    /// the transient — the room kept receiving the raw edge of the input
    /// (dry + echo copies at full tone brightness), the echo line re-injected
    /// the stored click into the comb bank at each round-trip, and the wet
    /// tap's DC blocker re-differentiated its edge on every repeat. Fixes:
    /// the room is now fed from the DAMPED loop state through an air-roll
    /// cap, the DC blocker lives inside the loop (plain-copy tap), and the
    /// comb bank carries air absorption.
    ///
    /// Pin: three deterministic white-noise snaps (LCG — bit-exact across
    /// runs) through the brightest shipped preset; per-snap HF (first-
    /// difference) energy in the 10–60 ms and 150–300 ms post-snap windows.
    /// Pre-fix the same windows measured −67.9 dBFS and −34.4 dBFS (worst
    /// snap) — ~5–10 dB of high-pitched residue per impact. Thresholds sit
    /// between: passes at −77.7/−40.4, fails the old build by ≥4.6 dB.
    #[test]
    fn v14_space_echo_snap_glitch_quiet_bright_room() {
        if !rustc_available() {
            return;
        }
        let dir = temp_dir("v14snapglitch");
        let mut reg = Registry::open(dir.clone());
        reg.rescan();
        // Brightest flavor: tone 8000, damp 15000, decay 0.9, verb 0.65.
        // v133 retarget: this pin predates the damp-law fix — under the
        // OLD inverted wiring damp=1100 WAS the bright extreme (loop
        // coefficient 1−one_c(1100)≈0.134). 15000 is the true-Hz
        // equivalent (one_c(15000)≈0.140), so the −73/−38.5 dBFS
        // calibration holds across the law change.
        let bright = [
            0.38f32, 0.62, 8000.0, 0.35, 0.55, 0.9, 15000.0, 1.9, 0.65, 0.3, 1.0,
        ];
        let inst = reg
            .create_instance("space_echo", 48000.0, &bright)
            .expect("bright room instance");
        let sr = 48000usize;
        let hits: [usize; 3] = [600usize, 1800, 3000].map(|ms| ms * sr / 1000);
        let mut out: Vec<f32> = Vec::with_capacity(55 * sr / 10);
        let mut s = 12345u64;
        for i in 0..55 * sr / 10 {
            let mut x = 0.0f32;
            for &h in &hits {
                if i >= h {
                    let off = i - h;
                    if off < sr / 1667 {
                        // 0.6 ms white-noise snap (LCG, deterministic — same
                        // recurrence as the offline probe that set the bounds)
                        s = s.wrapping_mul(1103515245).wrapping_add(12345) & 0x7FFF_FFFF;
                        x += 0.5 * ((s as f32 / 0x7FFF_FFFF as f32) * 2.0 - 1.0);
                    }
                    if off < sr / 20 {
                        x += 0.6
                            * (-(off as f32) / (0.006 * sr as f32)).exp()
                            * (2.0 * std::f32::consts::PI * 52.0 * off as f32 / sr as f32).sin();
                    }
                }
            }
            out.push(inst.process_private(x));
        }
        let hf_db = |a: usize, b: usize| -> f64 {
            let t = &out[a..b];
            let e: f64 = t[1..]
                .iter()
                .zip(&t[..t.len() - 1])
                .map(|(u, v)| (*u as f64 - *v as f64).powi(2))
                .sum::<f64>()
                / (t.len() - 1) as f64;
            10.0 * e.max(1e-18).log10()
        };
        for &h in &hits[1..] {
            // Skip the first snap: the room starts cold there.
            let early = hf_db(h + sr / 100, h + sr * 6 / 100);
            let plateau = hf_db(h + sr * 15 / 100, h + sr * 3 / 10);
            assert!(
                early < -73.0,
                "post-snap fizz 10-60 ms too bright: {early:.1} dBFS"
            );
            assert!(
                plateau < -38.5,
                "snap plateau 150-300 ms too bright: {plateau:.1} dBFS"
            );
        }
        // The room must still be ALIVE: broadband tail after the last snap.
        let tail = &out[7 * sr / 2..9 * sr / 2];
        let rms = (tail.iter().map(|v| (*v as f64) * (*v as f64)).sum::<f64>() / tail.len() as f64)
            .sqrt();
        assert!(rms > 5e-6, "bright room tail vanished: rms {rms:.2e}");
        drop(reg);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// v14 companion pin for the FAST bright echo (0.15 s, feedback 0.90,
    /// tone 8 kHz) — the dub-style setting where every round-trip re-reads
    /// the stored snap edge and, pre-fix, re-injected it into the comb bank
    /// at full brightness: post-snap HF settled into a bright tick flutter
    /// at the echo period (machine-gun "brrt" after each impact). Fed from
    /// the damped loop state now, so the repeats enter the room as dark as
    /// they audibly decay. Pre-fix windows measured −37.0 / −55.1 dBFS;
    /// post-fix −48.2 / −65.7 — thresholds split the difference with ≥3 dB
    /// margin on both sides.
    #[test]
    fn v14_space_echo_fast_echo_no_tick_flutter() {
        if !rustc_available() {
            return;
        }
        let dir = temp_dir("v14tickflutter");
        let mut reg = Registry::open(dir.clone());
        reg.rescan();
        let fast = [
            // v133: damp 16000 (slider max) is the true-Hz near-equivalent
            // of the old inverted damp=900 (1−one_c(900)≈0.111 vs
            // one_c(16000)≈0.123 at 48k) — the calibration carries over
            // on the safe side of every HF ceiling.
            0.15f32, 0.9, 8000.0, 0.5, 0.6, 0.85, 16000.0, 1.5, 0.6, 0.35, 1.0,
        ];
        let inst = reg
            .create_instance("space_echo", 48000.0, &fast)
            .expect("fast echo instance");
        let sr = 48000usize;
        let hits: [usize; 2] = [600usize, 2200].map(|ms| ms * sr / 1000);
        let mut out: Vec<f32> = Vec::with_capacity(5 * sr);
        let mut s = 12345u64;
        for i in 0..5 * sr {
            let mut x = 0.0f32;
            for &h in &hits {
                if i >= h {
                    let off = i - h;
                    if off < sr / 1667 {
                        s = s.wrapping_mul(1103515245).wrapping_add(12345) & 0x7FFF_FFFF;
                        x += 0.5 * ((s as f32 / 0x7FFF_FFFF as f32) * 2.0 - 1.0);
                    }
                    if off < sr / 20 {
                        x += 0.6
                            * (-(off as f32) / (0.006 * sr as f32)).exp()
                            * (2.0 * std::f32::consts::PI * 52.0 * off as f32 / sr as f32).sin();
                    }
                }
            }
            out.push(inst.process_private(x));
        }
        let hf_db = |a: usize, b: usize| -> f64 {
            let t = &out[a..b];
            let e: f64 = t[1..]
                .iter()
                .zip(&t[..t.len() - 1])
                .map(|(u, v)| (*u as f64 - *v as f64).powi(2))
                .sum::<f64>()
                / (t.len() - 1) as f64;
            10.0 * e.max(1e-18).log10()
        };
        let h0 = hits[1];
        let w1 = hf_db(h0 + 3 * sr / 10, h0 + 6 * sr / 10);
        let w2 = hf_db(h0 + 6 * sr / 10, h0 + 16 * sr / 10);
        assert!(
            w1 < -44.0,
            "post-snap flutter window 1 too bright: {w1:.1} dBFS"
        );
        assert!(
            w2 < -62.0,
            "post-snap flutter window 2 too bright: {w2:.1} dBFS"
        );
        drop(reg);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn user_presets_folder_prefix_and_roundtrip() {
        let dir = std::env::temp_dir().join(format!("sp-userpresets-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let d = ensure_user_presets_dir(&dir).unwrap();
        assert!(d.is_dir());
        assert_eq!(
            d.file_name().unwrap(),
            std::ffi::OsStr::new(USER_PRESET_DIR)
        );
        // Ownership by prefix: only `{stem}-*.json` files belong to a plugin.
        std::fs::write(d.join("space_echo-Warm Room.json"), "{}").unwrap();
        std::fs::write(d.join("space_echo-Cathedral Big.json"), "{}").unwrap();
        std::fs::write(d.join("parametric_eq-Warm Room.json"), "{}").unwrap();
        std::fs::write(d.join("space_echo-notes.txt"), "").unwrap();
        std::fs::write(d.join("unowned.json"), "").unwrap();
        std::fs::write(d.join("space_echo-X.json"), "{}").unwrap();
        assert_eq!(
            list_user_presets(&dir, "space_echo"),
            vec!["Cathedral Big", "Warm Room", "X"]
        );
        assert_eq!(list_user_presets(&dir, "parametric_eq"), vec!["Warm Room"]);
        assert_eq!(list_user_presets(&dir, "nope"), Vec::<String>::new());

        // JSON round trip: numbers out and back, plugin/name never leak as params.
        let params = vec![
            ("time".to_string(), 0.32f32),
            ("damp".to_string(), 1500.0),
            ("tiny".to_string(), -2.5e-3),
        ];
        let j = preset_to_json("space_echo", "Warm Room", &params).unwrap();
        let path = user_preset_path(&dir, "space_echo", "Warm Room");
        std::fs::write(&path, &j).unwrap();
        let back = preset_from_json(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(back.len(), 3, "{j}");
        assert!((back[0].1 - 0.32).abs() < 1e-6);
        assert!((back[1].1 - 1500.0).abs() < 1e-3);
        assert!((back[2].1 + 0.0025).abs() < 1e-9);
        assert!(!back.iter().any(|(k, _)| k == "plugin" || k == "name"));

        // Non-finite values must not be written at all.
        assert!(preset_to_json("x", "y", &[("bad".to_string(), f32::NAN)]).is_err());

        // Name sanitizing: no traversal, no hidden files, unicode-safe.
        assert_eq!(sanitize_preset_name("../../evil"), "evil");
        assert_eq!(sanitize_preset_name("  My/Room 2  "), "My-Room 2");
        assert_eq!(sanitize_preset_name("///"), "preset");
        assert_eq!(sanitize_preset_name("Warm Room ★"), "Warm Room");

        // Delete, and idempotent delete of a gone file.
        delete_user_preset(&dir, "space_echo", "Warm Room").unwrap();
        assert_eq!(
            list_user_presets(&dir, "space_echo"),
            vec!["Cathedral Big", "X"]
        );
        delete_user_preset(&dir, "space_echo", "Warm Room").unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ===================== v0.10 acceptance pins =====================

    /// AC5.1: default EQ presets ship with the program (no user files) and
    /// are well-formed: named, 26 labeled values, finite, in range.
    #[test]
    fn v10_eq_ships_default_presets() {
        let defs = builtin_presets("parametric_eq");
        let names: Vec<&str> = defs.iter().map(|(n, _)| *n).collect();
        assert!(
            names.contains(&"Radio filter"),
            "radio filter preset missing: {names:?}"
        );
        assert!(
            names.contains(&"Concert hall"),
            "concert hall preset missing: {names:?}"
        );
        assert!(defs.len() >= 5, "a decent starter set: {names:?}");
        for (name, pairs) in &defs {
            assert!(!pairs.is_empty(), "{name}: empty param list");
            let mut labels: Vec<&str> = pairs.iter().map(|(l, _)| *l).collect();
            labels.sort_unstable();
            labels.dedup();
            assert_eq!(labels.len(), pairs.len(), "{name}: labels unique");
            for (label, v) in pairs {
                assert!(v.is_finite(), "{name}/{label} not finite");
                if label.ends_with("type") {
                    assert!((0.0..=7.0).contains(v), "{name}/{label} bad type {v}");
                }
            }
        }
        // v0.13: the echo+reverb rooms shipped with the program too (they
        // used to live only in the script's canvas; now the whole family is
        // seeded into the user preset folder).
        let se = builtin_presets("space_echo");
        assert_eq!(se.len(), 5, "five shipped rooms: {se:?}");
        assert_eq!(
            se[0].1.len(),
            12,
            "every room sets all twelve params (tier 5 appended width)"
        );
    }

    /// AC5.2: a default preset lands on a REAL compiled EQ instance —
    /// applying "Radio filter" must visibly crush the low end it promises.
    #[test]
    #[ignore = "slow-tier: wall-clock heavy (script-compile/render)"]
    fn v10_default_preset_lands_on_the_chain() {
        if !rustc_available() {
            return;
        }
        let dir = temp_dir("v10-eqpreset");
        let mut reg = Registry::open(dir.clone());
        reg.rescan();
        let desc = reg.desc("parametric_eq").expect("desc").clone();

        let measure = |apply: bool, freq: f32| -> f32 {
            let inst = reg
                .create_instance("parametric_eq", 48_000.0, &[])
                .expect("eq");
            if apply {
                let (_, pairs) = builtin_presets("parametric_eq")
                    .into_iter()
                    .find(|(n, _)| *n == "Radio filter")
                    .unwrap();
                // Exactly the fxgui label lookup (clamped, unknown skipped).
                for (label, v) in &pairs {
                    if let Some((k, p)) = desc
                        .params
                        .iter()
                        .enumerate()
                        .find(|(_, p)| p.label == *label)
                    {
                        inst.set_param(k, v.clamp(p.min, p.max));
                    }
                }
            }
            // Let coefficient glide settle, then measure.
            let mut rms = 0.0f64;
            let n = 48_000usize / 2;
            for i in 0..n {
                let t = i as f32 / 48_000.0;
                let s = (t * freq * std::f32::consts::TAU).sin() * 0.5;
                let y = inst.process_private(s);
                if i > n / 2 {
                    rms += (y as f64) * (y as f64);
                }
            }
            (rms / ((n / 2) as f64)).sqrt() as f32
        };

        let flat_lo = measure(false, 100.0);
        let radio_lo = measure(true, 100.0);
        let radio_hi = measure(true, 1200.0);
        assert!(flat_lo > 0.2, "flat EQ passes 100 Hz (got {flat_lo})");
        assert!(
            radio_lo < flat_lo / 4.0,
            "radio filter must gut 100 Hz: flat {flat_lo} vs {radio_lo}"
        );
        assert!(
            radio_hi > radio_lo * 4.0,
            "…while keeping presence band (got {radio_hi})"
        );
        drop(reg);
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ===================== v0.13 acceptance pins =====================

    /// AC1.1/AC1.2/AC1.5: factory presets are ordinary files in the USER
    /// preset folder after seeding — same list, same loader, same delete —
    /// and the seeding obeys the ownership rule: seeded ONCE, then the
    /// folder is user territory (edits and deletions survive everything).
    #[test]
    fn v13_fx_factory_presets_merge_into_user_folder() {
        let dir = temp_dir("v13seedpresets");
        // AC1.1: prepare_effects_dir (the launch path) seeds factory AND
        // user presets into one folder, and one list shows every name.
        std::env::set_var("SLOOPER_EFFECTS_DIR", &dir);
        let dir = prepare_effects_dir(None);
        let names = list_user_presets(&dir, "parametric_eq");
        for want in [
            "Radio filter",
            "Concert hall",
            "Podcast voice",
            "Bass boost",
            "Lo-fi tape",
            "Treble sparkle",
        ] {
            assert!(
                names.iter().any(|n| n == want),
                "factory '{want}' not in the preset list: {names:?}"
            );
        }
        assert_eq!(
            list_user_presets(&dir, "space_echo").len(),
            5,
            "five rooms listed"
        );
        // AC1.2: a seeded file is real, parseable, and loads through the
        // ordinary user-preset loader path.
        let p = user_preset_path(&dir, "parametric_eq", "Podcast voice");
        let parsed = preset_from_json(&std::fs::read_to_string(&p).unwrap()).unwrap();
        assert_eq!(parsed.len(), 26, "one value per EQ param");
        assert!(parsed
            .iter()
            .any(|(l, v)| l == "B3 gain" && (*v - 3.0).abs() < 1e-6));
        // A user preset saved under a NEW name joins the same list.
        std::fs::write(
            user_preset_path(&dir, "parametric_eq", "My thing"),
            "{\"params\":{\"mix\":0.5}}",
        )
        .unwrap();
        let after = list_user_presets(&dir, "parametric_eq");
        assert!(
            after.contains(&"My thing".to_string()) && after.contains(&"Bass boost".to_string())
        );

        // AC1.5 ownership: after the one-time seed NOTHING is rewritten and
        // NOTHING is re-added — user edits and deletions are permanent…
        std::fs::write(&p, "{\"params\":{\"mix\":0.25}}").unwrap();
        delete_user_preset(&dir, "parametric_eq", "Bass boost").unwrap();
        assert_eq!(
            seed_builtin_presets(&dir),
            0,
            "seeded folder is never re-touched"
        );
        assert_eq!(prepare_effects_dir(None), dir, "launch path is idempotent");
        std::env::remove_var("SLOOPER_EFFECTS_DIR");
        assert!(
            std::fs::read_to_string(&p).unwrap().contains("0.25"),
            "user edit was rewritten"
        );
        assert!(!list_user_presets(&dir, "parametric_eq").contains(&"Bass boost".to_string()));
        // …while a brand-new folder (no marker) does get the starter set,
        // and an existing hand-written file under a factory name survives.
        let dir2 = temp_dir("v13seedpresets2");
        std::fs::create_dir_all(user_presets_dir(&dir2)).unwrap();
        std::fs::write(
            user_preset_path(&dir2, "parametric_eq", "Bass boost"),
            "{\"params\":{\"mix\":0.7}}",
        )
        .unwrap();
        assert_eq!(
            seed_builtin_presets(&dir2),
            11,
            "12 factory presets minus the hand-written one"
        );
        assert_eq!(
            std::fs::read_to_string(user_preset_path(&dir2, "parametric_eq", "Bass boost"))
                .unwrap(),
            "{\"params\":{\"mix\":0.7}}",
            "a hand-made file under a factory name must never be overwritten"
        );
        // A foreign file in the folder is never touched either.
        std::fs::write(user_presets_dir(&dir).join("other-thing.json"), "x").unwrap();
        seed_builtin_presets(&dir);
        assert_eq!(
            std::fs::read_to_string(user_presets_dir(&dir).join("other-thing.json")).unwrap(),
            "x"
        );
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&dir2);
    }

    #[test]
    fn factory_preset_docs_point_at_live_sections() {
        // The preset pointer users actually read — the `.factory-seeded`
        // marker text — must cite a doc file that carries a "Presets"
        // section. PLUGINS.md never had one (t_51543b0e); the real section
        // is docs/USAGE.md § "Presets", same citation as `builtin_presets`.
        let dir = temp_dir("presetdocs");
        assert!(seed_builtin_presets(&dir) > 0);
        let marker = std::fs::read_to_string(user_presets_dir(&dir).join(FACTORY_SEED_MARKER))
            .expect("marker file written by seed");
        assert!(
            marker.contains("docs/USAGE.md (Presets)"),
            "marker hint lost its pointer: {marker}"
        );
        assert!(
            !marker.contains("PLUGINS.md"),
            "marker must not cite PLUGINS.md (it has no Presets section)"
        );
        // The cited doc must really carry the section — read the SHIPPED
        // file, not a copy of the string.
        let usage = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("docs")
                .join("USAGE.md"),
        )
        .unwrap();
        assert!(usage.contains("### Presets"), "USAGE.md lost its Presets heading");
        // And the recovery the FACTORY_SEED_MARKER doc-comment promises
        // must be documented there, naming the marker file itself.
        assert!(
            usage.contains(FACTORY_SEED_MARKER),
            "USAGE.md must document the {FACTORY_SEED_MARKER} recovery"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bundled_effects_produce_sound() {
        // Headless "did it actually change audio" gate for the native-suite
        // tier (docs/EFFECT-SUITE.md): every bundled effect runs a fixed
        // fixture (tone + percussive bursts) through the REAL loader as a
        // private instance at default params. Output must stay finite and
        // in range, and must not be silent — the compile+load tests prove
        // validity; this proves audible intent.
        if !rustc_available() {
            return;
        }
        let dir = temp_dir("render");
        // The convolver scans a folder at create — keep it in the sandbox.
        std::env::set_var("SLOOPER_IMPULSES_DIR", dir.join("impulses"));
        let mut reg = Registry::open(dir.clone());
        reg.rescan();
        let sr = 44100.0f64;
        let n = 22050usize;
        let fixture: Vec<f32> = (0..n)
            .map(|i| {
                let t = i as f32 / sr as f32;
                let env = if i < n / 4 { 0.9 } else { 0.3 };
                env * (core::f32::consts::TAU * 220.0 * t).sin()
                    + if i % 7350 < 300 {
                        0.5 * (core::f32::consts::TAU * 4400.0 * t).sin()
                    } else {
                        0.0
                    }
            })
            .collect();
        for (name, _) in EXAMPLES {
            let stem = name.trim_end_matches(".rs");
            let inst = reg
                .create_instance(stem, sr, &[])
                .unwrap_or_else(|| panic!("{stem}: no instance"));
            let mut peak = 0.0f32;
            let mut energy = 0.0f64;
            for &x in &fixture {
                let y = inst.process_private(x);
                assert!(y.is_finite(), "{stem}: produced {y}");
                peak = peak.max(y.abs());
                energy += (y as f64) * (y as f64);
            }
            let rms = (energy / n as f64).sqrt();
            assert!(peak <= 4.0, "{stem}: peak {peak} out of range");
            assert!(
                rms > 1e-5,
                "{stem}: silent output at default params (rms {rms})"
            );
            drop(inst);
        }
        // Sidechain path: the v2 entry must run with a live key signal.
        // v207: the sweep put the stock dynamics + wah on the same feed
        // (and delay's duck on the stereo sc arg) — same probe for all.
        for stem in [
            "sidechain_comp",
            "vocoder",
            "compressor",
            "limiter",
            "multiband",
            "vfilter",
            "delay",
        ] {
            let inst = reg
                .create_instance(stem, sr, &[])
                .unwrap_or_else(|| panic!("{stem}: no instance"));
            for (i, &x) in fixture.iter().take(4410).enumerate() {
                let sc = if i < 2200 { x } else { 0.0 };
                let y = unsafe { inst.call_sample_sc(x, &[0.0; MAX_PARAMS], sc) };
                assert!(y.is_finite(), "{stem}: sc path produced {y}");
            }
            drop(inst);
        }
        // Tier-3 STEREO path: every bundled v3 script must (a) run the
        // pair path without NaN, (b) stay non-silent, and (c) actually
        // DECORRELATE a one-sided pulse — ol != or is the whole point.
        let mut st_checked = 0;
        for (name, _) in EXAMPLES {
            let stem = name.trim_end_matches(".rs");
            let Some(d) = reg.desc(stem) else { continue };
            if !d.stereo {
                continue;
            }
            st_checked += 1;
            let inst = reg
                .create_instance(stem, sr, &[])
                .unwrap_or_else(|| panic!("{stem}: no instance"));
            // Seed the DEFAULT slider values (a zeroed param array would
            // legitimately mute any effect whose gain defaults > 0).
            let d = reg.desc(stem).unwrap();
            let mut dp = [0.0f32; MAX_PARAMS];
            for (k, pd) in d.params.iter().enumerate() {
                dp[k] = pd.default;
            }
            let (mut peak, mut depro, mut energy) = (0.0f32, 0.0f64, 0.0f64);
            for (i, &x) in fixture.iter().enumerate() {
                // Left-only feed, with occasional right content too so
                // internal side-branches (delay lines) see both rails.
                let (l, r) = if i % 7000 < 3500 {
                    (x, 0.0)
                } else {
                    (x * 0.5, x)
                };
                // Tier-5b: feed a LIVE key — a v3 script that wants the
                // sidechain (vocoder) reads the `sc` arg of process_st,
                // and sc=0 legitimately mutes it (silent-modulator design),
                // which is NOT the decorrelation gate's business.
                let (ol, or) = unsafe { inst.call_sample_st(l, r, &dp, x) };
                assert!(ol.is_finite() && or.is_finite(), "{stem}: st path NaN");
                peak = peak.max(ol.abs()).max(or.abs());
                let d = (ol - or) as f64;
                depro += d * d;
                energy += (ol as f64).powi(2) + (or as f64).powi(2);
            }
            let rms = (energy / (2 * n) as f64).sqrt();
            assert!(peak <= 4.0, "{stem}: st peak {peak} out of range");
            assert!(rms > 1e-5, "{stem}: st path silent (rms {rms})");
            let decor = (depro / n as f64).sqrt();
            assert!(
                decor > 1e-3,
                "{stem}: st path never decorrelated L/R ({decor})"
            );
            drop(inst);
        }
        assert!(
            st_checked >= 11,
            "expected the v3 spread/autopan/chorus/delay/space_echo/phaser/flanger/shifter/gater/vocoder/pitchshft to load as stereo, got {st_checked}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Tier-4 regression (docs/EFFECT-SUITE.md rework log): tier-1 delay and
    /// flanger `read_lin` indexed the ring at ABSOLUTE slots, and the
    /// chorus feedback chased its own filter state — all three compiled,
    /// loaded and passed the non-silence gate while producing NO usable
    /// delay/feedback (an impulse came out as dry + a faint smear; RMS
    /// gates are blind to a starved feedback loop). This pin feeds an
    /// impulse / noise burst and demands real echo structure: delay
    /// places discrete echoes with the right decay ratio at its default
    /// 320 ms, the chorus feedback sustains the tail long after the
    /// input is gone, the flanger comb rings, and the ping-pong right
    /// ear echo arrives a fraction of a repeat LATE.
    #[test]
    #[ignore = "slow-tier: wall-clock heavy (script-compile/render)"]
    fn tier4_feedback_loops_ring() {
        if !rustc_available() {
            return;
        }
        let dir = temp_dir("t4fbk");
        let mut reg = Registry::open(dir.clone());
        for (name, src) in EXAMPLES {
            std::fs::write(dir.join(name), *src).unwrap();
        }
        reg.rescan();
        let sr = 48000.0f64;
        let n = (sr * 1.25) as usize;

        // ---- delay: the default 320 ms slider = real decaying echoes ----
        let inst = reg.create_instance("delay", sr, &[]).expect("delay inst");
        let mut y = Vec::with_capacity(n);
        for i in 0..n {
            y.push(inst.process_private(if i == 100 { 1.0 } else { 0.0 }));
        }
        let win_peak = |a: f64, b: f64, y: &[f32]| -> f32 {
            y[(100.0 + a) as usize..(100.0 + b) as usize]
                .iter()
                .fold(0.0f32, |m, v| m.max(v.abs()))
        };
        let dry = win_peak(0.0, 20.0, &y);
        let t = 0.32 * sr; // default time = 320 ms
        let e1 = win_peak(t - 500.0, t + 500.0, &y);
        let e2 = win_peak(2.0 * t - 500.0, 2.0 * t + 500.0, &y);
        assert!(dry > 0.5, "delay dry click missing ({dry})");
        assert!(
            e1 > dry * 0.15 && e1 < dry * 0.6,
            "delay echo1 not at the 320 ms default (peak {e1}, dry {dry})"
        );
        let ratio = e2 / e1.max(1e-6);
        assert!(
            ratio > 0.25 && ratio < 0.85,
            "delay echo2/echo1 ratio {ratio} off the 0.55-feedback decay"
        );
        drop(inst);

        // ---- delay ping-pong (v3): the R echo lags pp * 320 ms --------
        let inst = reg
            .create_instance("delay", sr, &[])
            .expect("delay st inst");
        let mut dp = [0.0f32; MAX_PARAMS];
        for (k, pd) in reg.desc("delay").unwrap().params.iter().enumerate() {
            dp[k] = pd.default;
        }
        let (mut yl, mut yr) = (Vec::new(), Vec::new());
        for i in 0..n {
            let (l, r) =
                unsafe { inst.call_sample_st(if i == 100 { 1.0 } else { 0.0 }, 0.0, &dp, 0.0) };
            yl.push(l);
            yr.push(r);
        }
        drop(inst);
        let r_lag = win_peak(1.7 * t - 600.0, 1.7 * t + 600.0, &yr);
        let r_ontime = win_peak(t + 600.0, 1.7 * t - 700.0, &yr);
        assert!(r_lag > 0.02, "ping-pong R echo never arrived ({r_lag})");
        assert!(
            r_lag > r_ontime * 2.5,
            "R echo is NOT late: lag-window {r_lag} vs on-time-window {r_ontime}"
        );

        // ---- chorus feedback is ALIVE (tier-1: dead code, always 0) ----
        let burst_rms_after = |fb: f32| -> f64 {
            let p = [0.8, 3.5, 12.0, fb, 5500.0, 1.0, 1.0, 1.0, 1.0];
            let inst = reg.create_instance("chorus", sr, &p).expect("chorus inst");
            let mut e = 0.0f64;
            let m = (sr * 1.0) as usize;
            for i in 0..m {
                let x = if i < (sr * 0.2) as usize {
                    let h = (i as u32).wrapping_mul(2654435761);
                    ((h as f32 / u32::MAX as f32) * 2.0 - 1.0) * 0.6
                } else {
                    0.0
                };
                let y = inst.process_private(x);
                if i > (sr * 0.55) as usize {
                    e += (y as f64) * (y as f64);
                }
            }
            drop(inst);
            (e / (m - (sr * 0.55) as usize) as f64).sqrt()
        };
        let lo = burst_rms_after(0.0);
        let hi = burst_rms_after(0.85);
        assert!(
            hi > 5e-7 && hi > lo * 50.0,
            "chorus feedback does not sustain a tail (fb0 {lo}, fb0.85 {hi})"
        );

        // ---- flanger comb rings with feedback --------------------------
        let burst_rms_fl = |fb: f32| -> f64 {
            let p = [0.22, 0.7, 1.8, fb, 3.0, 0.5, 1.0];
            let inst = reg
                .create_instance("flanger", sr, &p)
                .expect("flanger inst");
            let mut e = 0.0f64;
            let m = (sr * 1.0) as usize;
            for i in 0..m {
                let x = if i < (sr * 0.4) as usize {
                    let h = (i as u32).wrapping_mul(2654435761);
                    ((h as f32 / u32::MAX as f32) * 2.0 - 1.0) * 0.6
                } else {
                    0.0
                };
                let y = inst.process_private(x);
                // Ring window: 20..60 ms after the burst ends — a 1.8 ms
                // comb at 0.9 is down 20 dB/20 ms, so the LATE window a
                // long-delay script would use would see only silence.
                if i > (sr * 0.42) as usize && i < (sr * 0.46) as usize {
                    e += (y as f64) * (y as f64);
                }
            }
            drop(inst);
            (e / ((sr * 0.46) as usize - (sr * 0.42) as usize) as f64).sqrt()
        };
        let flo = burst_rms_fl(0.0);
        let fhi = burst_rms_fl(0.9);
        assert!(
            fhi > 1e-6 && fhi > flo * 20.0,
            "flanger feedback comb does not ring (fb0 {flo}, fb0.9 {fhi})"
        );
        // Sabotage-proof absolute: with the tier-1 absolute read the tap
        // never contained the impulse (impulse lands at slot 100, the tap
        // reads slot ~86) — the wet was EXACTLY zero. Demand real energy.
        {
            let p = [0.22f32, 0.7, 1.8, 0.9, 3.0, 0.5, 1.0];
            let inst = reg.create_instance("flanger", sr, &p).expect("flanger imp");
            let mut e = 0.0f64;
            for i in 0..(sr * 0.2) as usize {
                let y = inst.process_private(if i == 1000 { 1.0 } else { 0.0 });
                if i > (sr * 0.03) as usize {
                    e += (y as f64) * (y as f64);
                }
            }
            drop(inst);
            let late = (e / ((sr * 0.2) as usize - (sr * 0.03) as usize) as f64).sqrt();
            assert!(
                late > 1e-5,
                "flanger impulse leaves no comb ringing 30 ms late ({late})"
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// v125 regression (card t_d201dfe7): the v3 STEREO dry paths of the
    /// two flagship stock FX mis-reconstructed the mid/side pair. The
    /// chorus dropped the side from L and ADDED it to R — the dry R
    /// literally was the LEFT input, so a hard-R source vanished from
    /// the right channel; the delay added an UNSCALED `side` to R, so
    /// dry content leaked into R even at mix = 1.0. Both headers had
    /// promised the opposite ("the dry keeps its real (l, r)"). Mono
    /// pins are blind to the whole class (side = 0), so this pin drives
    /// real pairs: hard-L, hard-R and a decorrelated noise pair at
    /// mix = 0 must be frame-exact identity (mix = 0 zeroes the wet
    /// term exactly, so no tolerance games are needed), and the delay
    /// at mix = 1 with wet trim 0 must leave R dead silent through a
    /// hard-R burst — isolating the dry term. A second un-muted burst
    /// demands the ping-pong echo still arrives in a window far from
    /// the instance start (the anti-mute guard: the silent-run assert
    /// must never pass because the effect is dead).
    #[test]
    #[ignore = "slow-tier: wall-clock heavy (script-compile/render)"]
    fn v125_st_dry_passthrough() {
        if !rustc_available() {
            return;
        }
        let dir = temp_dir("v125stdry");
        let mut reg = Registry::open(dir.clone());
        for (name, src) in EXAMPLES {
            std::fs::write(dir.join(name), *src).unwrap();
        }
        reg.rescan();
        let sr = 48000.0f64;

        // Deterministic decorrelated noise pair (dsp-audio-probe LCG).
        fn lcg(s: &mut u32) -> f32 {
            *s = s.wrapping_mul(1103515245).wrapping_add(12345) & 0x7FFF_FFFF;
            *s as f32 / 2147483647.0 * 1.2 - 0.6
        }
        let defaults = |stem: &str| -> [f32; MAX_PARAMS] {
            let mut dp = [0.0f32; MAX_PARAMS];
            for (k, pd) in reg.desc(stem).unwrap().params.iter().enumerate() {
                dp[k] = pd.default;
            }
            dp
        };

        // ---- R1/R2: mix=0 must be the TRUE stereo pass-through -------
        // Param slots: chorus [.., mix=5, out=6, ..], delay [.., duck=5,
        // level=6, mix=7, out=8, ..] — positional by the PARAMS table.
        for (stem, mix_i) in [("chorus", 5usize), ("delay", 7usize)] {
            let inst = reg
                .create_instance(stem, sr, &[])
                .unwrap_or_else(|| panic!("{stem}: no instance"));
            let mut dp = defaults(stem);
            dp[mix_i] = 0.0; // fully dry
            dp[mix_i + 1] = 1.0; // out trim = 1
            let (mut sl, mut srr) = (0x12345u32, 0xFEDCBAu32);
            let (mut el, mut er) = (0.0f32, 0.0f32);
            for i in 0..1500 {
                let (l, r) = if i < 100 {
                    (0.8, 0.0)
                } else if i < 200 {
                    // the v125 bug killed THIS segment: R-dry was mid+side = li
                    (0.0, 0.8)
                } else {
                    (lcg(&mut sl), lcg(&mut srr))
                };
                let (ol, or) = unsafe { inst.call_sample_st(l, r, &dp, 0.0) };
                el = el.max((ol - l).abs());
                er = er.max((or - r).abs());
            }
            assert!(
                el < 1e-5,
                "{stem}: mix=0 LEFT rail not identity (max dev {el}) — dry L must rebuild mid+side",
            );
            assert!(
                er < 1e-5,
                "{stem}: mix=0 RIGHT rail not identity (max dev {er}) — dry R must rebuild mid-side (the v125 bug fed it mid+side = the LEFT input)",
            );
            drop(inst);
        }

        // ---- R3: delay mix=1 must not leak the side into R -----------
        // Wet trim 0 isolates the dry term exactly (wet = read*level, so
        // 0 zeroes even the early-instance read_head extrapolation the
        // delay does before the first tap matures — a separate pre-existing
        // startup transient, follow-up filed, not this card's contract).
        // Old code: R carried `side` ( = -r/2 ≈ -12 dBFS) unscaled at
        // mix = 1 for the whole hard-R burst.
        {
            let inst = reg.create_instance("delay", sr, &[]).expect("delay l1 inst");
            let mut dp = defaults("delay");
            dp[7] = 1.0; // mix = 1
            dp[8] = 1.0; // out trim = 1
            dp[6] = 0.0; // wet trim = 0: only the dry term can appear
            let burst = (0.15 * sr) as usize;
            let mut sn = 0x5EEDu32;
            let mut leak = 0.0f32;
            for i in 0..burst {
                let r = lcg(&mut sn);
                let (_ol, or) = unsafe { inst.call_sample_st(0.0, r, &dp, 0.0) };
                if i > (0.04 * sr) as usize {
                    leak = leak.max(or.abs());
                }
            }
            drop(inst);
            assert!(
                leak < 1e-4,
                "delay mix=1 leaks {leak} of dry side into R — the side term must scale with (1-mix)",
            );
        }

        // ---- R4 guard: the ping-pong wet is really there -------------
        // Same burst at full wet (defaults), 5 ms tap so the echo train
        // matures long before the measured window (i >= 30 ms is past
        // every startup tap in this configuration). Demand R content.
        {
            let inst = reg.create_instance("delay", sr, &[]).expect("delay l2 inst");
            let mut dp = defaults("delay");
            dp[7] = 1.0; // mix = 1
            dp[8] = 1.0; // out trim = 1
            dp[0] = 5.0; // time = 5 ms: echo train fully alive at 30 ms
            let mut sn = 0x5EEDu32;
            let mut tail = 0.0f32;
            for i in 0..(0.15 * sr) as usize {
                let r = lcg(&mut sn);
                let (_ol, or) = unsafe { inst.call_sample_st(0.0, r, &dp, 0.0) };
                if i > (0.03 * sr) as usize {
                    tail = tail.max(or.abs());
                }
            }
            drop(inst);
            assert!(
                tail > 0.05,
                "delay mix=1 shows no R ping-pong echo content ({tail}) — the wet path must survive the dry-path fix",
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// v157 regression (card t_0c6df534): delay's read_head computed
    /// `f = widx - frac` and cast `f.floor()` to usize with no sign
    /// guard. While a FRESH instance's write head is younger than the
    /// tap (first ~dt samples — 320 ms at the default time; again
    /// after a large time-slider increase, while `dt` slews above
    /// widx) f is negative: the cast saturates d to 0 while fr stays
    /// ~-25000, so the linear "interp" EXTRAPOLATES
    /// `buf[0] + (buf[1]-buf[0])*fr`. wet_r rode that into the ±4
    /// output clamp (audible startup thump on hard-R/wide input) and
    /// the echo term poisoned `buf = mid + echo*fb`. Fix: reads
    /// before the head are silence (the untouched ring is zero) —
    /// the same guard flanger's read_lin carries. A1 is the negative
    /// control: the pre-fix run prints max|R| pinned at the clamp.
    #[test]
    #[ignore = "slow-tier: wall-clock heavy (script-compile/render)"]
    fn v157_delay_fresh_head_read_is_silent() {
        if !rustc_available() {
            return;
        }
        let dir = temp_dir("v157drh");
        let mut reg = Registry::open(dir.clone());
        for (name, src) in EXAMPLES {
            std::fs::write(dir.join(name), *src).unwrap();
        }
        reg.rescan();
        let sr = 48000.0f64;

        // Hard-R decorrelated burst (dsp-audio-probe LCG).
        fn lcg(s: &mut u32) -> f32 {
            *s = s.wrapping_mul(1103515245).wrapping_add(12345) & 0x7FFF_FFFF;
            *s as f32 / 2147483647.0 * 1.2 - 0.6
        }

        let inst = reg.create_instance("delay", sr, &[]).expect("delay inst");
        let mut dp = [0.0f32; MAX_PARAMS];
        for (k, pd) in reg.desc("delay").unwrap().params.iter().enumerate() {
            dp[k] = pd.default;
        }
        dp[7] = 1.0; // mix = 1: the output IS the wet pair (v125 contract)
        dp[8] = 1.0; // out trim = 1

        let burst = (0.150 * sr) as usize;
        let n = (1.2 * sr) as usize;
        let mut sn = 0x5EEDu32;
        let mut yl: Vec<f32> = Vec::with_capacity(n);
        let mut yr: Vec<f32> = Vec::with_capacity(n);
        for i in 0..n {
            let r = if i < burst { lcg(&mut sn) } else { 0.0 };
            let (ol, or) = unsafe { inst.call_sample_st(0.0, r, &dp, 0.0) };
            yl.push(ol);
            yr.push(or);
        }

        let wmax = |a: f64, b: f64, y: &[f32]| -> f32 {
            y[(a * sr) as usize..(b * sr) as usize]
                .iter()
                .fold(0.0f32, |m, v| m.max(v.abs()))
        };

        // A1 (negative control): no echo can exist before the tap
        // matures; pre-fix the extrapolation rode this window to the
        // ±4 output clamp (measured max|R| ~ 4, post-fix exactly 0).
        let early_r = wmax(0.010, 0.148, &yr);
        assert!(
            early_r < 0.9,
            "delay fresh-instance read extrapolates before the write head: \
             max|R| in [10..148] ms is {early_r} (pre-fix rides the ±4 clamp) \
             — read_head must return silence while f < 0",
        );
        // A2: the feedback ring must stay sane (L is the wet-only sum).
        let full_l = wmax(0.0, 1.2, &yl);
        assert!(full_l < 2.0, "delay L shows ring poisoning: max|L| = {full_l}");
        // A3: L is dead-silent until the 320 ms tap matures, and the
        // first echo then arrives there — the fix must not kill the
        // delay (tier4_feedback_loops_ring contract stays live).
        let pre = wmax(0.148, 0.290, &yl);
        let e1 = wmax(0.300, 0.340, &yl);
        assert!(pre < 0.005, "delay echoed before its tap matured (max|L| {pre})");
        assert!(e1 > 0.02, "delay first echo never arrived at ~320 ms ({e1})");
        // A4: the ping-pong wet is alive too, at dt*(1+pp) = 544 ms.
        let e1r = wmax(0.520, 0.570, &yr);
        assert!(e1r > 0.02, "delay ping-pong R echo never arrived at ~544 ms ({e1r})");

        // A5: the same guard must cover the TIME-SLEW path. widx is
        // ~57.6 k at t=1.2 s; pushing time to 2000 ms slews dt up to
        // 96 k samples — past the head — where the extrapolation
        // fired again pre-fix.
        dp[0] = 2000.0;
        let m = (0.5 * sr) as usize;
        let mut worst = 0.0f32;
        for _ in 0..m {
            let (ol, _or) = unsafe { inst.call_sample_st(0.0, 0.0, &dp, 0.0) };
            worst = worst.max(ol.abs());
        }
        drop(inst);
        assert!(
            worst < 2.0,
            "delay time-slew to 2000 ms re-triggers the pre-head extrapolation: \
             max|L| over the following 500 ms is {worst}",
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// v126 regression (card t_4184fd04): autopan computed a PER-SIDE
    /// angle (`pan_l = cent + wheel`, `pan_r = cent - wheel`) and read
    /// each side's gain from its OWN angle, so the "pan bias" slider
    /// raised or lowered BOTH side gains together — cent=-1 muted the
    /// pair, cent=+1 static-hot-summed it (gl=gr=1), and the slider
    /// never moved the image. v126 biases ONE shared angle through the
    /// house pan_gains law (gl=cos, gr=sin of (th+1)/2·pi/2): power is
    /// 1 at every angle, cent=+-1 is a full shift at unchanged loudness,
    /// and the wheel sweeps around the bias. Pins feed a constant
    /// l = r = 0.5 with vol depth 0 and trim 1, so 2*out IS the side
    /// gain; slew 1 ms, settle windows skipped.
    /// A1/A2/A3: cent=+1 hard right, cent=-1 hard left (never the old
    ///   silence/hot-sum), cent=0 at 1/sqrt2;
    /// A4: gl^2+gr^2 = 1 at every bias station AND mid-sweep;
    /// A5: the lean (gr-gl) strictly increases with cent;
    /// A6: cent=0 depth=1 swings hard L AND hard R within 1 s;
    ///     cent=+0.5 depth=0.5 keeps the whole sweep at/right of centre
    ///     yet still reaches hard right — the bias moves the SWEEP;
    /// A7: the mono v1 fallback inherits the law: cent=+1 gives 0.5x of
    ///     the input, not the old 1.0 hot sum.
    #[test]
    #[ignore = "slow-tier: wall-clock heavy (script-compile/render)"]
    fn v126_autopan_centre_pans() {
        if !rustc_available() {
            return;
        }
        let dir = temp_dir("v126apc");
        let mut reg = Registry::open(dir.clone());
        for (name, src) in EXAMPLES {
            std::fs::write(dir.join(name), *src).unwrap();
        }
        reg.rescan();
        let sr = 48000.0f64;

        // Param slots (PARAMS table): [pan shape, pan rate, pan depth,
        // centre, phase off, vol shape, vol rate, vol depth, slew,
        // gain, host].
        let base = |cent: f32, depth: f32, rate: f32| -> [f32; MAX_PARAMS] {
            let mut dp = [0.0f32; MAX_PARAMS];
            dp[1] = rate;
            dp[2] = depth;
            dp[3] = cent;
            dp[8] = 1.0; // slew 1 ms: settles in ~15 ms
            dp[9] = 1.0; // output trim unity
            dp
        };
        // Static bias -> (gl, gr) measured as 2x the settled outputs.
        let station = |cent: f32| -> (f32, f32) {
            let dp = base(cent, 0.0, 0.005);
            let inst = reg
                .create_instance("autopan", sr, &[])
                .expect("autopan inst");
            let mut last = (0.0f32, 0.0f32);
            for _ in 0..(0.10 * sr) as usize {
                last = unsafe { inst.call_sample_st(0.5, 0.5, &dp, 0.0) };
            }
            drop(inst);
            (last.0 * 2.0, last.1 * 2.0)
        };

        // ---- A1/A2/A3: hard endpoints + house centre --------------
        let (gl_r, gr_r) = station(1.0);
        assert!(
            gl_r.abs() < 0.01 && (gr_r - 1.0).abs() < 0.01,
            "v126 A1: cent=+1 must land hard right gl~0,gr~1 — got gl={gl_r} gr={gr_r} (pre-fix the pair sat at 1/1: a hot mono sum, never a pan)",
        );
        let (gl_l, gr_l) = station(-1.0);
        assert!(
            (gl_l - 1.0).abs() < 0.01 && gr_l.abs() < 0.01,
            "v126 A2: cent=-1 must land hard left gl~1,gr~0 — got gl={gl_l} gr={gr_l} (pre-fix both gains hit 0: the bias muted the pair)",
        );
        let (gl_c, gr_c) = station(0.0);
        let f1s2 = std::f32::consts::FRAC_1_SQRT_2;
        assert!(
            (gl_c - f1s2).abs() < 0.005 && (gr_c - f1s2).abs() < 0.005,
            "v126 A3: cent=0 depth=0 must sit at the house centre 1/sqrt2 — got gl={gl_c} gr={gr_c}",
        );

        // ---- A4: constant loudness at every bias station ----------
        let mut stations = Vec::new();
        let mut worst_pow = 0.0f32;
        for &c in &[-1.0f32, -0.5, 0.0, 0.5, 1.0] {
            let (a, b) = station(c);
            worst_pow = worst_pow.max((a * a + b * b - 1.0).abs());
            stations.push((c, b - a)); // lean toward R
        }
        assert!(
            worst_pow < 1e-3,
            "v126 A4: pair power gl^2+gr^2 must stay 1 across the whole bias (unchanged loudness) — worst dev {worst_pow}",
        );
        // Mid-sweep: bias 0.7 depth 0.9 at 0.5 Hz, power through the sweep.
        {
            let dp = base(0.7, 0.9, 0.5);
            let inst = reg
                .create_instance("autopan", sr, &[])
                .expect("autopan sweep inst");
            let mut worst = 0.0f32;
            for i in 0..(2.0 * sr) as usize {
                let (ol, or) = unsafe { inst.call_sample_st(0.5, 0.5, &dp, 0.0) };
                if i > (0.3 * sr) as usize {
                    let (a, b) = (ol * 2.0, or * 2.0);
                    worst = worst.max((a * a + b * b - 1.0).abs());
                }
            }
            drop(inst);
            assert!(
                worst < 5e-3,
                "v126 A4: mid-sweep (cent=0.7 depth=0.9) pair power wanders {worst} off 1 — one equal-power law must hold everywhere",
            );
        }

        // ---- A5: the image moves monotonically with the bias -------
        for w in stations.windows(2) {
            assert!(
                w[1].1 > w[0].1,
                "v126 A5: lean (gr-gl) must strictly increase with cent — {} at cent {} vs {} at cent {}",
                w[0].1,
                w[0].0,
                w[1].1,
                w[1].0,
            );
        }

        // ---- A6: the wheel sweeps AROUND the bias ------------------
        let swing = |cent: f32, depth: f32| -> (f32, f32) {
            let dp = base(cent, depth, 2.0); // 2 Hz sine, depth-biased
            let inst = reg
                .create_instance("autopan", sr, &[])
                .expect("autopan swing inst");
            let mut lo = f32::MAX;
            let mut hi = f32::MIN;
            for i in 0..(1.1 * sr) as usize {
                let (ol, or) = unsafe { inst.call_sample_st(0.5, 0.5, &dp, 0.0) };
                if i > (0.2 * sr) as usize {
                    lo = lo.min(or - ol);
                    hi = hi.max(or - ol);
                }
            }
            drop(inst);
            (lo, hi)
        };
        let (lo0, hi0) = swing(0.0, 1.0);
        assert!(
            hi0 > 0.30 && lo0 < -0.30,
            "v126 A6a: cent=0 depth=1 must swing hard L AND hard R (out_r-out_l beyond +-0.30) — got [{lo0}, {hi0}]",
        );
        let (lob, hib) = swing(0.5, 0.5);
        assert!(
            lob >= -0.02 && hib > 0.30,
            "v126 A6b: cent=+0.5 depth=0.5 must keep the sweep at/right of centre yet still reach hard right — got [{lob}, {hib}] (bias must move the SWEEP, not the level)",
        );

        // ---- A7: mono v1 fallback inherits the fix ------------------
        {
            let dp = base(1.0, 0.0, 0.005);
            let inst = reg
                .create_instance("autopan", sr, &[])
                .expect("autopan mono inst");
            let mut y = 0.0f32;
            for _ in 0..(0.10 * sr) as usize {
                y = unsafe { inst.call_sample(0.5, &dp) };
            }
            drop(inst);
            // (gl+gr)/2 with gl=0,gr=1: exactly half the input.
            assert!(
                (y - 0.25).abs() < 0.02,
                "v126 A7: mono path at cent=+1 must be 0.25 (0.5x input) — got {y} (pre-fix the fallback hot-summed to 0.5)",
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// v130 regression (card t_8722d32c): vol shape 4 ("hold") latched on
    /// `(th2 + 1e-12) < hold_th` while hold_th started at 0.0 and th2 stays
    /// in [0,1) — the condition could NEVER fire. `hold` stayed 1.0, so
    /// vol_l/vol_r were constant 1.0 and the volume wheel was DEAD at any
    /// depth/rate. v130: "hold" = sample & hold stepped waveform — a new
    /// deterministic LCG gain latched exactly once per vol-LFO cycle
    /// (latching the sine at wrap phase instead would just pin a constant,
    /// so the card's sketch shape stays dead). Pins feed l = r = 0.5 with
    /// pan depth 0 / cent 0, so the settled pan is the house centre and
    /// out / (0.5/sqrt2) IS the vol gain. Slew 1 ms, 0.5 s settle skipped.
    /// A1 segments piecewise constant; A2 alive + span (pre-fix: pinned
    /// 1.0, zero steps — fails here); A3 exactly one step per cycle at
    /// 4 Hz; A4 L/R locked sample-exact despite phase off 0.5; A5 depth
    /// authority (dep 0 -> unity, dep 0.5 -> [0.5, 1]); A6 two instances
    /// bit-identical (deterministic, no std::rand); A7 sine still smooth
    /// (non-hold shapes untouched); A8 pan wheel alive while vsh=4.
    #[test]
    #[ignore = "slow-tier: wall-clock heavy (script-compile/render)"]
    fn v130_autopan_hold_latches() {
        if !rustc_available() {
            return;
        }
        let dir = temp_dir("v130aph");
        let mut reg = Registry::open(dir.clone());
        for (name, src) in EXAMPLES {
            std::fs::write(dir.join(name), *src).unwrap();
        }
        reg.rescan();
        let sr = 48000.0f64;
        let hc = std::f32::consts::FRAC_1_SQRT_2; // settled pan gain per side

        // Param slots: [pan shape, pan rate, pan depth, centre, phase off,
        // vol shape, vol rate, vol depth, slew, gain, host].
        let mk = |vsh: f32, vdep: f32, phoff: f32, pdep: f32, prate: f32| -> [f32; MAX_PARAMS] {
            let mut dp = [0.0f32; MAX_PARAMS];
            dp[1] = prate;
            dp[2] = pdep;
            dp[4] = phoff;
            dp[5] = vsh;
            dp[6] = 4.0; // vol rate 4 Hz -> one wrap per 12000 samples
            dp[7] = vdep;
            dp[8] = 1.0; // slew 1 ms: settles in ~15 ms
            dp[9] = 1.0; // output trim unity
            dp
        };
        // Raw pair stream, 0.5 s slew-settle skipped.
        let run = |dp: &[f32; MAX_PARAMS], n: usize| -> (Vec<f32>, Vec<f32>) {
            let inst = reg
                .create_instance("autopan", sr, &[])
                .expect("autopan hold inst");
            let settle = (0.5 * sr) as usize;
            let mut vl = Vec::with_capacity(n);
            let mut vr = Vec::with_capacity(n);
            for i in 0..(settle + n) {
                let (ol, or) = unsafe { inst.call_sample_st(0.5, 0.5, dp, 0.0) };
                if i >= settle {
                    vl.push(ol);
                    vr.push(or);
                }
            }
            drop(inst);
            (vl, vr)
        };
        // Normalised vol gain (pan settled at the house centre).
        let gain_of = |v: &[f32]| -> Vec<f32> {
            v.iter().map(|&o| o / (0.5 * hc)).collect()
        };
        // Sample indices where the piecewise gain steps (in-segment diff
        // is exact 0 after the slew fixed point, steps are ~0.1+).
        let steps = |v: &[f32]| -> Vec<usize> {
            (1..v.len())
                .filter(|&i| (v[i] - v[i - 1]).abs() > 1e-4)
                .collect()
        };

        // ---- A1/A2/A3/A4: stepped, alive, one step per cycle ---------
        // (phase off 0.5 rides along: hold must step BOTH sides together)
        let dp = mk(4.0, 1.0, 0.5, 0.0, 0.005);
        let (vl, vr) = run(&dp, (4.0 * sr) as usize); // 16 vol cycles
        let g = gain_of(&vl);
        let b = steps(&g);
        assert!(
            b.len() >= 14 && b.len() <= 18,
            "v130 A3: 4 Hz hold over 16 cycles must step ~16 times — got {} steps {b:?} (pre-fix the latch NEVER fired: hold pinned at 1.0, ZERO steps, dead tremolo)",
            b.len(),
        );
        for w in b.windows(2) {
            assert!(
                (11985usize..=12015).contains(&(w[1] - w[0])),
                "v130 A3: step gap {} samples is not one 4 Hz cycle (12000 +-15) — hold must re-latch exactly once per vol-LFO cycle",
                w[1] - w[0],
            );
        }
        // A1: inside a segment the gain is bit-identical (piecewise const).
        let mut edge = 0usize;
        let mut worst_seg = 0.0f32;
        for &bb in b.iter().chain(std::iter::once(&g.len())) {
            for i in (edge + 1).min(bb)..bb {
                worst_seg = worst_seg.max((g[i] - g[i - 1]).abs());
            }
            edge = bb;
        }
        assert!(
            worst_seg < 1e-6,
            "v130 A1: in-segment gain wanders {worst_seg} — hold segments must be constant between wraps",
        );
        // A2: the steps span real depth (pre-fix: constant 1.0).
        let seg_g: Vec<f32> = std::iter::once(0)
            .chain(b.clone())
            .map(|s| g[s.min(g.len() - 1)])
            .collect();
        let mean = seg_g.iter().sum::<f32>() / seg_g.len() as f32;
        let sd = (seg_g.iter().map(|x| (x - mean) * (x - mean)).sum::<f32>() / seg_g.len() as f32).sqrt();
        let lo = seg_g.iter().cloned().fold(f32::MAX, f32::min);
        let hi = seg_g.iter().cloned().fold(f32::MIN, f32::max);
        assert!(
            sd > 0.05 && lo < 0.45 && hi > 0.55,
            "v130 A2: hold at vdep=1 must modulate broadly — std {sd}, span [{lo}, {hi}] over {} steps (pre-fix everything sat at 1.0)",
            seg_g.len(),
        );

        // ---- A4: L/R locked together despite phase off ---------------
        for i in 0..vl.len() {
            let dl = vl[i] / (0.5 * hc);
            let dr = vr[i] / (0.5 * hc);
            assert!(
                (dl - dr).abs() < 1e-5,
                "v130 A4: vsh=4 at phase off 0.5 must step BOTH sides together — L {dl} vs R {dr} at {i}"
            );
            if i > 100 {
                break; // the parity class is global; a prefix proves it
            }
        }

        // ---- A5: depth authority --------------------------------------
        let (v0, _) = run(&mk(4.0, 0.0, 0.0, 0.0, 0.005), (1.0 * sr) as usize);
        let g0 = gain_of(&v0);
        let dev = g0.iter().fold(0.0f32, |m, &x| m.max((x - 1.0).abs()));
        assert!(
            dev < 1e-4,
            "v130 A5: vdep=0 must be unity gain whatever hold latches — worst dev {dev}",
        );
        let (vh, _) = run(&mk(4.0, 0.5, 0.0, 0.0, 0.005), (3.0 * sr) as usize);
        let gh = gain_of(&vh);
        let hlo = gh.iter().cloned().fold(f32::MAX, f32::min);
        let hhi = gh.iter().cloned().fold(f32::MIN, f32::max);
        assert!(
            hlo > 0.5 - 1e-3 && hhi <= 1.0 + 1e-3,
            "v130 A5: vdep=0.5 steps must live in [0.5, 1] — got [{hlo}, {hhi}]",
        );

        // ---- A6: deterministic — same params, same step sequence -----
        let (va, _) = run(&mk(4.0, 1.0, 0.0, 0.0, 0.005), (0.6 * sr) as usize);
        let (vb, _) = run(&mk(4.0, 1.0, 0.0, 0.0, 0.005), (0.6 * sr) as usize);
        assert!(
            va == vb,
            "v130 A6: two fresh instances with the same params must produce the IDENTICAL hold sequence (deterministic DSP)",
        );

        // ---- A7: non-hold shapes stay smooth -------------------------
        let (vs, _) = run(&mk(0.0, 1.0, 0.0, 0.0, 0.005), (1.0 * sr) as usize);
        let gs = gain_of(&vs);
        let smooth = (1..gs.len())
            .filter(|&i| (gs[i] - gs[i - 1]).abs() > 1e-6)
            .count() as f64
            / gs.len() as f64;
        assert!(
            smooth > 0.95,
            "v130 A7: vsh=0 sine must change every sample (smooth tremolo) — only {smooth:.3} of samples move (hold plumbing leaked into the smooth path)",
        );

        // ---- A8: the pan wheel stays alive while vol holds -----------
        {
            let dpp = mk(4.0, 0.0, 0.0, 1.0, 2.0); // vol depth 0, pan swings
            let (pl, pr) = run(&dpp, (1.2 * sr) as usize);
            let mut lo8 = f32::MAX;
            let mut hi8 = f32::MIN;
            for i in (0.2 * sr) as usize..pl.len() {
                lo8 = lo8.min(pr[i] - pl[i]);
                hi8 = hi8.max(pr[i] - pl[i]);
            }
            assert!(
                hi8 > 0.30 && lo8 < -0.30,
                "v130 A8: vsh=4 must leave the PAN wheel working (2 Hz depth 1 swings +-0.3) — got [{lo8}, {hi8}]",
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ===================== v133 acceptance pins =====================
    // Card t_8436a93d: the space_echo `damp` knob was wired INVERTED into
    // the comb loop. `Comb::process` consumes the one-pole STATE
    // coefficient (y = x·(1−c) + y·c with c = one_c(fc) = exp(−2π·fc/sr):
    // bigger c = darker), but `process` passed `1.0 − one_c(damp)`, so
    // turning the knob UP darkened the tail while the param META
    // (SLOOPER_UNIT_HZ), the GUI ("damp 2.8kHz") and the room presets all
    // promise higher = brighter — the exact law the sibling `tone` knob
    // already honors. R2 pins the LAW at source, R1 the LAW by measurement,
    // R3 the script↔host preset-table MIRROR, R4 the five rooms' tonal
    // ladder (bright tight hall → vast dark cathedral) that the inversion
    // had swapped. R5: the pre-v133 forensic flavors (v14 snap pins, the
    // mode probe) were calibrated through the inverted law and are
    // retargeted to the SAME effective coefficient below.

    /// v133 R2 (formula law at source): the comb-loop damping coefficient
    /// must pass `one_c(P_DAMP)` straight through — the same law the echo
    /// loop's `tone_c` uses — and the inverted form must be gone. Both
    /// polarities built with concat! so the assertion text itself can
    /// never supply the needle (house source-pin rule).
    #[test]
    fn v133_space_echo_damp_formula_mirrors_tone() {
        let src = include_str!("../effects/space_echo.rs");
        // (No concat! guard here: the scanned text is effects/space_echo.rs,
        // a DIFFERENT file than this literal's — no self-match to guard.)
        // v226 RETARGET: the coefficients became k_*-guarded state fields
        // (per-frame exp() retirement), so the law now lives in the guard
        // bodies — same contract: damp feeds the comb loop the RAW one_c
        // state coefficient, exactly mirroring the tone path.
        let tone_law = "st.tone_c = one_c(tone_p as f64, sr);";
        let damp_law = "st.damp_c = one_c(damp_p as f64, sr);";
        let inverted = concat!("st.damp_c = 1.0", " - one_c(damp_p");
        assert_eq!(
            src.lines().filter(|l| l.trim() == tone_law).count(),
            1,
            "tone path's one_c law anchor moved — retarget this pin together with the damp law, never drop it silently"
        );
        assert_eq!(
            src.lines().filter(|l| l.trim() == damp_law).count(),
            1,
            "damp_c must feed the comb loop the raw one_c(P_DAMP) state coefficient, mirroring the tone path"
        );
        assert!(
            !src.contains(inverted),
            "damp_c is inverted again: `1.0 - one_c(…)` makes the damp knob DARKEN when turned up while its declared unit (Hz cutoff, higher = brighter, see SLOOPER_UNIT_HZ in META) promises the opposite"
        );
    }

    /// v133 R3 (mirror parity): the script's canvas preset row and the
    /// host's `builtin_presets("space_echo")` are two copies of the same
    /// five rooms — a drift makes the canvas button and the preset loader
    /// ship different sounds. Parse the script table out of the embedded
    /// copy and compare names + every value exactly.
    #[test]
    fn v133_space_echo_preset_tables_mirrored() {
        let src = include_str!("../effects/space_echo.rs");
        let decl = src
            .split("const PRESETS")
            .nth(1)
            .expect("PRESETS table in the embedded script");
        // Skip the type annotation (`… [f32; NPARAMS as usize]); 5]` also
        // contains `];` — only the text after `= [` holds entries.
        let blk = decl.split_once("= [").expect("PRESETS initializer").1;
        let blk = blk.split("];").next().expect("PRESETS table close");
        let mut script: Vec<(&str, Vec<f32>)> = Vec::new();
        let mut rest = blk;
        while let Some(q) = rest.find("(\"") {
            rest = &rest[q + 2..];
            let ne = rest.find("\", [").expect("preset entry name");
            let name = &rest[..ne];
            rest = &rest[ne + 4..];
            let ve = rest.find(']').expect("preset values");
            let vals: Vec<f32> = rest[..ve]
                .split(',')
                .map(|t| {
                    t.trim()
                        .parse::<f32>()
                        .unwrap_or_else(|e| panic!("script preset {name}: value {t:?}: {e}"))
                })
                .collect();
            script.push((name, vals));
            rest = &rest[ve..];
        }
        let host = builtin_presets("space_echo");
        assert_eq!(script.len(), 5, "five rooms in the script table, parsed: {script:?}");
        assert_eq!(script.len(), host.len(), "host mirror must carry the same rooms: {script:?} vs {host:?}");
        for (i, (sn, sv)) in script.iter().enumerate() {
            assert_eq!(*sn, host[i].0, "room {i}: name drift between canvas table and host mirror");
            let hv: Vec<f32> = host[i].1.iter().map(|(_, v)| *v).collect();
            assert_eq!(sv.len(), hv.len(), "{sn}: param count drift");
            for (k, (a, b)) in sv.iter().zip(&hv).enumerate() {
                assert_eq!(a, b, "{sn}: param {k} drift — the canvas button and the seeded preset file would ship different rooms");
            }
        }
    }

    /// v133 R1 (measured law): a pure-room render gets a deterministic
    /// LCG snap (v14's recurrence) through FEEDBACK 0 — the echo loop
    /// never recirculates, so the room receives the snap exactly ONCE
    /// (the pre-v133 window design, echo fb 0.5, kept re-injecting
    /// undamped bright feed every echo round and flattened the damp
    /// contrast to 0.1 dB behind that floor — measured in the RED pass).
    /// Metric = mean Goertzel power at 1/2/3 kHz (the MID band the damp
    /// pole actually voices: the feed path caps input near 4.2 kHz, so a
    /// 3–8 kHz probe mostly reads feed skirt, not the comb damping —
    /// measured 0.1–4 dB flat in the standalone A/B harness), window =
    /// 500–900 ms of pure comb-loop ringing (settled past the mode
    /// transition). ABSOLUTE dBFS: damp 16000 holds ~−128 dBFS while
    /// damp 200 has collapsed to the ~−170 dBFS numerical floor — a
    /// ~40 dB spread; pre-v133 the two values swap (the 1.0−one_c wiring
    /// made the knob's darkest setting the brightest room in the house).
    /// Negative control: an un-driven room is silent, so a dead tail can
    /// never pass "darker than" vacuously; the bright extreme must be ALIVE.
    #[test]
    #[ignore = "slow-tier: wall-clock heavy (script-compile/render)"]
    fn v133_space_echo_damp_brightens_with_hz() {
        if !rustc_available() {
            return;
        }
        let dir = temp_dir("v133dampph");
        let mut reg = Registry::open(dir.clone());
        reg.rescan();
        let sr = 48000usize;
        // Only P_DAMP differs between runs (echo 0 / verb 1: room only;
        // feedback 0 ⇒ single room injection, no echo-round feed train).
        let mk = |damp: f32| -> [f32; 11] {
            [0.08, 0.0, 8000.0, 0.0, 0.0, 0.85, damp, 1.0, 1.0, 0.0, 1.0]
        };
        fn goertzel_pow(t: &[f32], f: f64) -> f64 {
            let w = 2.0 * f64::cos(2.0 * std::f64::consts::PI * f / 48000.0);
            let (mut s1, mut s2) = (0.0f64, 0.0f64);
            for &v in t {
                let s0 = v as f64 + w * s1 - s2;
                s2 = s1;
                s1 = s0;
            }
            (s1 * s1 + s2 * s2 - w * s1 * s2).max(0.0)
        }
        let measure = |damp: f32, drive: bool| -> (f64, f64) {
            let inst = reg
                .create_instance("space_echo", 48000.0, &mk(damp))
                .expect("room instance");
            let mut s = 12345u64;
            for _ in 0..sr / 1667 {
                // 0.6 ms white-noise snap (deterministic — same LCG as v14)
                let x = if drive {
                    s = s.wrapping_mul(1103515245).wrapping_add(12345) & 0x7FFF_FFFF;
                    0.5 * ((s as f32 / 0x7FFF_FFFF as f32) * 2.0 - 1.0)
                } else {
                    0.0
                };
                let _ = inst.process_private(x);
            }
            for _ in 0..(sr / 2) {
                let _ = inst.process_private(0.0); // 500 ms settle
            }
            let win: Vec<f32> = (0..(sr * 2 / 5)).map(|_| inst.process_private(0.0)).collect();
            let t: &[f32] = &win;
            let n = t.len() as f64;
            let mid = 10.0
                * ([1000.0f64, 2000.0, 3000.0]
                    .iter()
                    .map(|f| goertzel_pow(t, *f))
                    .sum::<f64>()
                    / 3.0
                    / (n * n))
                    .max(1e-30)
                    .log10();
            let rms = (t.iter().map(|v| (*v as f64) * (*v as f64)).sum::<f64>() / t.len() as f64)
                .sqrt();
            drop(inst);
            (mid, rms)
        };
        let (mid_dark, rms_dark) = measure(200.0, true);
        let (mid_mid, _) = measure(4000.0, true);
        let (mid_bright, rms_bright) = measure(16000.0, true);
        let (mid_silence, rms_silence) = measure(200.0, false); // negative control
        println!(
            "V133DAMP: MID dBFS 200Hz {mid_dark:.1} / 4k {mid_mid:.1} / 16k {mid_bright:.1}; rms {rms_dark:.2e}/{rms_bright:.2e}; silence {mid_silence:.1} rms {rms_silence:.2e}"
        );
        assert!(
            mid_silence < -85.0 && rms_silence < 1e-7,
            "v133 A0 negative control: un-driven room is NOT silent — MID {mid_silence:.1} dBFS rms {rms_silence:.2e}; every brightness comparison would be vacuous"
        );
        assert!(
            rms_bright > 1e-5,
            "v133 A1: bright-extreme room must be ALIVE in the capture window — rms {rms_bright:.2e}"
        );
        assert!(
            mid_bright > mid_dark + 15.0,
            "v133 A2: damp 16000 must hold ≥15 dB MORE 1–3 kHz tail energy than damp 200 at 500–900 ms — got bright {mid_bright:.1} vs dark {mid_dark:.1} dBFS (pre-v133 the 1.0−one_c wiring reversed this)"
        );
        assert!(
            mid_bright > mid_mid && mid_mid > mid_dark,
            "v133 A3: tail mid energy must rise with damp — 200:{mid_dark:.1} 4000:{mid_mid:.1} 16000:{mid_bright:.1} dBFS"
        );
        drop(reg);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// v133 R4 (factory-room tonal intent): the preset comments promise a
    /// brightness ladder — Practice Hall "tiny bright room" down to
    /// Cathedral "heavy air damping". With the damp knob inverted the
    /// shipped rooms measured EXACTLY backwards (the bright hall was the
    /// dullest room, the cathedral the brightest). Metric = mean Goertzel
    /// power at 1/2/3 kHz (the band the damp pole actually voices — the
    /// first-difference HF probe reads feed skirt here, flat to 1 dB),
    /// window = 100–400 ms after the snap with ECHO LEVEL 0 (room tail
    /// only; the later windows measure numerical floor, not rooms, as the
    /// small rooms fully decay). ABSOLUTE dBFS must descend strictly
    /// Practice Hall > Auditorium > Opera House > Cathedral. The v133
    /// rebalance (Practice 0.82/9000, Opera 0.86/2800, Cathedral 0.94/1200)
    /// measured min step +2.0 dB on the fixed law; the pre-v133 wiring +
    /// old table measured min step −2.9 dB (RED).
    #[test]
    #[ignore = "slow-tier: wall-clock heavy (script-compile/render)"]
    fn v133_space_echo_room_presets_tone_ladder() {
        if !rustc_available() {
            return;
        }
        let dir = temp_dir("v133roomladder");
        let mut reg = Registry::open(dir.clone());
        reg.rescan();
        let sr = 48000usize;
        fn goertzel_pow(t: &[f32], f: f64) -> f64 {
            let w = 2.0 * f64::cos(2.0 * std::f64::consts::PI * f / 48000.0);
            let (mut s1, mut s2) = (0.0f64, 0.0f64);
            for &v in t {
                let s0 = v as f64 + w * s1 - s2;
                s2 = s1;
                s1 = s0;
            }
            (s1 * s1 + s2 * s2 - w * s1 * s2).max(0.0)
        }
        let room_mid = |name: &str| -> (f64, f64) {
            let pairs = builtin_presets("space_echo")
                .into_iter()
                .find(|(n, _)| *n == name)
                .unwrap_or_else(|| panic!("room {name} missing from builtin_presets"))
                .1;
            let mut vals: Vec<f32> = pairs.iter().map(|(_, v)| *v).collect();
            vals[9] = 0.0; // echo-path level 0: measure the ROOM, not the slap
            let inst = reg
                .create_instance("space_echo", 48000.0, &vals)
                .expect("room instance");
            let mut s = 12345u64;
            for _ in 0..sr / 1667 {
                s = s.wrapping_mul(1103515245).wrapping_add(12345) & 0x7FFF_FFFF;
                let x = 0.5 * ((s as f32 / 0x7FFF_FFFF as f32) * 2.0 - 1.0);
                let _ = inst.process_private(x);
            }
            for _ in 0..(sr / 10) {
                let _ = inst.process_private(0.0); // 100 ms settle
            }
            let win: Vec<f32> = (0..(sr * 3 / 10)).map(|_| inst.process_private(0.0)).collect();
            let t: &[f32] = &win;
            let n = t.len() as f64;
            let mid = 10.0
                * ([1000.0f64, 2000.0, 3000.0]
                    .iter()
                    .map(|f| goertzel_pow(t, *f))
                    .sum::<f64>()
                    / 3.0
                    / (n * n))
                    .max(1e-30)
                    .log10();
            let rms = (t.iter().map(|v| (*v as f64) * (*v as f64)).sum::<f64>() / t.len() as f64)
                .sqrt();
            drop(inst);
            (mid, rms)
        };
        let ladder = ["Practice Hall", "Auditorium", "Opera House", "Cathedral"];
        let mut measured = Vec::new();
        for name in ladder {
            let (mid, rms) = room_mid(name);
            println!("V133LADDER {name}: MID {mid:.1} dBFS rms {rms:.2e}");
            assert!(
                rms > 2e-5,
                "v133 A1: room {name} must be alive in the capture window (rms {rms:.2e})"
            );
            measured.push((name, mid));
        }
        // Margins set from the v133 rebalance measurement (min step +2.0 dB
        // on the fixed law; the pre-v133 wiring + table measured −2.9 dB,
        // so every threshold below flips RED there).
        let m = |n: &str| -> f64 {
            measured.iter().find(|(x, _)| *x == n).unwrap().1
        };
        assert!(
            m("Practice Hall") > m("Auditorium") + 0.8,
            "v133 A2: 'tiny bright room' must beat Auditorium by ≥0.8 dB mid-tail energy — Practice {:.1} vs Aud {:.1}",
            m("Practice Hall"),
            m("Auditorium")
        );
        assert!(
            m("Auditorium") > m("Opera House") + 0.8,
            "v133 A3: ladder step Auditorium → Opera House must darken ≥0.8 dB — {:.1} vs {:.1}",
            m("Auditorium"),
            m("Opera House")
        );
        assert!(
            m("Opera House") > m("Cathedral") + 0.8,
            "v133 A4: 'heavy air damping' Cathedral must sit ≥0.8 dB UNDER Opera House — {:.1} vs {:.1}",
            m("Opera House"),
            m("Cathedral")
        );
        drop(reg);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Native Suite tier 5 pins (docs/EFFECT-SUITE.md): space_echo went ABI-v3
    /// STEREO (algorithmic-room task). Impulse-STRUCTURE shape per the
    /// tier-4 rule — energy gates are blind to dead loops, and here they
    /// would ALSO be blind to a fake "stereo" that is just the same mono
    /// tail twice. Asserts (mono feed l == r so every difference is the
    /// effect's own decorrelation):
    /// 1. discrete echoes at the default 380 ms with plausible decay —
    ///    the per-side echo loops actually recirculate on the ST path;
    /// 2. the late tail DECORRELATES (L-R energy vs tail energy) while the
    ///    same run at width = 0 is BIT-IDENTICAL left/right — the width
    ///    knob owns a real cross-mix (and this double assertion IS the
    ///    negative control: one run must pass, the other must be exactly 0);
    /// 3. the v1 fallback (`process`) equals the ST path's LEFT channel at
    ///    default width — mono hosts keep the historical circuit exactly.
    #[test]
    #[ignore = "slow-tier: wall-clock heavy (script-compile/render)"]
    fn tier5_space_echo_stereo_tail() {
        if !rustc_available() {
            return;
        }
        let dir = temp_dir("t5rev");
        let mut reg = Registry::open(dir.clone());
        for (name, src) in EXAMPLES {
            std::fs::write(dir.join(name), *src).unwrap();
        }
        reg.rescan();
        let d = reg.desc("space_echo").expect("space_echo desc").clone();
        assert!(d.stereo, "space_echo must load as an ABI-v3 stereo script");
        let sr = 48000.0f64;
        let n = (sr * 2.5) as usize;
        let imp = |i: usize| if i == 100 { 1.0f32 } else { 0.0 };

        // Room-leaning settings for the STRUCTURE pins.
        let mut dp = [0.0f32; MAX_PARAMS];
        for (k, pd) in d.params.iter().enumerate() {
            dp[k] = pd.default;
        }
        dp[5] = 0.95; // decay (max — the tail must outlive the echoes)
        dp[7] = 0.9; // mix

        // Pin 1: ECHO ONLY (verb closed) — discrete repeats with no room
        // smear standing in for the loop.
        dp[7] = 0.6; // 60 % wet: 0.4 dry click + roomy echo
        dp[9] = 0.6; // echo
        dp[10] = 0.0; // verb off
        let (yl, yr) = {
            let inst = reg
                .create_instance("space_echo", sr, &dp)
                .expect("echo inst");
            let mut p = dp;
            p[11] = 1.0;
            let (mut yl, mut yr) = (Vec::with_capacity(n), Vec::with_capacity(n));
            for i in 0..n {
                let (l, r) = unsafe { inst.call_sample_st(imp(i), imp(i), &p, 0.0) };
                yl.push(l);
                yr.push(r);
            }
            drop(inst);
            (yl, yr)
        };

        // ---- 1. discrete echoes at the default 380 ms ------------------
        let win_peak = |a: f64, b: f64, y: &[f32]| -> f32 {
            y[(100.0 + a) as usize..(100.0 + b) as usize]
                .iter()
                .fold(0.0f32, |m, v| m.max(v.abs()))
        };
        let dry = win_peak(0.0, 20.0, &yl);
        let t = 0.38 * sr; // default time slider
        let e1 = win_peak(t - 500.0, t + 500.0, &yl);
        let e2 = win_peak(2.0 * t - 500.0, 2.0 * t + 500.0, &yl);
        eprintln!("T5 dry {dry} e1 {e1} e2 {e2} ratio {}", e2 / e1.max(1e-9));
        assert!(dry > 0.3, "space_echo dry click missing ({dry})");
        assert!(
            e1 > dry * 0.10 && e1 < dry * 0.9,
            "space_echo echo1 not at the 380 ms default (peak {e1}, dry {dry})"
        );
        let ratio = e2 / e1.max(1e-6);
        assert!(
            ratio > 0.15 && ratio < 0.95,
            "space_echo echo2/echo1 ratio {ratio} off the 0.62-feedback decay"
        );
        // A CENTER impulse must exit bit-centered: the two echo paths
        // share tuning, tap `d` and LFO phase, so identical sides run the
        // identical circuit (measured max diff = 0 bit over the full run).
        // Catches any future accidental L/R asymmetry in the echo path.
        let asymmetric = yl
            .iter()
            .zip(&yr)
            .filter(|(a, b)| a.to_bits() != b.to_bits())
            .count();
        assert_eq!(
            asymmetric, 0,
            "echo-only CENTER input did not stay bit-centered (asymmetric samples: {asymmetric})"
        );

        // Pin 2: REVERB ONLY (echo closed) — the correlated echo component
        // would sink the decorrelation ratio (measured 0.17 with echo at
        // 0.6: the shared echo is 100 % correlated BY DESIGN and belongs
        // to the middle, not the sides; only the tail decorrelates).
        dp[7] = 0.9; // wet-dominated for the tail measurement
        dp[9] = 0.0; // echo off
        dp[10] = 1.5; // verb full

        let run_st = |width: f32| -> (Vec<f32>, Vec<f32>) {
            let inst = reg.create_instance("space_echo", sr, &dp).expect("st inst");
            let mut p = dp;
            p[11] = width;
            let (mut yl, mut yr) = (Vec::with_capacity(n), Vec::with_capacity(n));
            for i in 0..n {
                let (l, r) = unsafe { inst.call_sample_st(imp(i), imp(i), &p, 0.0) };
                yl.push(l);
                yr.push(r);
            }
            drop(inst);
            (yl, yr)
        };
        let (yl, yr) = run_st(1.0);

        // ---- 2. late tail decorrelates (width 1) ------------------------
        let tail = |yl: &[f32], yr: &[f32]| -> (f64, f64, f64) {
            let (a, b) = ((sr * 0.5) as usize + 100, (sr * 0.9) as usize + 100);
            let (mut el, mut er, mut ed) = (0.0f64, 0.0f64, 0.0f64);
            for i in a..b {
                el += (yl[i] as f64) * (yl[i] as f64);
                er += (yr[i] as f64) * (yr[i] as f64);
                let g = (yl[i] - yr[i]) as f64;
                ed += g * g;
            }
            let m = (b - a) as f64;
            ((el / m).sqrt(), (er / m).sqrt(), (ed / m).sqrt())
        };
        let (tl, tr, td) = tail(&yl, &yr);
        let mean_tail = (tl + tr) * 0.5;
        eprintln!(
            "T5 tail w1: L {tl} R {tr} D {td} ratio {}",
            td / mean_tail.max(1e-12)
        );
        assert!(
            mean_tail > 1e-4,
            "space_echo room tail died (rms {mean_tail})"
        );
        assert!(
            td > mean_tail * 0.35,
            "stereo room tail never decorrelated (dif {td} vs tail {mean_tail})"
        );
        // Hard-panned input keeps its side (echo re-opened for this one:
        // a source hard-panned left must ECHO left, not split).
        let inst = reg
            .create_instance("space_echo", sr, &dp)
            .expect("pan inst");
        let mut p1 = dp;
        p1[9] = 0.6; // echo on
        p1[10] = 0.0; // verb off
        p1[11] = 1.0;
        let (mut pl, mut pr) = (0.0f64, 0.0f64);
        // Window: everything between the dry click and just past echo 1 —
        // the echo must arrive LEFT, with (at width 1) little in R.
        let (w0, w1) = (900usize, (t + 600.0) as usize);
        for i in 0..w1 {
            let (l, r) =
                unsafe { inst.call_sample_st(if i == 100 { 1.0 } else { 0.0 }, 0.0, &p1, 0.0) };
            if i >= w0 {
                pl += (l as f64) * (l as f64);
                pr += (r as f64) * (r as f64);
            }
        }
        drop(inst);
        eprintln!("T5 pan L-energy {pl} R-energy {pr}");
        assert!(
            pr < pl * 0.5,
            "L-only feed did not stay left in the echo (L {pl} R {pr})"
        );

        // ---- 2b. width = 0 => BIT-IDENTICAL tail (exact mono) -----------
        let (wl, wr) = run_st(0.0);
        let (tl0, tr0, td0) = tail(&wl, &wr);
        let exact = wl
            .iter()
            .zip(wr.iter())
            .all(|(a, b)| a.to_bits() == b.to_bits());
        eprintln!("T5 tail w0: L {tl0} R {tr0} D {td0} bitexact {exact}");
        assert!(
            td0 == 0.0 && exact,
            "width 0 is not an exact mono tail (dif {td0})"
        );

        // ---- 3. v1 fallback == ST path LEFT at default width ------------
        // Self-contained pair of fresh runs (same frozen params) so the
        // comparison can never drift from another section's settings.
        {
            let p = dp; // echo off, verb full, width default 1.0
            let st = reg.create_instance("space_echo", sr, &p).expect("st3");
            let mono = reg.create_instance("space_echo", sr, &p).expect("v13");
            let mut exact3 = true;
            for i in 0..n {
                let l = unsafe { st.call_sample_st(imp(i), imp(i), &p, 0.0) }.0;
                let y = mono.process_private(imp(i));
                if y.to_bits() != l.to_bits() {
                    exact3 = false;
                    break;
                }
            }
            drop(st);
            drop(mono);
            assert!(
                exact3,
                "v1 mono path drifted from the ST path's left channel"
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Tier 5 persistence guard: param indices are STICKY per script stem
    /// (saved chain rows reference them by index), so the stereo upgrade
    /// had to APPEND `width` — this pin freezes the historical label list
    /// and defaults in order and fails loudly if anyone reorders, renames
    /// or re-tunes 0..10, or flips the v3 flag semantics (stereo yes,
    /// sidechain no: `desc.sidechain` is exact-v2-only, tier-3b rule).
    #[test]
    #[ignore = "slow-tier: wall-clock heavy (script-compile/render)"]
    fn tier5_space_echo_params_appended_only() {
        if !rustc_available() {
            return;
        }
        let dir = temp_dir("t5params");
        let mut reg = Registry::open(dir.clone());
        for (name, src) in EXAMPLES {
            std::fs::write(dir.join(name), *src).unwrap();
        }
        reg.rescan();
        let d = reg.desc("space_echo").expect("space_echo desc");
        let want: [(&str, f32); 12] = [
            ("time", 0.38),
            ("feedback", 0.62),
            ("tone", 3600.0),
            ("wobble", 0.0),
            ("rate", 0.6),
            ("decay", 0.84),
            ("damp", 2800.0),
            ("mix", 0.4),
            ("out", 1.0),
            ("echo", 1.0),
            ("verb", 1.0),
            ("width", 1.0),
        ];
        assert_eq!(d.params.len(), 12);
        for (k, (lab, def)) in want.into_iter().enumerate() {
            assert_eq!(d.params[k].label, lab, "param {k} label changed");
            assert!(
                (d.params[k].default - def).abs() < 1e-6,
                "param {k} default changed"
            );
        }
        assert!(d.stereo, "tier-5 space_echo is an ABI-v3 script");
        assert!(
            !d.sidechain,
            "v3 flag semantics: sidechain is exact-v2-only"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Native Suite tier 5 candidate #2 (docs/EFFECT-SUITE.md): phaser and flanger
    /// upgraded to ABI-v3 stereo (dual-path vintage sweep / shared comb
    /// with opposite-sweep sides). STRUCTURE pins per the tier-4 rule —
    /// an energy gate cannot tell a real stereo script from one mono
    /// signal played twice:
    ///  * spread 0 ⇒ BIT-identical L/R for identical inputs,
    ///  * default spread ⇒ decorrelated sweep (probe-measured D/RMS:
    ///    phaser 1.27, flanger 0.67 — thresholds well below),
    ///  * flanger hard-panned L: dry keeps its side (R exactly 0 in the
    ///    dry window) while the shared comb feeds BOTH sides,
    ///  * v1 fallback ≡ ST-path LEFT bit-for-bit — the tier-4 mono pins
    ///    and every pre-tier-5 chain keep measuring the same circuit.
    ///
    /// Also freezes the param tables (0..6 sticky, 7 = appended `spread`).
    #[test]
    #[ignore = "slow-tier: wall-clock heavy (script-compile/render)"]
    fn tier5_phaser_flanger_stereo() {
        if !rustc_available() {
            return;
        }
        let dir = temp_dir("t5pf");
        let mut reg = Registry::open(dir.clone());
        for (name, src) in EXAMPLES {
            std::fs::write(dir.join(name), *src).unwrap();
        }
        reg.rescan();

        // Deterministic LCG noise (never std::rand — pins must replay).
        let n: usize = 14400;
        let mut noise = Vec::with_capacity(n);
        let mut seed: u32 = 0x5eed_1234;
        for _ in 0..n {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            noise.push(((seed >> 8) as f32) * (2.0 / 16777216.0) - 1.0);
        }
        let sr = 48000.0f64;

        for (stem, min_decor) in [("phaser", 0.5f64), ("flanger", 0.3f64)] {
            let d = reg.desc(stem).unwrap_or_else(|| panic!("{stem} missing"));
            assert!(d.stereo, "{stem}: must load as an ABI-v3 stereo script");
            assert!(!d.sidechain, "{stem}: sidechain flag is exact-v2-only");
            assert_eq!(
                d.params.len(),
                8,
                "{stem}: seven sticky params + appended spread"
            );
            assert_eq!(d.params[7].label, "spread", "param 7 appended as 'spread'");
            assert!(
                (d.params[7].default - 0.5).abs() < 1e-6,
                "spread default 0.5 — wide out of the box"
            );

            let mut dp = [0.0f32; MAX_PARAMS];
            for (k, pd) in reg.desc(stem).unwrap().params.iter().enumerate() {
                dp[k] = pd.default;
            }
            let run = |spread: f32| -> (Vec<f32>, Vec<f32>) {
                let inst = reg.create_instance(stem, sr, &dp).expect("inst");
                let mut p = dp;
                p[7] = spread;
                let (mut yl, mut yr) = (Vec::with_capacity(n), Vec::with_capacity(n));
                for &sx in noise.iter().take(n) {
                    let (l, r) = unsafe { inst.call_sample_st(sx, sx, &p, 0.0) };
                    yl.push(l);
                    yr.push(r);
                }
                drop(inst);
                (yl, yr)
            };

            // 1. spread 0 => bit-exact mono for identical inputs.
            let (zl, zr) = run(0.0);
            let bad = zl
                .iter()
                .zip(&zr)
                .filter(|(a, b)| a.to_bits() != b.to_bits())
                .count();
            assert_eq!(
                bad, 0,
                "{stem}: spread 0 is not an exact-mono output ({bad} differing samples)"
            );

            // 2. default spread => the sweep splits the sides.
            let (yl, yr) = run(0.5);
            let (mut el, mut er, mut ed) = (0.0f64, 0.0f64, 0.0f64);
            for i in 2000..12000 {
                el += (yl[i] as f64).powi(2);
                er += (yr[i] as f64).powi(2);
                ed += (yl[i] as f64 - yr[i] as f64).powi(2);
            }
            let m = 10000.0;
            let decor = (ed / m).sqrt() / (((el / m).sqrt() + (er / m).sqrt()) * 0.5).max(1e-12);
            eprintln!("T5 {stem} decor {decor}");
            assert!(
                decor > min_decor,
                "{stem}: sweep never split the sides (D/RMS {decor})"
            );

            // 3. v1 fallback == ST path LEFT, bit-for-bit.
            let st = reg.create_instance(stem, sr, &dp).expect("st5");
            let mono = reg.create_instance(stem, sr, &dp).expect("v15");
            let mut drift = 0usize;
            for &sx in noise.iter().take(n) {
                let l = unsafe { st.call_sample_st(sx, sx, &dp, 0.0) }.0;
                let y = unsafe { mono.call_sample(sx, &dp) };
                if y.to_bits() != l.to_bits() {
                    drift += 1;
                }
            }
            drop(st);
            drop(mono);
            assert_eq!(
                drift, 0,
                "{stem}: v1 mono path drifted from the ST left channel"
            );
        }

        // 4. Flanger image: hard-panned L — the DRY click stays exactly
        // left, and the shared comb (mono by topology) feeds both sides
        // about equally. Both halves matter: wet-only-left would fake
        // "image preservation" while killing the width.
        {
            let mut dp = [0.0f32; MAX_PARAMS];
            for (k, pd) in reg.desc("flanger").unwrap().params.iter().enumerate() {
                dp[k] = pd.default;
            }
            let inst = reg.create_instance("flanger", sr, &dp).expect("fl inst");
            let (mut er95, mut el3, mut er3) = (0.0f64, 0.0f64, 0.0f64);
            for i in 0..20000 {
                let x = if i == 100 { 1.0f32 } else { 0.0 };
                let (l, r) = unsafe { inst.call_sample_st(x, 0.0, &dp, 0.0) };
                if (95..101).contains(&i) {
                    er95 += (r as f64).powi(2);
                }
                if (300..1500).contains(&i) {
                    el3 += (l as f64).powi(2);
                    er3 += (r as f64).powi(2);
                }
            }
            drop(inst);
            assert_eq!(er95, 0.0, "L-only impulse leaked into the RIGHT dry path");
            assert!(el3 > 1e-5, "comb did not ring in L ({el3})");
            assert!(
                er3 > 1e-5 && er3 < el3 * 4.0 && el3 < er3 * 4.0,
                "shared comb unbalanced between sides (L {el3} R {er3})"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Native Suite tier 5b (docs/EFFECT-SUITE.md): shifter / gater / pitchshft /
    /// vocoder upgraded to ABI-v3 stereo. STRUCTURE pins per the tier-4
    /// rule (energy gates cannot tell a real stereo script from one mono
    /// signal played twice). Measured probe values (2026-11-07): decor
    /// shifter 1.41, gater 0.93 (antiphase 2.00), vocoder 0.43,
    /// pitchshft 1.43; vocoder downmix error 1.1e-8 against a 0.25 peak.
    ///  * spread 0 ⇒ BIT-identical L/R for identical inputs (all four),
    ///  * default spread ⇒ decorrelation floors (halves of measured),
    ///  * true-rail scripts (shifter/gater/pitchshft): a hard-panned L
    ///    impulse leaves the R rail EXACTLY zero — no cross-feed at all,
    ///  * vocoder: the antisymmetric band interleave keeps the mono
    ///    downmix equal to the v2 mono circuit at ANY spread,
    ///  * v1 fallback ≡ ST-path LEFT bit-for-bit (vocoder: v1 stays the
    ///    documented passthrough).
    #[test]
    #[ignore = "slow-tier: wall-clock heavy (script-compile/render)"]
    fn tier5b_stereo_mods() {
        if !rustc_available() {
            return;
        }
        let dir = temp_dir("t5b");
        let mut reg = Registry::open(dir.clone());
        for (name, src) in EXAMPLES {
            std::fs::write(dir.join(name), *src).unwrap();
        }
        reg.rescan();

        let n: usize = 14400;
        let mut noise = Vec::with_capacity(n);
        let mut seed: u32 = 0x5eed_1234;
        for _ in 0..n {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            noise.push(((seed >> 8) as f32) * (2.0 / 16777216.0) - 1.0);
        }
        let sr = 48000.0f64;
        let defp = |stem: &str| -> [f32; MAX_PARAMS] {
            let mut dp = [0.0f32; MAX_PARAMS];
            for (k, pd) in reg.desc(stem).unwrap().params.iter().enumerate() {
                dp[k] = pd.default;
            }
            dp
        };

        // ---- shared shape: bit-exact 0, decor floor, hard-pan image,
        // fallback identity — for the three true-rail scripts.
        // (stem, spread idx, decor floor, extra param tweak)
        for (stem, sidx, min_decor, tweak) in [
            ("shifter", 4usize, 0.6f64, 0.0f32),
            ("gater", 7, 0.5, 0.0),
            ("pitchshft", 10, 0.6, 5.0),
        ] {
            let d = reg.desc(stem).unwrap_or_else(|| panic!("{stem} missing"));
            assert!(d.stereo, "{stem}: must load as an ABI-v3 stereo script");
            assert!(!d.sidechain, "{stem}: sidechain flag is exact-v2-only");
            assert!(
                d.params[sidx].label.starts_with("spread"),
                "{stem}: param {sidx} is spread"
            );
            let mut dp = defp(stem);
            if tweak != 0.0 {
                dp[1] = tweak; // pitchshft semitones: an idle shifter never decorrelates
            }
            let run = |spread: f32| -> (Vec<f32>, Vec<f32>) {
                let inst = reg.create_instance(stem, sr, &dp).expect("inst");
                let mut p = dp;
                p[sidx] = spread;
                let (mut yl, mut yr) = (Vec::with_capacity(n), Vec::with_capacity(n));
                for &sx in noise.iter().take(n) {
                    let (l, r) = unsafe { inst.call_sample_st(sx, sx, &p, 0.0) };
                    yl.push(l);
                    yr.push(r);
                }
                drop(inst);
                (yl, yr)
            };

            // 1. spread 0 => bit-exact mono for identical inputs.
            let (zl, zr) = run(0.0);
            let bad = zl
                .iter()
                .zip(&zr)
                .filter(|(a, b)| a.to_bits() != b.to_bits())
                .count();
            assert_eq!(
                bad, 0,
                "{stem}: spread 0 is not an exact-mono output ({bad} differing samples)"
            );

            // 2. default spread => the sides split.
            let (yl, yr) = run(0.5);
            let (mut el, mut er, mut ed) = (0.0f64, 0.0f64, 0.0f64);
            for i in 2000..12000 {
                el += (yl[i] as f64).powi(2);
                er += (yr[i] as f64).powi(2);
                ed += (yl[i] as f64 - yr[i] as f64).powi(2);
            }
            let m = 10000.0;
            let decor = (ed / m).sqrt() / (((el / m).sqrt() + (er / m).sqrt()) * 0.5).max(1e-12);
            eprintln!("T5b {stem} decor {decor}");
            assert!(
                decor > min_decor,
                "{stem}: the spread never split the sides (D/RMS {decor})"
            );

            // 3. hard-panned L impulse: the R rail stays EXACTLY zero —
            // these scripts are per-side circuits, any R energy at all
            // would mean a cross-feed nobody asked for. WINDOW 12000:
            // pitchshft's mod delay line is 6000 samples deep, so a
            // shorter window cannot reach the wet taps and a wet
            // cross-feed sabotage would sail through (tier-5b sabotage
            // matrix caught exactly this).
            let inst = reg.create_instance(stem, sr, &dp).expect("inst5b");
            let mut p = dp;
            p[sidx] = 0.5;
            let mut ermax = 0.0f32;
            for i in 0..12000usize {
                let x = if i == 100 { 1.0f32 } else { 0.0 };
                let (_, r) = unsafe { inst.call_sample_st(x, 0.0, &p, 0.0) };
                ermax = ermax.max(r.abs());
            }
            drop(inst);
            assert_eq!(
                ermax, 0.0,
                "{stem}: hard-panned L leaked {ermax} into the R rail"
            );

            // 4. v1 fallback == ST path LEFT, bit-for-bit.
            let st = reg.create_instance(stem, sr, &dp).expect("st5b");
            let mono = reg.create_instance(stem, sr, &dp).expect("v15b");
            let mut drift = 0usize;
            for &sx in noise.iter().take(n) {
                let l = unsafe { st.call_sample_st(sx, sx, &dp, 0.0) }.0;
                let y = unsafe { mono.call_sample(sx, &dp) };
                if y.to_bits() != l.to_bits() {
                    drift += 1;
                }
            }
            drop(st);
            drop(mono);
            assert_eq!(
                drift, 0,
                "{stem}: v1 mono path drifted from the ST left channel"
            );
        }

        // ---- vocoder: shared envelopes + antisymmetric band interleave.
        {
            let stem = "vocoder";
            let d = reg.desc(stem).unwrap();
            assert!(d.stereo, "vocoder must load through the v3 entry");
            assert!(
                !d.sidechain,
                "vocoder flags stereo, never sidechain (tier-3b semantics)"
            );
            let dp = defp(stem);
            assert_eq!(dp[8], 0.5, "vocoder spread default 0.5");
            // Carrier AND key ride the same noise stream (envs must open).
            let run = |spread: f32| -> (Vec<f32>, Vec<f32>) {
                let inst = reg.create_instance(stem, sr, &dp).expect("voc inst");
                let mut p = dp;
                p[8] = spread;
                let (mut yl, mut yr) = (Vec::with_capacity(n), Vec::with_capacity(n));
                for &sx in noise.iter().take(n) {
                    let (l, r) = unsafe { inst.call_sample_st(sx, sx, &p, sx) };
                    yl.push(l);
                    yr.push(r);
                }
                drop(inst);
                (yl, yr)
            };
            let (zl, zr) = run(0.0);
            let bad = zl
                .iter()
                .zip(&zr)
                .filter(|(a, b)| a.to_bits() != b.to_bits())
                .count();
            assert_eq!(
                bad, 0,
                "vocoder: spread 0 is not an exact-mono output ({bad} differing)"
            );

            let (yl, yr) = run(0.5);
            let (mut el, mut er, mut ed) = (0.0f64, 0.0f64, 0.0f64);
            for i in 2000..12000 {
                el += (yl[i] as f64).powi(2);
                er += (yr[i] as f64).powi(2);
                ed += (yl[i] as f64 - yr[i] as f64).powi(2);
            }
            let m = 10000.0;
            let decor = (ed / m).sqrt() / (((el / m).sqrt() + (er / m).sqrt()) * 0.5).max(1e-12);
            eprintln!("T5b vocoder decor {decor}");
            assert!(
                decor > 0.25,
                "vocoder: band interleave never split the sides (D/RMS {decor})"
            );

            // Downmix invariance: (L+R)/2 == the v2 mono circuit (a fresh
            // process_sc instance) — the side component must be exactly
            // antisymmetric, so the mono sum is untouchable by `spread`.
            let mono = reg.create_instance(stem, sr, &dp).expect("voc mono");
            let mut worst = 0.0f64;
            let mut peak = 0.0f64;
            for i in 0..n {
                let m0 = unsafe { mono.call_sample_sc(noise[i], &dp, noise[i]) };
                let dm = (yl[i] as f64 + yr[i] as f64) * 0.5;
                worst = worst.max((dm - m0 as f64).abs());
                peak = peak.max(m0.abs() as f64);
            }
            drop(mono);
            assert!(peak > 0.05, "vocoder sc path silent ({peak})");
            assert!(
                worst < peak * 1e-4,
                "vocoder: spread changed the mono downmix ({worst:.2e} vs peak {peak:.3})"
            );

            // v1 semantics: the vocoder stays a documented passthrough.
            let v1 = reg.create_instance(stem, sr, &dp).expect("voc v1");
            let mut drift = 0usize;
            for &sx in noise.iter().take(n) {
                if unsafe { v1.call_sample(sx, &dp) }.to_bits() != sx.to_bits() {
                    drift += 1;
                }
            }
            drop(v1);
            assert_eq!(drift, 0, "vocoder: v1 entry stopped passing through");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Tier-5b persistence guard (mirrors tier5_space_echo_params_appended_only):
    /// chain rows index params by SLOT, so the stereo upgrade had to APPEND
    /// `spread` in all four scripts. This freezes the historical label +
    /// default tables in order and fails if anyone reorders, renames or
    /// re-tunes the sticky 0..N-1 params, or flips the v3 flag semantics.
    #[test]
    #[ignore = "slow-tier: wall-clock heavy (script-compile/render)"]
    fn tier5b_params_appended_only() {
        if !rustc_available() {
            return;
        }
        let dir = temp_dir("t5bparams");
        let mut reg = Registry::open(dir.clone());
        for (name, src) in EXAMPLES {
            std::fs::write(dir.join(name), *src).unwrap();
        }
        reg.rescan();
        macro_rules! freeze {
            ($stem:expr, [$($lab:expr => $def:expr),+], $spread_lab:expr) => {{
                let d = reg.desc($stem).unwrap_or_else(|| panic!("{} desc", $stem));
                let want: &[(&str, f32)] = &[$(($lab, $def)),+];
                assert_eq!(d.params.len(), want.len() + 1, "{}: exactly one appended param", $stem);
                for (k, (lab, def)) in want.iter().enumerate() {
                    assert_eq!(&d.params[k].label, lab, "{}: sticky param {k} label changed", $stem);
                    assert!((d.params[k].default - def).abs() < 1e-6, "{}: sticky param {k} default changed", $stem);
                }
                let last = d.params.len() - 1;
                assert!(d.params[last].label.starts_with("spread"), "{}: appended param must be 'spread…'", $stem);
                assert!((d.params[last].default - 0.5).abs() < 1e-6, "{}: spread default 0.5 — wide out of the box", $stem);
                assert!(d.stereo, "{}: tier-5b script must be ABI v3", $stem);
                assert!(!d.sidechain, "{}: sidechain flag is exact-v2-only", $stem);
            }};
        }
        freeze!("shifter", [
            "shift Hz" => 240.0, "feedback" => 0.0, "mix" => 1.0, "out" => 1.0
        ], "spread");
        // gater went tier-6 after tier-5b: the shape label's "(0 sine/…)"
        // hint moved into META (an enum picker renders it), and `host` was
        // appended after spread. The freeze below pins that every RANGE and
        // DEFAULT of params 0..7 survived untouched — only that one label's
        // text changed, plus the new trailing param.
        {
            let d = reg.desc("gater").expect("gater desc");
            let want: &[(&str, f32)] = &[
                ("rate", 2.0),
                ("shape", 2.0),
                ("width/decay", 0.5),
                ("smooth ms", 4.0),
                ("phase", 0.0),
                ("mix", 1.0),
                ("out", 1.0),
                ("spread (R lane offset x180deg)", 0.5),
                ("host", 0.0),
            ];
            assert_eq!(
                d.params.len(),
                want.len(),
                "gater: 9 params after host append"
            );
            for (k, (lab, def)) in want.iter().enumerate() {
                assert_eq!(&d.params[k].label, lab, "gater: param {k} label changed");
                assert!(
                    (d.params[k].default - def).abs() < 1e-6,
                    "gater: param {k} default changed"
                );
            }
            assert!(d.stereo, "gater: still an ABI-v4 stereo script");
            assert!(!d.sidechain, "gater: sidechain flag is exact-v2-only");
        }
        // v1234 appends the modulator level; the original nine indices
        // (including spread) remain frozen for projects and automation.
        let voc = reg.desc("vocoder").unwrap();
        let want = [
            ("attack ms", 5.0), ("release ms", 60.0), ("peakiness", 1.3),
            ("freq low", 220.0), ("freq high", 7500.0), ("brightness", 0.0),
            ("mix", 1.0), ("out", 1.1), ("spread", 0.5), ("modulator level", 1.0),
        ];
        assert_eq!(voc.params.len(), want.len());
        for (param, (label, default)) in voc.params.iter().zip(want) {
            assert_eq!(param.label, label);
            assert!((param.default - default).abs() < 1e-6, "{label} default changed");
        }
        assert!(voc.stereo && !voc.sidechain, "vocoder keeps its stereo ABI");
        freeze!("pitchshft", [
            "mode" => 0.0, "semitones" => 0.0, "fine cents" => 0.0,
            "strength" => 0.7, "slew ms" => 15.0, "tone" => 0.8, "wet" => 1.0,
            "gain" => 1.0, "ref Hz" => 440.0, "gate dB" => -55.0
        ], "spread");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Native Suite tier 6 CAPABILITY PIN (docs/EFFECT-SUITE.md: param metadata +
    /// host sync): v4 param meta surfaces host-side as enum pickers and
    /// engineering units, and `host = song` locks a script's wheel to the
    /// transport push — sample-exact against BPM, jumping on seeks, held
    /// while paused, and self-advancing between pushes (block-size
    /// agnostic), with free mode left bit-identical for old sessions.
    #[test]
    #[ignore = "slow-tier: wall-clock heavy (script-compile/render)"]
    fn tier6_param_metadata_and_host_sync() {
        if !rustc_available() {
            return;
        }
        let dir = temp_dir("t6sync");
        let mut reg = Registry::open(dir.clone());
        for (name, src) in EXAMPLES {
            std::fs::write(dir.join(name), *src).unwrap();
        }
        reg.rescan();

        // ---- meta surfaces host-side ------------------------------------
        let g = reg
            .create_instance("gater", 48000.0, &[])
            .expect("gater inst");
        assert_eq!(
            g.param_meta(1).labels,
            vec!["sine", "tri", "pulse", "pluck", "rnd"]
        );
        assert_eq!(g.param_meta(8).labels, vec!["free", "song"]);
        assert_eq!(g.param_meta(0).unit, SLOOPER_UNIT_HZ);
        assert_eq!(g.param_meta(3).unit, SLOOPER_UNIT_MS);
        let plain = g.param_meta(5); // mix: declared plain
        assert_eq!((plain.unit, plain.labels.len(), plain.step), (0, 0, 0.0));
        let d = reg.desc("gater").unwrap();
        let (lo, hi) = (d.params[0].min, d.params[0].max);
        let hz = lo + 0.5 * (hi - lo);
        let want = if hz >= 1000.0 {
            format!("{:.2} kHz", hz / 1000.0)
        } else {
            format!("{:.1} Hz", hz)
        };
        assert_eq!(g.fmt_param(0, 0.5, lo, hi), want, "Hz unit formats");
        assert_eq!(g.fmt_param(8, 0.0, 0.0, 1.0), "free");
        assert_eq!(g.fmt_param(8, 1.0, 0.0, 1.0), "song");
        drop(g);
        let o = reg
            .create_instance("overdrive", 48000.0, &[])
            .expect("drive inst");
        assert_eq!(
            o.param_meta(1).labels,
            vec!["soft sat", "hard clip", "fold", "silky"]
        );
        drop(o);
        let od = reg.desc("overdrive").unwrap();
        assert!(!od.stereo, "v4 declared-mono flag must stick");
        assert!(
            !od.sidechain,
            "graceful process_sc must not read as sidechain"
        );
        assert!(
            reg.desc("autopan").unwrap().stereo,
            "autopan declares true stereo"
        );

        // ---- host = song locks the wheel ----------------------------------
        let sr = 48000.0f64;
        let bpm = 120.0f64;
        let inst = reg.create_instance("gater", sr, &[]).expect("sync inst");
        let mut dp = [0.0f32; MAX_PARAMS];
        for (k, pd) in reg.desc("gater").unwrap().params.iter().enumerate() {
            dp[k] = pd.default;
        }
        dp[0] = 0.5; // song mode: 0.5 cycles per beat = one 1 s period @120
        dp[1] = 2.0; // pulse
        dp[2] = 0.5; // duty
        dp[3] = 0.1; // nearly hard edges
        dp[8] = 1.0; // HOST = SONG
        let push = |inst: &Instance, from_beats: f64, playing: bool| {
            let pos = (from_beats * sr * 60.0 / bpm) as i64;
            inst.push_sync(&SyncInfoV1::block(pos, playing, bpm, 4.0, sr));
        };
        let feed = |inst: &Instance, n: usize, p: &[f32; MAX_PARAMS]| -> Vec<f32> {
            (0..n)
                .map(|_| unsafe { inst.call_sample_st(1.0, 1.0, p, 0.0).0 })
                .collect()
        };
        let peak = |y: &[f32]| -> f32 { y.iter().fold(0.0f32, |m, v| m.max(*v)) };

        // One full period in a single push: open for the first half-beat-
        // second, closed for the second (self-advance inside the block).
        push(&inst, 0.0, true);
        let y = feed(&inst, 48000, &dp);
        assert!(
            peak(&y[500..5000]) > 0.9,
            "song gate never opened ({})",
            peak(&y[500..5000])
        );
        assert!(
            peak(&y[30000..40000]) < 0.05,
            "song gate never closed ({})",
            peak(&y[30000..40000])
        );

        // Seek: push a pos inside the closed half → closed immediately.
        push(&inst, 1.0, true); // beat 1 = phase 0.5 = closed edge
        let y = feed(&inst, 2000, &dp);
        assert!(
            peak(&y) < 0.05,
            "seek to beat 1 did not jump the phase ({})",
            peak(&y)
        );

        // Paused: phase held at beat 0.25 (open) — output stays open.
        push(&inst, 0.25, false);
        let y = feed(&inst, 2000, &dp);
        assert!(
            peak(&y[1000..]) > 0.9,
            "paused push did not hold the open phase"
        );

        // Block-size agnostic: 1000-sample pushes along the same timeline
        // reproduce the open half / closed half split.
        push(&inst, 0.0, true);
        let mut split = Vec::with_capacity(48000);
        for b in 0..48 {
            split.extend(feed(&inst, 1000, &dp));
            push(&inst, (b + 1) as f64 * (1000.0 * bpm / (60.0 * sr)), true);
        }
        assert!(
            peak(&split[500..20000]) > 0.9,
            "split run lost the open half"
        );
        assert!(
            peak(&split[30000..47000]) < 0.05,
            "split run never closed ({})",
            peak(&split[30000..47000])
        );

        // Free mode default: the very same instance ignores sync pushes.
        dp[8] = 0.0;
        push(&inst, 0.0, true);
        let free = feed(&inst, 48000, &dp);
        assert!(peak(&free) > 0.9, "free mode must still gate normally");
        drop(inst);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Native Suite tier 2 CAPABILITY PIN (docs/EFFECT-SUITE.md: folder file
    /// scan): the convolver must load `.wav` impulses from the impulses
    /// folder and the `ir` slider must select them. A delta IR has to
    /// reproduce its input as a one-hop-delayed single blip with NO tail
    /// — that only happens if WAV parse, normalization, FFT tables and
    /// partitioned convolution are all real. Index 0 (built-in hall)
    /// must instead produce a long decaying tail.
    #[test]
    #[ignore = "slow-tier: wall-clock heavy (script-compile/render)"]
    fn convolver_folder_ir_delta() {
        if !rustc_available() {
            return;
        }
        let dir = temp_dir("convir");
        let imp = dir.join("impulses");
        std::fs::create_dir_all(&imp).unwrap();
        std::env::set_var("SLOOPER_IMPULSES_DIR", &imp);
        // Minimal float32 mono WAV writer: one 1.0 delta.
        fn wav_f32(path: &std::path::Path, sr: u32, x: &[f32]) {
            let data: Vec<u8> = x.iter().flat_map(|v| v.to_le_bytes()).collect();
            let mut b: Vec<u8> = Vec::new();
            b.extend_from_slice(b"RIFF");
            // NB: keep this an u32 — `36 + data.len()` is usize and its
            // to_le_bytes() is EIGHT bytes (silent 4-byte header shift).
            b.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
            b.extend_from_slice(b"WAVEfmt ");
            b.extend_from_slice(&16u32.to_le_bytes());
            b.extend_from_slice(&3u16.to_le_bytes()); // IEEE float
            b.extend_from_slice(&1u16.to_le_bytes()); // mono
            b.extend_from_slice(&sr.to_le_bytes());
            b.extend_from_slice(&(sr * 4).to_le_bytes());
            b.extend_from_slice(&4u16.to_le_bytes());
            b.extend_from_slice(&32u16.to_le_bytes());
            b.extend_from_slice(b"data");
            b.extend_from_slice(&(data.len() as u32).to_le_bytes());
            b.extend_from_slice(&data);
            std::fs::write(path, b).unwrap();
        }
        wav_f32(&imp.join("a-delta.wav"), 48_000, &[1.0]);

        let mut reg = Registry::open(dir.clone());
        reg.rescan();
        let d = reg.desc("convolver").expect("convolver desc");
        assert_eq!(d.params.len(), 4);
        let inst = reg
            .create_instance("convolver", 48_000.0, &[])
            .expect("convolver instance");

        let run = |ir: f32| -> Vec<f32> {
            let mut p = [0.0f32; MAX_PARAMS];
            p[0] = ir;
            p[1] = 1.0; // full wet
            p[2] = 1.0;
            p[3] = 20_000.0; // damping open
            (0..24_000)
                .map(|i| {
                    let x = if i == 8000 { 1.0 } else { 0.0 };
                    unsafe { inst.call_sample(x, &p) }
                })
                .collect()
        };

        let y = run(1.0); // folder delta IR
        let pre = y[..8_000].iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!(pre < 1e-6, "convolver leaked before input (pre {pre})");
        let win: &[f32] = &y[8_000 + 1_000..8_000 + 2_100];
        let (pi, pv) =
            win.iter().enumerate().fold(
                (0, 0.0f32),
                |a, (i, v)| if v.abs() > a.1 { (i, *v) } else { a },
            );
        assert!(pv > 0.3, "delta IR produced no blip (peak {pv})");
        let after = y[8_000 + 1_000 + pi + 40..]
            .iter()
            .fold(0.0f32, |m, v| m.max(v.abs()));
        assert!(after < 1e-4, "delta IR must have no tail (tail {after})");

        let y = run(0.0); // built-in hall: long tail required
        let tail_e: f64 = y[8_000 + 4_000..]
            .iter()
            .map(|v| (*v as f64) * (*v as f64))
            .sum();
        assert!(
            tail_e > 1e-4,
            "built-in hall has no reverb tail (energy {tail_e})"
        );
        drop(inst);
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---- v146: convolver folder docs must match the real DSP ----------
    //      (card t_4d29ddbc) ---------------------------------------------

    fn v146_convolver_src() -> &'static str {
        EXAMPLES
            .iter()
            .find(|(n, _)| *n == "convolver.rs")
            .map(|(_, s)| *s)
            .expect("convolver.rs ships in EXAMPLES")
    }

    #[test]
    fn v146_convolver_readme_tells_the_truth() {
        // The README.txt the effect generates into the impulses folder
        // must describe the normalization tidy() ACTUALLY runs. The old
        // copy promised "peak-normalized" while tidy() energy-normalizes
        // on purpose ("Energy normalization — not peak") — users matching
        // two IRs by peak level got the opposite of the folder's own
        // instructions. No peak promise may survive anywhere in the
        // shipped script (the header comment carried the same claim).
        let src = v146_convolver_src();
        assert!(
            src.contains("then energy-normalized"),
            "generated README no longer states the energy normalization"
        );
        assert!(
            src.contains("so a short and a long IR sit at the same loudness"),
            "generated README lost the loudness model that explains WHY energy-normalize"
        );
        for stale in ["peak-normalized", "peak normalized"] {
            assert!(!src.contains(stale), "convolver.rs still says {stale:?}");
        }
    }

    #[test]
    fn v146_convolver_desc_folder_hint_is_os_gated() {
        // DESC/DESC4 must not bake one OS's impulses path into EVERY
        // OS's effect list (Windows users were sent to
        // ~/.local/share/... — a directory that does not exist there).
        // The hint is ONE OS-gated const that both DESCs share.
        let src = v146_convolver_src();
        assert_eq!(
            src.matches("description: DESC_TEXT.as_ptr()").count(),
            2,
            "DESC and DESC4 must both read the shared OS-gated const"
        );
        // The sentence exists in exactly two copies (one per cfg arm) —
        // it must never get re-inlined into the DESC statics (that is
        // how the two copies drifted apart before).
        assert_eq!(
            src.matches("Editor lists what loaded.").count(),
            2,
            "description sentence duplicated — second drift point detected"
        );
        // Each cfg arm carries its OWN OS's folder path, guard attached.
        let lines: Vec<&str> = src.lines().collect();
        let win = lines
            .iter()
            .position(|l| l.contains("%LOCALAPPDATA%\\\\slooper\\\\impulses - index 0"))
            .expect("windows folder hint in DESC_TEXT");
        let nix = lines
            .iter()
            .position(|l| l.contains("~/.local/share/slooper/impulses - index 0"))
            .expect("unix folder hint in DESC_TEXT");
        assert_eq!(lines[win - 2].trim(), "#[cfg(windows)]", "windows hint lost its cfg guard");
        assert_eq!(lines[nix - 2].trim(), "#[cfg(not(windows))]", "unix hint lost its cfg guard");
        assert!(lines[win].contains("Convolution reverb") && lines[nix].contains("Convolution reverb"));
        // One copy of each hint, and the old cfg-less Linux literal is
        // gone from every description position.
        assert_eq!(src.matches("~/.local/share/slooper/impulses - index 0").count(), 1);
        assert_eq!(src.matches("%LOCALAPPDATA%\\\\slooper\\\\impulses - index 0").count(), 1);
    }

    #[test]
    fn v146_convolver_folder_artifacts_say_energy() {
        // Runtime half of the honesty gate: create() WRITES the folder
        // README and the loader READS the DESC — assert what a user
        // actually meets, not just the source needles. The Windows
        // polarity of the desc check executes on the windows-native CI
        // suite (same pin, cfg split).
        // No peak promise may survive anywhere in the script either.
        for stale in ["peak-normalized", "peak normalized"] {
            assert!(!v146_convolver_src().contains(stale), "convolver.rs still says {stale:?}");
        }
        if !rustc_available() {
            return;
        }
        let dir = temp_dir("v146conv");
        let imp = dir.join("impulses");
        std::env::set_var("SLOOPER_IMPULSES_DIR", &imp);
        let mut reg = Registry::open(dir.clone());
        reg.rescan();
        let inst = reg
            .create_instance("convolver", 48_000.0, &[])
            .expect("convolver instance");
        let readme = std::fs::read_to_string(imp.join("README.txt"))
            .expect("create() must drop README.txt into the impulses folder");
        assert!(
            readme.contains("then energy-normalized"),
            "written README lacks the energy wording:\n{readme}"
        );
        assert!(
            readme.contains("so a short and a long IR sit at the same loudness"),
            "written README lacks the loudness model:\n{readme}"
        );
        assert!(!readme.contains("peak-normalized"), "written README still promises peak:\n{readme}");
        let d = reg.desc("convolver").expect("convolver desc");
        let text = d.description.clone().unwrap_or_default();
        #[cfg(windows)]
        let (want, foreign) = ("%LOCALAPPDATA%\\slooper\\impulses", "~/.local/share/slooper/impulses");
        #[cfg(not(windows))]
        let (want, foreign) = ("~/.local/share/slooper/impulses", "%LOCALAPPDATA%");
        assert!(text.contains(want), "effect list shows {text:?} — expected the {want:?} folder hint");
        assert!(!text.contains(foreign), "effect list leaks the other OS's folder: {text:?}");
        drop(inst);
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---- v223: OPT-R2 convolver Hermitian-core parity gates -------------
    //      (card t_8fdcf81d). The f64 full-complex partitioned pipeline
    //      became a half-spectrum (real-signal) f32 core at 2.3-2.6x the
    //      speed. Pins prove the DSP is the same machine:
    //      (a) exact time-domain FIR reference through the multi-partition
    //          ring (delay/gain/scale/partition-alignment drift shows at
    //          O(1e-2); f32 pipeline noise measures O(1e-5) on the rig),
    //      (b) built-in hall tail golden windows recorded FROM THE OLD f64
    //          BUILD on the dsp-audio-probe rig (absolute dBFS, v14 law),
    //      (c) source law for the new hot path (exact-form needles per the
    //          v216/v221 doctrine).

    /// Float32 mono WAV writer — twin of convolver_folder_ir_delta's.
    fn v223_wav_f32(path: &std::path::Path, sr: u32, x: &[f32]) {
        let data: Vec<u8> = x.iter().flat_map(|v| v.to_le_bytes()).collect();
        let mut b: Vec<u8> = Vec::new();
        b.extend_from_slice(b"RIFF");
        // NB: u32 — an usize to_le_bytes() is EIGHT bytes (header shift).
        b.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&3u16.to_le_bytes()); // IEEE float
        b.extend_from_slice(&1u16.to_le_bytes()); // mono
        b.extend_from_slice(&sr.to_le_bytes());
        b.extend_from_slice(&(sr * 4).to_le_bytes());
        b.extend_from_slice(&4u16.to_le_bytes());
        b.extend_from_slice(&32u16.to_le_bytes());
        b.extend_from_slice(b"data");
        b.extend_from_slice(&(data.len() as u32).to_le_bytes());
        b.extend_from_slice(&data);
        std::fs::write(path, b).unwrap();
    }

    /// Deterministic drive stream — the v14-family LCG, amp 0.3, bit-exact
    /// with the probe rig that recorded the golden windows.
    fn v223_lcg_frame(s: &mut u32) -> f32 {
        *s = s.wrapping_mul(1103515245).wrapping_add(12345) & 0x7FFF_FFFF;
        (0.3 * ((*s as f64 / 2147483647.0) * 2.0 - 1.0)) as f32
    }

    #[test]
    fn v223_convolver_partitioned_fir_matches_reference() {
        // Four known taps spanning partitions 0,1,2 (FL=1024): the wet
        // output must equal the exact time-domain FIR of the damped input,
        //     y[T] = sum_j h'[j] * x_lp[T - FL + 1 - j]
        // (index convention verified IDENTICAL on the f64 HEAD build via
        // the probe rig; energy-normalized taps: h' = h / ||h||).
        if !rustc_available() {
            return;
        }
        let dir = temp_dir("v223fir");
        let imp = dir.join("impulses");
        std::fs::create_dir_all(&imp).unwrap();
        std::env::set_var("SLOOPER_IMPULSES_DIR", &imp);
        let taps: [(usize, f32); 4] = [(0, 1.0), (37, -0.5), (1500, 0.3), (2100, 0.2)];
        let mut ir = vec![0.0f32; 2101];
        for (j, v) in taps {
            ir[j] = v;
        }
        v223_wav_f32(&imp.join("a-taps.wav"), 48_000, &ir);
        let e = taps
            .iter()
            .fold(0.0f64, |m, &(_, v)| m + (v as f64) * (v as f64))
            .sqrt();

        let mut reg = Registry::open(dir.clone());
        reg.rescan();
        let mut p = [0.0f32; MAX_PARAMS];
        p[0] = 1.0; // folder IR (index 1)
        p[1] = 1.0; // full wet
        p[2] = 1.0;
        p[3] = 20_000.0;
        let inst = reg
            .create_instance("convolver", 48_000.0, &p)
            .expect("convolver with folder IR");

        // Reference one-pole — same coefficient expression the script's
        // k_* guard computes for damp=20000 @ 48k.
        let a = 1.0 - (-(2.0 * std::f64::consts::PI) * 20000.0 / 48000.0).exp();
        let mut lp = 0.0f64;
        let mut xlp: Vec<f64> = Vec::with_capacity(24000);
        let mut y: Vec<f32> = Vec::with_capacity(24000);
        let mut s = 12345u32;
        for _ in 0..24000usize {
            let x = v223_lcg_frame(&mut s);
            lp += (x as f64 - lp) * a;
            xlp.push(lp);
            y.push(unsafe { inst.call_sample(x, &p) });
        }
        let mut worst = 0.0f64;
        let mut worst_t = 0usize;
        for t in 1024 + 12000..24000 - 8 {
            let mut want = 0.0f64;
            for (j, v) in taps {
                want += (v as f64 / e) * xlp[t - 1024 + 1 - j];
            }
            let d = (y[t] as f64 - want).abs();
            if d > worst {
                worst = d;
                worst_t = t;
            }
        }
        assert!(
            worst < 1.0e-4,
            "partitioned FIR drift: max|diff| {worst:.2e} at T={worst_t} — structural \
             drift shows >=1e-2; f32 pipeline noise floor measured ~1e-5"
        );
        drop(inst);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v223_convolver_hall_tail_golden_windows() {
        // Absolute dBFS windows over the built-in hall tail recorded from
        // the OLD f64 build on the dsp-audio-probe rig (same LCG drive,
        // 48k, damp 14k, full wet). The refactor must not move the room:
        // +-0.5 dB tolerance; f32 core vs f64 measured <0.005 dB apart.
        if !rustc_available() {
            return;
        }
        let dir = temp_dir("v223gold");
        let imp = dir.join("impulses");
        std::fs::create_dir_all(&imp).unwrap();
        std::env::set_var("SLOOPER_IMPULSES_DIR", &imp);
        let mut reg = Registry::open(dir.clone());
        reg.rescan();
        let mut p = [0.0f32; MAX_PARAMS];
        p[0] = 0.0; // built-in hall
        p[1] = 1.0;
        p[2] = 1.0;
        p[3] = 14_000.0;
        let inst = reg
            .create_instance("convolver", 48_000.0, &p)
            .expect("convolver built-in hall");
        let mut y: Vec<f32> = Vec::with_capacity(120000);
        let mut s = 12345u32;
        for i in 0..120000usize {
            let x = if i < 24000 { v223_lcg_frame(&mut s) } else { 0.0 };
            y.push(unsafe { inst.call_sample(x, &p) });
        }
        // Windows open after the noise ENDS (frame 24000).
        let golden: [(f64, usize, usize); 3] = [
            (-30.19, 24000 + 9600, 24000 + 12480),  // 200-260 ms
            (-54.55, 24000 + 24000, 24000 + 26880), // 500-560 ms
            (-86.86, 24000 + 43200, 24000 + 46080), // 900-960 ms
        ];
        for (g, a, b) in golden {
            let rms = (y[a..b].iter().map(|v| (*v as f64) * (*v as f64)).sum::<f64>()
                / (b - a) as f64)
                .sqrt();
            let db = 20.0 * rms.max(1e-12).log10();
            assert!(
                (db - g).abs() <= 0.5,
                "hall tail window {a}..{b} at {db:+.2} dBFS vs golden {g:+.2} \
                 (delta {:.2} dB > 0.5)",
                (db - g).abs()
            );
        }
        drop(inst);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v223_convolver_hermitian_core_source_law() {
        let src = v146_convolver_src();
        // The engine is the half-size packed complex FFT on fixed-length
        // f32 streams (bounds-check-free => vectorizable; f64 walk is the
        // retired design).
        assert!(
            src.contains("const FM: usize = FN / 2;"),
            "packed-engine size lost"
        );
        assert!(
            src.contains("const NB: usize = FM + 1;"),
            "half-spectrum bin count lost"
        );
        assert!(
            src.contains("fn fft(re: &mut [f32; FM], im: &mut [f32; FM], inverse: bool)"),
            "fft engine must be the f32 fixed-length FM twin"
        );
        // Half-spectrum storage: IR spectra AND the runtime ring. The
        // f64 Vec-pair tuple is the retired spectral state — forbidden.
        assert_eq!(
            src.matches("Vec<(Box<[f32; NB]>, Box<[f32; NB]>)>").count(),
            2,
            "Ir.spectra + Conv.xring must both be NB-long f32 half-spectra"
        );
        assert!(
            !src.contains("(Vec<f64>, Vec<f64>)"),
            "f64 spectral state must not return"
        );
        // The 1/M inverse scale rides the OLA (exact power-of-two) — on
        // BOTH de-interleaved streams, nowhere else.
        assert_eq!(
            src.matches("* INV_FM").count(),
            2,
            "OLA must fold the 1/M scale exactly once per stream (vr, vi)"
        );
        // k_* damp guard: EXACT-FORM active line (a reworded or
        // `if false &&` form trips this per the v216 law).
        let guard = "if damp != c.k_damp {";
        assert_eq!(
            src.lines().filter(|l| l.trim() == guard).count(),
            1,
            "k_* damp guard must own exactly one active line"
        );
        assert_eq!(
            src.matches(") * damp as f64 / c.sr).exp()").count(),
            1,
            "the per-frame damp exp() must stay single-homed inside the guard"
        );
        // Both spectrum producers share the forward half-unpack.
        assert_eq!(
            src.matches("half_forward(&").count(),
            2,
            "make_ir + process_block must call the shared half_forward"
        );
    }

    // --- W3 (WINDOWS-PORT): script artifacts follow the target suffix --------

    #[test]
    fn w3_stamped_artifact_target_ext() {
        let dir = temp_dir("w3-stamp");
        let reg = Registry::open(dir.clone());
        let src = dir.join("kick.rs");
        std::fs::write(&src, "// w3\n").unwrap();
        let p = reg.stamped_artifact("kick", &src).unwrap();
        assert_eq!(p.parent().unwrap().file_name().unwrap(), ".build");
        let name = p.file_name().unwrap().to_str().unwrap().to_string();
        assert!(name.starts_with("kick-"), "{name}");
        assert!(
            name.ends_with(&format!(".{}", crate::paths::dylib_ext())),
            "{name}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn w3_compile_effect_sidecars_follow_target_ext() {
        if !rustc_available() {
            return; // no compiler on this machine: nothing to exercise
        }
        let dir = temp_dir("w3-compile");
        let out = dir.join(format!("pin.{}", crate::paths::dylib_ext()));
        // Broken source: the poison marker must carry the target suffix.
        let bad = dir.join("bad.rs");
        std::fs::write(&bad, "fn broken( {").unwrap();
        let e = compile_effect(&bad, &out).unwrap_err();
        assert!(e.contains("compile failed"), "{e}");
        assert!(crate::paths::build_sidecar(&out, "failed").is_file());
        assert!(!out.is_file());
        // Good source: artifact itself carries the target suffix and the
        // staging sidecar is renamed away.
        let good = dir.join("good.rs");
        std::fs::write(&good, "pub fn _noop() {}\n").unwrap();
        compile_effect(&good, &out).unwrap();
        assert!(out.is_file(), "{} missing", out.display());
        assert!(!crate::paths::build_sidecar(&out, "tmp").is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn w3_rustc_hint_is_rustup_on_unix() {
        let h = rustc_install_hint();
        assert!(h.contains("rustup") && !h.contains("MSVC"), "{h}");
    }

    #[cfg(windows)]
    #[test]
    fn w3_rustc_hint_names_build_tools_on_windows() {
        let h = rustc_install_hint();
        assert!(
            h.contains("MSVC Build Tools") && h.contains("rustup"),
            "{h}"
        );
    }

    /// v70 SOURCE-SCAN invariant (quick tier, both OSes): every stock
    /// effect carries a complete ABI v4 metadata table — v4 entry point,
    /// `param_meta: META.as_ptr()`, one META entry per declared param,
    /// unit codes ONLY from the named SLOOPER_UNIT_* set (a bare number
    /// silently misreads if the ABI renumbers), and every enum label list
    /// backed by a declared `Labels<N>` static with exactly N strings.
    /// The scan runs on the EMBEDDED sources — what every install gets.
    #[test]
    fn v70_stock_effects_declare_full_meta() {
        const UNIT_EXPRS: [&str; 10] = [
            "0",
            "SLOOPER_UNIT_PERCENT",
            "SLOOPER_UNIT_DB",
            "SLOOPER_UNIT_HZ",
            "SLOOPER_UNIT_MS",
            "SLOOPER_UNIT_SEMITONES",
            "SLOOPER_UNIT_BEATS",
            "SLOOPER_UNIT_TIMES",
            "SLOOPER_UNIT_SAMPLES",
            "SLOOPER_UNIT_SECONDS",
        ];
        for (file, src) in EXAMPLES {
            assert!(
                src.contains("pub extern \"C\" fn slooper_effect_info_v4()"),
                "{file}: no ABI v4 entry point"
            );
            assert!(
                src.contains("param_meta: META.as_ptr()"),
                "{file}: DESC4 without param_meta"
            );
            let mstart = src
                .find("static META: [ParamMetaV1")
                .unwrap_or_else(|| panic!("{file}: no META static"));
            let block = &src[mstart..mstart + src[mstart..].find("];").unwrap() + 2];
            // entry count == n_params (resolve NPARAMS const when used)
            let n_meta = block.matches("ParamMetaV1 {").count();
            let np_at = src.find("n_params:").expect("n_params field");
            let mut nexpr = src[np_at + "n_params:".len()..].split(',').next().unwrap().trim();
            nexpr = nexpr.strip_suffix("as u32").unwrap_or(nexpr).trim();
            let ndecl: usize = match nexpr.parse::<usize>() {
                Ok(n) => n,
                Err(_) if nexpr == "PARAMS.len()" => {
                    let s = src.find("static PARAMS:").expect("PARAMS static");
                    let blk = &src[s..s + src[s..].find("];").unwrap()];
                    blk.matches("EffectParamV1 {").count()
                }
                Err(_) => {
                    assert_eq!(nexpr, "NPARAMS", "{file}: unexpected n_params expr");
                    let c = src.find("const NPARAMS:").unwrap_or_else(|| panic!("{file}"));
                    let rhs = src[c..].split('=').nth(1).unwrap().split(';').next().unwrap().trim();
                    rhs.parse().unwrap()
                }
            };
            assert_eq!(n_meta, ndecl, "{file}: META entries != n_params");
            // per-entry sanity
            for line in block.lines().filter(|l| l.contains("ParamMetaV1 {")) {
                let unit = line.split("unit:").nth(1).unwrap().split(',').next().unwrap().trim();
                assert!(UNIT_EXPRS.contains(&unit), "{file}: bare/unknown unit '{unit}'");
                let nl: u32 = line
                    .split("n_labels:")
                    .nth(1)
                    .unwrap()
                    .split_whitespace()
                    .next()
                    .unwrap()
                    .parse()
                    .unwrap_or_else(|_| panic!("{file}: unparsable n_labels"));
                if nl >= 1 {
                    let lname = line
                        .split("labels:")
                        .nth(1)
                        .unwrap()
                        .split(".0.as_ptr()")
                        .next()
                        .unwrap()
                        .trim()
                        .to_string();
                    assert_ne!(lname, "core::ptr::null", "{file}: n_labels>0 but null labels");
                    let s_at = src
                        .find(&format!("static {lname}: Labels<"))
                        .unwrap_or_else(|| panic!("{file}: {lname} static missing"));
                    let seg = &src[s_at..s_at + src[s_at..].find(");").unwrap() + 2];
                    let n_strs = seg.matches(".as_ptr()").count();
                    assert_eq!(n_strs, nl as usize, "{file}: {lname} string count != n_labels");
                }
            }
        }
    }

    /// v70 RUNTIME invariant (slow tier): every stock effect's v4 table
    /// really loads through the host — per-param views sane, per-effect
    /// spot asserts from REQUIREMENTS.md, mono/stereo path identity, and
    /// the fmt_param unit branches (TIMES / SECONDS) proven from the
    /// loaded tables.
    #[test]
    #[ignore = "slow-tier: script-compile all 23 stock effects"]
    fn v70_all_stock_meta_runtime() {
        if !rustc_available() {
            return;
        }
        let dir = temp_dir("v70meta");
        let mut reg = Registry::open(dir.clone());
        for (name, src) in EXAMPLES {
            std::fs::write(dir.join(name), *src).unwrap();
        }
        reg.rescan();

        // ---- every effect: table loaded + sane -------------------------
        for (file, _) in EXAMPLES {
            let stem = file.trim_end_matches(".rs");
            let inst = reg
                .create_instance(stem, 48000.0, &[])
                .unwrap_or_else(|| panic!("{stem}: instance"));
            let d = reg.desc(stem).expect("desc");
            let mut any = false;
            for k in 0..d.params.len() {
                let m = inst.param_meta(k);
                assert!(m.unit <= 9, "{stem} param {k}: unit {} out of range", m.unit);
                assert!(m.labels.len() <= 32, "{stem} param {k}: too many labels");
                any |= m.unit > 0 || !m.labels.is_empty() || m.step > 0.0;
            }
            assert!(any, "{stem}: v4 param_meta table did not load");
            drop(inst);
        }

        // ---- spot asserts (units/steps/labels per REQUIREMENTS.md) -----
        let c = reg.create_instance("chorus", 48000.0, &[]).unwrap();
        assert_eq!(c.param_meta(0).unit, SLOOPER_UNIT_HZ, "chorus rate");
        assert_eq!(c.param_meta(4).unit, SLOOPER_UNIT_HZ, "chorus tone");
        assert_eq!(c.param_meta(6).unit, SLOOPER_UNIT_TIMES, "chorus out");
        assert_eq!(c.param_meta(7).step, 1.0, "chorus voices integer step");
        assert!(c.is_stereo(), "chorus keeps its v3-era stereo path");
        drop(c);
        let cr = reg.create_instance("crush", 48000.0, &[]).unwrap();
        assert_eq!(cr.param_meta(0).step, 1.0, "crush bits integer step");
        assert_eq!(cr.param_meta(1).unit, SLOOPER_UNIT_MS, "crush downsample");
        assert!(!cr.is_stereo(), "crush stays on the v1-era mono path");
        drop(cr);
        let ph = reg.create_instance("phaser", 48000.0, &[]).unwrap();
        assert_eq!(ph.param_meta(4).step, 1.0, "phaser stages integer step");
        drop(ph);
        let eq = reg.create_instance("parametric_eq", 48000.0, &[]).unwrap();
        assert_eq!(
            eq.param_meta(0).labels,
            vec!["off", "low shelf", "hi shelf", "peak", "low pass", "hi pass", "notch", "band pass"],
            "EQ band type picker labels (must equal TYPE_NAMES)"
        );
        assert_eq!(eq.param_meta(1).unit, SLOOPER_UNIT_HZ, "EQ freq");
        assert_eq!(eq.param_meta(2).unit, SLOOPER_UNIT_DB, "EQ gain");
        assert_eq!(eq.param_meta(4).labels.len(), 8, "EQ B2 type labels");
        assert!(eq.param_meta(3).labels.is_empty(), "EQ B1 Q carries no labels");
        drop(eq);
        let ws = reg.create_instance("waveshaper", 48000.0, &[]).unwrap();
        assert_eq!(ws.param_meta(12).labels, vec!["off", "on"], "waveshaper dc toggle");
        assert_eq!(ws.param_meta(9).unit, SLOOPER_UNIT_TIMES, "waveshaper drive");
        drop(ws);
        let mb = reg.create_instance("multiband", 48000.0, &[]).unwrap();
        assert_eq!(mb.param_meta(13).labels, vec!["compress", "maximise"]);
        drop(mb);
        let sp = reg.create_instance("spread", 48000.0, &[]).unwrap();
        assert_eq!(sp.param_meta(4).labels, vec!["off", "flip R"], "spread flip toggle");
        assert!(sp.is_stereo(), "spread keeps its v3-era stereo path");
        drop(sp);
        let voc = reg.create_instance("vocoder", 48000.0, &[]).unwrap();
        assert_eq!(voc.param_meta(0).unit, SLOOPER_UNIT_MS, "vocoder attack");
        assert_eq!(voc.param_meta(5).unit, SLOOPER_UNIT_DB, "vocoder brightness");
        drop(voc);

        // ---- fmt_param new-unit branches (loaded tables) ---------------
        let comp = reg.create_instance("compressor", 48000.0, &[]).unwrap();
        let d = reg.desc("compressor").unwrap();
        let (lo, hi) = (d.params[1].min, d.params[1].max); // ratio 1..24
        assert_eq!(comp.fmt_param(1, 0.5, lo, hi), "12.50x", "TIMES unit fmt");
        assert!(!comp.is_stereo(), "compressor (v1-era) stays mono-path");
        drop(comp);
        let se = reg.create_instance("space_echo", 48000.0, &[]).unwrap();
        let d2 = reg.desc("space_echo").unwrap();
        let (lo2, hi2) = (d2.params[0].min, d2.params[0].max); // 0.02..2.4 s
        assert_eq!(se.fmt_param(0, 0.5, lo2, hi2), "1.21 s", "SECONDS unit fmt");
        assert!(d2.stereo, "space_echo v4 table keeps the stereo declaration");
        assert!(se.is_stereo(), "space_echo v4 table keeps the stereo path");
        drop(se);

        let _ = std::fs::remove_dir_all(&dir);
    }


    /// v207 (MIX-SC-3): the stock dynamics + wah ride the slot's sidechain
    /// row behind `ext sc`. The law is identical in every family:
    /// det = (1-amt)*|in| + amt*|key|. Each family proves its own audio
    /// response (duck, gate-brighten wah, echo-tail duck), the recovery,
    /// and — negative control — the amt=0 DEAF default that keeps the
    /// pre-v207 behavior. Per-instance source plumbing is the v189 pins'
    /// law; here the key arrives as the sc sample, exactly as the engine
    /// delivers a slot's row (docs/SIDECHAIN.md § per-consumer).
    #[test]
    fn v207_sc_sweep_duck_recover_and_deaf_default() {
        if !rustc_available() {
            return;
        }
        let dir = temp_dir("v207sc");
        let mut reg = Registry::open(dir.clone());
        reg.rescan();
        let sr = 44100.0f64;
        const N: usize = 11025; // 250 ms
        const K0: usize = 4410; // key ON at 100 ms
        const K1: usize = 8820; // key OFF at 200 ms

        // Run one stem with a constant-level key in [K0,K1); return the
        // RMS of (settled-before, settled-during, late-after) windows.
        let probe = |stem: &str, params: &[f32], x: &dyn Fn(usize) -> f32, key: f32| -> [f32; 3] {
            let inst = reg
                .create_instance(stem, sr, &[])
                .unwrap_or_else(|| panic!("{stem}: no instance"));
            let mut p = [0.0f32; MAX_PARAMS];
            p[..params.len()].copy_from_slice(params);
            let mut acc = [0.0f64; 3];
            let mut cnt = [0.0f64; 3];
            for i in 0..N {
                let sc = if (K0..K1).contains(&i) { key } else { 0.0 };
                let y = unsafe { inst.call_sample_sc(x(i), &p, sc) };
                assert!(y.is_finite(), "{stem}: non-finite at {i}");
                // `after` starts late enough for the 10 ms releases.
                let w = if (2205..K0).contains(&i) {
                    0
                } else if (7056..K1).contains(&i) {
                    1
                } else if i >= 10605 {
                    2
                } else {
                    continue;
                };
                acc[w] += (y as f64) * (y as f64);
                cnt[w] += 1.0;
            }
            std::array::from_fn(|w| (acc[w] / cnt[w].max(1.0)).sqrt() as f32)
        };
        let quiet = |_i: usize| -> f32 { 0.01 };

        // Compressor: 19.5 dB over a -30 threshold at ratio 24 = ~-18.7 dB.
        let [base, duck, back] = probe(
            "compressor",
            &[-30.0, 24.0, 0.5, 10.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            &quiet,
            0.3,
        );
        assert!(duck < base * 0.35, "compressor: duck {duck} vs base {base}");
        assert!(back > base * 0.7, "compressor: recovery {back} vs {base}");
        let [b0, d0, _] = probe(
            "compressor",
            &[-30.0, 24.0, 0.5, 10.0, 0.0, 1.0, 1.0, 0.0, 1.0],
            &quiet,
            0.3,
        );
        assert!(
            (d0 - b0).abs() < b0 * 0.1,
            "compressor amt=0 must be DEAF to the key: {d0} vs {b0}"
        );

        // Limiter (compress mode): the key pulls the same gain law down.
        let [base, duck, back] = probe(
            "limiter",
            &[0.0, -48.0, 20.0, 0.5, 10.0, 1.0, 1.0],
            &quiet,
            0.8, // this script maps dB as 2^(dB/20): key must clear 0.354
        );
        assert!(duck < base * 0.35, "limiter: duck {duck} vs base {base}");
        assert!(back > base * 0.7, "limiter: recovery {back} vs {base}");
        let [b0, d0, _] = probe(
            "limiter",
            &[0.0, -48.0, 20.0, 0.5, 10.0, 1.0, 0.0],
            &quiet,
            0.8,
        );
        assert!((d0 - b0).abs() < b0 * 0.1, "limiter amt=0 deaf: {d0} vs {b0}");

        // Multiband: all three band detectors share the slot row.
        let [base, duck, back] = probe(
            "multiband",
            &[
                200.0, 2000.0, -60.0, -60.0, -60.0, 1.0, 1.0, 1.0, 12.0, 0.5, 10.0, 1.0, 1.0,
                0.0, 1.0,
            ],
            &quiet,
            0.8, // this script maps dB as 2^(dB/20): key must clear 0.125
        );
        assert!(duck < base * 0.35, "multiband: duck {duck} vs base {base}");
        assert!(back > base * 0.7, "multiband: recovery {back} vs {base}");
        let [b0, d0, _] = probe(
            "multiband",
            &[
                200.0, 2000.0, -60.0, -60.0, -60.0, 1.0, 1.0, 1.0, 12.0, 0.5, 10.0, 1.0, 1.0,
                0.0, 0.0,
            ],
            &quiet,
            0.8,
        );
        assert!((d0 - b0).abs() < b0 * 0.1, "multiband amt=0 deaf: {d0} vs {b0}");

        // Vfilter: the KEYED wah — a constant noise bed through a 300 Hz
        // LP opens up (denser output swings) while the key plays.
        let mut z = 12345u32;
        let mut noise = |_i: usize| -> f32 {
            z = z
                .wrapping_mul(1103515245)
                .wrapping_add(12345)
                & 0x7fffffff;
            (z as f32 / 1073741823.0) - 1.0
        };
        let mut swing = |amt: f32| -> [f32; 2] {
            let inst = reg.create_instance("vfilter", sr, &[]).unwrap();
            let mut p = [0.0f32; MAX_PARAMS];
            p[1] = 300.0; // cutoff
            p[3] = 1.0; // env amount
            p[4] = 2.0; // follower attack ms
            p[5] = 50.0; // follower release ms
            p[6] = 1.0; // drive (unity)
            p[8] = 1.0; // full wet
            p[9] = 1.0; // out
            p[10] = amt;
            let mut prev = 0.0f32;
            let mut w = [0.0f64; 2];
            let mut c = [0.0f64; 2];
            for i in 0..N {
                let sc = if (K0..K1).contains(&i) { 0.3 } else { 0.0 };
                let y = unsafe { inst.call_sample_sc(noise(i), &p, sc) };
                assert!(y.is_finite(), "vfilter non-finite at {i}");
                let k = if (2205..K0).contains(&i) {
                    0
                } else if (7056..K1).contains(&i) {
                    1
                } else {
                    prev = y;
                    continue;
                };
                w[k] += (y - prev).abs() as f64;
                c[k] += 1.0;
                prev = y;
            }
            [(w[0] / c[0]) as f32, (w[1] / c[1]) as f32]
        };
        let [s0, s1] = swing(1.0);
        assert!(
            s1 > s0 * 1.25,
            "keyed wah: cutoff must OPEN on the key (swing {s0} -> {s1})"
        );
        let [c0, c1] = swing(0.0);
        assert!(
            (c1 - c0).abs() < c0 * 0.25,
            "vfilter amt=0 deaf to the key: {c0} -> {c1}"
        );

        // Delay: the wet tail ducks on the key (50 ms echoes fall inside
        // the key window). Compare the same impulse's tail vs amt=0.
        let tail = |amt: f32| -> f32 {
            let inst = reg.create_instance("delay", sr, &[]).unwrap();
            let mut p = [0.0f32; MAX_PARAMS];
            p[0] = 50.0; // time ms
            p[1] = 0.7; // feedback
            p[2] = 8000.0; // feedback tone LP
            p[3] = 60.0; // feedback HP
            p[5] = 1.0; // duck amount
            p[6] = 1.0; // wet trim
            p[7] = 1.0; // mix
            p[8] = 1.0; // out
            p[10] = amt;
            let mut acc = 0.0f64;
            let mut cnt = 0.0f64;
            for i in 0..N {
                let x = if i == 10 { 0.9 } else { 0.0 };
                let sc = if (K0..K1).contains(&i) { 0.4 } else { 0.0 };
                let y = unsafe { inst.call_sample_sc(x, &p, sc) };
                assert!(y.is_finite(), "delay non-finite at {i}");
                if (4600..K1).contains(&i) {
                    acc += (y as f64) * (y as f64);
                    cnt += 1.0;
                }
            }
            (acc / cnt).sqrt() as f32
        };
        let t_keyed = tail(1.0);
        let t_plain = tail(0.0);
        assert!(
            t_plain > 1e-5 && t_keyed < t_plain * 0.5,
            "delay tail must duck on the key: {t_keyed} vs {t_plain}"
        );
    }


    // ---- v226 (OPT-R2 space_echo): coefficient hoist + shared-clock trig ----
    // effects/space_echo.rs per-frame cost 278 -> 122 ns (bench dlopen rig,
    // taskset -c 2, interleaved): the 16 per-sample comb sin() became one
    // shared sin_cos(vphase) + per-comb create-time offset constants; the
    // four per-sample one_c() exp() calls became two create-time constants
    // (AIR_FC, FEED_CAP_FC) + two k_*-guarded recomputes (limiter.rs idiom);
    // hot-loop `%` idivs became branch wraps. Golden windows + the flip pin
    // below recorded from the PRE-v226 HEAD build (probe rig, probe.py next
    // to this card's scratch dir); post-change they replay at 0.000 dB.

    fn v226_space_echo_src() -> &'static str {
        EXAMPLES
            .iter()
            .find(|(n, _)| *n == "space_echo.rs")
            .map(|(_, s)| *s)
            .expect("space_echo.rs ships in EXAMPLES")
    }

    /// Absolute-window RMS dBFS golden windows over the bright-room tail
    /// (v14 snap recipe: LCG snaps + decaying body, 3 hits, 9 s render),
    /// recorded from the PRE-v226 HEAD build on the dsp-audio-probe rig.
    /// The v226 refactor is value-preserving (trig identity + arithmetic
    /// wraps + cached exp), so the tolerance is tight (0.2 dB): a lost
    /// comb bank, a modulation-depth slip or a frozen coefficient moves a
    /// window by far more. Silence control: a fresh instance outputs
    /// EXACT 0.0 forever on a silent input.
    #[test]
    fn v226_space_echo_tail_golden_windows() {
        if !rustc_available() {
            return;
        }
        let dir = temp_dir("v226gold");
        let mut reg = Registry::open(dir.clone());
        reg.rescan();
        // Brightest flavor (tone 8000, damp 15000, decay 0.9, verb 0.65);
        // width stays at its PARAMS default 1.0, as in the pre-tier-5 arrays.
        let bright = [
            0.38f32, 0.62, 8000.0, 0.35, 0.55, 0.9, 15000.0, 1.9, 0.65, 0.3, 1.0,
        ];
        let inst = reg
            .create_instance("space_echo", 48000.0, &bright)
            .expect("bright room instance");
        let sr = 48000usize;
        let hits: [usize; 3] = [600usize, 1800, 3000].map(|ms| ms * sr / 1000);
        let mut out: Vec<f32> = Vec::with_capacity(9 * sr);
        let mut s = 12345u64;
        for i in 0..9 * sr {
            let mut x = 0.0f32;
            for &h in &hits {
                if i >= h {
                    let off = i - h;
                    if off < sr / 1667 {
                        s = s.wrapping_mul(1103515245).wrapping_add(12345) & 0x7FFF_FFFF;
                        x += 0.5 * ((s as f32 / 0x7FFF_FFFF as f32) * 2.0 - 1.0);
                    }
                    if off < sr / 20 {
                        x += 0.6
                            * (-(off as f32) / (0.006 * sr as f32)).exp()
                            * (2.0 * std::f32::consts::PI * 52.0 * off as f32 / sr as f32).sin();
                    }
                }
            }
            out.push(inst.process_private(x));
        }
        let rms_db = |a: usize, b: usize| -> f64 {
            let t = &out[a..b];
            let rms =
                (t.iter().map(|v| (*v as f64) * (*v as f64)).sum::<f64>() / t.len() as f64).sqrt();
            20.0 * rms.max(1e-12).log10()
        };
        // v14 user report: bright presets answered every drum hit with
        // high-pitched glitches. First-difference (HF) energy after each
        // snap measured -67.9 / -34.4 dBFS in the broken build and
        // -77.7 / -40.4 fixed; the limits sit between.
        let hf_db = |a: usize, b: usize| -> f64 {
            let t = &out[a..b];
            let e = t.windows(2).map(|w| (w[1] as f64 - w[0] as f64).powi(2)).sum::<f64>()
                / (t.len() - 1) as f64;
            10.0 * e.max(1e-18).log10()
        };
        for &h in &hits[1..] {
            let early = hf_db(h + sr / 100, h + sr * 6 / 100);
            let plateau = hf_db(h + sr * 15 / 100, h + sr * 3 / 10);
            assert!(early < -73.0, "post-snap fizz 10-60 ms too bright: {early:.1} dBFS");
            assert!(plateau < -38.5, "snap plateau 150-300 ms too bright: {plateau:.1} dBFS");
        }
        // (hit index, open ms, close ms, dBFS) — hit 0 skipped (cold room).
        let golden: [(usize, usize, usize, f64); 8] = [
            (1, 20, 100, -72.222),
            (1, 200, 600, -42.987),
            (1, 1000, 2000, -44.955),
            (1, 3000, 4000, -68.074),
            (2, 20, 100, -71.456),
            (2, 200, 600, -43.218),
            (2, 1000, 2000, -57.775),
            (2, 3000, 4000, -82.784),
        ];
        for (hi, a_ms, b_ms, g) in golden {
            let h = hits[hi];
            let db = rms_db(h + a_ms * sr / 1000, h + b_ms * sr / 1000);
            assert!(
                (db - g).abs() <= 0.2,
                "tail window h{hi}+{a_ms}-{b_ms}ms at {db:+.3} dBFS vs golden {g:+.3} \
                 (delta {:.3} dB > 0.2)",
                (db - g).abs()
            );
        }
        // Negative control: silence passes through EXACTLY zero.
        let fresh = reg
            .create_instance("space_echo", 48000.0, &bright)
            .expect("fresh instance");
        for i in 0..20000 {
            assert_eq!(fresh.process_private(0.0), 0.0, "silence frame {i} not 0");
        }
        drop(reg);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The k_* coefficient guards must RE-FIRE when a knob moves: the room
    /// starts DARK (damp 400 Hz), damp jumps to 14 kHz at 1.0 s, and the
    /// SECOND snap (2.2 s) must answer like a statically bright room.
    /// Anchors from the probe rig (HF first-difference dBFS, 2.2 s snap
    /// +150..300 ms): dark-static -130.4, bright-static -108.7, flipped
    /// -108.9 — the flip lands on bright, 21.5 dB above dark. A guard that
    /// froze the coefficient (or a k_ initial that swallowed the first
    /// change) keeps the room dark and reddens this pin.
    #[test]
    fn v226_space_echo_damp_flip_voices_room() {
        if !rustc_available() {
            return;
        }
        let dir = temp_dir("v226dampflip");
        let mut reg = Registry::open(dir.clone());
        reg.rescan();
        let sr = 48000usize;
        let h1 = 600 * sr / 1000;
        let h2 = 2200 * sr / 1000;
        let flip = sr; // damp 400 -> 14000 at 1.0 s (between the snaps)
        let render = |flip_at: Option<usize>| -> Vec<f32> {
            let p = [
                0.38f32, 0.62, 8000.0, 0.35, 0.55, 0.9, 400.0, 1.9, 0.65, 0.3, 1.0,
            ];
            let inst = reg
                .create_instance("space_echo", 48000.0, &p)
                .expect("dark room instance");
            let mut out: Vec<f32> = Vec::with_capacity(5 * sr);
            let mut s = 12345u64;
            for i in 0..5 * sr {
                if Some(i) == flip_at {
                    inst.set_param(6, 14000.0);
                }
                let mut x = 0.0f32;
                for &h in &[h1, h2] {
                    if i >= h {
                        let off = i - h;
                        if off < sr / 1667 {
                            s = s.wrapping_mul(1103515245).wrapping_add(12345) & 0x7FFF_FFFF;
                            x += 0.5 * ((s as f32 / 0x7FFF_FFFF as f32) * 2.0 - 1.0);
                        }
                        if off < sr / 20 {
                            x += 0.6
                                * (-(off as f32) / (0.006 * sr as f32)).exp()
                                * (2.0 * std::f32::consts::PI * 52.0 * off as f32 / sr as f32)
                                    .sin();
                        }
                    }
                }
                out.push(inst.process_private(x));
            }
            out
        };
        let hf_db = |t: &[f32]| -> f64 {
            let e = t[1..]
                .iter()
                .zip(&t[..t.len() - 1])
                .map(|(u, v)| (*u as f64 - *v as f64).powi(2))
                .sum::<f64>()
                / (t.len() - 1) as f64;
            10.0 * e.max(1e-18).log10()
        };
        let win = |out: &[f32]| hf_db(&out[h2 + sr * 15 / 1000..h2 + sr * 30 / 1000]);
        let dark = win(&render(None));
        let flipped = win(&render(Some(flip)));
        assert!(
            flipped > -120.0,
            "damp knob moved mid-set but the flipped room stays dark: {flipped:.1} dBFS"
        );
        assert!(
            dark < -125.0,
            "dark room baseline moved (window uncalibrated?): {dark:.1} dBFS"
        );
        assert!(
            flipped - dark > 5.0,
            "flipped room not brighter than dark (frozen guard?): \
             flipped {flipped:.1} vs dark {dark:.1}"
        );
        drop(reg);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Structural law (source scan of the shipped EXAMPLES copy, comment
    /// lines stripped — the v224 `code()` idiom): the fixed-FC poles live
    /// in create(), the knob poles sit behind EXACT-FORM k_* guards (the
    /// v216 law: a presence-scan sabotage like `if false !=` trips these),
    /// the comb bank shares ONE trig per frame, and the echo-LFO tap sin
    /// (bit-exact tap timing, the card's named risk) stays per-sample.
    #[test]
    fn v226_space_echo_coeff_guard_source_law() {
        let src = v226_space_echo_src();
        // Create-time constants. The v133 `1.0 - one_c(...)` AIR form must
        // survive verbatim (its glitch-floor calibration measured the pole
        // as built) — hoisted, not re-formulated.
        assert_eq!(
            src.matches("air_c: 1.0 - one_c(AIR_FC, sr),").count(),
            1,
            "AIR pole must be computed exactly once, in create(), v133 form"
        );
        assert_eq!(
            src.matches("cap_c: one_c(FEED_CAP_FC, sr),").count(),
            1,
            "FEED_CAP pole must be computed exactly once, in create()"
        );
        // k_* guards: exact active lines (single-homed exp()s inside them).
        for guard in ["if tone_p != st.k_tone {", "if damp_p != st.k_damp {"] {
            assert_eq!(
                src.lines().filter(|l| l.trim() == guard).count(),
                1,
                "guard {guard} must own exactly one active line"
            );
        }
        assert_eq!(
            src.matches("st.tone_c = one_c(tone_p as f64, sr);").count(),
            1,
            "tone exp() single-homed inside its guard"
        );
        assert_eq!(
            src.matches("st.damp_c = one_c(damp_p as f64, sr);").count(),
            1,
            "damp exp() single-homed inside its guard"
        );
        assert_eq!(
            src.matches("let feed_c = tone_c.max(st.cap_c);").count(),
            1,
            "feed cap must be a max() against the create-time constant"
        );
        // Shared-clock comb trig: ONE sin_cos per frame, one identity FMA
        // per comb, the per-sample per-comb sin() FORBIDDEN.
        assert_eq!(
            src.lines()
                .filter(|l| l.trim() == "let (sv, cv) = st.vphase.sin_cos();")
                .count(),
            1,
            "the bank must share exactly one sin_cos line"
        );
        assert_eq!(
            src.matches("sv * self.c_off + cv * self.s_off").count(),
            1,
            "the comb modulation identity must be single-homed"
        );
        assert!(
            !src.contains("(phase + self.off).sin()"),
            "per-comb per-sample sin() must not return"
        );
        // Tap timing law: the echo LFO keeps its per-sample sin() EXACTLY.
        assert_eq!(
            src.matches("wobble * 0.01 * st.phase.sin()").count(),
            1,
            "echo-LFO tap modulation must stay per-sample bit-exact"
        );
        // Modulo law: `%` idivs retired from the hot wraps (same value).
        assert_eq!(
            src.matches("let dim = if di >= n { di % n } else { di };").count(),
            1,
            "comb index reduction must keep the guarded branch-wrap form"
        );
        for retired in ["(di % n)) % n", "(i0 + n - 1) % n", "% self.buf.len()"] {
            assert!(!src.contains(retired), "idiv form {retired} must not return");
        }
        // Per-frame budget in process_st (comments stripped so doc prose
        // cannot satisfy or mask a count): exactly two one_c() calls — the
        // two guard bodies — zero exp(), exactly one sin() and one sin_cos().
        let ps = &src[src.find("extern \"C\" fn process_st(").expect("process_st")
            ..src.find("Custom child GUI").expect("gui section")];
        let code: Vec<&str> = ps.lines().filter(|l| !l.trim_start().starts_with("//")).collect();
        let code = code.join("\n");
        assert_eq!(code.matches("one_c(").count(), 2, "only the two guard one_c() calls may run per frame");
        assert_eq!(code.matches(".exp()").count(), 0, "no exp() outside one_c's guards");
        assert_eq!(code.matches(".sin()").count(), 1, "exactly the per-sample tap LFO sin()");
        assert_eq!(code.matches(".sin_cos()").count(), 1, "exactly the shared bank clock sin_cos()");
    }
    // ---------------------------------------------------------------------
    // v230 OPT-R2 fleet k_* sweep (13 scripts + template). Doctrine:
    // refs/dsp-audio-probe.md (absolute-window dBFS goldens + negative
    // control), v226 space_echo is the single-file precedent.
    //
    // Driver: 14400 frames @48k of sine+gated-LCG-noise, sc = delayed
    // input (exercises SC-shape scripts), and a three-phase all-knob
    // program — hold 0.5 (ramp over 100 frames), hold 0.75, JUMP to 0.25
    // at 9600. Every knob-derived guard fires on the ramp AND the jump;
    // an sr-only guard is proven by the frame-0 sentinel/rebuild.
    // Six 2400-frame max-side RMS windows capture the tail response.
    //
    // Re-anchor procedure: `git stash push -m <tag> effects/` (fx.rs
    // keeps this module), then
    // `SLOOPER_V230_CAPTURE=1 cargo test --lib v230_fleet_golden -- --nocapture`,
    // paste the printed const, `git stash pop`, re-run green. Tolerance
    // 0.05 dB: LSB reassociation sits ~1e-6 dB away; a frozen coefficient
    // shifts windows by several dB. Silence control: a fresh instance on
    // silence stays at/below its captured leak floor (normally exactly
    // 0.0, so -240.000).
    // ---------------------------------------------------------------------
    const V230_FLEET: &[&str] = &[
        "compressor",
        "sidechain_comp",
        "transient",
        "enhancer",
        "delay",
        "autopan",
        "vocoder",
        "spread",
        "shifter",
        "gater",
        "chorus",
        "flanger",
        "phaser",
    ];

    struct V230Golden {
        /// Six 2400-frame max-side RMS windows, dBFS.
        win: [f64; 6],
        /// Silence negative control: peak dBFS over 2000 silent frames.
        sil: f64,
    }

    /// Anchored from PRE-v230 HEAD (main @ 1e42082) by the capture run.
    const V230_GOLDS: &[(&str, V230Golden)] = &[
        // v349: re-captured — the fleet program sweeps EVERY param incl. the new duck (idx 8), so the windows moved by design.
        ("compressor", V230Golden { win: [-9.856, -11.285, -4.232, -3.985, -12.770, -12.922], sil: -240.000 }),
        ("sidechain_comp", V230Golden { win: [-16.050, -20.087, -12.832, -12.711, -19.231, -19.454], sil: -240.000 }),
        ("transient", V230Golden { win: [-10.792, -10.500, -3.936, -3.591, -18.357, -18.502], sil: -240.000 }),
        ("enhancer", V230Golden { win: [-7.219, -5.966, -1.368, -1.075, -12.803, -14.035], sil: -240.000 }),
        ("delay", V230Golden { win: [-17.390, -17.098, -23.137, -23.091, -13.534, -13.680], sil: -240.000 }),
        ("autopan", V230Golden { win: [-13.379, -13.648, -13.592, -14.538, -21.592, -19.217], sil: -240.000 }),
        ("vocoder", V230Golden { win: [-17.389, -17.096, -23.133, -23.087, -13.530, -13.677], sil: -240.000 }),
        ("spread", V230Golden { win: [-8.026, -8.160, -6.520, -5.677, -16.466, -16.739], sil: -240.000 }),
        ("shifter", V230Golden { win: [-16.931, -16.562, -10.672, -10.379, -19.271, -19.451], sil: -240.000 }),
        ("gater", V230Golden { win: [-12.421, -12.334, -9.961, -12.158, -17.717, -18.448], sil: -240.000 }),
        ("chorus", V230Golden { win: [-14.542, -14.075, -12.477, -14.700, -18.450, -17.659], sil: -240.000 }),
        ("flanger", V230Golden { win: [-16.305, -14.376, -12.814, -12.513, -18.016, -17.927], sil: -240.000 }),
        ("phaser", V230Golden { win: [-12.163, -11.996, -6.588, -4.708, -18.763, -19.196], sil: -240.000 }),
        ("v230_trem", V230Golden { win: [-12.799, -12.785, -11.370, -9.578, -17.968, -17.751], sil: -240.000 }),
    ];

    /// The knob program at frame `i`: every param rides its DECLARED
    /// range at phase t (hold 0.5, ramp to 0.75 over 100 frames, JUMP to
    /// 0.25 at 9600) — range mapping is what makes the goldens
    /// sensitive: a raw 0.5 on an attack knob spanning 0.1..100 ms is a
    /// no-op, its midpoint is not.
    fn v230_program(d: &EffectDesc, i: usize) -> [f32; MAX_PARAMS] {
        let t = if i < 4800 {
            0.5f32
        } else if i < 4900 {
            0.5 + (0.75 - 0.5) * ((i - 4800) as f32 / 100.0)
        } else if i < 9600 {
            0.75
        } else {
            0.25
        };
        core::array::from_fn(|k| match d.params.get(k) {
            Some(p) => p.min + (p.max - p.min) * t,
            None => 0.0,
        })
    }

    fn v230_drive(inst: &Instance, d: &EffectDesc) -> Vec<[f32; 2]> {
        let mut out = Vec::with_capacity(14400);
        let mut s = 0x5DEECE66u64;
        let mut prev = 0.0f32;
        for i in 0..14400usize {
            let ns = {
                s = s
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                ((s >> 40) as f32) / 8388608.0 - 1.0
            };
            let x = 0.35
                * (2.0 * std::f32::consts::PI * 233.0 * i as f32 / 48000.0).sin()
                + if i / 1200 % 2 == 0 { 0.3 * ns } else { 0.0 };
            let p = v230_program(d, i);
            // R slightly unequal: stereo-shape scripts must actually run.
            let (l, r) = unsafe { inst.process_raw((x, 0.9 * x), prev, &p) };
            prev = x;
            out.push([l, r]);
        }
        out
    }

    fn v230_windows(out: &[[f32; 2]]) -> [f64; 6] {
        core::array::from_fn(|w| {
            let a = &out[w * 2400..(w + 1) * 2400];
            let rms = |side: usize| -> f64 {
                (a.iter().map(|f| (f[side] as f64).powi(2)).sum::<f64>() / a.len() as f64).sqrt()
            };
            20.0 * rms(0).max(rms(1)).max(1e-12).log10()
        })
    }

    fn v230_silence(inst: &Instance, d: &EffectDesc) -> f64 {
        let p = v230_program(d, 0);
        let mut peak = 0.0f32;
        for _ in 0..2000 {
            let (l, r) = unsafe { inst.process_raw((0.0, 0.0), 0.0, &p) };
            peak = peak.max(l.abs()).max(r.abs());
        }
        20.0 * (peak as f64).max(1e-12).log10()
    }

    #[test]
    fn v230_fleet_golden_windows() {
        if !rustc_available() {
            return;
        }
        let capture = std::env::var("SLOOPER_V230_CAPTURE").is_ok();
        let dir = temp_dir("v230fleet");
        let mut reg = Registry::open(dir.clone());
        reg.rescan();
        // The template ships OUTSIDE EXAMPLES (it seeds the user effects
        // folder); drop it in under a unique stem so the registry
        // compiles it like any user script — the idiom it teaches must
        // behave, not just read well.
        std::fs::write(dir.join("v230_trem.rs"), TEMPLATE_SRC).unwrap();
        reg.rescan();
        let mut report = String::new();
        for stem in V230_FLEET.iter().chain(["v230_trem"].iter()) {
            let inst = reg
                .create_instance(stem, 48000.0, &[])
                .unwrap_or_else(|| panic!("{stem}: instance (does it ship in EXAMPLES?)"));
            let d = reg.desc(stem).expect("desc");
            let win = v230_windows(&v230_drive(&inst, d));
            // Fresh instance for silence (a driven instance carries state).
            let fresh = reg.create_instance(stem, 48000.0, &[]).expect("fresh");
            let sil = v230_silence(&fresh, d);
            if capture {
                report.push_str(&format!(
                    "    (\"{stem}\", V230Golden {{ win: [{}], sil: {sil:.3} }}),\n",
                    win.map(|v| format!("{v:.3}")).join(", ")
                ));
                continue;
            }
            let gold = &V230_GOLDS
                .iter()
                .find(|(n, _)| n == stem)
                .unwrap_or_else(|| panic!("no v230 golden captured for {stem}"))
                .1;
            for (w, (&got, &want)) in win.iter().zip(gold.win.iter()).enumerate() {
                assert!(
                    (got - want).abs() <= 0.05,
                    "{stem} window {w}: {got:+.3} dBFS vs golden {want:+.3} \
                     (delta {:.3} dB > 0.05)",
                    (got - want).abs()
                );
            }
            assert!(
                sil <= gold.sil + 0.02,
                "{stem} silence control leaked to {sil:.1} dBFS (golden floor {:.1})",
                gold.sil
            );
        }
        if capture {
            println!("=== V230_GOLDS paste ===\n{report}=== END ===");
        }
        drop(reg);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Source law: the swept scripts must KEEP their k_* guards (the
    /// behavior pins cannot see a guard quietly deleted once goldens
    /// pass), with the two legitimate init idioms — NAN sentinel, or
    /// desc-default seed + rebuild() (vocoder: defaults are consistent
    /// values, so a param that never moves never needs the guard).
    #[test]
    fn v230_fleet_guard_source_law() {
        let expected: &[(&str, usize)] = &[
            ("compressor.rs", 3),
            ("sidechain_comp.rs", 3),
            ("transient.rs", 2),
            ("enhancer.rs", 0),
            ("delay.rs", 2),
            ("autopan.rs", 3),
            // v236: +2 for the vocoder peakiness guard (k_peak, once per
            // process path) that resyncs the windowed band-gain ramp.
            ("vocoder.rs", 8),
            ("spread.rs", 2),
            ("shifter.rs", 2),
            ("gater.rs", 2),
            ("chorus.rs", 3),
            ("flanger.rs", 2),
            ("phaser.rs", 2),
        ];
        for (name, want) in expected {
            let src = EXAMPLES
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, s)| *s)
                .unwrap_or_else(|| panic!("{name} ships in EXAMPLES"));
            let guards = src
                .lines()
                .filter(|l| !l.trim().starts_with("//") && l.contains("!= ") && l.contains(".k_"))
                .count();
            assert_eq!(guards, *want, "{name}: active k_* guard lines");
            if *want > 0 {
                let init_ok = src.contains("f32::NAN")
                    || src.contains("f64::NAN")
                    || src.contains("rebuild(&mut st)");
                assert!(init_ok, "{name}: guards need a NAN sentinel or rebuild seed");
            }
        }
        // enhancer: all THREE sr-only poles live in create() — the file
        // may contain exp() exactly three times, never in the hot path.
        let enh = EXAMPLES
            .iter()
            .find(|(n, _)| *n == "enhancer.rs")
            .map(|(_, s)| *s)
            .expect("enhancer");
        assert_eq!(
            enh.matches(".exp()").count(),
            3,
            "enhancer sr-only poles: exactly three exp() calls, all in create()"
        );
        // The template must TEACH the idiom (new user scripts inherit it).
        assert!(TEMPLATE_SRC.contains("k_rate: f32::NAN"), "template NAN sentinel");
        assert_eq!(
            TEMPLATE_SRC.matches("if rate != st.k_rate {").count(),
            1,
            "template guard must own exactly one active line"
        );
    }


    // ---- v236 (OPT-R2 vocoder): windowed env^peak band gains ----------
    // effects/vocoder.rs ran 18 bands x (ln,exp) = 36 transcendentals PER
    // SAMPLE at default peakiness (sweep finding #4). The gain target is
    // now recomputed once per 16-sample window and linearly ramped; both
    // process paths advance the same window phase, so the tier-5b fold
    // laws are untouched. Bench (dlopen rig, taskset -c 2, interleaved):
    //   process_sc 149 -> 58 ns/f, process_st 188 -> 80 ns/f (2.4x).
    // dBFS goldens below recorded from the PRE-v236 HEAD .so on the same
    // rig; the windowed build replays them within 0.1 dB.

    fn v236_vocoder_src() -> &'static str {
        EXAMPLES
            .iter()
            .find(|(n, _)| *n == "vocoder.rs")
            .map(|(_, s)| *s)
            .expect("vocoder.rs ships in EXAMPLES")
    }

    fn v236_vocoder_defp(reg: &Registry) -> [f32; MAX_PARAMS] {
        let mut dp = [0.0f32; MAX_PARAMS];
        for (k, pd) in reg.desc("vocoder").unwrap().params.iter().enumerate() {
            dp[k] = pd.default;
        }
        dp
    }

    /// LCG noise matching the probe rig's golden material (xorshift32).
    fn v236_xnoise(s: &mut u64) -> f64 {
        *s ^= (*s << 13) & 0xFFFF_FFFF;
        *s ^= *s >> 17;
        *s ^= (*s << 5) & 0xFFFF_FFFF;
        *s as f64 / 2147483647.0 - 1.0
    }

    fn v236_rms_db(v: &[f32]) -> f64 {
        let e = v.iter().map(|x| (*x as f64) * (*x as f64)).sum::<f64>() / v.len() as f64;
        20.0 * e.sqrt().max(1e-12).log10()
    }

    /// The powf law demands the STRUCTURE: exactly two powf-pair sites
    /// (one per process path) and both must sit INSIDE the window-guard
    /// block (adjacency checked — a hoisted target reddens this, which is
    /// exactly the per-sample regression the change exists to prevent).
    #[test]
    fn v236_vocoder_window_gain_source_law() {
        let src = v236_vocoder_src();
        assert_eq!(
            src.matches("const GWIN: usize = 16;").count(),
            1,
            "GWIN declared exactly once"
        );
        // The ramp accumulate: exactly two sites (both paths), and the
        // powf pair exactly two sites too.
        assert_eq!(
            src.lines().filter(|l| l.trim() == "b.w += b.w_inc;").count(),
            2,
            "band-gain ramp accumulate single-homed per process path"
        );
        // Window-guard adjacency: `if s.wp == 0 {` immediately followed by
        // the target let + ramp-increment assignment. Count occurrences of
        // the whole 3-line block.
        let block = "if s.wp == 0 {\n                let t = if b.env <= 1e-9 { 0.0 } else { (peak * b.env.ln()).exp() };\n                b.w_inc = (t - b.w) * (1.0 / GWIN as f64);\n            }";
        assert_eq!(
            src.matches(block).count(),
            2,
            "the env^peak powf pair must sit inside the s.wp window guard in BOTH paths (hoisted or per-sample forms are forbidden)"
        );
        assert_eq!(
            src.matches("(peak * b.env.ln()).exp()").count(),
            2,
            "exactly one powf pair per path — no third site"
        );
        // Window phase must wrap identically in both paths.
        assert_eq!(
            src.lines().filter(|l| l.trim() == "if s.wp >= GWIN {").count(),
            2,
            "window phase wraps in exactly both process paths"
        );
        // …and must actually ADVANCE in both — a stalled phase silently
        // turns the windowed pair back into a per-sample one.
        assert_eq!(
            src.lines().filter(|l| l.trim() == "s.wp += 1;").count(),
            2,
            "window phase advances in exactly both process paths"
        );
        // peak~1 bypass stays sample-exact.
        assert_eq!(
            src.lines().filter(|l| l.trim() == "let w = if s.peak1 {").count(),
            2,
            "bypass branch active in both paths"
        );
        assert_eq!(
            src.matches("s.k_peak = peak;").count(),
            2,
            "peakiness guard single-homed per path"
        );
        // The peakiness guard must carry the ramp RESYNC (wp reset) in
        // both paths — a knob move that left a stale window schedule
        // would keep the old curve's ramp running.
        let pblk = "if peak != s.k_peak {\n        s.k_peak = peak;\n        s.peak1 = (peak - 1.0).abs() < 0.02;\n        s.wp = 0; // resync the windowed band-gain ramp to the new curve\n    }";
        assert_eq!(
            src.matches(pblk).count(),
            2,
            "peak guard must own the wp resync in BOTH paths"
        );
    }

    /// The audio LAW survives windowing: RMS(modulator×a) == RMS(base)+
    /// 20·log10(a^peakiness). Two legs at peakiness 2.0 (static halves,
    /// mid-run step) and one at peakiness 1.0. The step leg is the frozen-
    /// gain detector: a stuck window gain would keep the ratio at 0 dB
    /// instead of 2^2=12.04 dB. Expected values banked by the probe rig on
    /// the PRE-v236 build (12.041/6.021 dB) — tolerance 0.15 dB.
    #[test]
    fn v236_vocoder_alpha_pow_peak_law() {
        if !rustc_available() {
            return;
        }
        let dir = temp_dir("v236alpha");
        let mut reg = Registry::open(dir.clone());
        reg.rescan();
        let sr = 48000usize;
        let n = 3 * sr;
        let mat = |i: usize, step: bool| -> (f32, f32, f32) {
            let t = i as f64 / sr as f64;
            let env = if step && i >= sr + sr / 2 { 0.6 } else { 0.3 };
            let modu = env * (2.0 * std::f64::consts::PI * 150.0 * t).sin();
            let car = 0.2 * (2.0 * std::f64::consts::PI * 880.0 * t).sin();
            (car as f32, car as f32, modu as f32)
        };
        let run = |scale: f32, step: bool, peakiness: f32| -> Vec<f32> {
            let mut p = v236_vocoder_defp(&reg);
            p[2] = peakiness;
            let inst = reg.create_instance("vocoder", sr as f64, &p).unwrap();
            let mut out = Vec::with_capacity(n);
            for i in 0..n {
                let (l, r, m) = mat(i, step);
                let m = m * scale;
                let (y, _) = unsafe { inst.call_sample_st(l, r, &p, m) };
                out.push(y);
            }
            drop(inst);
            out
        };
        // Static halves at peakiness 2.0: window 2-3 s.
        let a = v236_rms_db(&run(1.0, false, 2.0)[2 * sr..]);
        let b = v236_rms_db(&run(0.5, false, 2.0)[2 * sr..]);
        assert!(
            (a - b - 12.04).abs() < 0.15,
            "static halves: want 12.04 dB got {:.3}",
            a - b
        );
        // Step halves the modulator mid-run at 1.5 s (window AFTER step).
        let c = v236_rms_db(&run(1.0, true, 2.0)[2 * sr..]);
        let d = v236_rms_db(&run(0.5, true, 2.0)[2 * sr..]);
        assert!(
            (c - d - 12.04).abs() < 0.15,
            "step halves: want 12.04 dB got {:.3} (frozen window gain => ~0)",
            c - d
        );
        // peakiness 1.0 bypass: 20·log10(0.5) = 6.02 dB.
        let e = v236_rms_db(&run(1.0, false, 1.0)[2 * sr..]);
        let f = v236_rms_db(&run(0.5, false, 1.0)[2 * sr..]);
        assert!(
            (e - f - 6.02).abs() < 0.15,
            "bypass: want 6.02 dB got {:.3}",
            e - f
        );
        drop(reg);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Fold laws under the windowed gain: identical inputs at spread 0
    /// must fold BIT-exactly, and the stereo downmix must equal the mono
    /// SC path within peak·1e-4 — the SC and ST paths advance the same
    /// window phase, so the ramped gains agree sample-for-sample.
    #[test]
    fn v236_vocoder_fold_laws_hold_windowed() {
        if !rustc_available() {
            return;
        }
        let dir = temp_dir("v236fold");
        let mut reg = Registry::open(dir.clone());
        reg.rescan();
        let dp = v236_vocoder_defp(&reg);
        let mut noise = Vec::with_capacity(14000);
        let mut s = 0x2468ACE1u64;
        for _ in 0..14000 {
            noise.push(v236_xnoise(&mut s) as f32);
        }
        // spread 0 bit fold
        let mut p0 = dp;
        p0[8] = 0.0;
        let inst = reg.create_instance("vocoder", 48000.0, &p0).unwrap();
        let mut bad = 0usize;
        for &x in &noise {
            let (l, r) = unsafe { inst.call_sample_st(x, x, &p0, x) };
            if l.to_bits() != r.to_bits() {
                bad += 1;
            }
        }
        drop(inst);
        assert_eq!(bad, 0, "spread 0 fold drifted ({bad} differing frames)");
        // (L+R)/2 vs SC path under the SAME envelope stream
        let st = reg.create_instance("vocoder", 48000.0, &dp).unwrap();
        let sc = reg.create_instance("vocoder", 48000.0, &dp).unwrap();
        let mut worst = 0.0f64;
        let mut peak = 0.0f64;
        for &x in &noise {
            let (l, r) = unsafe { st.call_sample_st(x, x, &dp, x) };
            let m = unsafe { sc.call_sample_sc(x, &dp, x) };
            let dm = ((l as f64 + r as f64) * 0.5 - m as f64).abs();
            worst = worst.max(dm);
            peak = peak.max(m as f64);
        }
        drop(st);
        drop(sc);
        assert!(peak > 0.02, "downmix pin ran silent (peak {peak:.3})");
        assert!(
            worst < peak * 1e-4,
            "downmix drift {worst:.2e} vs peak·1e-4 ({:.2e})",
            peak * 1e-4
        );
        drop(reg);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Absolute-window RMS dBFS goldens (dsp-audio-probe law) over a
    /// 6 s gated-noise/vibrato render at peakiness 2.0, recorded from the
    /// PRE-v236 HEAD .so on the ctypes probe rig (probe_head.json).
    /// Windowed build replays within 0.1 dB — tolerance 0.2 dB. Negative
    /// control: zero carrier must yield EXACT 0.0 output forever.
    #[test]
    fn v236_vocoder_window_gain_golden_windows() {
        if !rustc_available() {
            return;
        }
        let dir = temp_dir("v236gold");
        let mut reg = Registry::open(dir.clone());
        reg.rescan();
        let sr = 48000usize;
        let n = 6 * sr;
        let mut p = v236_vocoder_defp(&reg);
        p[2] = 2.0; // peakiness
        let inst = reg.create_instance("vocoder", sr as f64, &p).unwrap();
        let mut s = 246353423u64;
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            // EXACT probe material: gated xorshift noise carrier, the same
            // gated stream AM'd (0.35 + 0.3 sin 2.7 Hz) as modulator.
            let gate = if ((i / (sr * 4 / 10)) % 3) != 2 { 1.0 } else { 0.12 };
            let t = i as f64 / sr as f64;
            let am = 0.35 + 0.3 * (2.0 * std::f64::consts::PI * 2.7 * t).sin();
            let x = (v236_xnoise(&mut s) * gate) as f32;
            let sc = (x as f64 * am) as f32;
            let (y, _) = unsafe { inst.call_sample_st(x, x, &p, sc) };
            out.push(y);
        }
        drop(inst);
        // goldens: ten 500 ms windows from t=1 s, recorded from the
        // PRE-v236 HEAD .so on the ctypes probe rig (probe_head.json):
        // the windowed build replayed them within 0.098 dB.
        let gold = [
            -49.138, -43.921, -64.599, -45.947, -46.243, -46.125, -46.154, -46.348, -46.199,
            -58.775,
        ];
        for (k, g) in gold.iter().enumerate() {
            let db = v236_rms_db(&out[(k + 2) * sr / 2..(k + 3) * sr / 2]);
            assert!(
                (db - g).abs() < 0.2,
                "golden window {k} at {db:+.3} dBFS vs golden {g:+.3} (delta {:.3})",
                (db - g).abs()
            );
        }
        // Negative control: silent carrier must output exact 0.0 (envs
        // and window gains stay at their zero state forever).
        let inst = reg.create_instance("vocoder", sr as f64, &p).unwrap();
        for _ in 0..20000 {
            let (y, _) = unsafe { inst.call_sample_st(0.0, 0.0, &p, 0.0) };
            assert_eq!(y, 0.0, "silent input leaked a nonzero sample");
        }
        drop(inst);
        drop(reg);
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ===================================================================
    // v349: Sidechain Compressor folded into Compressor (card t_68eb44c0).
    // Compressor gains `duck`; sidechain_comp is DEPRECATED — still in
    // EXAMPLES (loadable for saved chains) but not pickable.
    // ===================================================================

    fn v349_run(reg: &Registry, stem: &str, params: &[f32], n: usize, x: f32, key: f32) -> Vec<f32> {
        let inst = reg.create_instance(stem, 48000.0, &[]).unwrap_or_else(|| panic!("{stem}"));
        let mut p = [0.0f32; MAX_PARAMS];
        p[..params.len()].copy_from_slice(params);
        (0..n).map(|_| unsafe { inst.call_sample_sc(x, &p, key) }).collect()
    }

    /// Absolute-window dBFS (dsp-audio-probe.md) of the last 2400 samples.
    fn v349_tail_db(v: &[f32]) -> f64 {
        let a = &v[v.len() - 2400..];
        let rms = (a.iter().map(|y| (*y as f64).powi(2)).sum::<f64>() / a.len() as f64).sqrt();
        20.0 * rms.max(1e-12).log10()
    }

    #[test]
    fn v349_compressor_duck_param_shape_and_default() {
        if !rustc_available() {
            return;
        }
        let dir = temp_dir("v349shape");
        let mut reg = Registry::open(dir.clone());
        reg.rescan();
        let d = reg.desc("compressor").expect("compressor");
        assert_eq!(d.params.len(), 9, "ext sc stays idx 7; duck appended at idx 8");
        assert_eq!(d.params[7].label, "ext sc");
        assert_eq!(d.params[8].label, "duck");
        assert!((d.params[8].default - 1.0).abs() < 1e-6, "default 1 = pre-v349 sound");
        assert!(d.params[8].min == 0.0 && d.params[8].max == 1.0);
        let inst = reg.create_instance("compressor", 48000.0, &[]).unwrap();
        assert_eq!(inst.param_meta(8).unit, SLOOPER_UNIT_PERCENT, "duck shows as %");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// duck = 1 must be BIT-identical to the 8-param (pre-v349) law; a
    /// stale saved chain pads param 8 with its default (1.0).
    #[test]
    fn v349_compressor_duck_one_is_bit_exact_and_padded_chains_match() {
        if !rustc_available() {
            return;
        }
        let dir = temp_dir("v349exact");
        let mut reg = Registry::open(dir.clone());
        reg.rescan();
        let base = [-30.0f32, 6.0, 2.0, 80.0, 6.0, 1.3, 1.0, 0.0];
        let mut with = base.to_vec();
        with.push(1.0);
        let a = v349_run(&reg, "compressor", &base, 4800, 0.5, 0.0); // slot 8 = 0 (raw zero pad)
        let b = v349_run(&reg, "compressor", &with, 4800, 0.5, 0.0);
        let da = v349_tail_db(&a);
        let db_ = v349_tail_db(&b);
        // ABSOLUTE law (DC 0.5 = -6.02 dB, 23.98 over -30, 6:1, 6 dB knee:
        // gr = -0.8333*(23.98-3) = -17.48 dB, +2.28 dB makeup 1.3 on 0.5)
        // -> 20log10(0.5*10^(-17.48/20)*1.3) = -21.2 dBFS, so duck=1 is the
        // untouched pre-v349 gain law, not merely "different from duck 0".
        assert!((db_ - (-21.2)).abs() < 0.3, "duck 1 absolute {db_:.2} dBFS");
        // duck=0 (raw zero pad) is a pure pass-through of the gain law:
        assert!(da > -8.0, "duck 0 applies no reduction (tail {da:.2} dBFS)");
        // duck=1 compresses: -30 thr, 6:1 on a 0.5 sine-free DC ≈ clearly lower
        assert!(db_ < da - 6.0, "duck 1 applies the full reduction: {db_:.2} vs {da:.2}");
        // Same input through two fresh instances = identical bits (determinism control).
        let b2 = v349_run(&reg, "compressor", &with, 4800, 0.5, 0.0);
        assert_eq!(b, b2);
        // Seed-padding law: Instance::new with the 8 stored values pads duck with its default.
        let inst = reg.create_instance("compressor", 48000.0, &base).unwrap();
        let mut p = [0.0f32; MAX_PARAMS];
        p[..8].copy_from_slice(&base);
        p[8] = reg.desc("compressor").unwrap().params[8].default;
        let c: Vec<f32> = (0..4800).map(|_| unsafe { inst.call_sample_sc(0.5, &p, 0.0) }).collect();
        assert_eq!(c, b, "an 8-value saved chain padded with duck's default is bit-identical to duck=1");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The fold: Compressor(ext sc 1, duck 0.8, sidechain_comp defaults)
    /// tracks the old script — key-only detection, same reduction law —
    /// with ABSOLUTE-window dBFS pins and negative controls.
    #[test]
    fn v349_compressor_sidechain_duck_tracks_old_script() {
        if !rustc_available() {
            return;
        }
        let dir = temp_dir("v349fold");
        let mut reg = Registry::open(dir.clone());
        reg.rescan();
        // (-24 key thr, 4:1, 5 ms, 180 ms, HARD knee, duck .8): the two
        // scripts' soft-knee laws differ (see the knee pin below), so exact
        // parity is a knee-0 property.
        let old = [-24.0f32, 4.0, 5.0, 180.0, 0.0, 0.8];
        let newp = [-24.0f32, 4.0, 5.0, 180.0, 0.0, 1.0, 1.0, 1.0, 0.8];
        let (x, key, n) = (0.25f32, 0.5f32, 24000usize);
        let o = v349_run(&reg, "sidechain_comp", &old, n, x, key);
        let c = v349_run(&reg, "compressor", &newp, n, x, key);
        let (od, cd) = (v349_tail_db(&o), v349_tail_db(&c));
        // Key 0.5 = -6.02 dB, 17.98 dB over -24; reduction = .75*17.98*.8
        // = 10.79 dB on input 0.25 (-12.04 dBFS) -> -22.83 dBFS absolute.
        assert!((od - (-22.83)).abs() < 0.1, "old script absolute {od:.3}");
        assert!((cd - (-22.83)).abs() < 0.1, "folded compressor absolute {cd:.3}");
        assert!((od - cd).abs() < 0.05, "fold must track the old script: old {od:.3} vs new {cd:.3}");
        assert!(od < -12.04 - 3.0 && od > -12.04 - 12.0, "ducked window absolute {od:.2} dBFS");
        // Negative control 1: no key -> NO ducking on either.
        let o0 = v349_tail_db(&v349_run(&reg, "sidechain_comp", &old, n, x, 0.0));
        let c0 = v349_tail_db(&v349_run(&reg, "compressor", &newp, n, x, 0.0));
        assert!((o0 - (-12.04)).abs() < 0.05 && (c0 - (-12.04)).abs() < 0.05, "silent key: {o0:.2}/{c0:.2}");
        // Negative control 2: ext sc 0 -> DEAF to the key. The detector then
        // hears the input itself (-12.04 dB = 11.96 over -24): reduction
        // .75*11.96*.8 = 7.18 dB -> -19.22 dBFS absolute; the key-driven
        // run above (-22.83) is clearly deeper, and a key of 0 gives the
        // SAME -19.22 (proof the key is ignored, not merely quieter).
        let mut deaf = newp;
        deaf[7] = 0.0;
        let dd = v349_tail_db(&v349_run(&reg, "compressor", &deaf, n, x, key));
        let dd0 = v349_tail_db(&v349_run(&reg, "compressor", &deaf, n, x, 0.0));
        assert!((dd - (-19.22)).abs() < 0.1, "ext sc 0 absolute {dd:.2}");
        assert!((dd - dd0).abs() < 1e-4, "ext sc 0 must ignore the key: {dd:.4} vs {dd0:.4}");
        assert!(dd > cd + 3.0, "key-only detection ducks deeper: {cd:.2} vs {dd:.2}");
        // Duck scaling is monotone: duck 0.4 sits between no-duck and duck 0.8.
        let mut half = newp;
        half[8] = 0.4;
        let hd = v349_tail_db(&v349_run(&reg, "compressor", &half, n, x, key));
        assert!(hd > cd + 1.0 && hd < -12.04 - 0.5, "duck 0.4 mid-way: {hd:.2} (0.8 → {cd:.2})");
        // Honest delta pin: with a 6 dB soft knee the two laws DIFFER by
        // duck*(1-1/R)*knee/2 = 1.8 dB (Compressor's W3C offset law is
        // shallower). Pinned so nobody "fixes" one side silently, and so the
        // docs' knee-0 caveat stays true.
        let (mut o6, mut c6) = (old, newp);
        o6[4] = 6.0;
        c6[4] = 6.0;
        let (od6, cd6) = (
            v349_tail_db(&v349_run(&reg, "sidechain_comp", &o6, n, x, key)),
            v349_tail_db(&v349_run(&reg, "compressor", &c6, n, x, key)),
        );
        assert!(((cd6 - od6) - 1.8).abs() < 0.1, "knee-6 law delta {:.3} dB, want 1.8", cd6 - od6);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// v448 (t_1340f2ac comment sweep): bundled scripts must not describe a
    /// removed chain-row SC surface ("chain window: listen", "Sidechain in"
    /// row, CHAIN-window SC). Per-effect picks live in the mixer SC popup
    /// (docs/SIDECHAIN.md ruling, v441). Source-scan over the shipped scripts.
    #[test]
    fn v448_bundled_scripts_name_mixer_sc_popup_not_chain_window() {
        let scripts = [
            include_str!("../effects/compressor.rs"),
            include_str!("../effects/effect_api.rs"),
            include_str!("../effects/limiter.rs"),
            include_str!("../effects/multiband.rs"),
            include_str!("../effects/vfilter.rs"),
            include_str!("../effects/sidechain_comp.rs"),
        ];
        let stale = [
            concat!("chain ", "window"),
            concat!("\"Sidechain ", "in\" row"),
            concat!("mixer ", "CHAIN"),
        ];
        for src in scripts {
            for needle in stale {
                assert!(
                    !src.contains(needle),
                    "stale SC wording {needle:?} in a bundled script"
                );
            }
        }
        // Positive polarity: the replacement wording is present (the concat!
        // split keeps this needle from matching its own literal).
        assert!(include_str!("../effects/compressor.rs")
            .contains(concat!("mixer SC ", "popup")));
    }

    #[test]
    fn v448_bundled_scripts_excuse_wording_replaced_with_invariants() {
        // Card t_1340f2ac comment sweep: each EXCUSE-class phrase below was
        // replaced by a measured-invariant rewrite (ctypes probe M1-M6, the
        // plugin-designer scratch dir). Forbidden phrase GONE + invariant
        // phrase PRESENT per file; the positive needles were verified ABSENT
        // before the rewrite, so the pin cannot pass vacuously on the old
        // text, and the scan targets are other files than this one (no
        // self-needle match).
        let autopan = include_str!("../effects/autopan.rs");
        assert!(!autopan.contains("musically harmless"), "autopan: excuse wording survived");
        assert!(autopan.contains("never a dropout"), "autopan: invariant rewrite missing");
        let pitchshft = include_str!("../effects/pitchshft.rs");
        assert!(!pitchshft.contains("kills the worst"), "pitchshft: excuse wording survived");
        assert!(pitchshft.contains("sidelobe"), "pitchshft: invariant rewrite missing");
        let granular = include_str!("../synths/granular.rs");
        assert!(!granular.contains("granularity is fine"), "granular: excuse wording survived");
        assert!(granular.contains("block-size invariant"), "granular: invariant rewrite missing");
        let drums = include_str!("../synths/drums.rs");
        assert!(!drums.contains("provably inaudible"), "drums: excuse wording survived");
        assert!(drums.contains("-100.9"), "drums: measured invariant missing");
        let tri = include_str!("../synths/tri_osc.rs");
        assert!(!tri.contains("6 partials max"), "tri_osc: stale partial count survived");
        assert!(tri.contains("folded"), "tri_osc: aliasing invariant missing");
        let additive = include_str!("../synths/additive.rs");
        assert!(!additive.contains("band-clean enough"), "additive: excuse wording survived");
        assert!(additive.contains("folds"), "additive: folding invariant missing");
        let probe = include_str!("../examples/latency_probe.rs");
        assert!(!probe.contains("impossible in practice"), "latency_probe: excuse wording survived");
        assert!(!probe.contains("nothing to do"), "latency_probe: hidden no-op claim survived");
        assert!(probe.contains("serialized"), "latency_probe: thread-model invariant missing");
        let v266 = include_str!("../examples/v266_remove_midopen.rs");
        assert!(!v266.contains("v264_remove_midopen"), "v266: stale example name survived");
        assert!(v266.contains("v266_remove_midopen"), "v266: cargo-run line not renamed");
    }

    /// v502 (t_92cdb109 plugin debt sweep): windowed-RMS goldens (dBFS, the
    /// v230 idiom) from the PRE-v502 scripts (origin/staging 20a66af):
    /// overdrive's ~35 Hz DC pole moved from a per-sample exp() to create(),
    /// pitchshft's tone powf/exp and shift-ratio powf moved behind k_*
    /// guards — pure functions of unchanged inputs. Locally the raw f32 bits
    /// were IDENTICAL before/after (bench sumbits equal; FNV hashes of the
    /// 14400-frame drive equal) — the pin uses RMS windows with a 0.05 dB
    /// tolerance because Windows libm differs from glibc in the last ulp
    /// (a bit-hash golden FAILED on the windows-native runner). A stale-cache
    /// bug in either guard moves these windows by whole dB.
    /// Measured (taskset -c 2, 9 interleaved runs, bench dlopen rig):
    /// overdrive 26.2 -> 20.3 ns/sample, pitchshft 215 -> 204 (mode 0) and
    /// 222 -> 205 (mode 1) ns/sample.
    #[test]
    fn v502_hoisted_coefficients_match_pre_change_goldens() {
        if !rustc_available() {
            return;
        }
        let capture = std::env::var("SLOOPER_V502_CAPTURE").is_ok();
        let dir = temp_dir("v502hoist");
        let mut reg = Registry::open(dir.clone());
        reg.rescan();
        let mut report = String::new();
        let cases: [(&str, Option<f32>); 4] = [
            ("overdrive", None),
            ("pitchshft", Some(0.0)),
            ("pitchshft", Some(1.0)),
            ("pitchshft", Some(2.0)),
        ];
        for (stem, mode) in cases {
            let inst = reg
                .create_instance(stem, 48000.0, &[])
                .unwrap_or_else(|| panic!("{stem}: instance"));
            let d = reg.desc(stem).expect("desc");
            let mut out = Vec::with_capacity(14400);
            let mut prev = 0.0f32;
            let mut sd = 0x5DEECE66u64;
            for i in 0..14400usize {
                let ns = {
                    sd = sd
                        .wrapping_mul(6364136223846793005)
                        .wrapping_add(1442695040888963407);
                    ((sd >> 40) as f32) / 8388608.0 - 1.0
                };
                let x = 0.35 * (2.0 * std::f32::consts::PI * 233.0 * i as f32 / 48000.0).sin()
                    + if i / 1200 % 2 == 0 { 0.3 * ns } else { 0.0 };
                let mut p = v230_program(d, i);
                if let Some(m) = mode {
                    p[0] = m;
                }
                let (l, r) = unsafe { inst.process_raw((x, 0.9 * x), prev, &p) };
                prev = x;
                out.push([l, r]);
            }
            let win = v230_windows(&out);
            if capture {
                report.push_str(&format!(
                    "        (\"{stem}\", {mode:?}, [{}]),\n",
                    win.map(|v| format!("{v:.3}")).join(", ")
                ));
                continue;
            }
            let gold = &V502_GOLDS
                .iter()
                .find(|(n, m, _)| *n == stem && *m == mode)
                .unwrap_or_else(|| panic!("no v502 golden for {stem} {mode:?}"))
                .2;
            for (w, (&got, &want)) in win.iter().zip(gold.iter()).enumerate() {
                assert!(
                    (got - want).abs() <= 0.05,
                    "{stem} mode {mode:?} window {w}: {got:+.3} dBFS vs pre-v502 golden {want:+.3}"
                );
            }
        }
        if capture {
            println!("=== V502_GOLDS paste ===\n{report}=== END ===");
        }
        drop(reg);
        let _ = std::fs::remove_dir_all(&dir);
    }

    const V502_GOLDS: &[(&str, Option<f32>, [f64; 6])] = &[
        ("overdrive", None, [-12.696, -12.705, -8.365, -8.345, -16.310, -16.446]),
        ("pitchshft", Some(0.0), [-17.376, -17.095, -13.380, -12.885, -19.346, -19.407]),
        ("pitchshft", Some(1.0), [-17.377, -17.094, -13.379, -12.891, -19.302, -19.321]),
        ("pitchshft", Some(2.0), [-11.369, -11.078, -7.840, -7.528, -17.056, -17.202]),
    ];

    /// v502 source law: dead state / redundant `unsafe` stay gone, the
    /// hoists stay hoisted. Needles are concat!-split so this literal does
    /// not match its own text.
    #[test]
    fn v502_plugin_debt_stays_retired() {
        let enh = include_str!("../effects/enhancer.rs");
        assert!(!enh.contains(concat!("    pre", ": f64,")), "enhancer: dead `pre` field back");
        assert!(!enh.contains(concat!("struct St {\n    sr", ": f64,")), "enhancer: dead `sr` field back");
        let od = include_str!("../effects/overdrive.rs");
        assert!(od.contains(concat!("let a = s.c", "_dc;")), "overdrive: DC pole not read from state");
        assert!(!od.contains(concat!("one_c(35.0, s", ".sr)")), "overdrive: per-sample DC exp() back");
        assert!(od.contains(concat!("c_dc: one_c(35.0, ", "sr),")), "overdrive: create-time DC pole missing");
        let ps = include_str!("../effects/pitchshft.rs");
        assert!(ps.contains(concat!("if tone != s.k", "_tone")), "pitchshft: tone guard missing");
        assert!(ps.contains(concat!("if cents != s.k", "_cents")), "pitchshft: ratio guard missing");
        for (name, src) in [
            ("waveshaper", include_str!("../effects/waveshaper.rs")),
            ("space_echo", include_str!("../effects/space_echo.rs")),
            ("parametric_eq", include_str!("../effects/parametric_eq.rs")),
        ] {
            // The GuiApiV1 fn-pointers are safe to call, so wrapping them in
            // `unsafe` was dead (rustc -W unused-unsafe: 3 + 3 + 11 sites
            // pre-v502).
            for needle in [
                concat!("unsafe { (api.get_param", ")"),
                concat!("unsafe { (api.set_param", ")"),
                concat!("unsafe { (api.text_width", ")"),
            ] {
                assert!(!src.contains(needle), "{name}: redundant unsafe around {needle}");
            }
        }
    }

    #[test]
    fn v349_sidechain_duck_preset_matches_old_defaults() {
        let ps = builtin_presets("compressor");
        let (name, pairs) = ps.iter().find(|(n, _)| *n == "Sidechain duck").expect("preset");
        assert_eq!(*name, "Sidechain duck");
        let get = |l: &str| pairs.iter().find(|(k, _)| *k == l).unwrap_or_else(|| panic!("{l}")).1;
        assert_eq!(pairs.len(), 9, "all nine compressor params set");
        assert_eq!(get("ext sc"), 1.0, "key-only detector");
        assert_eq!(get("duck"), 0.8);
        // Mirrors sidechain_comp.rs PARAMS defaults.
        let sc_src = include_str!("../effects/sidechain_comp.rs");
        for (needle, v) in [
            ("min: -60.0, max: 0.0, default: -24.0", get("threshold")),
            ("min: 1.0, max: 24.0, default: 4.0", get("ratio")),
            ("min: 0.1, max: 50.0, default: 5.0", get("attack ms")),
            ("min: 10.0, max: 800.0, default: 180.0", get("release ms")),
        ] {
            assert!(sc_src.contains(needle), "{needle}");
            let d: f32 = needle.rsplit("default: ").next().unwrap().parse().unwrap();
            assert_eq!(d, v, "{needle}");
        }
        // Knee is the one DELIBERATE departure (different soft-knee laws; the
        // fold test pins the 1.8 dB delta): hard knee = exact parity.
        assert_eq!(get("knee dB"), 0.0);
        // Every label maps onto a real compressor param.
        let c_src = include_str!("../effects/compressor.rs");
        for (l, _) in pairs {
            assert!(c_src.contains(&format!("label: c\"{l}\"")), "label {l} not in compressor PARAMS");
        }
        assert!(BUILTIN_PRESET_STEMS.contains(&"compressor"));
    }

    /// Deprecation contract: still bundled + loadable (saved chains),
    /// but absent from the picker list.
    #[test]
    fn v349_sidechain_comp_deprecated_loadable_not_pickable() {
        if !rustc_available() {
            return;
        }
        assert!(DEPRECATED_EXAMPLES.contains(&"sidechain_comp"));
        assert!(
            EXAMPLES.iter().any(|(n, _)| *n == "sidechain_comp.rs"),
            "must stay seeded so saved chains load (no removal)"
        );
        for d in DEPRECATED_EXAMPLES {
            assert!(
                EXAMPLES.iter().any(|(n, _)| n.trim_end_matches(".rs") == *d),
                "{d}: deprecated names must be real EXAMPLES entries (retire = RETIRED_EXAMPLES)"
            );
        }
        let dir = temp_dir("v349dep");
        let mut reg = Registry::open(dir.clone());
        reg.rescan();
        assert!(reg.stems().contains(&"sidechain_comp".to_string()), "still loads");
        assert!(reg.desc("sidechain_comp").is_some_and(|d| d.sidechain));
        assert!(reg.create_instance("sidechain_comp", 48000.0, &[]).is_some());
        let pick = reg.pickable_stems();
        assert!(!pick.contains(&"sidechain_comp".to_string()), "hidden from the picker");
        assert!(pick.contains(&"compressor".to_string()), "negative control: others stay offered");
        assert_eq!(pick.len() + DEPRECATED_EXAMPLES.len(), reg.stems().len());
        let d = reg.desc("sidechain_comp").unwrap();
        assert!(d.description.as_deref().unwrap_or("").contains("DEPRECATED"), "the hover text says so");
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---- v461 (t_e835ca38): FX comment sweep pins ----------------------

    /// `prune_stale` / the retired-name purge match EXACT artifact names.
    /// The old bare `{stem}-` prefix deleted a hyphen-sibling stem's fresh
    /// build (`crush-b-<stamp>.so` when pruning stem `crush`), so the
    /// sibling failed with "cannot open shared object file". Sabotage:
    /// revert `is_artifact_of` to `name.starts_with(&format!("{stem}-"))`
    /// and the sibling assert goes red.
    #[test]
    fn v461_prune_stale_spares_hyphen_sibling_stem() {
        let dir = temp_dir("v461prune");
        let b = dir.join(".build");
        std::fs::create_dir_all(&b).unwrap();
        let ext = crate::paths::dylib_ext();
        let old = b.join(format!("a-0000000000000001.{ext}"));
        let keep = b.join(format!("a-0000000000000002.{ext}"));
        let side = b.join(format!("a-0000000000000001.{ext}.failed"));
        let sib = b.join(format!("a-b-0000000000000003.{ext}"));
        let other = b.join(format!("ab-0000000000000004.{ext}"));
        for f in [&old, &keep, &side, &sib, &other] {
            std::fs::write(f, b"x").unwrap();
        }
        Registry::open(dir.clone()).prune_stale("a", &keep);
        assert!(!old.exists(), "own older stamp is pruned");
        assert!(!side.exists(), "own older stamp's sidecar is pruned");
        assert!(keep.exists(), "the kept artifact survives");
        assert!(sib.exists(), "stem `a-b` artifact must survive pruning stem `a`");
        assert!(other.exists(), "stem `ab` artifact must survive pruning stem `a`");
        assert!(is_artifact_of(&format!("a-00000000000000ff.{ext}"), "a"));
        assert!(!is_artifact_of(&format!("a-b-00000000000000ff.{ext}"), "a"));
        assert!(!is_artifact_of(&format!("a-xyz.{ext}"), "a"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The leaked-library note in `LibHandle`: re-scanning an UNCHANGED
    /// folder re-opens the same stamped paths (dlopen refcount), so the
    /// process's `.build` mapping count must not grow; an EDIT adds a new
    /// artifact. Linux-only (`/proc/self/maps`).
    #[cfg(target_os = "linux")]
    #[test]
    fn v461_rescan_unchanged_adds_no_mappings() {
        if !rustc_available() {
            return;
        }
        let dir = temp_dir("v461maps");
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("effects");
        std::fs::copy(root.join("crush.rs"), dir.join("crush.rs")).unwrap();
        let mine = dir.join(".build").to_string_lossy().into_owned();
        let maps = || {
            std::fs::read_to_string("/proc/self/maps")
                .unwrap()
                .lines()
                .filter(|l| l.contains(&mine))
                .count()
        };
        let mut reg = Registry::open(dir.clone()).real_builds();
        reg.rescan();
        assert!(reg.desc("crush").is_some(), "crush must load");
        let n1 = maps();
        assert!(n1 > 0, "the loaded artifact is mapped");
        reg.rescan();
        reg.rescan();
        assert_eq!(maps(), n1, "an unchanged rescan must not add mappings");
        let p = dir.join("crush.rs");
        let mut t = std::fs::read_to_string(&p).unwrap();
        t.push_str("\n// v461 edit\n");
        std::fs::write(&p, t).unwrap();
        reg.rescan();
        assert!(maps() > n1, "an edited script maps a new stamped artifact");
        drop(reg);
        let _ = std::fs::remove_dir_all(&dir);
    }

}

#[cfg(test)]
/// v114 (card t_d3820fa6): the rustc availability probe must be
/// self-healing — installing/repairing/removed Rust mid-session flips the
/// W3 answer WITHOUT an app restart. These pins swap PATH inside the
/// shared libtest process; the suite is single-threaded
/// (`.cargo/config.toml`), and the guard restores PATH and re-probes the
/// cache back to TRUE on the way out — even on panic — so every later
/// script-compiling pin still sees a healthy toolchain (R5).
mod v114_probe_tests {
    use super::{rustc_available, rustc_probe_stale};

    /// Points PATH at a private empty dir (rustc unresolvable), restores
    /// the real PATH + refreshes the probe cache to TRUE on drop.
    struct PathSwap {
        saved: Option<std::ffi::OsString>,
        empty: std::path::PathBuf,
    }
    impl PathSwap {
        fn to_empty() -> Self {
            let saved = std::env::var_os("PATH");
            // scratch OUTSIDE the repo (v32 trap (e): never poison CWD)
            let empty = std::env::temp_dir().join(format!(
                "slooper-v114-empty-{}",
                std::process::id()
            ));
            std::fs::create_dir_all(&empty).unwrap();
            std::env::set_var("PATH", &empty);
            Self { saved, empty }
        }
        fn restore(&mut self) {
            match &self.saved {
                Some(p) => std::env::set_var("PATH", p),
                None => std::env::remove_var("PATH"),
            }
        }
    }
    impl Drop for PathSwap {
        fn drop(&mut self) {
            self.restore();
            // Leave the shared cache TRUE for later pins, panic or not:
            // PATH is back, so this probe reflects the real host.
            rustc_probe_stale();
            let _ = std::fs::remove_dir(&self.empty);
        }
    }

    #[test]
    fn v114_rustc_probe_negative_answer_expires() {
        let mut swap = PathSwap::to_empty();
        assert!(
            !rustc_probe_stale(),
            "R1 setup: an unreachable rustc must probe as unavailable"
        );
        swap.restore();
        // R2: inside the TTL window the cached NO is served — the banner
        // path never spawns `rustc --version` per frame.
        assert!(
            !rustc_available(),
            "R2: negative answers must be rate-limited, not re-probed per call"
        );
        // R1: past the TTL the next read re-probes and finds the toolchain
        // — no app restart needed after an install.
        std::thread::sleep(std::time::Duration::from_millis(1100));
        assert!(
            rustc_available(),
            "R1: an installed toolchain must be picked up without an app restart"
        );
    }

    #[test]
    fn v114_rustc_probe_stale_sees_vanished_toolchain() {
        // Healthy box (cargo test itself needs rustc): start positive.
        assert!(rustc_available(), "R3 setup: rustc is present under cargo test");
        let mut swap = PathSwap::to_empty();
        // R3: positives are NOT re-probed periodically — a healthy machine
        // pays no spawn cost; only a failed compile triggers a re-probe.
        assert!(
            rustc_available(),
            "R3: cached positives stay served (no periodic spawn)"
        );
        // The compile paths call this on BOTH rustc failure legs (pin below):
        // the forced probe sees the vanished toolchain immediately.
        assert!(
            !rustc_probe_stale(),
            "R3: the failed-compile re-probe must see the vanished toolchain"
        );
        swap.restore();
        assert!(
            rustc_probe_stale(),
            "R5: probe cache left TRUE for the rest of the suite"
        );
    }

    #[test]
    fn v114_rustc_probe_stale_wired_into_compile_paths() {
        // Active-line counting (W12e trap: a `//`-commented call must NOT
        // count). Both failure legs of both compile fns must actively call
        // the hook — sabotage-proven by hand-commenting one call site.
        fn active_calls(src: &str, marker: &str) -> usize {
            src.lines()
                .filter(|l| {
                    let t = l.trim_start();
                    l.contains(marker) && !t.starts_with("//") && !t.starts_with("///")
                })
                .count()
        }
        for (path, fname, marker) in [
            ("src/fx.rs", "compile_effect", "rustc_probe_stale();"),
            ("src/synth.rs", "compile_synth", "crate::fx::rustc_probe_stale();"),
        ] {
            let full = std::fs::read_to_string(std::path::Path::new(env!(
                "CARGO_MANIFEST_DIR"
            ))
            .join(path))
            .unwrap();
            let start = full
                .find(&format!("fn {fname}("))
                .unwrap_or_else(|| panic!("{fname} not found in {path}"));
            // Slice to the next TOP-LEVEL fn so the body is exact — other
            // occurrences of the marker (this test's own literals!) must
            // never count (vacuous-pin trap).
            let rest = &full[start..];
            let end = ["\nfn ", "\nunsafe fn ", "\npub fn ", "\npub(crate) fn "]
                .iter()
                .filter_map(|p| rest[1..].find(p).map(|i| i + 1))
                .min()
                .unwrap_or(rest.len());
            let body = &rest[..end];
            let n = active_calls(body, marker);
            assert!(
                n >= 2,
                "{path}: {fname} must actively call the probe hook on BOTH \
                 failure legs (spawn map_err + non-zero status); found {n}"
            );
        }
    }
}

#[cfg(test)]
mod v248_pool_tests {
    use super::*;

    #[test]
    fn v248_fx_rescan_pool_seeds_mixed_folder() {
        // Behavior pin for the fx half of the pool: one rescan of a folder
        // whose artifacts ALL miss builds every healthy script (pool path)
        // and still rejects only the broken one, per-file, with its error
        // — the same entry semantics the old serial loop produced.
        if !rustc_available() {
            return; // no compiler on this machine: nothing to exercise (W3 rule)
        }
        let dir = std::env::temp_dir().join("fx-v248-pool");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["v248one", "v248two", "v248three"] {
            std::fs::write(dir.join(format!("{name}.rs")), TEMPLATE_SRC).unwrap();
        }
        std::fs::write(dir.join("v248broken.rs"), "fn broken( {").unwrap();
        let mut reg = Registry::open(dir.clone()).real_builds();
        reg.rescan();
        for name in ["v248one", "v248two", "v248three"] {
            assert!(
                reg.desc(name).is_some(),
                "{name} must build on the pool and validate; entries: {:?}",
                reg.items()
                    .iter()
                    .map(|e| (e.stem.clone(), e.error.clone()))
                    .collect::<Vec<_>>()
            );
        }
        let bad = reg
            .items()
            .iter()
            .find(|e| e.stem == "v248broken")
            .expect("the broken script must still get an entry");
        assert!(
            bad.error
                .as_deref()
                .unwrap_or_default()
                .contains("compile failed"),
            "broken script must carry the compile error: {:?}",
            bad.error
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v248_compile_effect_lock_wired() {
        // compile_effect must actively hold the per-artifact build lock —
        // it had NO guard before v248, and the pool makes same-stamp
        // races real (shared `.tmp` sidecar). Body-sliced to the next
        // top-level fn so this test's own literals can never self-match
        // (W12e/v114 vacuity traps); concat-split marker.
        let full = std::fs::read_to_string(std::path::Path::new(env!(
            "CARGO_MANIFEST_DIR"
        ))
        .join("src/fx.rs"))
        .unwrap();
        let start = full
            .find("fn compile_effect(")
            .expect("compile_effect gone");
        let rest = &full[start..];
        let end = ["\nfn ", "\nunsafe fn ", "\npub fn ", "\npub(crate) fn "]
            .iter()
            .filter_map(|p| rest[1..].find(p).map(|i| i + 1))
            .min()
            .expect("no fn after compile_effect");
        let body = &rest[..end];
        let marker = ["compile_mutex", "_for("].concat();
        let n = body
            .lines()
            .filter(|l| {
                let t = l.trim_start();
                l.contains(&marker) && !t.starts_with("//") && !t.starts_with("///")
            })
            .count();
        assert_eq!(
            n, 1,
            "compile_effect must take the per-artifact lock exactly once; found {n}"
        );
    }

    /// v345 (card t_096e194e) dead-pub-surface pin: `process_private` /
    /// `process_raw` are the offline-DSP pin drivers and stay PRIVATE; the
    /// vestigial UiEntry reorder helpers are GONE (v550 also retired
    /// `UiEntry` + `merge_entries` themselves: zero callers). Needles concat!-split (vacuity doctrine) — this
    /// scan reads the whole file, pin literals included.
    #[test]
    fn v345_dead_surface_fx() {
        let src = include_str!("fx.rs");
        assert!(
            !src.contains(concat!("pub fn ", "process_private(")),
            "process_private must stay private (v345)"
        );
        assert!(src.contains(concat!("fn ", "process_private(&self")));
        assert!(
            !src.contains(concat!("pub unsafe fn ", "process_raw(")),
            "process_raw must stay private (v345)"
        );
        assert!(src.contains(concat!("unsafe fn ", "process_raw(&self")));
        assert!(
            !src.contains(concat!("fn ", "resort_entries(")),
            "resort_entries retired (v345)"
        );
        assert!(
            !src.contains(concat!("fn ", "move_enabled(")),
            "move_enabled retired (v345)"
        );
    }

    // ---- v352 (card t_2b65e141): shared dsp:: helpers in effect_api.rs ----
    // The FINDING was drift risk: the same one-pole/biquad/dB/allpass math
    // copy-pasted across sibling scripts, so a fix lands in 1 of 7 copies.
    // The helper laws in effects/effect_api.rs are the EXACT expressions the
    // migrated scripts already ran — the math pin holds that contract on the
    // host side (mod api compiles the same file), so retuning a law now has
    // to touch the reference expression here too, deliberately.

    #[test]
    #[allow(clippy::excessive_precision)] // the 8.685889638 reference is the scripts' load-bearing f32 literal
    fn v352_dsp_helper_math_is_bit_exact() {
        // One-pole laws vs the inline expressions the migrated scripts ran
        // (same operand order => bit-equality, not tolerance).
        for &sr in &[8000.0f64, 44100.0, 48000.0, 96000.0, 192000.0] {
            for &ms in &[0.05f64, 0.1, 1.0, 3.0, 5.0, 60.0, 120.0, 800.0] {
                assert_eq!(
                    crate::fx::api::dsp::one_pole_ms(ms, sr),
                    (-(1.0 / (ms * 0.001 * sr))).exp(),
                    "one_pole_ms {ms}@{sr}"
                );
            }
            for &tau in &[0.35f64, 1.0, 48.0, 0.08 * sr, 1.0e9] {
                assert_eq!(
                    crate::fx::api::dsp::one_pole_tau(tau),
                    (-(1.0 / tau)).exp(),
                    "one_pole_tau {tau}"
                );
            }
            for &fc in &[20.0f64, 110.0, 1000.0, 3000.0, 6000.0, 20000.0] {
                assert_eq!(
                    crate::fx::api::dsp::one_pole_hz(fc, sr),
                    (-(core::f64::consts::TAU * fc / sr)).exp(),
                    "one_pole_hz {fc}@{sr}"
                );
            }
            let (sw, _cw) = (0.7 * core::f64::consts::PI).sin_cos();
            for &q in &[0.05f64, 0.5, core::f64::consts::FRAC_1_SQRT_2, 2.0, 40.0] {
                assert_eq!(
                    crate::fx::api::dsp::rbj_alpha(sw, q),
                    sw / (2.0 * q),
                    "rbj_alpha {q}"
                );
            }
        }
        // dB law + the silence floor.
        for &x in &[1.0f32, 0.5, 0.1, 1.0e-7, 2.0] {
            assert_eq!(
                crate::fx::api::dsp::db(x),
                (if x < 1.0e-7 { 1.0e-7 } else { x }).ln() * 8.685889638
            );
        }
        assert_eq!(
            crate::fx::api::dsp::db(0.0),
            crate::fx::api::dsp::db(1.0e-9),
            "silence must clamp to the 1e-7 floor"
        );

        // DspBiquad: BYPASS is exact pass-through; the DF1 step equation
        // matches an inline reference; the NaN law zeroes state -> 0.0.
        let mut b = crate::fx::api::dsp::DspBiquad::BYPASS;
        for &x in &[0.3f64, -1.2, 0.0, 0.9] {
            assert_eq!(b.run(x), x, "BYPASS must be y == x");
        }
        let mut b = crate::fx::api::dsp::DspBiquad {
            b0: 0.41,
            b1: 0.82,
            b2: 0.41,
            a1: -0.6,
            a2: 0.3,
            x1: 0.0,
            x2: 0.0,
            y1: 0.0,
            y2: 0.0,
        };
        let (mut r0, mut r1, mut s0, mut s1) = (0.0f64, 0.0, 0.0, 0.0);
        let mut t = 0.123456f64;
        for _ in 0..64 {
            t = t * 1.1 - 0.3; // deterministic drive
            let y = b.run(t);
            // The law the vocoder/multiband Biquad ran, inline:
            let ry = 0.41 * t + 0.82 * r0 + 0.41 * r1 - (-0.6) * s0 - 0.3 * s1;
            r1 = r0;
            r0 = t;
            s1 = s0;
            s0 = ry;
            assert_eq!(y, ry, "DF1 step equation");
        }
        assert_eq!(b.run(f64::NAN), 0.0, "NaN containment returns 0.0");
        assert_eq!(
            b.run(1.0),
            0.41,
            "NaN reset must clear the delay states (next y == b0*x)"
        );

        // DspAllpass1: step equation + NaN law (shifter's Ap, byte-identical).
        let mut ap = crate::fx::api::dsp::DspAllpass1::new(0.7706);
        let (mut ax1, mut ay1) = (0.0f64, 0.0);
        let mut t = 0.654321f64;
        for _ in 0..64 {
            t = t * 0.9 + 0.2;
            let y = ap.run(t);
            let ry = 0.7706 * (t - ay1) + ax1;
            ax1 = t;
            ay1 = ry;
            assert_eq!(y, ry, "allpass step equation");
        }
        assert_eq!(ap.run(f64::NAN), 0.0);
        assert_eq!(ap.run(1.0), 0.7706, "allpass NaN reset must clear state");
    }

    /// Source law: the migrated scripts call the shared `dsp::` helpers and
    /// no longer carry their own copies of the migrated math. Both
    /// polarities are counted on ACTIVE lines (comment lines stripped — the
    /// v352 notes and the phaser pointer comment must not satisfy or mask
    /// anything). Sabotage-proven both ways: restoring an inline form
    /// reddens a gone-check, deleting a `dsp::` call reddens a count.
    #[test]
    fn v352_migrated_scripts_use_shared_dsp() {
        let active = |src: &str| -> String {
            src.lines()
                .filter(|l| !l.trim_start().starts_with("//"))
                .collect::<Vec<_>>()
                .join("\n")
        };
        let src_of = |name: &str| -> String {
            active(
                EXAMPLES
                    .iter()
                    .find(|(n, _)| *n == name)
                    .map(|(_, s)| *s)
                    .unwrap_or_else(|| panic!("{name} ships in EXAMPLES")),
            )
        };
        // (file, [(needle, expected active-line occurrence count)])
        let laws: &[(&str, &[(&str, usize)])] = &[
            ("compressor.rs", &[
                ("fn db(x: f32) -> f32", 0),
                ("(-(1.0 / (attack as f64 * 0.001 * sr)))", 0),
                ("(-(1.0 / (release as f64 * 0.001 * sr)))", 0),
                ("dsp::db(st.env)", 1),
                ("dsp::one_pole_ms(attack as f64, sr)", 1),
                ("dsp::one_pole_ms(release as f64, sr)", 1),
            ]),
            ("sidechain_comp.rs", &[
                ("fn db(x: f32) -> f32", 0),
                ("(-(1.0 / (attack as f64 * 0.001 * sr)))", 0),
                ("(-(1.0 / (release as f64 * 0.001 * sr)))", 0),
                ("dsp::db(st.env)", 1),
                ("dsp::one_pole_ms(attack as f64, sr)", 1),
                ("dsp::one_pole_ms(release as f64, sr)", 1),
            ]),
            ("vfilter.rs", &[
                ("(-(1.0 / (1.0 * 0.001 * sr)))", 0),
                ("(-(1.0 / (120.0 * 0.001 * sr)))", 0),
                ("((-1.0) / ((ms.max(0.05) * 0.001) * sr))", 0),
                ("dsp::one_pole_ms(1.0, sr)", 1),
                ("dsp::one_pole_ms(120.0, sr)", 1),
                ("dsp::one_pole_ms(ms.max(0.05), sr)", 1),
            ]),
            ("vocoder.rs", &[
                ("struct Biquad {", 0),
                ("impl Biquad {", 0),
                ("let alpha = sw / (2.0 * q);", 0),
                ("(-(1.0 / (5.0 * 0.001 * sr)))", 0),
                ("(-(1.0 / (60.0 * 0.001 * sr)))", 0),
                ("(-(1.0 / ((att.max(0.1) as f64) * 0.001 * s.sr)))", 0),
                ("(-(1.0 / ((rel.max(1.0) as f64) * 0.001 * s.sr)))", 0),
                ("(-(core::f64::consts::TAU * 3000.0 / sr))", 0),
                ("type Biquad = dsp::DspBiquad;", 1),
                ("dsp::rbj_alpha(sw, q)", 1),
                ("dsp::one_pole_ms(5.0, sr)", 1),
                ("dsp::one_pole_ms(60.0, sr)", 1),
                // Both process paths (mono SC + stereo) carry the guard.
                ("dsp::one_pole_ms(att.max(0.1) as f64, s.sr)", 2),
                ("dsp::one_pole_ms(rel.max(1.0) as f64, s.sr)", 2),
                ("dsp::one_pole_hz(3000.0, sr)", 1),
            ]),
            ("gater.rs", &[
                ("(-(1.0 / (tau * 0.35)))", 0),
                ("(-(1.0 / tau))", 0),
                ("dsp::one_pole_tau(tau * 0.35)", 1),
                ("dsp::one_pole_tau(tau)", 1),
            ]),
            ("parametric_eq.rs", &[
                ("let alpha = sw / (2.0 * q);", 0),
                ("(-(1.0 / (sr * 0.08)))", 0),
                ("dsp::rbj_alpha(sw, q)", 1),
                ("dsp::one_pole_tau(sr * 0.08)", 1),
                // parametric_eq KEEPS its DF2T-transposed glide Biquad — a
                // different topology (glide + cache), not a dup of DspBiquad.
                ("struct Biquad {", 1),
            ]),
            ("multiband.rs", &[
                ("struct Biquad {", 0),
                ("impl Biquad {", 0),
                ("let alpha = sn / (2.0 * q);", 0),
                ("((-1.0) * (ms.max(0.01) * 0.001) * sr).recip()", 0),
                ("type Biquad = dsp::DspBiquad;", 1),
                ("dsp::rbj_alpha(sn, q)", 2),
                ("dsp::one_pole_ms(ms.max(0.01), sr)", 1),
            ]),
            ("shifter.rs", &[
                ("struct Ap {", 0),
                ("impl Ap {", 0),
                ("type Ap = dsp::DspAllpass1;", 1),
            ]),
        ];
        for (name, needles) in laws {
            let src = src_of(name);
            for (needle, want) in *needles {
                let got = src.matches(needle).count();
                assert_eq!(got, *want, "{name}: active-line count for {needle:?}");
            }
        }
        // The contract file carries the helper section (code lines only —
        // the banner comment lists the names as prose).
        let api = active(API_SRC);
        for needle in [
            "pub mod dsp {",
            "pub fn db(",
            "pub fn one_pole_ms(",
            "pub fn one_pole_tau(",
            "pub fn one_pole_hz(",
            "pub fn rbj_alpha(",
            "pub struct DspBiquad",
            "pub struct DspAllpass1",
            "pub const BYPASS: Self",
        ] {
            assert_eq!(api.matches(needle).count(), 1, "API_SRC: {needle:?}");
        }
        // The template points new scripts at the helpers (comment-only, so
        // the tremolo itself is unchanged — v230_trem still renders it).
        assert!(
            TEMPLATE_SRC.contains("OPTIONAL SHARED DSP HELPERS"),
            "template must document the dsp:: helpers"
        );
        assert!(
            TEMPLATE_SRC.contains("dsp::one_pole_ms"),
            "template must show the helper call shape"
        );
    }
}

#[cfg(test)]
mod v550_tests {
    use super::*;

    /// v550: `builtin_presets` hands out STATIC labels. The old EQ/space-echo
    /// builders `Box::leak`ed a fresh String per label per call (the MCP
    /// `plugin.preset.list` tool calls this on every request: 6000 calls
    /// leaked 20.5 MB RSS). Pointer identity across two calls is the
    /// leak-free signature: a leaking builder returns new addresses each time.
    #[test]
    fn v550_builtin_presets_labels_are_static_not_leaked() {
        for stem in BUILTIN_PRESET_STEMS {
            let a = builtin_presets(stem);
            let b = builtin_presets(stem);
            assert!(!a.is_empty(), "{stem}: no presets");
            for ((na, pa), (nb, pb)) in a.iter().zip(&b) {
                assert_eq!(na, nb);
                assert_eq!(pa.len(), pb.len());
                for ((la, va), (lb, vb)) in pa.iter().zip(pb) {
                    assert_eq!(la, lb);
                    assert_eq!(va, vb);
                    assert_eq!(
                        la.as_ptr(),
                        lb.as_ptr(),
                        "{stem}/{na}/{la}: label re-allocated per call (leak)"
                    );
                }
            }
        }
        // Contract kept: EQ presets set 6 bands x {type,freq,gain,Q} then mix, out.
        let eq = builtin_presets("parametric_eq");
        let (_, first) = &eq[0];
        assert_eq!(first.len(), 26);
        assert_eq!(first[0].0, "B1 type");
        assert_eq!(first[3].0, "B1 Q");
        assert_eq!(first[22].0, "B6 gain");
        assert_eq!(first[23].0, "B6 Q");
        assert_eq!((first[24].0, first[25].0), ("mix", "out"));
    }

    /// v550: UiEntry / merge_entries had zero callers and are gone; the
    /// leaking label builders stay gone. Needles concat!-split (vacuity).
    #[test]
    fn v550_dead_ui_entry_model_is_gone() {
        let src = include_str!("fx.rs");
        let cut = src.find("\n#[cfg(test)]\nmod tests {").expect("tests mod");
        let prod = &src[..cut];
        for needle in [
            concat!("pub struct ", "UiEntry"),
            concat!("pub fn ", "merge_entries"),
            concat!("Box", "::leak"),
        ] {
            assert!(!prod.contains(needle), "{needle} must not return (v550)");
        }
    }
}

#[cfg(test)]
mod v1215_level_history_tests {
    include!("fx/v1215_level_history_tests.inc");
}
