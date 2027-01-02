//! Persistent configuration: rebindable keyboard shortcuts, MIDI bindings,
//! per-track mixer levels, metronome/grid settings and folder locations.
//!
//! Stored as JSON at `$XDG_CONFIG_HOME/slooper/config.json` (falling back to
//! `~/.config/slooper/config.json`). A missing or corrupt file yields
//! defaults; saving is best-effort (UI keeps working if the write fails) —
//! best-effort today means the write TRUNCATES in place (open defect
//! t_d42f52c8) and a failure is only logged to stderr (t_2fc37f4b).
//! Unknown fields are ignored and removed fields (root loops, the old
//! metronome-quantize toggle) simply drop out, so configs from any older
//! build load cleanly. A wrongly-typed field in a hand-edited file no
//! longer quarantines the whole config either: `Config::load` recovers
//! field-by-field (the malformed field defaults, its neighbours load);
//! only a file that is not a JSON object at all still quarantines
//! (v1007, card t_8c372001).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::midi::{MidiAction, MidiBind};
use crate::quantize;

/// One saved MIDI binding: an action plus its trigger (None = unbound).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MidiBinding {
    /// v255 (card t_56670810) load-compat: a retired action that the old
    /// app stored map-form (VolLoop with a payload index) CANNOT be
    /// absorbed by `#[serde(other)]` (serde refuses an unknown variant
    /// WITH a payload). Without this seam such a legacy config fails the
    /// whole `Config::load` and gets quarantined to config.corrupt — so
    /// any unparseable action name tombstones to `Reserved` here (which
    /// the ui loaders then drop). Drift-free on purpose: no name list —
    /// an action this build can parse is kept, anything else is dead.
    #[serde(deserialize_with = "de_midi_action_compat")]
    pub action: MidiAction,
    pub bind: Option<MidiBind>,
}

fn de_midi_action_compat<'de, D>(de: D) -> Result<MidiAction, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let v = serde_json::Value::deserialize(de)?;
    // Known names (unit or map-form) round-trip through the derived impl;
    // anything this build no longer knows is Reserved, never an error.
    Ok(serde_json::from_value::<MidiAction>(v).unwrap_or(MidiAction::Reserved))
}

/// v29 R7: a MIDI control bound to one VALUE (mixer knob, plugin param)
/// for the CURRENT PROJECT — unlike action slots, these live in the
/// project file and in the session config, and are managed from the
/// automation manager's bindings rack (plugin setups are per project).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ValueBind {
    /// Automation-domain target id: "track.vol", "master.vol",
    /// "fx:0:2", "synth:1", ... (see crate::automation).
    pub target: String,
    /// Owner track (ignored for master.* targets).
    pub track: u32,
    /// The bound control's identity (message type + channel + number).
    pub bind: crate::midi::MidiBind,
    /// 0 = KNOB: raw lo..hi scales onto the target's range.
    /// 1 = SWITCH: a matching message toggles the (boolean) value.
    pub kind: u8,
    /// Raw minimum / maximum captured by the knob wizard
    /// (lo > hi = inverted travel, corrected on apply).
    pub lo: u8,
    pub hi: u8,
}

/// v29 R5: one drum-machine pad: a 1-note impulse instrument.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DrumPadSave {
    pub name: String,
    /// Asset FILE the pad fires (empty = silent until picked). Stored as
    /// a path so the project can relink it after reload.
    pub asset: String,
    /// Default paint velocity.
    pub vel: u8,
    pub muted: bool,
}

/// v69 (goal-5 parity): a named drum kit user preset. Lives under
/// `data_dir()/drum-kits/<name>.json` — the same folder layout as the v56
/// sampler presets and v61 track templates (one shared sanitizer, no
/// traversal). Pads keep asset PATHS like [`DrumPadSave`], so a kit saved
/// in one project re-links against another project's rack (unresolved
/// pads stay silent, they never brick).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DrumKitSave {
    pub name: String,
    pub pads: Vec<DrumPadSave>,
}

/// v30 R1: the drum machine PATTERN (the pattern builder): a velocity
/// grid of `steps` columns x pad rows. The pad SOUNDS (the kit) are NOT
/// here any more — every track's synth module owns its own kit, so each
/// synth can carry a different patch. `pads` remains only as a migration
/// source for v29 files.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DrumSave {
    /// v30: legacy (v29 global kit). Read once on load to seed the target
    /// track's kit; saved as an empty vec from now on.
    #[serde(default)]
    pub pads: Vec<DrumPadSave>,
    #[serde(default = "default_drum_steps")]
    pub steps: u32,
    /// v30 R1: grid subdivision in STEPS PER BEAT (4 = 16th notes, the
    /// historical default). Steps per bar = metronome beats * sub.
    #[serde(default = "default_drum_sub")]
    pub sub: u32,
    /// grid[pad][step]: 0 = off, 1..=127 = hit velocity.
    #[serde(default)]
    pub grid: Vec<Vec<u8>>,
    /// Arrangement track the pattern commits to.
    #[serde(default)]
    pub track: u32,
}

fn default_drum_steps() -> u32 {
    16
}
fn default_drum_sub() -> u32 {
    4
}

/// v30 R1: the stock drum kit (pattern builder default): 8 silent pads
/// with generic instrument names. An empty saved kit entry always
/// means THIS.
pub fn default_drum_kit() -> Vec<DrumPadSave> {
    ["Kick", "Snare", "Hat", "Open", "Clap", "Tom", "Cow", "Perc"]
        .iter()
        .map(|n| DrumPadSave {
            name: n.to_string(),
            asset: String::new(),
            vel: 100,
            muted: false,
        })
        .collect()
}

/// v51: one sampler key-map slot: a rack asset (stored as a PATH like the
/// drum kit, so projects can re-link after a reload) plus the root note
/// whose pitch the sample already has.
///
/// v93 (card t_aaffeb92) — resolution contract, PRESET SCHEMA of record:
/// `asset` is a POINTER to the canonical rack location, never embedded
/// audio. Embedding was rejected on purpose: presets would duplicate
/// gigabytes of sample data and fork rack edits (project.rs states the
/// same rule for clips: "Audio is never embedded"). At every resolution
/// seam (`App::warm_sample_asset`, ui.rs) the stored path is used if the
/// file exists; otherwise the file NAME is re-resolved against the
/// configured rack folders (`project::resolve_asset`, the clip contract)
/// and the slot is rewritten to what was found (self-heal); the referenced
/// file is then DECODED into the asset table, which the v51-v92 resolution
/// silently assumed was already populated (it wasn't after a restart —
/// that was the "(missing)" bug). Only a file genuinely gone from disk and
/// rack yields the slot-level "(missing)" marker + a named status echo.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SamplerSlotSave {
    pub asset: String,
    pub root: u8,
    /// v52 R2: the velocity this layer answers. Several slots may share a
    /// root — they become VELOCITY LAYERS: hard cutoff switches to the
    /// highest layer at/below the note velocity, crossfade blends the
    /// bracketing layers. 127 (the serde default) plays at ANY velocity,
    /// so single-slot maps saved before v52 behave exactly as before.
    #[serde(default = "default_sampler_vel")]
    pub vel: u8,
}

fn default_sampler_vel() -> u8 {
    127
}

/// v65: a named slider-value snapshot of one script synth — the preset
/// bar of the synth window (goal-5 parity with FX/hosted-plugin/sampler
/// presets). `values` are POSITIONAL into the synth's param list (same
/// shape as Config `track_synth_params` and the v61 templates); the
/// loader seeds them through the live desc, so a preset written against
/// an older/newer script layout degrades to desc defaults instead of
/// bricking the instrument (the fx.rs preset rule).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct SynthPresetSave {
    pub synth: String,
    pub name: String,
    #[serde(default)]
    pub values: Vec<f32>,
}

/// v51: one track's multi-sample keyboard map for the bundled sampler.
/// `mode`: 0 = hard cutoff — zones switch at the halfway point, a note
/// exactly halfway plays the LOWER sample; 1 = crossfade — the two
/// nearest samples are bent to the note and mixed by inverse distance.
/// An empty `slots` on a map that EXISTS means silent (NOT the legacy
/// single-asset params); no map entry at all keeps the params rule.
/// v193: no `Eq` — the custom-curve library carries f32 node fields.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct SamplerMapSave {
    #[serde(default)]
    pub slots: Vec<SamplerSlotSave>,
    #[serde(default)]
    pub mode: u8,
    /// v188 (SAMP-XF-1): crossfade curve id for BOTH blend axes
    /// (`crate::xfcurve`, docs/SAMPLER-XFADE.md § 3/§ 4: 0 = linear
    /// default, 1 sine, 2 cosine, 3 exp in, 4 exp out, 255 = custom).
    /// serde default 0 = every pre-series project loads bit-exact — the
    /// whole migration is this one default (§ 4); inert when `mode` = 0.
    #[serde(default)]
    pub xf_curve: u8,
    /// v193 (SAMP-XF-3): which library entry the engine evaluates when
    /// `xf_curve` = 255 (§ 4: the id names the KIND, this names the
    /// ENTRY). A dangling name degrades to linear at eval time — never
    /// a panic, never silence. Skipped while empty: pre-XF3 saves stay
    /// byte-identical.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub xf_custom_name: String,
    /// v193 (SAMP-XF-3): the track's inline named custom-curve library
    /// (§ 4/§ 5) — travels with the project because it lives inside the
    /// track's map record; no new file kind, no rack section. Names are
    /// track-unique (sanitize + " 2" suffix). Skipped while empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub xf_curves: Vec<crate::xfcurve::NamedXfCurve>,
}

impl SamplerMapSave {
    /// v193 (SAMP-XF-3, docs/SAMPLER-XFADE.md § 5): library list for
    /// the XF-4 manager UI (order = insertion order).
    pub fn xf_curve_names(&self) -> Vec<&str> {
        self.xf_curves.iter().map(|c| c.name.as_str()).collect()
    }

    /// The normalized node table of one library entry (empty slice if
    /// the name dangles — the caller then degrades, § 4).
    pub fn xf_nodes_for(&self, name: &str) -> &[crate::xfcurve::XfNode] {
        crate::xfcurve::curve_nodes(&self.xf_curves, name).unwrap_or(&[])
    }

    /// The table the ENGINE should evaluate for the current selection:
    /// the library entry when the selection is custom and resolves,
    /// empty otherwise (built-in arm, or dangling custom = linear).
    pub fn xf_active_nodes(&self) -> &[crate::xfcurve::XfNode] {
        if self.xf_curve == crate::xfcurve::XF_CUSTOM_ID {
            self.xf_nodes_for(&self.xf_custom_name)
        } else {
            &[]
        }
    }

    /// Add a named custom curve (sanitize + collision suffix, table
    /// normalized); returns the FINAL name (§ 5).
    pub fn add_xf_curve(&mut self, raw_name: &str, nodes: Vec<crate::xfcurve::XfNode>) -> String {
        crate::xfcurve::add_curve(&mut self.xf_curves, raw_name, nodes)
    }

    /// Select a library entry as the custom curve (§ 4 selection pair:
    /// id 255 + name). False, changing nothing, if the name dangles.
    pub fn select_xf_curve(&mut self, name: &str) -> bool {
        if self.xf_curves.iter().any(|c| c.name == name) {
            self.xf_curve = crate::xfcurve::XF_CUSTOM_ID;
            self.xf_custom_name = name.to_string();
            true
        } else {
            false
        }
    }

    /// Rename an entry (sanitize + collision suffix). If the renamed
    /// entry was selected, `xf_custom_name` FOLLOWS in the same
    /// operation — rename can never strand a selection (§ 5). Returns
    /// the FINAL new name, None when `old` names no entry.
    pub fn rename_xf_curve(&mut self, old: &str, raw_new: &str) -> Option<String> {
        let new = crate::xfcurve::rename_curve(&mut self.xf_curves, old, raw_new)?;
        if self.xf_curve == crate::xfcurve::XF_CUSTOM_ID && self.xf_custom_name == old {
            self.xf_custom_name = new.clone();
        }
        Some(new)
    }

    /// Delete an entry. If it was the selected one, the selection
    /// falls back to `linear` (id 0) and the name clears (§ 5) — the
    /// caller owns the status echo. True = an entry was removed.
    pub fn delete_xf_curve(&mut self, name: &str) -> bool {
        if !crate::xfcurve::delete_curve(&mut self.xf_curves, name) {
            return false;
        }
        if self.xf_curve == crate::xfcurve::XF_CUSTOM_ID && self.xf_custom_name == name {
            self.xf_curve = 0;
            self.xf_custom_name.clear();
        }
        true
    }
}

/// Axis calibration for one continuous (knob/slider) binding slot: the raw
/// controller values captured when the user swept the control to its minimum
/// and maximum. Values between are scaled onto the program's 0..=127 space.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MidiAxisCal {
    pub slot: u16,
    pub lo: u8,
    pub hi: u8,
}

/// A track's VST insert: plugin path + kind, plus normalized slider values
/// in load order. If the plugin file is gone at next start, the track
/// simply comes up without the insert.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VstSave {
    pub path: String,
    /// "VST2" or "VST3".
    pub kind: String,
    /// Display name (UI only; the plugin file is authoritative).
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub params: Vec<f32>,
}

/// One enabled effect in a track's saved chain (script stem + slider values,
/// in chain order). The stem is the key: dropping scripts are always safe.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TrackFxSave {
    pub stem: String,
    #[serde(default)]
    pub params: Vec<f32>,
}

/// v97 (sc-4): one NON-UNITY sidechain receive level for the (target t,
/// source s) route. Sparse by design — unity routes are never written, so
/// old project/config files (missing key) load at unity unchanged.
/// v99 (sc-5): per-SENDER general send levels ride the SAME Vec as
/// SELF-PAIR entries (`t == s`): a self-pair can never be a live route
/// (`Engine::set_sc_send` clears the self-bit), so the slot is provably
/// free. For a self entry `gain` = the sender's send gain and `pan` = its
/// send pan (-1..=1, 0 = centre); pair entries ignore `pan` (always
/// written 0.0). Absent/legacy entries load at unity + centre unchanged.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct ScRecvGain {
    /// Target track (the receiver — its chain's SC row). For a SELF-PAIR
    /// (`t == s`, v99) this carries the sender id of the send-level row.
    pub t: u8,
    /// Source track (the sender whose tap this level scales).
    pub s: u8,
    /// Receive level (v97) / sender send gain (v99 self-pair), linear
    /// amplitude (1.0 = unity = pre-v97 behavior).
    pub gain: f32,
    /// v99 (sc-5): send pan for a SELF-PAIR entry, -1.0 (hard left) ..=
    /// 1.0 (hard right), 0.0 = centre (the serde default — v97-era files
    /// load every send centred, exactly their pre-v99 behavior).
    #[serde(default)]
    pub pan: f32,
}

/// One slot of a track's mixer chain (see `Config::track_chain`). Tagged so
/// a chain mixes effect scripts and hosted plugins in any order.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum ChainSave {
    /// Bundled/user effect script by stem.
    Fx {
        stem: String,
        #[serde(default)]
        params: Vec<f32>,
        /// v80 (TS-005): per-slot mute. Additive key — old files load
        /// un-muted.
        #[serde(default)]
        bypass: bool,
        /// v189 (MIX-SC-1): per-consumer sidechain source tracks for THIS
        /// slot (sorted track indices; empty = the legacy track-level
        /// feed). Additive key — old files load empty.
        #[serde(default)]
        sc_srcs: Vec<u8>,
        /// Host wet-to-dry key amount (0–1). Old projects stay off.
        #[serde(default, skip_serializing_if = "sc_duck_off")]
        sc_duck_amount: f32,
        /// Last nonzero sidechain amount, restored by the editor's toggle.
        #[serde(default, skip_serializing_if = "sc_duck_off")]
        sc_last_amount: f32,
    },
    /// In-process hosted plugin (VST2/VST3/CLAP).
    Vst {
        path: String,
        /// "VST2", "VST3" or "CLAP".
        kind: String,
        /// Plugin id inside a multi-plugin file: CLAP descriptor id, or the
        /// VST3 class id (absent = the bundle's first plugin).
        #[serde(default)]
        plugin_id: Option<String>,
        /// Display name (UI only; the plugin file is authoritative).
        #[serde(default)]
        name: String,
        #[serde(default)]
        params: Vec<f32>,
        /// v22: plugin state chunk, base64 (VST3 + chunk-capable hosts).
        /// Older files simply lack the key and load with `None`.
        #[serde(default)]
        state: Option<String>,
        /// v62: selected VST2 factory program (None = none/untracked).
        /// Additive serde key — old files load unchanged.
        #[serde(default)]
        program: Option<i32>,
        /// v80 (TS-005): per-slot mute (additive, like `program`).
        #[serde(default)]
        bypass: bool,
        /// v189 (MIX-SC-1): per-consumer sidechain sources for this slot
        /// (see `ChainSave::Fx::sc_srcs`). Plugin slots STORE the pick;
        /// it feeds the plugin's SC input bus when the open entry exposes
        /// one (v261) and the mixer's SC scope lists such rows (v435;
        /// docs/SIDECHAIN.md).
        #[serde(default)]
        sc_srcs: Vec<u8>,
    },
}

fn sc_duck_off(amount: &f32) -> bool {
    *amount == 0.0
}

/// v189 (MIX-SC-1): slot source mask → persisted sorted index list.
/// The row form is a list (like `track_routes`), never a number — a
/// u128 mask would serialize as an unreadable giant and hide bad data.
pub fn sc_srcs_from_mask(m: u128) -> Vec<u8> {
    let mut m = m;
    let mut v = Vec::new();
    while m != 0 {
        v.push(m.trailing_zeros() as u8);
        m &= m - 1;
    }
    v
}

/// v189: mask from a persisted list. Entries outside the track domain
/// (>= 128) drop at load — the same normalization `track_routes` applies.
pub fn sc_srcs_to_mask(v: &[u8]) -> u128 {
    v.iter()
        .filter(|s| **s < 128)
        .fold(0u128, |m, &s| m | (1u128 << s))
}

/// v61 (S12): ONE named track template — the complete instrument setup
/// of a single track: synth binding (stem + params + state chunk), the
/// effects chain (same tagged row format the saves already carry, so a
/// template can mix scripts and hosted plugins), mixer vol/pan/gain in
/// MIDI units, and the track's default clip color. Written as
/// `<name>.json` under `data_dir()/track-templates/` (v56 sampler-preset
/// layout; sanitized single-component file names on both OSes).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TrackTemplateSave {
    /// Synth stem (plugin stems ride their encoded form, same as
    /// `Config::track_synth`); `None` = unbound track.
    pub synth: Option<String>,
    #[serde(default)]
    pub synth_params: Vec<f32>,
    /// Plugin state chunk, base64 (same vessel as `track_synth_states`).
    #[serde(default)]
    pub synth_state: Option<String>,
    /// FX chain in order.
    #[serde(default)]
    pub chain: Vec<ChainSave>,
    #[serde(default = "unity_vol_default")]
    pub vol: u8,
    #[serde(default = "center_pan_default")]
    pub pan: u8,
    #[serde(default = "unity_gain_default")]
    pub gain: u8,
    /// Clip-palette index (see `Config::trk_color`); `None` = unset.
    #[serde(default)]
    pub color: Option<u8>,
}

fn unity_vol_default() -> u8 {
    crate::ui::VOL_UNITY_MIDI
}
fn center_pan_default() -> u8 {
    64
}
fn unity_gain_default() -> u8 {
    crate::audio::GAIN_UNITY_MIDI
}

// ---------------------------------------------------------------------------
// base64 (standard alphabet, padded) — hand-rolled so plugin state can ride
// in JSON/config without pulling a dependency (offline AUR builds).
// ---------------------------------------------------------------------------

const B64_T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn b64_encode(v: &[u8]) -> String {
    let mut s = String::with_capacity(v.len().div_ceil(3) * 4);
    for c in v.chunks(3) {
        let b = [c[0], *c.get(1).unwrap_or(&0), *c.get(2).unwrap_or(&0)];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        s.push(B64_T[(n >> 18 & 63) as usize] as char);
        s.push(B64_T[(n >> 12 & 63) as usize] as char);
        s.push(if c.len() > 1 {
            B64_T[(n >> 6 & 63) as usize] as char
        } else {
            '='
        });
        s.push(if c.len() > 2 {
            B64_T[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    s
}

pub fn b64_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() / 4 * 3 + 3);
    let mut acc: u32 = 0;
    let mut bits = 0u32;
    for ch in s.bytes() {
        let v = match ch {
            b'A'..=b'Z' => ch - b'A',
            b'a'..=b'z' => ch - b'a' + 26,
            b'0'..=b'9' => ch - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b'\n' | b'\r' | b' ' => continue,
            _ => return None,
        } as u32;
        acc = acc << 6 | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

/// v29: sub-folder display order for one rack folder (see
/// [`Config::rack_dir_order`]).
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RackDirOrder {
    pub folder: String,
    pub dirs: Vec<String>,
}

/// v30 R6: geometry of the user-movable side windows (asset rack, MIDI
/// bindings, MIDI monitor). Each entry is `[x, y, w, h]` of the window's
/// outer rect; all-zero = never moved/resized (built-in default).
/// v30-batch-2 also carries the mixer (`mixer`) and the DOCK table:
/// `dock[i] = [docked (0/1), edge (0 left / 1 right / 2 bottom), order]`
/// for window i (0 rack, 1 bindings, 2 monitor, 3 mixer). Windows snap
/// into those edge slots and may be pulled back out to float freely.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SideWins {
    pub rack: [f32; 4],
    pub binds: [f32; 4],
    pub monitor: [f32; 4],
    pub mixer: [f32; 4],
    pub dock: [[i16; 3]; 4],
    /// v47 R1: ACTIVE-tab flag per primary window. Docked windows sharing
    /// (edge, order) form one TAB GROUP (a shared slot with a tab strip);
    /// exactly one member of a group keeps this flag set — the one whose
    /// body is painted. (Dynamic windows carry the same flag in `DynDock`.)
    #[serde(default)]
    pub prim_tab: [bool; 4],
    /// v299: which edge OWNS each screen corner — the strip that runs
    /// corner-to-corner where the left/right and top/bottom docks meet.
    /// Index 0=TL 1=TR 2=BL 3=BR; value = the owning edge (0 left /
    /// 1 right / 2 bottom / 3 top). Default = the side strips win every
    /// corner (the pre-v299 behavior — `default_corners`).
    #[serde(default = "default_corners")]
    pub corners: [i16; 4],
}

/// v35: dock/rect state for ONE dynamic window class instance — the
/// plugin-class windows that join the dock system. `kind` is the DynKind
/// key: "params" | "settings" | "drums" | "roll" | "auto" | "chain:<track>" |
/// "synth:<track>" | "synths:<track>". `dock` uses the same encoding as
/// SideWins: [docked (0/1), edge (0 left / 1 right / 2 bottom / 3 top),
/// order along the edge].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DynDock {
    pub kind: String,
    pub dock: [i16; 3],
    pub rect: [f32; 4],
    /// v47 R1: active-tab flag (see `SideWins::prim_tab`).
    #[serde(default)]
    pub tab_act: bool,
}

impl Default for DynDock {
    fn default() -> Self {
        DynDock {
            kind: String::new(),
            dock: [0, 1, 0],
            rect: [0.0; 4],
            tab_act: false,
        }
    }
}

/// v47 R2: a NAMED window-layout template (a "view template"): all
/// side-window geometry, dock slots and tab groups, every registered
/// dynamic window's geometry, and the list of dynamic-window KINDS that
/// were open at capture time. Applying restores geometry for everything
/// and visibility only for windows that can be re-opened generically
/// (drums, master, settings, chain/synth pickers); plugin-specific windows
/// (params, roll, automation, FX editor) need a live target and open only
/// through their own command — but land in their saved slot when they do.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WinLayout {
    pub name: String,
    pub side: SideWins,
    pub dyns: Vec<DynDock>,
    pub open: Vec<String>,
}

impl WinLayout {
    /// Kind keys that applying may open/close generically.
    pub fn reopenable(kind_head: &str) -> bool {
        matches!(kind_head, "drums" | "master" | "settings" | "chain" | "synth" | "synths")
    }
}

/// v3600: one `.slscript` file the user added as an action. slooper keeps the
/// path, never the contents: each run reads, checks and asks again.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScriptAction {
    pub name: String,
    pub path: String,
    /// A key as in [`Config::shortcuts`]; null = none.
    pub key: Option<String>,
}

/// v337 (card t_5c1e5f9c): per-dock-area geometry history — the
/// "remembers the last size it was THERE" cache. Every subwindow (the
/// four primaries and every dynamic window) keeps a bounded LRU of
/// geometry records, one per DOCK CONTEXT, so moving a window around any
/// number of times and bringing it back to a place it used to occupy —
/// even days later — restores the size it last had there.
///
/// The bounds are COUNT-based only: NO time expiry (the report asked for
/// entries days old to survive), eviction is LRU. The hard global cap
/// keeps a long-running config from growing unbounded.
pub const DOCK_HIST_PER_WINDOW: usize = 32;
pub const DOCK_HIST_PER_EDGE: usize = 6;
pub const DOCK_HIST_GLOBAL_CAP: usize = 512;
pub const DOCK_HIST_MAX_PX: f32 = 16384.0;
/// The FLOAT context's edge code (the four dock edges are 0..3) — a
/// window's float rect is remembered as its own context, beside the
/// per-edge dock records.
pub const DOCK_HIST_EDGE_FLOAT: u8 = 4;
/// Along-slot rank buckets: orders above this share the top bucket (a
/// window deep in a long stack still finds its own place back).
pub const DOCK_HIST_RANK_MAX: u8 = 7;

/// v337: one remembered geometry for one dock context. `along`/`across`
/// follow the window's edge orientation — edge 0/1 (left/right): along =
/// height, across = width; edge 2/3 (bottom/top): along = width, across
/// = height; the FLOAT context: along = float width, across = float
/// height. `at` is the unix-ms stamp of the last commit — LRU order
/// ONLY, never an expiry gate.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct DockGeomRec {
    pub along: f32,
    pub across: f32,
    pub at: u64,
}

impl DockGeomRec {
    /// The ONLY write path into a record: hostile values (non-finite,
    /// sub-8 px, past DOCK_HIST_MAX_PX) sanitize to the store's own
    /// never-recorded convention (0.0 = "no preference") / the clamp.
    pub fn new(along: f32, across: f32, at: u64) -> Self {
        let clean = |v: f32| {
            if !v.is_finite() || v < 8.0 {
                0.0
            } else {
                v.min(DOCK_HIST_MAX_PX)
            }
        };
        DockGeomRec {
            along: clean(along),
            across: clean(across),
            at,
        }
    }
}

/// v337: the dock context a record belongs to — the exact edge, the
/// along-slot rank BUCKET (0..=DOCK_HIST_RANK_MAX) and whether the window
/// sat in a multi-member tab group. The same triple is "the same place"
/// for the user; a context never seen has no record and the landing
/// keeps the pre-v337 behavior.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub struct DockCtx {
    pub edge: u8,
    pub rank: u8,
    pub tabbed: bool,
}

/// v337: one entry — a context plus the geometry last used there.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct DockGeomEnt {
    pub ctx: DockCtx,
    pub rec: DockGeomRec,
}

/// v337: window identity key → recency-ordered contexts (most recent
/// first). The keys are the persisted dock tables' own identity keys
/// (`PrimKind` for the four primaries, the `DynKind` key for dynamic
/// windows), so a record can never outlive its window's address.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DockHist(pub std::collections::BTreeMap<String, Vec<DockGeomEnt>>);

impl DockHist {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Enforce every bound after a mutation — per-window count,
    /// per-(window, edge) count, global count. Recency = list position
    /// (most recent first); the global pass drops the oldest `at` stamps
    /// first. Count-based ONLY — never a time gate.
    pub fn trim(&mut self) {
        for list in self.0.values_mut() {
            list.truncate(DOCK_HIST_PER_WINDOW);
            let mut per_edge = [0usize; 4];
            list.retain(|e| {
                if e.ctx.edge >= DOCK_HIST_EDGE_FLOAT {
                    // the float context is one entry by construction
                    return true;
                }
                let s = e.ctx.edge as usize;
                per_edge[s] += 1;
                per_edge[s] <= DOCK_HIST_PER_EDGE
            });
        }
        let total: usize = self.0.values().map(|v| v.len()).sum();
        if total > DOCK_HIST_GLOBAL_CAP {
            let mut all: Vec<(u64, String, usize)> = Vec::new();
            for (k, v) in self.0.iter() {
                for (p, e) in v.iter().enumerate() {
                    all.push((e.rec.at, k.clone(), p));
                }
            }
            all.sort();
            // Oldest stamps first. Group the doomed positions per list
            // and remove each list newest-index-first, so an earlier
            // removal never shifts a not-yet-removed entry's index.
            let mut doomed: std::collections::BTreeMap<String, Vec<usize>> =
                std::collections::BTreeMap::new();
            for entry in all.iter().take(total - DOCK_HIST_GLOBAL_CAP) {
                doomed.entry(entry.1.clone()).or_default().push(entry.2);
            }
            for (k, mut ps) in doomed {
                ps.sort_unstable();
                if let Some(v) = self.0.get_mut(&k) {
                    for p in ps.iter().rev() {
                        if *p < v.len() {
                            v.remove(*p);
                        }
                    }
                }
            }
        }
    }

    /// Sanitize values + enforce bounds — the hostile-input gate (a
    /// hand-edited config can neither panic nor poison the store).
    pub fn sanitize(&mut self) {
        for list in self.0.values_mut() {
            for e in list.iter_mut() {
                e.rec = DockGeomRec::new(e.rec.along, e.rec.across, e.rec.at);
            }
        }
        self.trim();
    }
}

/// v3950: where a window last sat outside the main window. `pos` counts from
/// the corner of `display` and `area` is that display's size, both in its own
/// points (pixels / scale). `size` is in GUI points. An empty `display`: the
/// desktop never told us (Wayland, see `window_session`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExternalWin {
    pub open: bool,
    pub display: String,
    pub pos: [f32; 2],
    pub area: [f32; 2],
    pub size: [f32; 2],
    /// Wayland: the display it was on. The desktop knows the spot.
    pub wayland_display: String,
}

/// Keyed like [`DockHist`].
pub type ExternalWins = std::collections::BTreeMap<String, ExternalWin>;

/// v3950: a hand-edited entry is dropped, never the whole config.
fn de_external_wins<'de, D>(de: D) -> Result<ExternalWins, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let serde_json::Value::Object(map) = serde_json::Value::deserialize(de)? else {
        return Ok(ExternalWins::new());
    };
    let max = DOCK_HIST_MAX_PX;
    let sane = |(key, v)| {
        let mut w: ExternalWin = serde_json::from_value(v).ok()?;
        w.size = w.size.map(|v| v.clamp(80.0, max));
        w.pos.iter().chain(&w.area).all(|v| v.abs() <= max).then_some((key, w))
    };
    Ok(map.into_iter().filter_map(sane).take(DOCK_HIST_GLOBAL_CAP).collect())
}

/// v337: the LENIENT loader for `dock_hist`. Config::load quarantines
/// the WHOLE config on a serde error, so a hand-edited history must
/// never be able to fail parsing: decode into a Value tree, keep every
/// structurally sane entry, sanitize the rest. Garbage becomes "no
/// record" — never a lost config, never a panic.
fn de_dock_hist<'de, D>(de: D) -> Result<DockHist, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let v = serde_json::Value::deserialize(de)?;
    let mut out = DockHist::default();
    if let serde_json::Value::Object(map) = v {
        for (k, val) in map {
            let serde_json::Value::Array(entries) = val else {
                continue;
            };
            let mut list = Vec::new();
            for e in entries {
                if let Some(ent) = dock_ent_from_value(&e) {
                    list.push(ent);
                }
            }
            if !list.is_empty() {
                out.0.insert(k, list);
            }
        }
    }
    out.sanitize();
    Ok(out)
}

fn dock_ent_from_value(v: &serde_json::Value) -> Option<DockGeomEnt> {
    let serde_json::Value::Object(o) = v else {
        return None;
    };
    let serde_json::Value::Object(ctx) = o.get("ctx")? else {
        return None;
    };
    let serde_json::Value::Object(rec) = o.get("rec")? else {
        return None;
    };
    let num = |x: Option<&serde_json::Value>| x.and_then(|v| v.as_f64());
    let ctx = DockCtx {
        edge: num(ctx.get("edge"))
            .filter(|n| (0.0..=f64::from(DOCK_HIST_EDGE_FLOAT)).contains(n))
            .unwrap_or(0.0) as u8,
        rank: num(ctx.get("rank")).unwrap_or(0.0).clamp(0.0, 255.0) as u8,
        tabbed: ctx.get("tabbed").and_then(|v| v.as_bool()).unwrap_or(false),
    };
    let at = num(rec.get("at")).filter(|n| *n >= 0.0).unwrap_or(0.0) as u64;
    let f = |x: Option<&serde_json::Value>| -> f32 {
        match num(x) {
            Some(n) if n.is_finite() && n >= 8.0 => n as f32,
            _ => 0.0,
        }
    };
    Some(DockGeomEnt {
        ctx,
        rec: DockGeomRec {
            along: f(rec.get("along")),
            across: f(rec.get("across")),
            at,
        },
    })
}

impl Default for SideWins {
    fn default() -> Self {
        SideWins {
            rack: [0.0; 4],
            binds: [0.0; 4],
            monitor: [0.0; 4],
            mixer: [0.0; 4],
            // Classic layout: rack left, mixer flush right, bindings just
            // left of the mixer, monitor along the bottom — ALL DOCKED.
            dock: default_dock(),
            prim_tab: [false; 4],
            corners: default_corners(),
        }
    }
}

/// Classic docked layout (v30-batch-2 default): 0 = docked flag,
/// edge 0 left / 1 right / 2 bottom; order 0 = closest to the screen
/// edge within its side. [rack L, bindings right-inner, monitor bottom,
/// mixer right-outer].
pub fn default_dock() -> [[i16; 3]; 4] {
    // Classic layout, spread so the docks can't eat the canvas: rack LEFT,
    // mixer flush RIGHT (its strips align with the track rows), bindings
    // and monitor share the BOTTOM edge side by side. Same-edge panels
    // stack ALONG the edge (ranks order them); the canvas keeps 348..1152.
    [[1, 0, 0], [1, 2, 1], [1, 2, 0], [1, 1, 0]]
}

/// v299: the stock corner-priority table — the SIDE strips win every
/// corner (the pre-v299 fixed reservation order 0,1,2,3, so an untouched
/// config lays out byte-identically). A FN, not a const: design_audit's
/// v176 geometry tripwire rosters `const` decls, and this is dock TABLE
/// data like `default_dock` above — same idiom.
pub fn default_corners() -> [i16; 4] {
    // 0=TL 1=TR 2=BL 3=BR; value = owning edge (0 left / 1 right / 2
    // bottom / 3 top). [TL=left, TR=right, BL=left, BR=right] = sides win.
    [0, 1, 0, 1]
}

/// v335 (card t_a4c0609e): the mixer subwindow's TWO renderings — the
/// docked STRIP layout (one strip per track, `mixer_body`) and the
/// COLUMN layout (one tall channel column per track — the mix-page
/// painter reused INSIDE the window, no twin). F9 / the toolbar toggle /
/// the rebindable action flip between them; the dock edge picks the
/// default (see `MixerViewMemory`).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum MixerView {
    /// One horizontal strip per track (the historic docked layout).
    #[default]
    Strip,
    /// One vertical channel column per track (the mix-page layout).
    Columns,
}

/// v335 (card t_a4c0609e): the remembered view PER DOCK-EDGE CLASS — a
/// manual flip within an edge is remembered per class, so moving back
/// restores it. `side` (left/right docks) defaults to STRIPS,
/// `top_bottom` to COLUMNS (the "other layout" the 2026-12-10 report
/// asked for), and `float` tracks the LAST-USED view: the mixer's paint
/// pass writes it every frame the window displays, so floating shows
/// exactly what the mixer showed last (a flip while floating updates
/// the same field through the flip seam).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct MixerViewMemory {
    pub side: MixerView,
    pub top_bottom: MixerView,
    pub float: MixerView,
}

impl Default for MixerViewMemory {
    fn default() -> Self {
        Self {
            side: MixerView::Strip,
            top_bottom: MixerView::Columns,
            float: MixerView::Strip,
        }
    }
}

/// Everything Settings persists.
#[derive(Debug, Serialize, Deserialize)]
#[serde(default)] // partial / hand-edited files keep the rest at defaults
pub struct Config {
    /// Keyboard shortcuts as key names (e.g. `"R"`, `"Space"`, `"Ctrl+Shift+J"`),
    /// one per entry of `MidiAction::ALL` (same order); null = the default,
    /// `"!"` = unbound. Tables from older
    /// layouts are remapped on load (`midi::migrate_shortcuts`).
    #[serde(default)]
    pub shortcuts: Vec<Option<String>>,
    /// MIDI bindings (only bound actions are stored).
    #[serde(default)]
    pub midi: Vec<MidiBinding>,
    /// Axis calibrations for continuous bindings (knob min/max sweep).
    /// Slots without an entry use the controller's full 0..=127 travel.
    #[serde(default)]
    pub midi_axis: Vec<MidiAxisCal>,
    /// Last applied audio port selections — restored on the next launch so the
    /// user doesn't have to re-check the same ports every time.
    #[serde(default)]
    pub ports_in: Vec<String>,
    #[serde(default)]
    pub ports_out: Vec<String>,
    /// Stereo routing for `ports_out` (same order): bit 0 = left bus,
    /// bit 1 = right bus (3 = mono downmix). Missing/short vectors fall
    /// back to 3 — pre-stereo configs keep their exact mono behaviour.
    #[serde(default)]
    pub ports_out_lr: Vec<u8>,
    /// GUI zoom factor (egui `zoom_factor`): 1.0 = default UI size, >1 larger.
    #[serde(default = "default_gui_scale")]
    pub gui_scale: f32,
    /// Latency compensation in milliseconds: each fresh recording discards
    /// this much input at its start, so the button click that started the
    /// take lands exactly at the take's first sample. Monitoring and the
    /// output mix are never delayed.
    #[serde(default)]
    pub latency_ms: f32,
    /// Per-track playback volume, MIDI-knob style (0..=127; 0 = -inf, 127 =
    /// 0 dB). Missing entries fall back to 127.
    #[serde(default)]
    pub trk_vol: Vec<u8>,
    /// v58: per-track default clip color (palette index; null/absent =
    /// built-in kind colors). Session state, like the volume tables.
    #[serde(default)]
    pub trk_color: Vec<Option<u8>>,
    /// Per-track grid block height in points, written when the user drags a
    /// separation bar (0 = automatic: lanes × lane height). Missing entries
    /// fall back to automatic.
    #[serde(default)]
    pub trk_h: Vec<f32>,
    /// Per-track gain trim, MIDI-knob style (0..=127; 0 = -inf, 80 = 0 dB,
    /// 127 = +10 dB). Missing entries fall back to 80 (unity).
    #[serde(default)]
    pub trk_gain: Vec<u8>,
    /// Per-track stereo pan, MIDI-knob style (0..=127; 0 = hard left,
    /// 64 = centre, 127 = hard right). Missing entries fall back to 64.
    #[serde(default)]
    pub trk_pan: Vec<u8>,
    /// Metronome tempo in BPM — also the tempo of the project grid.
    #[serde(default = "default_metro_bpm")]
    pub metro_bpm: u32,
    /// Metronome click subdivision as clicks per beat (1 = quarter, 2 = eighth).
    #[serde(default = "default_metro_sub")]
    pub metro_sub: u32,
    /// Metronome beats per measure (time-signature numerator); the first
    /// quarter note of every measure gets the downbeat tone and defines the
    /// measure the timeline grid (and the ruler) is drawn on.
    #[serde(default = "default_metro_num")]
    pub metro_num: u32,
    /// Quantize grid: evenly-spaced steps per beat (index into the UI's
    /// SUBDIVISIONS table; see `quantize::unit_samples_denom`).
    #[serde(default = "default_grid_sub")]
    pub q_sub: u32,
    /// Drag/drop snap grid: evenly-spaced steps per beat.
    #[serde(default = "default_grid_sub")]
    pub snap_sub: u32,
    /// Snap freshly recorded takes' placement to the quantize grid.
    #[serde(default = "default_true")]
    pub auto_quantize: bool,
    /// Keep the playhead in view while the transport runs.
    #[serde(default)]
    pub follow_playhead: bool,
    /// Timeline loop toggle: wrap the playhead at the end of the loop
    /// region (see `loop_mode` below).
    #[serde(default = "default_true")]
    pub loop_tl: bool,
    /// Loop region mode: 0 = area (dragged handles on the ruler),
    /// 1 = current longest (0 → last clip end), 2 = whole song.
    #[serde(default = "default_loop_mode")]
    pub loop_mode: usize,
    /// Area loop bounds in samples (mode 0; end 0 = "not set yet" → 2 bars
    /// once the sample rate is known).
    #[serde(default)]
    pub loop_area_start: u64,
    #[serde(default)]
    pub loop_area_end: u64,
    /// Master output volume, MIDI range (0 = -inf, 115 = 0 dB, 127 = +6 dB
    /// — the same `vol_amp` mapping every track volume uses).
    #[serde(default = "default_master_vol")]
    pub master_vol: u8,
    /// Live input monitoring master switch (Settings checkbox). Default on.
    #[serde(default = "default_true")]
    pub monitor_on: bool,
    /// v32: live MIDI input feeds the synthesizers (Settings checkbox;
    /// default on). Off means MIDI drives only bindings/recording/monitor.
    #[serde(default = "default_true")]
    pub midi_live: bool,
    /// Audition rack entries on click (asset preview). Default on.
    #[serde(default = "default_true")]
    pub preview_on: bool,
    /// Preview length in seconds: entries shorter than this play in full,
    /// longer ones are auditioned from the start for exactly this long.
    #[serde(default = "default_preview_secs")]
    pub preview_secs: f32,
    /// v96 (sc-2): the TRACKS whose instruments + mixer chains audition
    /// MIDI (piano-roll "preview through track" generalized to a set —
    /// previewing a selection of source+target finally HEARS the
    /// sidechain). Empty = see `preview_piano`.
    #[serde(default)]
    pub preview_tracks: Vec<u32>,
    /// v96: LEGACY scalar route (`None` = default synth). Old config
    /// files still carry it; it loads as a one-element set (see
    /// `preview_set_from_cfg`). Never written anymore.
    #[serde(default, skip_serializing)]
    pub preview_track: Option<u32>,
    /// v1660: with an empty `preview_tracks`, true = "default (piano)" was
    /// picked; false = nothing was picked, so previews follow the selection.
    #[serde(default)]
    pub preview_piano: bool,
    /// v3570: stem of the script synth that previews play through when no
    /// track is picked; empty = the bundled piano.
    #[serde(default)]
    pub preview_synth: String,
    /// Grid snap on/off (main header checkbox). True = placement snaps to
    /// the subdivision grid; false = one sample (the minimum resolution).
    #[serde(default = "default_true")]
    pub snap_on: bool,
    /// v34 R1: the automation manager's OWN snap selector. The manager
    /// used to be beat-snapped in bars mode and free otherwise, with no
    /// way to say "snap my nodes to 1/8".
    #[serde(default)]
    pub auto_snap_on: bool,
    /// The automation manager's subdivision (same u32 grid values as
    /// `snap_sub`; independent of the main grid's choice).
    #[serde(default = "default_grid_sub")]
    pub auto_snap_sub: u32,
    /// v391 (custom snap fractions 2/4, card t_d0a73f9f): the SHARED user
    /// preset list — whole-note denominators N of the user-entered `1/N`
    /// snap/quantize fractions (entry law: `quantize::parse_denominator`,
    /// `1..=quantize::MAX_DENOMINATOR`). ONE list for every snap selector
    /// (main header, quantize grid, piano roll, automation dock — the user
    /// ask: presets are saved and SHARED). Stored law (see
    /// [`normalize_snap_presets`]): out-of-range values dropped, deduped,
    /// ascending, capped at [`SNAP_CUSTOM_CAP`]. Additive: configs written
    /// before v391 load with the empty default.
    #[serde(default)]
    pub snap_custom_presets: Vec<u32>,
    /// v391: the main-header snap selector's CUSTOM pick — a denominator
    /// from [`Self::snap_custom_presets`]; `None` = the built-in `snap_sub`
    /// row. Resolution is total ([`valid_snap_custom`]): a pick that is no
    /// longer a preset member (deleted, hand-edited, out of range) falls
    /// back to the built-in — it never dangles.
    #[serde(default)]
    pub snap_custom: Option<u32>,
    /// v391: the quantize-button grid's custom pick (same law as
    /// `snap_custom`, for `q_sub`).
    #[serde(default)]
    pub q_custom: Option<u32>,
    /// v391: the automation dock's custom pick (same law, for
    /// `auto_snap_sub`). Wired: `App::auto_snap_custom` is seeded from it
    /// at boot, written back by `config_snapshot`, and edited by the
    /// automation window's selector.
    #[serde(default)]
    pub auto_snap_custom: Option<u32>,
    /// v52 R6: one wheel tick over a note trims its velocity by this
    /// many points (was hard-wired 5; user asked to choose it).
    #[serde(default = "default_roll_vel_step")]
    pub roll_vel_step: u8,
    /// Length of the last note drawn or edge-resized in the piano roll, in
    /// `midipat::PPQ` ticks (480 = a quarter note); a click places the next
    /// note this long. `None` = nothing drawn yet: one snap step, or a
    /// quarter note with snap off.
    #[serde(default)]
    pub roll_note_ticks: Option<u32>,
    // v273 (t_001da578): the v266 vel-view RANGE fields (vel_view_lo/hi)
    // are RETIRED — the velocity view is ALWAYS 0-127 and the only
    // velocity-view configuration is the lane height below (v271). Old
    // configs carrying the retired keys load clean (serde ignores
    // unknown fields); the migration is pinned by
    // v273_config_legacy_vel_view_keys_ignored below.
    /// v271 (t_e1e33b3c): velocity-lane VIEW-WINDOW height in px — the
    /// lane's portion of the roll is user geometry now: drag its seam to
    /// resize (the arrangement track-separator idiom), and the exact
    /// value survives reload like every other user geometry. Raw storage
    /// (v266 idiom): consumers clamp to the lane's sane bounds at use
    /// (`ui::VEL_LANE_MIN_H..=VEL_LANE_MAX_H`); the default is the
    /// pre-v271 lane height (`ui::VEL_LANE_H` home), so the v127 law is
    /// byte-identical until the user resizes.
    #[serde(default = "default_vel_lane_h")]
    pub vel_lane_h: f32,
    /// v1114 (card t_0bd59dcb): arranger toolbar icon visibility, keyed by the
    /// stable action IDs of `ui::main_toolbar::ACTIONS` (never labels or
    /// order). Sparse: only a user choice that differs from the action's
    /// default is stored, so a missing key (older config) = the initial
    /// defaults, and an all-hidden toolbar is every ID stored `false`.
    /// Unknown IDs are dropped on load. Separate from the sample-header
    /// tool preferences.
    #[serde(default)]
    pub main_toolbar_visibility: std::collections::BTreeMap<String, bool>,
    /// Piano-roll toolbar icon visibility, keyed by the stable IDs of
    /// `ui::main_toolbar::ROLL_ACTIONS`. Sparse like the arranger map above,
    /// and stored apart from it.
    #[serde(default)]
    pub roll_toolbar_visibility: std::collections::BTreeMap<String, bool>,
    /// v268 (t_91a42416): pitch-curve DRAW mode — 0 = continuous (the
    /// smart-fit multi-point curve, the pre-v268 behaviour), 1 = simple
    /// (every stroke commits as ONE curve point: a single segment start
    /// -> one bend endpoint). A draw-tool preference like vel_view: it
    /// lives here, not in the Pattern, and switching modes NEVER touches
    /// stored curves.
    #[serde(default)]
    pub nb_draw_mode: u8,
    /// v382 (card t_5acd5b6c): piano-roll VELOCITY-LANE edit mode — 0 =
    /// bars (the per-bar drag, the pre-v382 behaviour), 1 = curve (one
    /// freehand stroke sets every bar under it). A tool preference like
    /// `nb_draw_mode`: it lives here, never in the Pattern; old configs
    /// load bars.
    #[serde(default)]
    pub vel_edit_mode: u8,
    /// v1117 (card t_fc0c5e07): the clip row's visible controls, as the
    /// stable IDs of `ui::sample_header_tools` (never labels or order). A UI
    /// preference shared across projects - never stored in a project or
    /// asset. Sparse: an ID turns on a control that starts hidden, and
    /// `hide:<ID>` hides one that starts visible. A missing key (older
    /// config) and `[]` both mean the defaults; unknown IDs are dropped on
    /// load.
    #[serde(default)]
    pub sample_header_tools: Vec<String>,
    /// v408 (card t_63650ba8): automation-manager freehand DRAW mode —
    /// 0 = continuous (the smart-fit multi-point curve, the v406 behaviour),
    /// 1 = simple (every Z+drag stroke commits as ONE curve point: a
    /// single segment start -> end with the best-fit curvature). The same
    /// meaning as `nb_draw_mode`, its own switch; a tool preference that
    /// lives here, never in the saved curve asset.
    #[serde(default)]
    pub auto_draw_mode: u8,
    /// v1012 (card t_a5e89928): the MISSING-key default is `true` — the
    /// container-level `#[serde(default)]` promises "absent fields keep
    /// the struct defaults", and a bare field default (`bool::default()
    /// == false`) silently overrode that, marking every sparse/hand-edited
    /// file pre-0.3: `load` rescaled every fader (-0.86 dB on the stock
    /// 115) and rewrote the file at first boot. Only an EXPLICIT `false`
    /// (the genuine pre-0.3 marker) triggers the one-time legacy
    /// migration in `load`.
    #[serde(default = "default_true")]
    pub vol_scale_v2: bool,
    /// Where `.slooper` project files live (empty = `~/slooper-projects`).
    #[serde(default)]
    pub project_dir: String,
    /// v34 R8: last folder each picker opened, keyed by picker
    /// ("rack", "rack-browse", "export", "effects", "vst", "projects").
    /// Every folder/file dialog should open WHERE THE USER LAST WAS, and
    /// the map also travels with the project (see Project::dirs).
    #[serde(default)]
    pub dir_memo: std::collections::HashMap<String, String>,
    /// Asset rack folders, in order. The first entry is the *primary* folder:
    /// recordings are written there.
    #[serde(default)]
    pub rack_folders: Vec<String>,
    /// v29: collapsed rack sub-folder groups, `"<folder path>\u{1}<dir>"`
    /// (the view state that used to be session-only).
    #[serde(default)]
    pub rack_collapsed: std::collections::BTreeSet<String>,
    /// v29: per-folder sub-folder display order: `[(folder path, [dirs...])]`.
    /// Dirs not listed sort alphabetically after the listed ones. The FIRST
    /// listed (or first alphabetical, if none are) sub-folder of the primary
    /// folder is where recordings are dropped.
    #[serde(default)]
    pub rack_dir_order: Vec<RackDirOrder>,
    /// v50 R5: explicit recordings target directory (absolute path, any
    /// rack root or sub-folder). "" = the legacy implicit rule (primary
    /// folder's top sub-folder). Set from a folder's right-click menu.
    #[serde(default)]
    pub record_target: String,
    /// v29: group the rack by sub-folder (true) instead of by asset type
    /// (false, the historical default).
    #[serde(default)]
    pub rack_group_by_dir: bool,
    /// v29: per-track recording sources `[audio, midi, auto]` — which of
    /// the three the track's single REC button arms. Defaults to audio.
    #[serde(default)]
    pub rec_src: Vec<[bool; 3]>,
    /// v42 "p": per-track PREVIEW arming (kept beside `rec_src` but a
    /// separate field so older configs deserialize untouched).
    #[serde(default)]
    pub rec_prev: Vec<bool>,
    /// v411: the ONE global loop-record toggle (top bar) — while on, every
    /// record-armed audio track records in loop mode at REC start.
    #[serde(default)]
    pub rec_loop_all: bool,
    /// v29 R7: session copy of the project's MIDI-value bindings (the
    /// project file is authoritative on load; this keeps a bare session).
    #[serde(default)]
    pub value_binds: Vec<ValueBind>,
    /// v29 R5: drum machine state (session copy; project file wins).
    #[serde(default)]
    pub drum: Option<DrumSave>,
    /// v30 R1: per-track drum kits (index = track, index = pad row).
    /// An EMPTY entry = the stock 8-pad kit (never written to disk).
    #[serde(default)]
    pub drum_kits: Vec<Vec<DrumPadSave>>,
    /// v51: per-track sampler key maps (index = track). `None` = no map
    /// (the sampler's single-asset params rule); `Some` = the multi-sample
    /// map, even with zero slots (= silence).
    #[serde(default)]
    pub sampler_maps: Vec<Option<SamplerMapSave>>,
    /// v29 R5: was the drum-machine window open?
    #[serde(default)]
    pub show_drums: bool,
    /// v39: was the MASTER OUT meter panel open? Defaults OPEN (the new
    /// master section is the front door for loudness metering).
    #[serde(default = "default_true")]
    pub show_master: bool,
    /// Effects folder ("" = default: `effects/` next to the installed
    /// package). The folder is created and seeded on first use.
    #[serde(default)]
    pub fx_dir: String,
    /// Per-track effect chains (legacy format, pre-VST-in-chain). Read
    /// only when `track_chain` is absent (`Config::chain`); the session
    /// save always writes an empty `track_fx` (the chain goes to
    /// `track_chain`).
    #[serde(default)]
    pub track_fx: Vec<Vec<TrackFxSave>>,
    /// Per-track mixer chains: index = track, entries = chain slots in
    /// audio order. Scripted effects and VST plugins are one unified list —
    /// a plugin can sit anywhere in the chain (the mixer-chain model).
    #[serde(default)]
    pub track_chain: Vec<Vec<ChainSave>>,
    /// v272 (card t_caf1b643): the MASTER channel's session chain
    /// (docs/MIXER-ROUTING.md § 13) — the bus every track routed to
    /// MASTER feeds post-FX. Script rows only (v272 law); absent =
    /// empty = the bit-exact legacy migration (§ 13.4).
    #[serde(default)]
    pub master_chain: Vec<ChainSave>,
    /// v32 R5: sidechain send mask — bit k of `sc_send[t]` means "track k's
    /// audio keys track t's effect chain" (mixer SC picker). The live copy
    /// rides the engine atomics (`Engine::set_sc_send`).
    #[serde(default)]
    pub sc_send: Vec<u128>,
    /// v97 (sc-4): per-route sidechain receive levels (mixer "Sidechain in"
    /// sliders). Sparse — only non-unity pairs; engine copy rides the
    /// `sc_recv` atomics (`Engine::set_sc_recv_gain`).
    #[serde(default)]
    pub sc_recv_gain: Vec<ScRecvGain>,
    /// Extra VST search folders (user-set; the standard system folders are
    /// always scanned on top of these).
    #[serde(default)]
    pub vst_dirs: Vec<String>,
    /// v23: editor crash-guard cache — plugin path → (file mtime seconds,
    /// editor safe to open). Written by the editor probe (see
    /// `vsthost::probe_editor`); an entry whose mtime no longer matches the
    /// plugin file is stale and re-probes, so a plugin update re-arms its
    /// window automatically. Absent = never probed.
    #[serde(default)]
    pub editor_probe: std::collections::BTreeMap<String, (u64, bool)>,
    /// Per-track VST insert (legacy single-insert format; folded into
    /// `track_chain` on load, never written again).
    #[serde(default)]
    pub track_vst: Vec<Option<VstSave>>,
    /// Per-track synth bindings: script stem ("" / None = default piano)
    /// plus saved slider values, index = track. Tracks beyond the
    /// configured count keep their bindings untouched.
    #[serde(default)]
    pub track_synth: Vec<Option<String>>,
    #[serde(default)]
    pub track_synth_params: Vec<Vec<f32>>,
    /// Per-track synth state chunk (base64; index = track). v22: plugin
    /// patches are REAL state now — the v20 "session-only" rule threw away
    /// every change a user made inside a plugin GUI.
    #[serde(default)]
    pub track_synth_states: Vec<Option<String>>,
    /// v62: per-track selected VST2 factory program (-1 = none). Index =
    /// track; re-applied when the synth (re)opens.
    #[serde(default)]
    pub track_synth_programs: Vec<i32>,
    /// v1990: per-track file of the sample a script synth without a key map
    /// plays (granular). Its "asset" value is an index into this session's
    /// asset table, which starts empty at the next launch.
    #[serde(default)]
    pub track_synth_samples: Vec<Option<String>>,
    /// v103 (card t_62c5a14e): per-track PITCH-BEND RANGE in semitones
    /// (index = track; absent/default = `vsthost::DEFAULT_BEND_RANGE` =
    /// ±2 st, 0 = bend off). Hosted plugins get it as RPN0; the raw roll
    /// bends are rescaled to it on delivery.
    #[serde(default)]
    pub track_bend_ranges: Vec<u8>,
    /// v164 (card t_0c73850c): equal divisions of the octave (EDO) for
    /// the whole program — every MIDI key advances ONE EDO step, so N=24
    /// means two physical octaves of keys span one sounded octave.
    /// Clamp [1,128] (1 = octave drone, 128 ≈ 9.4 ¢); 12 = standard
    /// tuning, bit-identical to the pre-EDO engine at any root. Runtime
    /// truth is the `tune` atomic; this is persistence (Settings ▸ Tuning).
    #[serde(default = "default_edo_n")]
    pub edo_n: u32,
    /// v164: the EDO ladder's ROOT note — full MIDI note number 0..=127,
    /// default C4 = 60 ("root C"). The root key sounds its exact 12-EDO
    /// pitch and the ladder fans out from it; inert at N = 12.
    #[serde(default = "default_edo_root")]
    pub edo_root: u8,
    /// v1055 (card t_fbce4948): the A4 REFERENCE in Hz — the frequency
    /// the tuning model calls A4 (default 440.0, the shipped standard;
    /// 432/415/442 or any custom value). Every runtime note→frequency
    /// conversion derives from it (`crate::tune` is the single home: the
    /// script synths take it through the `a4_hz` host callback, hosted
    /// plugins through the staged residual). CONTINUOUS f64, sanitized
    /// to [tune::A4_MIN_HZ, tune::A4_MAX_HZ]. Runtime truth is the
    /// `tune` atomic; this is persistence (Settings ▸ Tuning).
    #[serde(default = "default_a4_ref")]
    pub a4_ref: f64,
    /// v172 (card t_7ca820d3, edo-3): EDO -> notation font pack bindings
    /// (pack = folder or loose font under `<data_dir>/edo-fonts`; see
    /// `crate::tune`'s pack section). v336 (card t_76bb6854): an ABSENT 24
    /// falls back to the bundled `24edo-standard` pack (boot-seeded); ""
    /// (`crate::tune::PACK_UNBOUND`) is the explicit unbind marker. Every
    /// other absent key — and ALL of 12-EDO — renders the default v166
    /// labels (Settings ▸ Tuning).
    #[serde(default)]
    pub edo_packs: std::collections::BTreeMap<u32, String>,
    /// Number of tracks the program exposes (clamped 1..=`MAX_LOOPS`, 128).
    /// Per-track levels and bindings are kept for ALL slots regardless, so raising
    /// the count again restores everything that was configured while a
    /// lower count hid the track.
    #[serde(default = "default_n_tracks")]
    pub n_tracks: usize,
    /// v25: panel visibility (Settings ▸ GUI). Each dock can be hidden for
    /// a cleaner window; all three default to visible.
    #[serde(default = "default_true")]
    pub show_rack: bool,
    #[serde(default = "default_true")]
    pub show_mixer: bool,
    /// v52 R5: true (default) = today's behavior — while docked left/right
    /// the mixer mirrors the main GUI's track heights and shares its scroll.
    /// False: mixer strips keep a UNIFORM height, start at the panel top and
    /// own their scroll even when docked — the mixer becomes its own view.
    #[serde(default = "default_true")]
    pub mixer_follow_tracks: bool,
    /// v1490: the loading intro has played to the end once. While false the
    /// next GUI launch plays all of it and ignores skip input.
    #[serde(default)]
    pub intro_seen: bool,
    /// v1490 (Settings ▸ GUI): true (default) = every later launch plays the
    /// intro, click/key skips it; false = plain background while loading.
    #[serde(default = "default_true")]
    pub intro_on_launch: bool,
    /// v163 (card t_5cf0f288): master spectrum trace mode. False
    /// (default) = the point/bars rendering per display cell; true =
    /// ONE continuous smooth curve (Catmull-Rom through the same cells).
    /// The MASTER OUT panel carries an inline toggle; both entry points
    /// ride App::set_spectrum_line (one seam: state + save + echo).
    #[serde(default)]
    pub spectrum_line: bool,
    /// v276 (card t_b79d33a3): master spectrum PEAK-HOLD ("keep peaks")
    /// mode. True = the spectrum paints a persistent max-hold trace of
    /// the display projection (no decay) until the user toggles it off
    /// (which clears the table). The MASTER OUT panel carries the toggle
    /// in the spectrum's config row; the single entry point
    /// is App::set_spec_peak_hold (one seam: state + save + echo).
    #[serde(default)]
    pub spec_peak_hold: bool,
    /// v184 (card t_ef31d00d / MIX-SCR-1): the mixer scroll mode. true
    /// (default) = LINKED — the scroller moves every strip/column
    /// together (the mixer's historic behavior). false = PER-STRIP — the
    /// scroller moves only the strip/column under the cursor. Governs
    /// the mix-page columns (horizontal always; a vertical axis appears
    /// only when columns overflow a short page) and the docked mixer's
    /// horizontal strip axis (a narrow dock clips a strip's tail — the
    /// scroller reveals it, per strip or as one). The docked mixer's
    /// VERTICAL scroll stays the v34 R6 / v52 R5 law (follow-tracks).
    #[serde(default = "default_true")]
    pub mixer_scroll_linked: bool,
    /// v335 (card t_a4c0609e): the mixer subwindow's remembered view per
    /// dock-edge class (see `MixerViewMemory`). F9 / the toolbar toggle /
    /// the rebindable action flip the EFFECTIVE view and persist it as
    /// the current class's choice; the dock edge picks the default. Old
    /// configs without the key load the defaults (side=strips,
    /// top/bottom=columns, float=strips).
    #[serde(default)]
    pub mixer_view: MixerViewMemory,
    /// v170 (card t_3d0dfae8): "Never warn again" for removing a NON-EMPTY
    /// child track. Set from the standard confirm dialog (kit::confirm);
    /// true = removing a child track with clips happens without the
    /// data-loss popup (empty child lanes never pop regardless).
    #[serde(default)]
    pub lane_rm_never_warn: bool,
    /// v181 (TS-025 R3): "Never warn again" for saving over an EXISTING
    /// project file whose name differs from the loaded project. Set from
    /// the standard confirm dialog; true = the save-as overwrite popup is
    /// skipped (saving over the loaded project's own path never pops).
    #[serde(default)]
    pub save_overwrite_never_warn: bool,
    #[serde(default = "default_true")]
    pub show_midi: bool,
    /// v30 R4: the project-value-bindings window now belongs to the MAIN
    /// GUI (it used to exist only while the automation manager was open).
    #[serde(default = "default_true")]
    pub show_binds: bool,
    /// v30 R6: last-used rects [x, y, w, h] of the free side windows.
    /// A zeroed entry means "use the built-in dock footprint".
    #[serde(default)]
    pub side_wins: SideWins,
    /// v35: docked/floating state of the DYNAMIC windows (mixer chain,
    /// parameters, synth sliders, drums, roll, automation, SYNTHS picker
    /// — per track where applicable). Kinds absent here start floating.
    #[serde(default)]
    pub dyn_docks: Vec<DynDock>,
    /// v47 R2: named window-layout templates (Windows menu): capture,
    /// apply, delete. Each holds the complete dock/float/tab geometry.
    #[serde(default)]
    pub win_layouts: Vec<WinLayout>,
    /// v3600: the scripts the user added as actions, in the order added.
    #[serde(default)]
    pub script_actions: Vec<ScriptAction>,
    /// v337 (card t_5c1e5f9c): per-dock-area geometry history — each
    /// subwindow remembers the size it last had in every place it was
    /// docked (and its float rect), so re-docking to a spot restores it
    /// even days later. Additive + default: configs without the field
    /// load empty; the lenient loader can never quarantine a config over
    /// it; an empty history does not serialize at all.
    #[serde(
        default,
        deserialize_with = "de_dock_hist",
        skip_serializing_if = "DockHist::is_empty"
    )]
    pub dock_hist: DockHist,
    /// v3950: windows outside the main window come back where they were.
    #[serde(default, deserialize_with = "de_external_wins")]
    pub external_wins: ExternalWins,
    /// v3950: the name under which a Wayland desktop keeps their positions.
    #[serde(default)]
    pub window_session: String,
    /// v25: panel/window theme — "dark" (default) or "light". The
    /// arrangement canvas and piano roll keep their fixed studio palette
    /// either way (contrast for editing is intentional).
    #[serde(default = "default_theme")]
    pub theme: String,
    /// THEME-2 (card t_f90cff4d): the active custom-theme id — "" (or
    /// "builtin") = the compiled-in look, byte-identical to a pre-theme
    /// build (docs/THEMING-DESIGN.md D4: a SECOND field, never an overload
    /// of `theme`, so old configs and downgrades stay trivially safe).
    /// Names a `<id>.theme.jsonc` in the themes folder; an id that no
    /// longer resolves falls back to the built-in and is KEPT here.
    #[serde(default)]
    pub ui_theme: String,
    /// v42/MPE: MIDI Polyphonic Expression. When set, pitch-bend (0xEx)
    /// and per-note aftertouch (0xAx) from the input port drive track
    /// instruments per channel/voice. Default OFF — classic single-channel
    /// rigs keep byte-identical behavior.
    #[serde(default)]
    pub mpe: bool,
    /// v439: count-in before a recording starts - bars of metronome clicks
    /// (0 = off, 1, 2 or 4) the transport plays before REC begins capturing
    /// on the downbeat. The click sounds even when the metronome is off.
    #[serde(default, deserialize_with = "de_count_in")]
    pub count_in_bars: u32,
    /// v3020: overlapping audio clips crossfade automatically, in playback
    /// and export. Off: no automatic fade on any track; fades set by hand
    /// stay. A track with a curve of its own (`ProjTrack::clip_xf`) uses
    /// that instead of `auto_xf_curve`.
    #[serde(default = "default_true")]
    pub auto_xf: bool,
    /// v3020: the curve for those automatic fades, by name. Built-in arms
    /// only: custom curves belong to a track. Anything else loads as Root.
    /// Kept while `auto_xf` is off.
    #[serde(default = "default_auto_xf_curve", deserialize_with = "de_auto_xf_curve")]
    pub auto_xf_curve: crate::xfcurve::XfCurve,
    /// W8b (Windows): open plugin editors INSIDE the main window (child
    /// HWND under the winit window, slooper-drawn chrome) instead of as
    /// free top-level windows. Ignored on Linux — editors there are always
    /// their own windows (`x11::embed_requested` is permanently false and
    /// `x11::main_thread_hwnd` is None, so `App::embed_hwnd` never fills even
    /// when a Windows-written config carries `true`).
    /// `SLOOPER_WIN_EMBED` still forces it on without touching the config
    /// (power users / CI).
    #[serde(default)]
    pub win_editor_embed: bool,
    /// W9 (Windows): the WinMM MIDI input devices to open at launch
    /// (exact labels from `Evt::MidiInputs`; the Ports picker writes it).
    /// Linux never reads it — JACK MIDI auto-connects everything.
    #[serde(default)]
    pub win_midi_inputs: Vec<String>,
    /// W12f (Windows): host audio backend preference — "auto" (native JACK
    /// when its DLL is discoverable, else WASAPI), "wasapi", or "jack".
    /// Values/precedence resolved by `audio::resolve_backend` (env
    /// `SLOOPER_AUDIO_BACKEND` wins). Linux never reads it — JACK is THE
    /// backend there.
    #[serde(default = "default_audio_backend")]
    pub win_audio_backend: String,
    /// v94/MCP: built-in MCP server (docs/MCP-DESIGN.md). Default OFF —
    /// `mcp_enabled=false` boots zero sockets; the user opts in via
    /// Settings ▸ AUTOMATION. Loopback-only, always.
    #[serde(default)]
    pub mcp_enabled: bool,
    /// v94: loopback listen port. 0 = pick any free port (the chosen port
    /// lands in `data_dir()/mcp-endpoint.json`, same as any other port).
    #[serde(default = "default_mcp_port")]
    pub mcp_port: u16,
    /// v94: read-only latch — refuse every tool whose declared `read`
    /// flag is false. Hot: consulted at dispatch time, never needs a
    /// restart (of the app OR the agent's connection).
    #[serde(default)]
    pub mcp_read_only: bool,
}

/// v108/MCP-02: one pending RESTART-tier settings write made through the
/// MCP `settings.set` tool — `new` is persisted to config.json now, but the
/// RUNNING app keeps `prev` until a restart (a half-applied port/backend/
/// domain-table change is exactly the "do not half-apply" failure). The
/// entry lives in `App::mcp_cfg_pending` only for this session: once the
/// file is saved with `new` in it, the next `Config::load` delivers it as
/// live state. `prev` is the clobber guard: `save_config` re-applies `new`
/// only while the live snapshot still equals `prev`.
#[derive(Clone, Debug)]
pub struct McpPending {
    pub name: String,
    pub new: serde_json::Value,
    pub prev: serde_json::Value,
}

impl McpPending {
    /// Same clobber guard for next-start validation and for the actual save.
    pub(crate) fn applies_to(&self, live: &serde_json::Value) -> bool {
        live.get(&self.name).unwrap_or(&serde_json::Value::Null) == &self.prev
    }
}

impl Default for Config {
    fn default() -> Self {
        Config {
            shortcuts: Vec::new(),
            midi: Vec::new(),
            midi_axis: Vec::new(),
            ports_in: Vec::new(),
            ports_out: Vec::new(),
            ports_out_lr: Vec::new(),
            gui_scale: default_gui_scale(),
            latency_ms: 0.0,
            trk_vol: Vec::new(),
            trk_color: Vec::new(),
            trk_h: Vec::new(),
            trk_gain: Vec::new(),
            trk_pan: Vec::new(),
            n_tracks: default_n_tracks(),
            metro_bpm: default_metro_bpm(),
            metro_sub: default_metro_sub(),
            metro_num: default_metro_num(),
            q_sub: default_grid_sub(),
            snap_sub: default_grid_sub(),
            roll_vel_step: default_roll_vel_step(),
            roll_note_ticks: None,
            vel_lane_h: default_vel_lane_h(),
            main_toolbar_visibility: Default::default(),
            roll_toolbar_visibility: Default::default(),
            nb_draw_mode: 0,
            vel_edit_mode: 0,
            sample_header_tools: Vec::new(),
            auto_draw_mode: 0,
            auto_snap_on: false,
            auto_snap_sub: default_grid_sub(),
            snap_custom_presets: Vec::new(),
            snap_custom: None,
            q_custom: None,
            auto_snap_custom: None,
            dir_memo: Default::default(),
            auto_quantize: default_true(),
            follow_playhead: false,
            loop_tl: default_true(),
            loop_mode: default_loop_mode(),
            loop_area_start: 0,
            loop_area_end: 0,
            master_vol: default_master_vol(),
            monitor_on: true,
            midi_live: true,
            preview_on: true,
            preview_secs: default_preview_secs(),
            preview_tracks: Vec::new(),
            preview_track: None,
            preview_piano: false,
            preview_synth: String::new(),
            snap_on: true,
            vol_scale_v2: true,
            project_dir: String::new(),
            rack_folders: Vec::new(),
            rack_collapsed: Default::default(),
            rack_dir_order: Vec::new(),
            record_target: String::new(),
            rack_group_by_dir: false,
            rec_src: vec![[true, false, false]; 8],
            rec_prev: Vec::new(),
            rec_loop_all: false,
            value_binds: Vec::new(),
            drum: None,
            drum_kits: Vec::new(),
            sampler_maps: Vec::new(),
            show_drums: false,
            show_master: true,
            fx_dir: String::new(),
            track_fx: Vec::new(),
            track_chain: Vec::new(),
            master_chain: Vec::new(),
            sc_send: Vec::new(),
            sc_recv_gain: Vec::new(),
            vst_dirs: Vec::new(),
            editor_probe: Default::default(),
            track_vst: Vec::new(),
            track_synth: Vec::new(),
            track_synth_params: Vec::new(),
            track_synth_states: Vec::new(),
            track_synth_programs: Vec::new(),
            track_synth_samples: Vec::new(),
            track_bend_ranges: Vec::new(),
            edo_n: crate::tune::EDO_DEFAULT_N,
            edo_root: crate::tune::EDO_DEFAULT_ROOT,
            a4_ref: crate::tune::A4_DEFAULT_HZ,
            edo_packs: std::collections::BTreeMap::new(),
            show_rack: true,
            show_mixer: true,
            mixer_follow_tracks: true,
            intro_seen: false,
            intro_on_launch: true,
            spectrum_line: false,
            spec_peak_hold: false,
            mixer_scroll_linked: true,
            mixer_view: MixerViewMemory::default(),
            lane_rm_never_warn: false,
            save_overwrite_never_warn: false,
            show_midi: true,
            show_binds: true,
            side_wins: SideWins::default(),
            dyn_docks: Vec::new(),
            win_layouts: Vec::new(),
            script_actions: Vec::new(),
            dock_hist: DockHist::default(),
            external_wins: ExternalWins::new(),
            window_session: String::new(),
            theme: default_theme(),
            ui_theme: String::new(),
            mpe: false,
            count_in_bars: 0,
            auto_xf: default_true(),
            auto_xf_curve: default_auto_xf_curve(),
            win_editor_embed: false,
            win_midi_inputs: Vec::new(),
            win_audio_backend: default_audio_backend(),
            mcp_enabled: false,
            mcp_port: default_mcp_port(),
            mcp_read_only: false,
        }
    }
}

/// v94: the MCP server's default loopback port. Free at assignment time
/// (2026-11 registry check against the repo's other fixed numbers); 0 in
/// the config means "ephemeral" and is what tests/pins always use.
fn default_mcp_port() -> u16 {
    47618
}

/// W12f: "auto" = native JACK if its DLL is discoverable, else WASAPI.
fn default_audio_backend() -> String {
    "auto".into()
}

fn default_gui_scale() -> f32 {
    1.0
}

fn default_theme() -> String {
    "dark".into()
}

/// "Current longest" is the default loop region mode (index 1 of
/// `["area", "current longest", "whole song"]`).
fn default_loop_mode() -> usize {
    1
}

/// Master volume default = 0 dB on the `vol_amp` MIDI mapping.
fn default_master_vol() -> u8 {
    115
}

/// Asset-preview length default: 5 seconds.
fn default_preview_secs() -> f32 {
    5.0
}

/// Track-count default: the historical fixed 16 tracks.
fn default_n_tracks() -> usize {
    16
}

/// v164: standard 12-EDO serde default for Config and Project.
pub(crate) fn default_edo_n() -> u32 {
    crate::tune::EDO_DEFAULT_N
}

/// v164: root C4 = MIDI 60 serde default for Config and Project.
pub(crate) fn default_edo_root() -> u8 {
    crate::tune::EDO_DEFAULT_ROOT
}

/// v1055 (card t_fbce4948): the 440 Hz standard serde default for
/// Config and Project.
pub(crate) fn default_a4_ref() -> f64 {
    crate::tune::A4_DEFAULT_HZ
}

/// Convert a pre-0.3 MIDI-linear fader (0 = silence, 127 = 0 dB, plain
/// linear amplitude) onto the current dB-scale MIDI value. Shared by the
/// config migration and the v1 project loader.
pub fn vol_midi_from_legacy(v: u8) -> u8 {
    if v == 0 {
        return 0;
    }
    let db = 20.0 * (v as f32 / 127.0).log10();
    crate::ui::vol_midi(db)
}

fn default_metro_bpm() -> u32 {
    120
}

fn default_metro_sub() -> u32 {
    1
}

/// v439: the count-in lengths on offer (bars); anything else means off.
pub const COUNT_IN_CHOICES: [u32; 4] = [0, 1, 2, 4];

/// v439: clamp a requested count-in to the offered set (unknown = off).
pub fn sanitize_count_in(bars: u32) -> u32 {
    if COUNT_IN_CHOICES.contains(&bars) {
        bars
    } else {
        0
    }
}

fn de_count_in<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    use serde::Deserialize;
    Ok(sanitize_count_in(u32::deserialize(d)?))
}

fn default_auto_xf_curve() -> crate::xfcurve::XfCurve {
    crate::xfcurve::XfCurve::Root
}

/// An unknown name (a newer build's curve, a hand edit) must not fail the
/// whole config file, which would reset every other setting.
fn de_auto_xf_curve<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<crate::xfcurve::XfCurve, D::Error> {
    use serde::Deserialize;
    let v = serde_json::Value::deserialize(d)?;
    Ok(serde_json::from_value(v)
        .ok()
        .filter(|c| crate::xfcurve::XfCurve::BUILTINS.contains(c))
        .unwrap_or_else(default_auto_xf_curve))
}

fn default_metro_num() -> u32 {
    4
}

fn default_roll_vel_step() -> u8 {
    5
}

/// v271: the pre-v271 velocity-lane height — mirrors the `ui::VEL_LANE_H`
/// home (config.rs owns its literal like every other default; the
/// `v271_config_vel_lane_h_serde_defaults` pin + `ui::tests::
/// v271_vel_lane_seam_handle_paints_hover` freeze the pair in step).
fn default_vel_lane_h() -> f32 {
    30.0
}

fn default_grid_sub() -> u32 {
    4
}

/// v391 (custom snap fractions 2/4): cap on the shared user-preset list —
/// the stated bound for this feature. A hand-edited config carrying more
/// keeps its SMALLEST denominators ([`normalize_snap_presets`] sorts
/// ascending before truncating).
pub const SNAP_CUSTOM_CAP: usize = 32;

/// v391: the stored law for the shared user preset list — drop values
/// outside `1..=quantize::MAX_DENOMINATOR` (a hand-edited config must not
/// be able to smuggle in a pick no consumer could honor), dedupe, sort
/// ascending, cap at [`SNAP_CUSTOM_CAP`]. Total: never panics, never keeps
/// an entry that could dangle at use time. Applied on BOTH persistence
/// boundaries (boot load and save), so the file always carries the law.
pub fn normalize_snap_presets(raw: &[u32]) -> Vec<u32> {
    let mut v: Vec<u32> = raw
        .iter()
        .copied()
        .filter(|n| (1..=quantize::MAX_DENOMINATOR).contains(n))
        .collect();
    v.sort_unstable();
    v.dedup();
    v.truncate(SNAP_CUSTOM_CAP);
    v
}

/// v391: a saved custom pick ONLY when it is a live preset member — valid
/// range AND present in `presets`; `None` otherwise (the selector then
/// points at its built-in row). This is the "no dangling index" law for
/// the custom selections — the denominator-side twin of the `sub_idx`
/// fallback. Total on every input.
pub fn valid_snap_custom(custom: Option<u32>, presets: &[u32]) -> Option<u32> {
    match custom {
        Some(n) if (1..=quantize::MAX_DENOMINATOR).contains(&n) && presets.contains(&n) => Some(n),
        _ => None,
    }
}

/// v391: the effective whole-note denominator for a snap/quantize selector:
/// the live custom pick ([`valid_snap_custom`]), else the built-in row's
/// `4 * steps`. Total on EVERY input — a stored `steps` that is not a
/// built-in row (hand-edited config) falls back to the default grid row,
/// mirroring the `sub_idx` law, so no consumer ever resolves a dangling
/// selection.
pub fn resolve_snap_denom(steps: u32, custom: Option<u32>, presets: &[u32]) -> u32 {
    if let Some(n) = valid_snap_custom(custom, presets) {
        return n;
    }
    let s = if quantize::is_builtin_steps(steps) {
        steps
    } else {
        default_grid_sub()
    };
    quantize::denom_of_steps(s)
}

fn default_true() -> bool {
    true
}

/// Sibling tmp path for [`write_atomic`]: `<name>.tmp-<pid>` beside the target.
fn write_atomic_tmp_path(target: &std::path::Path) -> PathBuf {
    let mut name = target.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".tmp-{}", std::process::id()));
    target.with_file_name(name)
}

/// Atomic replace: write a tmp sibling, flush it to disk, then `rename` over
/// the target (`std::fs::rename` replaces an existing target on both OSes).
/// A reader — or a crash — sees either the old bytes or the new bytes, never
/// a truncated file. Same idiom as `instances::write_entry`.
pub fn write_atomic(target: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let tmp = write_atomic_tmp_path(target);
    let res = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, target)
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

impl Config {
    /// The saved light/dark variant. One rule for the app and the intro.
    pub(crate) fn light_theme(&self) -> bool {
        self.theme.trim().eq_ignore_ascii_case("light")
    }

    /// `paths::config_dir()/config.json` — `$XDG_CONFIG_HOME/slooper/`
    /// (or `~/.config/...`) on Linux, `%APPDATA%\slooper\` on Windows
    /// (WINDOWS-PORT W2; resolution lives in [`crate::paths`]).
    pub fn path() -> PathBuf {
        crate::paths::config_dir().join("config.json")
    }

    /// Effective mixer chains: `track_chain` when present, else migrated
    /// from the legacy split (`track_fx` scripts + trailing `track_vst`).
    pub fn chain(&self) -> Vec<Vec<ChainSave>> {
        if !self.track_chain.is_empty() {
            return self.track_chain.clone();
        }
        let n = self.track_fx.len().max(self.track_vst.len());
        (0..n)
            .map(|i| {
                let mut v: Vec<ChainSave> = self
                    .track_fx
                    .get(i)
                    .map(|s| {
                        s.iter()
                            .map(|f| ChainSave::Fx {
                                bypass: false, // legacy single-fx rows were never muted
                                // v189: legacy rows never carried a
                                // per-slot feed (track-level only).
                                sc_srcs: Vec::new(),
                                sc_duck_amount: 0.0,
                                sc_last_amount: 0.0,
                                stem: f.stem.clone(),
                                params: f.params.clone(),
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                if let Some(Some(vs)) = self.track_vst.get(i) {
                    v.push(ChainSave::Vst {
                        bypass: false, // legacy single-VST rows were never muted
                        sc_srcs: Vec::new(), // v189: nor a per-slot feed
                        plugin_id: None,
                        path: vs.path.clone(),
                        kind: vs.kind.clone(),
                        name: vs.name.clone(),
                        params: vs.params.clone(),
                        state: None,
                        // v62: legacy single-VST rows predate factory programs.
                        program: None,
                    });
                }
                v
            })
            .collect()
    }

    /// v423: the per-track LOOP-record ticks (`rec_loop`, v42) are RETIRED in
    /// favour of the ONE global toggle `rec_loop_all`. A pre-v423 file that
    /// still carries `rec_loop` with ANY track on loads with the global
    /// toggle on (the field itself is no longer modelled, so the next save
    /// drops it). Returns true when the migration turned the toggle on.
    pub fn migrate_legacy_rec_loop(&mut self, raw: &str) -> bool {
        let any = serde_json::from_str::<serde_json::Value>(raw)
            .ok()
            .and_then(|v| {
                v.get("rec_loop")
                    .and_then(|a| a.as_array())
                    .map(|a| a.iter().any(|b| b.as_bool() == Some(true)))
            })
            .unwrap_or(false);
        if any {
            self.rec_loop_all = true;
        }
        any
    }

    /// v1007 (card t_8c372001): recovery parse for a config the whole-file
    /// `serde_json::from_str` rejects. Returns `None` when the file is not
    /// a JSON object at all (the caller quarantines it); otherwise starts
    /// from `Config::default()` and applies every key whose value parses on
    /// its own, logging + skipping the malformed ones.
    ///
    /// Why per-key probes are exact: the derived `Deserialize` treats each
    /// field independently (no cross-field validation), and the container
    /// `#[serde(default)]` fills every ABSENT field with its default — so
    /// `{"k": v}` alone parses ⟺ the value of `k` is well-formed for this
    /// build. Unknown keys parse trivially (serde ignores them) and drop
    /// out of the result exactly like on the healthy path; `skip_serializing`
    /// legacy fields still deserialize (the probe never serializes the
    /// defaults), so e.g. `preview_track` keeps loading.
    ///
    /// The recovered config is NOT written back: the hand-edited file keeps
    /// its bytes until the next normal save persists the healed config.
    fn recover_fieldwise(raw: &str) -> Option<(Self, Vec<String>)> {
        let val: serde_json::Value = serde_json::from_str(raw).ok()?;
        let obj = val.as_object()?;
        let mut acc: serde_json::Map<String, serde_json::Value> =
            serde_json::Map::new();
        let mut skipped: Vec<String> = Vec::new();
        for (key, value) in obj {
            let mut probe = acc.clone();
            probe.insert(key.clone(), value.clone());
            match serde_json::from_value::<Self>(serde_json::Value::Object(probe.clone())) {
                Ok(_) => acc = probe,
                Err(e) => skipped.push(format!("`{key}`: {e}")),
            }
        }
        // Structurally guaranteed to succeed (every accepted key parsed on
        // its own); quarantine as the last resort if that ever changes.
        let cfg = serde_json::from_value::<Self>(serde_json::Value::Object(acc)).ok()?;
        Some((cfg, skipped))
    }

    /// Load the config, falling back to defaults on any error.
    pub fn load() -> Self {
        let path = Self::path();
        let Ok(bytes) = std::fs::read(&path) else {
            return Self::default();
        };
        // Strip one UTF-8 BOM, then validate all remaining bytes. A decoding
        // failure is corrupt content, not a failed filesystem read.
        let json = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
        // Preserve the original bytes for recovery, using the existing
        // single backup slot for both encoding and JSON errors.
        let quarantine = |e: &str| {
            match std::fs::rename(&path, path.with_extension("corrupt")) {
                Ok(()) => eprintln!(
                    "[slooper] config invalid ({e}) — saved as config.corrupt, using defaults"
                ),
                Err(err) => eprintln!(
                    "[slooper] config invalid ({e}) — could not save config.corrupt ({err}), using defaults"
                ),
            }
        };
        let raw = match std::str::from_utf8(json) {
            Ok(raw) => raw,
            Err(e) => {
                quarantine(&e.to_string());
                return Self::default();
            }
        };
        let mut cfg = match serde_json::from_str::<Self>(raw) {
            Ok(cfg) => cfg,
            Err(e) => {
                // v1007 (card t_8c372001): one wrongly-typed field in a
                // hand-edited file used to quarantine the WHOLE config (the
                // container `#[serde(default)]` only ever tolerated MISSING
                // keys). Recover field-by-field instead: every key whose
                // value parses on its own loads, the malformed ones default;
                // quarantine only when the file is not a JSON object at all.
                match Self::recover_fieldwise(raw) {
                    Some((recovered, skipped)) => {
                        for s in &skipped {
                            eprintln!(
                                "[slooper] config: ignored malformed field ({s}) — using its default"
                            );
                        }
                        recovered
                    }
                    None => {
                        quarantine(&e.to_string());
                        return Self::default();
                    }
                }
            }
        };
        cfg.migrate_legacy_rec_loop(raw);
        if !cfg.vol_scale_v2 {
            // Pre-0.3 config: volumes were MIDI-linear (127 = 0 dB).
            cfg.master_vol = vol_midi_from_legacy(cfg.master_vol);
            for v in &mut cfg.trk_vol {
                *v = vol_midi_from_legacy(*v);
            }
            cfg.vol_scale_v2 = true;
            // v1006 (card t_2fc37f4b, class sibling): the boot-time
            // migration save must not be dropped silently. No status line
            // exists yet at load time, and this write SELF-HEALS — a
            // failure leaves `vol_scale_v2` false in the file, so EVERY
            // later load re-migrates in memory and the first in-session
            // `save_config` persists it (whose failure DOES reach the
            // status line). Log it so the log is never silent about a
            // dropped save.
            if let Err(e) = cfg.save() {
                eprintln!("[slooper] could not persist vol-scale migration: {e}");
            }
        }
        // W12d (WINDOWS-PORT): a config written on the other OS may carry
        // absolute paths that are legal *relative* junk here (C:\… on Linux,
        // /home/… on Windows) — create-or-seed consumers would write into
        // them. Drop those shapes and fall back to this OS's defaults; the
        // next normal save persists the cleaned config (the other OS's
        // folders are unrecoverable by syntax anyway — its pickers refill).
        let foreign = cfg.drop_foreign_paths();
        if foreign > 0 {
            eprintln!(
                "[slooper] config: dropped {foreign} path(s) of the other OS — this OS's defaults apply"
            );
        }
        cfg
    }

    /// Save the config; creates the directory if needed.
    pub fn save(&self) -> Result<(), String> {
        let p = Self::path();
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let s = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        // Atomic replace: a kill / power loss / ENOSPC mid-write must leave
        // the previous config intact, never a torn file (which the next boot
        // would quarantine, resetting every setting to defaults).
        write_atomic(&p, s.as_bytes()).map_err(|e| e.to_string())
    }

    /// Where `.slooper` files live: the configured folder, or the
    /// `slooper-projects` folder in the user's home when unset.
    pub fn projects_dir(&self) -> PathBuf {
        if self.project_dir.trim().is_empty() {
            crate::paths::default_projects_dir()
        } else {
            PathBuf::from(self.project_dir.trim())
        }
    }

    /// W12d (WINDOWS-PORT): drop every user path whose syntax belongs to
    /// the *other* OS — see [`crate::paths::path_is_foreign`] for why such
    /// strings are legal junk on the receiving OS. `Config::load` calls
    /// this on every launch; a same-OS config never matches (return 0).
    ///
    /// Fields that feed create-or-seed consumers get cleaned:
    /// `project_dir`/`fx_dir` are blanked (⇒ per-OS defaults),
    /// `rack_folders`/`vst_dirs` lose the foreign entries (an emptied rack
    /// list falls back to the samples root like a first launch would),
    /// and `dir_memo` forgets folders this OS cannot open. The inert
    /// view caches (`editor_probe`, `rack_collapsed`, `rack_dir_order`)
    /// are deliberately NOT touched — their stale keys can never hit and
    /// dropping them would break the round trip back to the owning OS.
    /// Returns the number of dropped/blanked entries.
    fn drop_foreign_paths(&mut self) -> usize {
        let mut n = 0usize;
        for f in [&mut self.project_dir, &mut self.fx_dir] {
            if crate::paths::path_is_foreign(f) {
                f.clear();
                n += 1;
            }
        }
        for v in [&mut self.rack_folders, &mut self.vst_dirs] {
            let before = v.len();
            v.retain(|p| !crate::paths::path_is_foreign(p));
            n += before - v.len();
        }
        let before = self.dir_memo.len();
        self.dir_memo
            .retain(|_, v| !crate::paths::path_is_foreign(v));
        n += before - self.dir_memo.len();
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Write-side pin for the atomic config save. A killed / failed write
    /// must never leave a torn file where the old config was.
    #[test]
    fn v950_config_write_atomic_replaces_and_survives_failed_rename() {
        let dir = std::env::temp_dir().join(format!("sp-cfg-atomic-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("config.json");
        std::fs::write(&target, b"OLD-GOOD-CONFIG").unwrap();

        // Success path: new bytes fully replace the old ones, no tmp left behind.
        write_atomic(&target, b"{\"new\":1}").unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"{\"new\":1}");
        let leftovers = std::fs::read_dir(&dir).unwrap().count();
        assert_eq!(leftovers, 1, "tmp file must be renamed away, not left behind");

        // Failure path: a tmp write that cannot be created (the target
        // directory's tmp name is occupied by a DIRECTORY) must fail and
        // leave the previous bytes intact — the old truncate-then-write
        // would have destroyed them.
        let tmp = write_atomic_tmp_path(&target);
        std::fs::create_dir_all(&tmp).unwrap();
        assert!(write_atomic(&target, b"{\"torn\":").is_err());
        assert_eq!(std::fs::read(&target).unwrap(), b"{\"new\":1}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_volume_faders_migrate_to_db_scale() {
        use crate::ui::VOL_UNITY_MIDI;
        // Old scale: 127 = 0 dB, linear amplitude. New: 115 = 0 dB.
        assert_eq!(vol_midi_from_legacy(127), VOL_UNITY_MIDI);
        assert_eq!(vol_midi_from_legacy(0), 0);
        assert_eq!(vol_midi_from_legacy(64), 104); // -5.94 dB
                                                   // Monotone and never exceeds unity below 127.
        let mut prev = 0u8;
        for v in 0..=127u8 {
            let m = vol_midi_from_legacy(v);
            assert!(m >= prev, "not monotone at {v}");
            prev = m;
        }
    }

    /// v99 (sc-5) -> v260 (SC-LISTEN) RETARGET (card t_4f016777): the
    /// SELF-PAIR entries (`t == s`, the retired MIX sender trim — see
    /// docs/SIDECHAIN.md § v99 RETIRED) remain deserializable ON PURPOSE:
    /// a bad file quarantines the whole config, so v99-era files must
    /// keep loading (the entries are then IGNORED at load — runtime law
    /// pinned in ui::tests::v260_sc_config_selfpair_migration). Additivity
    /// in BOTH directions stays: v97-era files (entries WITHOUT the `pan`
    /// key) load pan = 0.0 = centre = their pre-v99 behavior, and self
    /// pairs round-trip gain + pan exactly (a v99-era file re-saved by an
    /// old build never blocks a new build from reading it).
    #[test]
    fn v260_sc_config_selfpair_deserializes() {
        // A file without the key has no entries: every route at unity.
        let old: Config = serde_json::from_str("{}").unwrap();
        assert!(old.sc_recv_gain.is_empty(), "no key = unity everywhere");
        // v97-era JSON: no `pan` key on either entry -> centre default,
        // gains untouched (the exact byte-string a v97 build wrote).
        let legacy: Config = serde_json::from_str(
            r#"{"sc_recv_gain":[{"t":1,"s":0,"gain":0.5},{"t":2,"s":2,"gain":1.25,"pan":-0.4}]}"#,
        )
        .unwrap();
        assert_eq!(legacy.sc_recv_gain[0].pan, 0.0, "v97-era entry loads centred");
        assert_eq!(legacy.sc_recv_gain[0].gain, 0.5, "v97-era gain unchanged");
        // The self-pair (t==s==2) reads back its pan exactly.
        assert_eq!(legacy.sc_recv_gain[1].t, 2);
        assert!((legacy.sc_recv_gain[1].pan + 0.4).abs() < 1e-6, "self-pair pan round");
        // Full struct round trip (save path writes pan on every entry).
        let c = Config {
            sc_recv_gain: vec![
                ScRecvGain { t: 0, s: 0, gain: 1.5, pan: -0.75 },
                ScRecvGain { t: 1, s: 0, gain: 0.25, pan: 0.0 },
            ],
            ..Config::default()
        };
        let back: Config = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        assert_eq!(back.sc_recv_gain, c.sc_recv_gain, "self-pair round-trip exact");
    }

    #[test]
    fn w8b_win_editor_embed_defaults_off_and_parses() {
        // W8b p2-a: the embed switch must be additive-safe for every
        // existing config file on disk (missing key = today's behavior).
        assert!(!Config::default().win_editor_embed);
        let legacy: Config = serde_json::from_str("{}").unwrap();
        assert!(
            !legacy.win_editor_embed,
            "old configs parse with the flag off"
        );
        let on: Config = serde_json::from_str(r#"{"win_editor_embed": true}"#).unwrap();
        assert!(on.win_editor_embed);
    }

    #[test]
    fn w9_win_midi_inputs_defaults_empty_and_roundtrips() {
        // W9: additive-safe like the W8b flag; the selection is a label
        // list that must survive save/load verbatim (labels carry " [2]"
        // suffixes — a mangling round trip opens the wrong device).
        assert!(Config::default().win_midi_inputs.is_empty());
        let legacy: Config = serde_json::from_str("{}").unwrap();
        assert!(
            legacy.win_midi_inputs.is_empty(),
            "old configs parse with nothing selected"
        );
        let json = r#"{"win_midi_inputs": ["KeyStage 61", "KeyStage 61 [2]"]}"#;
        let cfg: Config = serde_json::from_str(json).unwrap();
        assert_eq!(
            cfg.win_midi_inputs,
            vec!["KeyStage 61".to_string(), "KeyStage 61 [2]".to_string()]
        );
        let back: Config = serde_json::from_str(&serde_json::to_string(&cfg).unwrap()).unwrap();
        assert_eq!(
            back.win_midi_inputs, cfg.win_midi_inputs,
            "round-trips verbatim"
        );
    }

    /// W12f: `win_audio_backend` is additive-safe — old configs default to
    /// "auto" (native JACK when a DLL is found, else the shipped WASAPI),
    /// and an explicit value round-trips verbatim (the picker writes exact
    /// words; a mangling round trip would silently re-switch backends).
    #[test]
    fn w12f_win_audio_backend_defaults_auto_and_roundtrips() {
        assert_eq!(Config::default().win_audio_backend, "auto");
        let legacy: Config = serde_json::from_str("{}").unwrap();
        assert_eq!(
            legacy.win_audio_backend, "auto",
            "old configs default to auto"
        );
        let cfg: Config = serde_json::from_str(r#"{"win_audio_backend":"jack"}"#).unwrap();
        assert_eq!(cfg.win_audio_backend, "jack");
        let back: Config = serde_json::from_str(&serde_json::to_string(&cfg).unwrap()).unwrap();
        assert_eq!(back.win_audio_backend, "jack", "round-trips verbatim");
    }

    /// Restores `SLOOPER_CONFIG_DIR` and drops the sandbox even when an
    /// assertion panics mid-test (leaked config dirs poison every later
    /// test that calls `Config::load`).
    struct ConfigSandbox(PathBuf);

    impl ConfigSandbox {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("sp-w12d-{tag}"));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            std::env::set_var("SLOOPER_CONFIG_DIR", &dir);
            ConfigSandbox(dir)
        }
    }

    impl Drop for ConfigSandbox {
        fn drop(&mut self) {
            std::env::remove_var("SLOOPER_CONFIG_DIR");
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn v961_config_load_accepts_utf8_bom() {
        let _sandbox = ConfigSandbox::new("v961-bom");
        let path = Config::path();
        let original = "\u{feff}{\"master_vol\":73,\"vol_scale_v2\":true,\"project_dir\":\"café\",\"rec_loop\":[false,true]}";
        std::fs::write(&path, original).unwrap();

        let cfg = Config::load();
        assert_eq!(cfg.master_vol, 73, "BOM must not reset settings");
        assert_eq!(cfg.project_dir, "café");
        assert!(cfg.rec_loop_all, "legacy migration must see BOM-free JSON");
        assert!(!path.with_extension("corrupt").exists());
        assert_eq!(std::fs::read(&path).unwrap(), original.as_bytes());
    }

    #[test]
    fn v961_config_load_preserves_invalid_utf8_before_next_save() {
        let _sandbox = ConfigSandbox::new("v961-invalid-utf8");
        let path = Config::path();
        let backup = path.with_extension("corrupt");
        let original = b"{\"master_vol\":73,\"project_dir\":\"caf\xe9\"}";
        std::fs::write(&path, original).unwrap();

        let cfg = Config::load();
        assert_eq!(cfg.master_vol, Config::default().master_vol);
        assert_eq!(std::fs::read(&backup).expect("encoding failure must preserve the file"), original);
        assert!(!path.exists(), "invalid file should have been moved aside");
        cfg.save().unwrap();
        assert!(path.is_file());
        assert_eq!(std::fs::read(&backup).unwrap(), original);
    }

    /// The card's exact repro: a tool that writes only the keys it cares
    /// about. A missing `vol_scale_v2` means current
    /// scale: no rescale, no rewrite.
    #[test]
    fn v1012_sparse_tool_written_config_keeps_master_vol_no_rewrite() {
        let _sandbox = ConfigSandbox::new("v1012-sparse");
        let path = Config::path();
        let original = br#"{"master_vol":115,"theme":"analog"}"#;
        std::fs::write(&path, original).unwrap();

        let cfg = Config::load();
        assert_eq!(cfg.master_vol, 115, "the written fader survives load");
        assert_eq!(cfg.theme, "analog", "the written theme survives load");
        assert_eq!(
            std::fs::read(&path).unwrap(),
            original,
            "load must not rewrite a current-scale sparse file"
        );
    }

    /// The migration contract survives for files that EXPLICITLY carry the
    /// pre-0.3 marker: legacy MIDI-linear faders convert once and persist.
    #[test]
    fn v1012_explicit_false_still_migrates_legacy_faders() {
        use crate::ui::VOL_UNITY_MIDI;
        let _sandbox = ConfigSandbox::new("v1012-explicit-false");
        let path = Config::path();
        std::fs::write(
            &path,
            br#"{"master_vol":127,"trk_vol":[127,0],"vol_scale_v2":false}"#,
        )
        .unwrap();

        let cfg = Config::load();
        assert_eq!(cfg.master_vol, VOL_UNITY_MIDI, "old 0 dB -> new 0 dB");
        assert_eq!(cfg.trk_vol.len(), 2);
        assert_eq!(cfg.trk_vol[0], VOL_UNITY_MIDI);
        assert_eq!(cfg.trk_vol[1], 0, "mute stays mute");
        let on_disk: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(on_disk["vol_scale_v2"], true, "migration persists");
        assert_eq!(on_disk["master_vol"], VOL_UNITY_MIDI as i64);
    }

    // ---- v1007 (card t_8c372001): field-by-field recovery for hand-edited
    // ---- configs. One wrongly-typed field used to quarantine the WHOLE
    // ---- file (the container `#[serde(default)]` only ever tolerated
    // ---- MISSING keys); every pin below drives `Config::load` against a
    // ---- real file in the ConfigSandbox: bad shape → that field defaults,
    // ---- everything else loads, no quarantine; non-object / non-JSON
    // ---- files still quarantine.

    /// Writes `raw` into a fresh sandbox config.json; returns (sandbox, path).
    fn v1007_write_config(tag: &str, raw: &str) -> (ConfigSandbox, PathBuf) {
        let sandbox = ConfigSandbox::new(tag);
        let path = Config::path();
        std::fs::write(&path, raw).unwrap();
        (sandbox, path)
    }

    #[test]
    fn v1007_config_stringly_u32_healed() {
        // R1: a hand-edited STRING where Option<u32> was expected must not
        // quarantine the file — neighbours survive, the bad field defaults.
        let raw = r#"{"vol_scale_v2":true,"metro_bpm":140,"master_vol":100,"snap_custom":"16"}"#;
        let (_sb, path) = v1007_write_config("v1007-stringly", raw);
        let cfg = Config::load();
        assert_eq!(cfg.metro_bpm, 140, "neighbouring settings must survive");
        assert_eq!(cfg.master_vol, 100);
        assert_eq!(cfg.snap_custom, None, "the bad field defaults");
        assert!(!path.with_extension("corrupt").exists(), "no quarantine");
        assert_eq!(
            std::fs::read(&path).unwrap(),
            raw.as_bytes(),
            "R6: recovery must not rewrite the hand-edited file"
        );
    }

    #[test]
    fn v1007_config_null_u32_healed() {
        // R4: `null` for a plain u32 (a tool writing a missing value).
        let (_sb, path) = v1007_write_config(
            "v1007-null",
            r#"{"vol_scale_v2":true,"metro_bpm":null,"master_vol":100}"#,
        );
        let cfg = Config::load();
        assert_eq!(cfg.master_vol, 100);
        assert_eq!(cfg.metro_bpm, Config::default().metro_bpm, "defaults apply");
        assert!(!path.with_extension("corrupt").exists());
    }

    #[test]
    fn v1007_config_multi_bad_healed() {
        // R5: several bad fields + an unknown future-build key in ONE file:
        // each bad field defaults independently, the unknown key is ignored
        // exactly like on the healthy path.
        let (_sb, path) = v1007_write_config(
            "v1007-multi",
            r#"{"vol_scale_v2":true,"metro_bpm":140,"snap_sub":-1,"snap_custom_presets":7,"q_custom":"8","future_key_from_newer_build":{"x":1}}"#,
        );
        let cfg = Config::load();
        assert_eq!(cfg.metro_bpm, 140);
        assert_eq!(cfg.snap_sub, Config::default().snap_sub);
        assert!(cfg.snap_custom_presets.is_empty());
        assert_eq!(cfg.q_custom, None);
        assert!(!path.with_extension("corrupt").exists());
    }

    #[test]
    fn v1007_config_non_object_still_quarantines() {
        // R7: the fix-sketch boundary — a file that is NOT a JSON object at
        // all still quarantines.
        let (_sb, path) = v1007_write_config("v1007-nonobj", r#"[1,2,3]"#);
        let cfg = Config::load();
        assert_eq!(cfg.master_vol, Config::default().master_vol);
        assert!(
            path.with_extension("corrupt").exists(),
            "non-object JSON still quarantines"
        );
        assert!(!path.exists());
    }

    #[test]
    fn v1007_config_bad_json_still_quarantines() {
        // R8: invalid JSON text still quarantines.
        let (_sb, path) = v1007_write_config("v1007-badjson", r#"{oops"#);
        let cfg = Config::load();
        assert_eq!(cfg.master_vol, Config::default().master_vol);
        assert!(path.with_extension("corrupt").exists());
        assert!(!path.exists());
    }

    #[test]
    fn v1007_config_clean_file_fast_path_untouched() {
        // R9: a healthy config (unknown keys included) keeps the untouched
        // fast path — no recovery, bytes identical, no quarantine.
        let raw = r#"{"vol_scale_v2":true,"metro_bpm":132,"unknown_future":42}"#;
        let (_sb, path) = v1007_write_config("v1007-clean", raw);
        let cfg = Config::load();
        assert_eq!(cfg.metro_bpm, 132);
        assert!(!path.with_extension("corrupt").exists());
        assert_eq!(std::fs::read(&path).unwrap(), raw.as_bytes());
    }

    #[test]
    fn w12d_path_shape_foreign_rules() {
        // W12d: the syntax detector behind the config round trip. Every OS
        // asserts its own truth (runs in both CI lanes).
        use crate::paths::path_is_foreign;
        // Never foreign: empty/blank, relative names of every kind, and
        // this OS's absolute paths.
        assert!(!path_is_foreign(""));
        assert!(!path_is_foreign("   "));
        assert!(!path_is_foreign("relative/dir"));
        assert!(!path_is_foreign("C:foo"), "drive-RELATIVE is not claimed");
        if cfg!(windows) {
            assert!(!path_is_foreign(r"C:\Users\studio\rack"));
            assert!(!path_is_foreign("C:/Users/studio/rack"));
            assert!(!path_is_foreign(r"\\srv\share\rack"), "UNC is native");
            assert!(
                path_is_foreign("/home/studio/rack"),
                "Unix root = drive junk"
            );
            assert!(path_is_foreign("  /tmp/x  "), "checked after trim");
        } else {
            assert!(!path_is_foreign("/home/studio/rack"));
            assert!(!path_is_foreign(r"back\slash-name"), "legal POSIX name");
            assert!(path_is_foreign(r"C:\Users\studio\rack"), "drive root");
            assert!(path_is_foreign("C:/Users/studio/rack"));
            assert!(path_is_foreign("C:"), "bare drive root");
            assert!(
                path_is_foreign(r"\\srv\share\rack"),
                "UNC cannot exist here"
            );
        }
    }

    #[test]
    fn w12d_verbatim_other_os_json_parses_then_filters() {
        // The JSON layer itself is OS-neutral: a Windows-written config
        // parses losslessly ANYWHERE (paths untouched until the load-level
        // filter). Escaping matches what serde on Windows actually writes.
        let win = r#"{"project_dir":"C:\\Users\\studio\\proj","fx_dir":"C:\\Users\\studio\\fx","rack_folders":["C:\\rack","D:\\takes"],"vst_dirs":["D:\\VST2"],"dir_memo":{"export":"C:\\out"},"metro_bpm":96,"win_midi_inputs":["KeyStage 61"]}"#;
        let cfg: Config = serde_json::from_str(win).expect("other-OS config must parse");
        assert_eq!(cfg.fx_dir, r"C:\Users\studio\fx", "parse is verbatim");
        assert_eq!(cfg.rack_folders.len(), 2);
        let mut cfg = cfg;
        let dropped = cfg.drop_foreign_paths();
        if cfg!(windows) {
            assert_eq!(dropped, 0, "a Windows config is native on Windows");
            assert_eq!(cfg.fx_dir, r"C:\Users\studio\fx");
            assert_eq!(cfg.rack_folders.len(), 2);
        } else {
            // project_dir + fx_dir + 2 rack folders + 1 vst dir + 1 memo
            assert_eq!(dropped, 6, "every drive path counted");
            assert!(cfg.project_dir.is_empty() && cfg.fx_dir.is_empty());
            assert!(cfg.rack_folders.is_empty() && cfg.vst_dirs.is_empty());
            assert!(!cfg.dir_memo.contains_key("export"));
            assert_eq!(cfg.metro_bpm, 96, "non-path fields untouched");
            assert_eq!(cfg.win_midi_inputs, ["KeyStage 61"]);
        }
    }

    #[test]
    fn w12d_load_end_to_end_keeps_local_drops_foreign() {
        // The real entry point: a config file on disk (written from the
        // other OS, carrying BOTH path shapes as values) loads with
        // exactly the foreign ones gone and ours — including relative
        // entries — intact. The fx_dir assert guards the worst junk-write
        // consumer: prepare_effects_dir seeds bundled scripts into it.
        let _sb = ConfigSandbox::new("load");
        let (foreign, local) = if cfg!(windows) {
            (
                "/home/studio/rack".to_string(),
                "C:\\Users\\studio\\rack".to_string(),
            )
        } else {
            (
                "C:\\Users\\studio\\rack".to_string(),
                "/tmp/w12d-rack".to_string(),
            )
        };
        let cfg0 = Config {
            project_dir: foreign.clone(),
            fx_dir: foreign.clone(),
            rack_folders: vec![foreign.clone(), local.clone(), "relative-pack".into()],
            vst_dirs: vec![foreign.clone()],
            dir_memo: [
                ("export".to_string(), foreign.clone()),
                ("rack".to_string(), local.clone()),
            ]
            .into_iter()
            .collect(),
            editor_probe: [(foreign.clone(), (1234, true))].into_iter().collect(),
            rack_collapsed: [format!("{foreign}\u{1}kit-a")].into_iter().collect(),
            ..Config::default()
        };
        cfg0.save().unwrap();
        let cfg = Config::load();
        assert!(cfg.project_dir.is_empty(), "foreign project_dir dropped");
        assert!(
            cfg.fx_dir.is_empty(),
            "fx_dir must NEVER seed into foreign here"
        );
        assert_eq!(
            cfg.rack_folders,
            vec![local.clone(), "relative-pack".to_string()],
            "local + relative rack folders survive"
        );
        assert!(cfg.vst_dirs.is_empty());
        assert_eq!(
            cfg.dir_memo.get("rack").map(String::as_str),
            Some(local.as_str())
        );
        assert!(!cfg.dir_memo.contains_key("export"));
        // Inert view caches stay verbatim (their keys can never hit here,
        // and dropping them would break the round trip back).
        assert!(cfg.editor_probe.contains_key(&foreign));
        assert!(cfg.rack_collapsed.contains(&format!("{foreign}\u{1}kit-a")));
        // Deterministic across loads (load does not half-persist shapes).
        let again = Config::load();
        assert_eq!(again.rack_folders, cfg.rack_folders);
    }

    #[test]
    fn config_roundtrip() {
        let cfg = Config {
            mpe: true,
            win_editor_embed: true,
            auto_snap_on: false,
            auto_snap_sub: 8,
            roll_vel_step: default_roll_vel_step(),
            roll_note_ticks: Some(360),
            vel_lane_h: default_vel_lane_h(),
            main_toolbar_visibility: Default::default(),
            roll_toolbar_visibility: Default::default(),
            dir_memo: Default::default(),
            n_tracks: 16,
            shortcuts: vec![Some("R".into()), None, Some("Space".into())],
            midi: vec![MidiBinding {
                action: MidiAction::RecLoop(0),
                bind: Some(MidiBind {
                    ty: 0,
                    ch: 1,
                    d1: 60,
                }),
            }],
            midi_axis: Vec::new(),
            editor_probe: Default::default(),
            ports_in: vec!["remote:out_1".into()],
            ports_out: vec!["remote:in_1".into(), "remote:in_2".into()],
            ports_out_lr: vec![1, 2],
            gui_scale: 1.25,
            latency_ms: 12.5,
            metro_bpm: 96,
            metro_sub: 3,
            metro_num: 7,
            q_sub: 6,
            snap_sub: 2,
            auto_quantize: false,
            follow_playhead: true,
            loop_tl: false,
            loop_mode: 1,
            loop_area_start: 24,
            loop_area_end: 192_000,
            master_vol: 100,
            monitor_on: false,
            midi_live: false,
            preview_on: false,
            preview_secs: 2.5,
            preview_tracks: vec![3],
            preview_track: None,
            preview_piano: true,
            preview_synth: "pad".into(),
            snap_on: false,
            vol_scale_v2: true,
            project_dir: "/tmp/projects".into(),
            rack_folders: vec!["/tmp/samples".into(), "/tmp/takes".into()],
            rack_collapsed: ["\u{1}kit-a".to_string()].into_iter().collect(),
            rack_dir_order: vec![RackDirOrder {
                folder: "/tmp/samples".into(),
                dirs: vec!["kick".into(), "snare".into()],
            }],
            rack_group_by_dir: true,
            rec_src: vec![[true, true, false], [false, false, true]],
            rec_prev: vec![true],
            value_binds: vec![ValueBind {
                target: "track.vol".into(),
                track: 1,
                bind: crate::midi::MidiBind {
                    ty: 1,
                    ch: 0,
                    d1: 7,
                },
                kind: 0,
                lo: 9,
                hi: 118,
            }],
            drum: Some(DrumSave {
                pads: vec![
                    DrumPadSave {
                        name: "Kick".into(),
                        asset: "/s/kick.wav".into(),
                        vel: 100,
                        muted: false,
                    },
                    DrumPadSave {
                        name: "Hat".into(),
                        asset: "".into(),
                        vel: 80,
                        muted: true,
                    },
                ],
                steps: 16,
                sub: 3,
                grid: vec![vec![0u8; 16], vec![90, 0, 0, 0]],
                track: 2,
            }),
            drum_kits: vec![vec![DrumPadSave {
                name: "Boom".into(),
                asset: "/s/boom.wav".into(),
                vel: 70,
                muted: false,
            }]],
            show_drums: true,
            show_master: false, // exercise the non-default round-trip
            fx_dir: "/tmp/effects".into(),
            track_chain: Vec::new(), // exercise the legacy track_fx/track_vst migration
            master_chain: Vec::new(),
            sc_send: Vec::new(),
            sc_recv_gain: Vec::new(),
            track_fx: vec![vec![TrackFxSave {
                stem: "template".into(),
                params: vec![0.5, 4.0],
            }]],
            trk_vol: vec![127, 100],
            trk_h: vec![120.0],
            trk_gain: vec![80, 60],
            trk_pan: vec![64, 20],
            track_synth: vec![None, Some("piano".into())],
            track_synth_params: vec![vec![], vec![0.2]],
            track_synth_states: vec![],
            track_synth_programs: vec![],
            track_synth_samples: vec![],
            track_bend_ranges: vec![],
            edo_n: crate::tune::EDO_DEFAULT_N,
            edo_root: crate::tune::EDO_DEFAULT_ROOT,
            vst_dirs: vec!["/tmp/vst".into()],
            track_vst: vec![
                None,
                Some(VstSave {
                    path: "/tmp/vst/thing.vst3".into(),
                    kind: "VST3".into(),
                    name: "Thing".into(),
                    params: vec![0.4],
                }),
            ],
            show_rack: false,
            show_mixer: true,
            show_midi: false,
            show_binds: true,
            side_wins: crate::config::SideWins {
                rack: [1.0, 2.0, 300.0, 400.0],
                binds: [0.0; 4],
                monitor: [0.0; 4],
                mixer: [5.0, 6.0, 250.0, 600.0],
                dock: [[0, 0, 0], [1, 1, 1], [1, 2, 0], [0, 1, 0]],
                prim_tab: [false, true, false, false],
                corners: crate::config::default_corners(),
            },
            dyn_docks: vec![crate::config::DynDock {
                kind: "chain:1".into(),
                dock: [1, 3, 0],
                rect: [4.0, 5.0, 440.0, 300.0],
                tab_act: true,
            }],
            theme: "light".into(),
            ..Default::default()
        };
        let s = serde_json::to_string(&cfg).unwrap();
        let back: Config = serde_json::from_str(&s).unwrap();
        assert_eq!(back.shortcuts, cfg.shortcuts);
        assert_eq!(back.midi, cfg.midi);
        assert_eq!(
            back.dyn_docks, cfg.dyn_docks,
            "v35 dynamic dock state round-trips"
        );
        assert!((back.gui_scale - 1.25).abs() < f32::EPSILON);
        assert!((back.latency_ms - 12.5).abs() < f32::EPSILON);
        assert_eq!(back.metro_bpm, 96);
        assert_eq!(back.metro_sub, 3);
        assert_eq!(back.metro_num, 7);
        assert_eq!(back.q_sub, 6);
        assert_eq!(back.snap_sub, 2);
        assert!(!back.monitor_on, "monitoring toggle round-trips");
        assert!(!back.auto_quantize && !back.loop_tl);
        assert!(back.follow_playhead);
        assert_eq!(back.project_dir, "/tmp/projects");
        assert_eq!(back.rack_folders, cfg.rack_folders);
        assert_eq!(back.ports_in, cfg.ports_in);
        assert_eq!(back.ports_out, cfg.ports_out);
        assert_eq!(back.ports_out_lr, cfg.ports_out_lr);
        assert_eq!(back.trk_vol, cfg.trk_vol);
        assert_eq!(back.vst_dirs, cfg.vst_dirs);
        assert_eq!(back.track_vst.len(), 2);
        let v = back.track_vst[1].clone().unwrap();
        assert_eq!(
            (v.path.as_str(), v.kind.as_str(), v.params.as_slice()),
            ("/tmp/vst/thing.vst3", "VST3", &[0.4f32][..])
        );
        assert_eq!(back.trk_gain, cfg.trk_gain);
        assert_eq!(back.trk_pan, cfg.trk_pan);
        assert!(!back.preview_on, "preview toggle round-trips");
        assert!(back.win_editor_embed, "W8b embed flag round-trips");
        assert!((back.preview_secs - 2.5).abs() < f32::EPSILON);
        assert_eq!(back.preview_tracks, vec![3], "preview track set round-trips");
        assert!(back.preview_piano, "piano pick round-trips");
        assert_eq!(back.preview_synth, "pad", "preview synth round-trips");
        assert!(!back.snap_on, "snap toggle round-trips");
        assert_eq!(back.fx_dir, "/tmp/effects");
        // v25: panel visibility + theme ride the config file.
        assert!(!back.show_rack && back.show_mixer && !back.show_midi);
        assert_eq!(back.theme, "light");
        assert_eq!(back.track_fx[0][0].stem, "template");
        assert_eq!(back.track_fx[0][0].params, vec![0.5, 4.0]);
    }

    /// v96 (sc-2): an OLD config file carrying the SCALAR `preview_track`
    /// still deserializes (skip_serializing only affects WRITING), and a
    /// new save carries the SET only — the legacy scalar is never
    /// re-emitted. (The scalar→set mapping itself is `preview_set_from_cfg`,
    /// pinned in ui::tests.)
    #[test]
    fn v96_config_scalar_preview_backcompat() {
        let old: Config = serde_json::from_str(r#"{"preview_track": 3}"#).unwrap();
        assert_eq!(old.preview_track, Some(3), "legacy scalar loads");
        assert!(old.preview_tracks.is_empty(), "no set in an old file");
        let new: Config = serde_json::from_str(r#"{"preview_tracks":[0,2]}"#).unwrap();
        assert_eq!(new.preview_tracks, vec![0, 2], "set field loads");
        let json = serde_json::to_string(&new).unwrap();
        assert!(json.contains("\"preview_tracks\":[0,2]"), "{json}");
        assert!(
            !json.contains("preview_track\""),
            "legacy scalar is never re-written: {json}"
        );
    }

    #[test]
    fn missing_fields_default_and_removed_fields_tolerated() {
        // An old config: removed fields (root_loops, q_metro) must be
        // ignored, new ones must land on their documented defaults.
        let back: Config =
            serde_json::from_str(r#"{"root_loops": 3, "q_metro": true, "unknown": 1}"#).unwrap();
        assert_eq!(back.q_sub, 4);
        assert_eq!(back.snap_sub, 4);
        assert!(
            back.auto_quantize,
            "recordings snap to the grid unless unticked"
        );
        assert!(back.loop_tl, "the timeline loops by default");
        assert!(back.preview_on, "asset preview is on by default");
        assert_eq!(back.preview_secs, 5.0, "default preview length is 5 s");
        // v25: an older config (no keys) = every panel visible, dark theme.
        assert!(back.show_rack && back.show_mixer && back.show_midi);
        assert_eq!(back.theme, "dark");
        assert!(back.midi.is_empty());
        assert!(back.shortcuts.is_empty());
        assert_eq!(back.master_vol, Config::default().master_vol, "a missing fader is the stock fader");
        // The struct defaults have their own code path: a missing or
        // quarantined file loads through `Config::default()`, not serde.
        assert!(Config::default().shortcuts.is_empty());
        assert_eq!(Config::default().q_sub, 4);
        // Per-track levels are #[serde(default)] — old configs load as empty
        // and App::new falls them back to 127 (vol) / 80 (gain) / 64 (pan).
        assert!(back.trk_vol.is_empty());
        assert!(back.trk_gain.is_empty());
        assert!(back.trk_pan.is_empty());
        assert!(back.ports_out_lr.is_empty());
        assert!(back.rack_folders.is_empty());
    }

    #[test]
    fn removed_midi_actions_become_reserved() {
        // A persisted binding naming an action this build removed must not
        // poison the whole config load. v255 adds the REAL retired-knob
        // shapes: the map-form `{"VolLoop":2}` a pre-v255 app actually
        // wrote (string names covered only the v0.2 casualties).
        let back: Config = serde_json::from_str(
            r#"{"midi":[{"action":"OdSelected","bind":{"ty":0,"ch":0,"d1":60}},
                       {"action":{"RecLoop":3},"bind":null},
                       {"action":{"VolLoop":2},"bind":{"ty":1,"ch":0,"d1":7}},
                       {"action":{"GainLoop":0},"bind":{"ty":1,"ch":0,"d1":8}},
                       {"action":{"PanLoop":15},"bind":{"ty":1,"ch":15,"d1":10}}]}"#
        )
        .expect("old action names still deserialize");
        assert_eq!(back.midi[0].action, MidiAction::Reserved);
        assert_eq!(back.midi[1].action, MidiAction::RecLoop(3));
        // v255: the sweep's trio landed in the same tombstone — the load
        // path (ui::load_midi_binds) drops these, never re-homes them.
        assert_eq!(back.midi[2].action, MidiAction::Reserved);
        assert_eq!(back.midi[3].action, MidiAction::Reserved);
        assert_eq!(back.midi[4].action, MidiAction::Reserved);
    }

    #[test]
    fn projects_dir_fallback() {
        let mut cfg = Config::default();
        assert!(cfg.projects_dir().ends_with("slooper-projects"));
        cfg.project_dir = "/srv/music".into();
        assert_eq!(cfg.projects_dir(), PathBuf::from("/srv/music"));
    }

    /// The config-flip workflow (hand-edited files) must not silently
    /// reset every field that is absent from the JSON.
    #[test]
    fn partial_config_keeps_defaults() {
        let cfg: Config = serde_json::from_str(
            r#"{"show_drums": true, "dyn_docks": [{"kind":"drums","dock":[1,1,1],"rect":[0.0,0.0,0.0,0.0]}]}"#,
        )
        .unwrap();
        assert!(cfg.show_drums, "present field honored");
        assert_eq!(cfg.dyn_docks.len(), 1, "seeded dynamic dock state");
        assert_eq!(cfg.theme, "dark", "absent fields at default");
        assert_eq!(cfg.n_tracks, Config::default().n_tracks);
    }

    /// v51: sampler key maps ride the config session and survive old
    /// files (missing field = empty, legacy rules).
    #[test]
    fn v51_sampler_maps_config_roundtrip() {
        let c = Config {
            sampler_maps: vec![Some(SamplerMapSave {
                slots: vec![SamplerSlotSave {
                    asset: "/x/kick.wav".into(),
                    root: 48,
                    vel: 127,
                }],
                mode: 1,
                xf_curve: 0, xf_custom_name: String::new(), xf_curves: Vec::new(),
            })],
            ..Default::default()
        };
        let s = serde_json::to_string(&c).unwrap();
        let back: Config = serde_json::from_str(&s).unwrap();
        let m = back.sampler_maps[0].as_ref().expect("map survives");
        assert_eq!((m.mode, m.slots.len(), m.slots[0].root), (1, 1, 48));
        assert_eq!(m.slots[0].asset, "/x/kick.wav");
    }

    /// v22 pin: plugin state chunks ride base64 through the JSON saves —
    /// xattr storage vanished silently on vfat/external drives, which is
    /// how plugin edits "went back to default" after closing the GUI.
    #[test]
    fn v22_b64_state_roundtrip() {
        let raw: Vec<u8> = (0..=255u8).cycle().take(1000).collect();
        let enc = b64_encode(&raw);
        assert!(
            !enc.contains('\n') && !enc.contains(' '),
            "state must survive as one JSON string"
        );
        assert_eq!(b64_decode(&enc).unwrap(), raw);
        assert_eq!(b64_encode(&[]), "");
        assert_eq!(b64_decode("").unwrap(), Vec::<u8>::new());
        assert!(
            b64_decode("!!!").is_none(),
            "garbage is rejected, not trusted"
        );
    }

    /// v23 pin: the editor crash-guard cache (path → (mtime, safe))
    /// rides the config file, so a plugin that crashes THIS display
    /// server stays on the parameter window across restarts — and an
    /// older config without the key still loads (empty cache = probe
    /// again, never ban from memory alone).
    #[test]
    fn v23_editor_probe_cache_roundtrip() {
        let mut cfg = Config::default();
        cfg.editor_probe
            .insert("/host/ADLplug.so".into(), (1_700_000_000, false));
        cfg.editor_probe
            .insert("/host/wolf-shaper.vst3".into(), (1_700_000_001, true));
        let json = serde_json::to_string(&cfg).unwrap();
        let back: Config = serde_json::from_str(&json).unwrap();
        assert_eq!(
            back.editor_probe.get("/host/ADLplug.so"),
            Some(&(1_700_000_000, false))
        );
        let old: Config = serde_json::from_str(r#"{"n_tracks":8}"#).unwrap();
        assert!(old.editor_probe.is_empty(), "pre-v23 config loads clean");
    }

    /// v34 pin (R3): CLAP rows persist kind "CLAP" AND the in-file plugin
    /// id; pre-CLAP project files (no field) must still deserialize.
    #[test]
    fn v34_chainsave_clap_carries_plugin_id() {
        let c = ChainSave::Vst {
            bypass: false,
            sc_srcs: Vec::new(),
            path: "/home/u/.clap/Camshaft.clap".into(),
            kind: "CLAP".into(),
            plugin_id: Some("com.azuriteid.camshaft.comppressor".into()),
            name: "CamComp".into(),
            params: vec![0.5],
            state: Some(b64_encode(b"F1 0.25")),
            program: None,
        };
        let j = serde_json::to_string(&c).unwrap();
        assert!(j.contains("\"CLAP\""), "{j}");
        let back: ChainSave = serde_json::from_str(&j).unwrap();
        match back {
            ChainSave::Vst {
                kind,
                plugin_id,
                state,
                ..
            } => {
                assert_eq!(kind, "CLAP");
                assert_eq!(
                    plugin_id.as_deref(),
                    Some("com.azuriteid.camshaft.comppressor")
                );
                assert_eq!(
                    state.as_deref().and_then(b64_decode),
                    Some(b"F1 0.25".to_vec())
                );
            }
            _ => panic!("variant lost"),
        }
        let old: ChainSave = serde_json::from_str(
            r#"{ "type": "vst", "path": "/x.vst3", "kind": "VST3", "name": "n",
                 "params": [], "state": null }"#,
        )
        .unwrap();
        match old {
            ChainSave::Vst { plugin_id, .. } => assert!(plugin_id.is_none()),
            _ => panic!("variant lost"),
        }
    }

    /// v22 pin: `ChainSave::Vst` persists the state chunk (project saves),
    /// and pre-v22 files without the key load as `None`.
    #[test]
    fn v22_chainsave_vst_state_roundtrip() {
        let c = ChainSave::Vst {
            bypass: false,
            sc_srcs: Vec::new(),
            plugin_id: None,
            path: "/host/thing.vst3".into(),
            kind: "VST3".into(),
            name: "Thing".into(),
            params: vec![0.25, 0.75],
            state: Some(b64_encode(b"plugin-chunk")),
            program: Some(3),
        };
        let j = serde_json::to_string(&c).unwrap();
        let back: ChainSave = serde_json::from_str(&j).unwrap();
        match back {
            ChainSave::Vst { state, params, .. } => {
                assert_eq!(
                    state.as_deref().and_then(b64_decode),
                    Some(b"plugin-chunk".to_vec())
                );
                assert_eq!(params, vec![0.25, 0.75]);
            }
            _ => panic!("variant lost"),
        }
        let old = r#"{"type":"vst","path":"/p","kind":"VST2","name":"","params":[0.5]}"#;
        match serde_json::from_str::<ChainSave>(old).unwrap() {
            ChainSave::Vst { state, .. } => assert!(state.is_none(), "old files load state=None"),
            _ => unreachable!(),
        }
    }

/// v62 R1/R3: the factory program rides ChainSave and the per-track
    /// synth table as an ADDITIVE serde key: round-trip keeps the value,
    /// legacy files (key absent) load as None/empty — no format bump.
    #[test]
    fn v62_program_config_serde() {
        let c = ChainSave::Vst {
            bypass: false,
            sc_srcs: Vec::new(),
            path: "/p/x.so".into(),
            kind: "VST2".into(),
            plugin_id: None,
            name: "x".into(),
            params: vec![0.5],
            state: None,
            program: Some(2),
        };
        let j = serde_json::to_string(&c).unwrap();
        assert!(j.contains("\"program\":2"), "{j}");
        match serde_json::from_str::<ChainSave>(&j).unwrap() {
            ChainSave::Vst { program, .. } => assert_eq!(program, Some(2), "round-trip"),
            _ => unreachable!(),
        }
        // Legacy shape: strip the key from the written JSON and reload.
        let mut v: serde_json::Value = serde_json::from_str(&j).unwrap();
        v.as_object_mut().unwrap().remove("program");
        match serde_json::from_str::<ChainSave>(&v.to_string()).unwrap() {
            ChainSave::Vst { program, .. } => assert_eq!(program, None, "old files load None"),
            _ => unreachable!(),
        }
        // The per-track synth table round-trips and loads empty when the
        // key is absent (App maps missing slots to -1 itself).
        let cfg = Config {
            track_synth_programs: vec![-1, 3],
            ..Default::default()
        };
        let j = serde_json::to_string(&cfg).unwrap();
        assert!(j.contains("\"track_synth_programs\":[-1,3]"), "table lands in JSON");
        let back: Config = serde_json::from_str(&j).unwrap();
        assert_eq!(back.track_synth_programs, vec![-1, 3]);
        let mut v: serde_json::Value = serde_json::from_str(&j).unwrap();
        v.as_object_mut().unwrap().remove("track_synth_programs");
        let old: Config = serde_json::from_str(&v.to_string()).unwrap();
        assert!(old.track_synth_programs.is_empty(), "old configs load empty");
    }

    /// v80 (TS-005): per-slot mute persists as an ADDITIVE key on both
    /// ChainSave shapes — round-trip keeps it; legacy files (key absent)
    /// load un-muted, no format bump.
    #[test]
    fn v80_bypass_serde_roundtrip() {
        let c = ChainSave::Vst {
            plugin_id: None,
            path: "/p/mute.vst3".into(),
            kind: "VST3".into(),
            name: "MuteMe".into(),
            params: vec![0.5],
            state: None,
            program: None,
            bypass: true,
            sc_srcs: Vec::new(),
        };
        let j = serde_json::to_string(&c).unwrap();
        assert!(j.contains("\"bypass\":true"), "muted lands in JSON: {j}");
        match serde_json::from_str::<ChainSave>(&j).unwrap() {
            ChainSave::Vst { bypass, .. } => assert!(bypass, "round-trip keeps the mute"),
            _ => unreachable!(),
        }
        // Legacy shape: strip the key — old files load un-muted.
        let mut v: serde_json::Value = serde_json::from_str(&j).unwrap();
        v.as_object_mut().unwrap().remove("bypass");
        match serde_json::from_str::<ChainSave>(&v.to_string()).unwrap() {
            ChainSave::Vst { bypass, .. } => assert!(!bypass, "old files load un-muted"),
            _ => unreachable!(),
        }
        let f = ChainSave::Fx {
            stem: "crush".into(),
            params: vec![],
            bypass: true,
            sc_srcs: Vec::new(),
            sc_duck_amount: 0.0,
            sc_last_amount: 0.0,
        };
        match serde_json::from_str::<ChainSave>(&serde_json::to_string(&f).unwrap()).unwrap() {
            ChainSave::Fx { bypass, .. } => assert!(bypass, "fx variant round-trips too"),
            _ => unreachable!(),
        }
    }

    #[test]
    fn v1214_host_key_duck_additive_chain_save() {
        let old = serde_json::json!({"type":"fx", "stem":"overdrive", "sc_srcs":[7]});
        let saved: ChainSave = serde_json::from_value(old.clone()).unwrap();
        let off = serde_json::to_value(saved).unwrap();
        assert!(off.get("sc_duck_amount").is_none(), "legacy off stays sparse");

        let mut on = old;
        on["sc_duck_amount"] = 0.625.into();
        let saved: ChainSave = serde_json::from_value(on).unwrap();
        let serialized = serde_json::to_value(saved).unwrap();
        assert_eq!(serialized["sc_duck_amount"], 0.625, "preserve the slot amount");
        assert_eq!(serialized["sc_srcs"], serde_json::json!([7]));
    }

    /// v189 (MIX-SC-1): the per-consumer sidechain source list persists
    /// as an ADDITIVE key on BOTH ChainSave shapes — round-trip keeps it,
    /// legacy files (key absent) load EMPTY (= the bit-exact legacy
    /// track-level feed), no format bump. The mask<->list helpers own
    /// the wire shape (sorted indices, out-of-domain entries dropped).
    #[test]
    fn v189_sc_srcs_serde_roundtrip() {
        let c = ChainSave::Vst {
            plugin_id: None,
            path: "/p/sc.vst3".into(),
            kind: "VST3".into(),
            name: "ScPick".into(),
            params: vec![],
            state: None,
            program: None,
            bypass: false,
            sc_srcs: vec![2, 7, 127],
        };
        let j = serde_json::to_string(&c).unwrap();
        assert!(j.contains("\"sc_srcs\":[2,7,127]"), "pick lands in JSON: {j}");
        match serde_json::from_str::<ChainSave>(&j).unwrap() {
            ChainSave::Vst { sc_srcs, .. } => assert_eq!(sc_srcs, vec![2, 7, 127], "round-trip"),
            _ => unreachable!(),
        }
        // Legacy shape: strip the key — old files load empty.
        let mut v: serde_json::Value = serde_json::from_str(&j).unwrap();
        v.as_object_mut().unwrap().remove("sc_srcs");
        match serde_json::from_str::<ChainSave>(&v.to_string()).unwrap() {
            ChainSave::Vst { sc_srcs, .. } => assert!(sc_srcs.is_empty(), "old files load empty"),
            _ => unreachable!(),
        }
        let f = ChainSave::Fx {
            stem: "crush".into(),
            params: vec![],
            bypass: false,
            sc_srcs: vec![0, 40],
            sc_duck_amount: 0.0,
            sc_last_amount: 0.0,
        };
        match serde_json::from_str::<ChainSave>(&serde_json::to_string(&f).unwrap()).unwrap() {
            ChainSave::Fx { sc_srcs, .. } => assert_eq!(sc_srcs, vec![0, 40], "fx variant too"),
            _ => unreachable!(),
        }
        // The helpers own the wire shape: mask -> sorted list -> mask,
        // full domain, and out-of-domain entries (>= 128) drop at load.
        let m = (1u128 << 0) | (1u128 << 7) | (1u128 << 127);
        assert_eq!(sc_srcs_from_mask(m), vec![0, 7, 127]);
        assert_eq!(sc_srcs_to_mask(&sc_srcs_from_mask(m)), m);
        assert_eq!(sc_srcs_to_mask(&[3, 128, 200]), 1u128 << 3, "junk indices drop");
        assert_eq!(sc_srcs_from_mask(0).len(), 0, "empty mask = legacy feed");
    }

    /// v103 (card t_62c5a14e): the per-track bend-range table is
    /// additive-serializable — old files (key absent) load clean and the
    /// app fills its default; an EXPLICIT 0 (= bend off) never collapses.
    #[test]
    fn v103_bend_ranges_persist_config() {
        let legacy: Config = serde_json::from_str("{}").unwrap();
        assert!(
            legacy.track_bend_ranges.is_empty(),
            "old config files load with the table absent"
        );
        let c = Config {
            track_bend_ranges: vec![0, 5, 12],
            ..Config::default()
        };
        let back: Config =
            serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        assert_eq!(
            back.track_bend_ranges,
            vec![0, 5, 12],
            "explicit 0 (off) survives byte-exact"
        );
    }

    // v164 (card t_0c73850c): the tuning pair round-trips through the
    // serialized Config, and a pre-v164 file (keys stripped) defaults to
    // standard 12-EDO / root C4 — old files keep loading bit-identically.
    #[test]
    fn v164_config_edo_roundtrip_and_legacy_default() {
        let cfg = Config {
            edo_n: 53,
            edo_root: 69,
            ..Config::default()
        };
        let s = serde_json::to_string(&cfg).unwrap();
        let back: Config = serde_json::from_str(&s).unwrap();
        assert_eq!((back.edo_n, back.edo_root), (53, 69));
        let mut j: serde_json::Value = serde_json::from_str(&s).unwrap();
        j.as_object_mut().unwrap().remove("edo_n");
        j.as_object_mut().unwrap().remove("edo_root");
        let legacy: Config = serde_json::from_str(&j.to_string()).unwrap();
        assert_eq!(
            (legacy.edo_n, legacy.edo_root),
            (crate::tune::EDO_DEFAULT_N, crate::tune::EDO_DEFAULT_ROOT),
            "pre-v164 file defaults to standard tuning"
        );
    }

    // v1055 (card t_fbce4948): the A4 reference round-trips through the
    // serialized Config, and a pre-v1055 file (key stripped) defaults to
    // the 440 standard — old files keep loading bit-identically.
    #[test]
    fn v1055_ref_config_roundtrip_and_legacy_default() {
        let cfg = Config {
            a4_ref: 432.0,
            ..Config::default()
        };
        let s = serde_json::to_string(&cfg).unwrap();
        assert!(s.contains("\"a4_ref\":432.0"), "the key is written: {s}");
        let back: Config = serde_json::from_str(&s).unwrap();
        assert_eq!(back.a4_ref.to_bits(), 432.0f64.to_bits());
        let mut j: serde_json::Value = serde_json::from_str(&s).unwrap();
        j.as_object_mut().unwrap().remove("a4_ref");
        let legacy: Config = serde_json::from_str(&j.to_string()).unwrap();
        assert_eq!(
            legacy.a4_ref.to_bits(),
            crate::tune::A4_DEFAULT_HZ.to_bits(),
            "pre-v1055 file defaults to the 440 standard"
        );
    }

    #[test]
    fn v181_cfg_save_overwrite_never_warn_roundtrip() {
        // v181 (TS-025 R3): the save-as overwrite never-warn latch —
        // serde-default = warn ON for old files; the choice round-trips.
        let legacy: Config = serde_json::from_str("{}").unwrap();
        assert!(
            !legacy.save_overwrite_never_warn,
            "absence = warn (popup ON)"
        );
        let c = Config {
            save_overwrite_never_warn: true,
            ..Config::default()
        };
        let j = serde_json::to_string(&c).unwrap();
        assert!(
            j.contains("\"save_overwrite_never_warn\":true"),
            "the key is written"
        );
        let back: Config = serde_json::from_str(&j).unwrap();
        assert!(
            back.save_overwrite_never_warn,
            "the choice survives save+reload"
        );
    }

    #[test]
    fn v170_cfg_lane_rm_never_warn_roundtrip() {
        // AC R3 (config layer): serde-default = warn ON for old files;
        // the latched choice round-trips through the real config schema.
        let legacy: Config = serde_json::from_str("{}").unwrap();
        assert!(!legacy.lane_rm_never_warn, "absence = warn (popup ON)");
        let c = Config { lane_rm_never_warn: true, ..Config::default() };
        let j = serde_json::to_string(&c).unwrap();
        assert!(j.contains("\"lane_rm_never_warn\":true"), "the key is written");
        let back: Config = serde_json::from_str(&j).unwrap();
        assert!(back.lane_rm_never_warn, "the choice survives save+reload");
    }

    #[test]
    fn v172_cfg_edo_packs_roundtrip_and_legacy_default() {
        // AC R3 (config layer): the EDO -> pack-name bindings persist with
        // settings; pre-v172 files (no key) simply have no bindings.
        let legacy: Config = serde_json::from_str("{}").unwrap();
        assert!(legacy.edo_packs.is_empty(), "absence = no pack anywhere");
        let mut packs = std::collections::BTreeMap::new();
        packs.insert(24u32, "Half-Tones".to_owned());
        packs.insert(53u32, "bos-12".to_owned());
        let c = Config { edo_packs: packs.clone(), ..Config::default() };
        let j = serde_json::to_string(&c).unwrap();
        assert!(j.contains("\"edo_packs\""), "the key is written");
        let back: Config = serde_json::from_str(&j).unwrap();
        assert_eq!(back.edo_packs, packs, "integer keys survive the JSON string-key round-trip");
    }

    #[test]
    fn v193_map_save_json_doc_layout_and_legacy_migration() {
        // Acceptance R2 (serialization half): the SAMPLER-XFADE § 4
        // example JSON parses field-for-field into SamplerMapSave.
        use crate::xfcurve::XF_CUSTOM_ID;
        let j = r#"{"slots":[],"mode":1,"xf_curve":255,
            "xf_custom_name":"soft hold",
            "xf_curves":[{"name":"soft hold",
                "nodes":[{"t":0.0,"v":0.0,"c":0.0},
                         {"t":0.62,"v":0.25,"c":0.8},
                         {"t":1.0,"v":1.0,"c":0.0}]}]}"#;
        let m: SamplerMapSave = serde_json::from_str(j).unwrap();
        assert_eq!((m.xf_curve, m.xf_custom_name.as_str()), (XF_CUSTOM_ID, "soft hold"));
        assert_eq!(m.xf_curves.len(), 1);
        assert_eq!(m.xf_curves[0].name, "soft hold");
        let nodes = &m.xf_curves[0].nodes;
        assert_eq!(nodes.len(), 3);
        assert_eq!((nodes[1].t, nodes[1].v, nodes[1].c), (0.62, 0.25, 0.8));
        // Active resolution (§ 4: the id names the KIND, the name the
        // ENTRY): custom + resolving name -> the table...
        assert_eq!(m.xf_active_nodes().len(), 3);
        // ...a dangling name -> EMPTY (degrade to linear at eval, § 4)...
        let mut d = m.clone();
        d.xf_custom_name = "gone".into();
        assert!(d.xf_active_nodes().is_empty(), "dangling custom name = no table");
        // ...and a built-in selection never exposes a table.
        let mut b = m.clone();
        b.xf_curve = 1;
        assert!(b.xf_active_nodes().is_empty());
        // Migration pin (acceptance R2): an OLD project JSON (no XF
        // fields at all) loads at defaults, and the empty new fields are
        // NEVER serialized — v188-era saves round-trip byte-shaped,
        // Project VERSION stays 3 (field-additive idiom, § 4).
        let legacy: SamplerMapSave = serde_json::from_str(r#"{"slots":[],"mode":1}"#).unwrap();
        assert_eq!((legacy.xf_curve, legacy.xf_custom_name.as_str()), (0, ""));
        assert!(legacy.xf_curves.is_empty());
        let j2 = serde_json::to_string(&legacy).unwrap();
        assert!(!j2.contains("xf_custom_name") && !j2.contains("xf_curves"),
            "skip_serializing_if keeps old saves byte-shaped: {j2}");
        // Full-library round-trip (names, nodes, curvatures all survive).
        let back: SamplerMapSave = serde_json::from_str(&serde_json::to_string(&m).unwrap()).unwrap();
        assert_eq!(back, m);
    }

    #[test]
    fn v193_library_selection_law() {
        // Acceptance R2 (API half): add / list / rename / delete on the
        // map record + the § 5 selection laws — rename FOLLOWS the
        // selection, delete of the selected entry falls back to linear.
        use crate::xfcurve::XfNode;
        let n3 = || {
            vec![
                XfNode { t: 0.0, v: 0.0, c: 0.0 },
                XfNode { t: 0.5, v: 0.9, c: 0.0 },
                XfNode { t: 1.0, v: 1.0, c: 0.0 },
            ]
        };
        let mut m = SamplerMapSave { mode: 1, ..Default::default() };
        assert_eq!(m.add_xf_curve("sweep", n3()), "sweep");
        assert_eq!(m.add_xf_curve("sweep", n3()), "sweep 2", "collision suffix loop");
        assert_eq!(m.xf_curve_names(), vec!["sweep", "sweep 2"]);
        // Selection pair (id 255 + name); dangling selects change nothing.
        assert!(!m.select_xf_curve("nope"));
        assert_eq!((m.xf_curve, m.xf_custom_name.as_str()), (0, ""));
        assert!(m.select_xf_curve("sweep 2"));
        assert_eq!((m.xf_curve, m.xf_custom_name.as_str()), (255, "sweep 2"));
        assert_eq!(m.xf_active_nodes().len(), 3);
        // Rename goes through sanitize ('/' -> '-') and the selection
        // follows in the SAME operation — rename can never strand it.
        assert_eq!(m.rename_xf_curve("sweep 2", "s/2").as_deref(), Some("s-2"));
        assert_eq!((m.xf_curve, m.xf_custom_name.as_str()), (255, "s-2"));
        assert_eq!(m.xf_active_nodes().len(), 3, "selection still resolves after rename");
        // Renaming an entry that is NOT selected leaves the selection.
        assert_eq!(m.rename_xf_curve("sweep", "wide").as_deref(), Some("wide"));
        assert_eq!(m.xf_custom_name, "s-2");
        assert_eq!(m.rename_xf_curve("nope", "x"), None);
        // Delete an unselected entry: selection untouched.
        assert!(m.delete_xf_curve("wide"));
        assert_eq!((m.xf_curve, m.xf_custom_name.as_str()), (255, "s-2"));
        // Delete the SELECTED entry: falls back to linear (id 0) + the
        // name clears (§ 5 — the caller owns the status echo).
        assert!(m.delete_xf_curve("s-2"));
        assert_eq!((m.xf_curve, m.xf_custom_name.as_str()), (0, ""));
        assert!(m.xf_active_nodes().is_empty());
        assert!(!m.delete_xf_curve("s-2"), "double delete = false");
        assert_eq!(m.xf_curve_names(), Vec::<&str>::new());
    }

    #[test]
    fn v273_config_legacy_vel_view_keys_ignored() {
        // v273 (t_001da578) migration law: the v266 view-RANGE fields are
        // RETIRED (the velocity view is ALWAYS 0-127; the lane height —
        // v271 — is the only configuration). An OLD config carrying the
        // retired keys must load clean (serde ignores unknown fields),
        // and Default must no longer write them.
        let c: Config =
            serde_json::from_str(r#"{"vel_view_lo":40,"vel_view_hi":110}"#).unwrap();
        assert_eq!(
            c.vel_lane_h,
            default_vel_lane_h(),
            "the retired keys change nothing else"
        );
        let tree = serde_json::to_value(Config::default()).unwrap();
        assert!(
            tree.get("vel_view_lo").is_none(),
            "Default must not write the retired keys"
        );
        assert!(
            tree.get("vel_view_hi").is_none(),
            "Default must not write the retired keys"
        );
    }

    #[test]
    fn v268_config_nb_draw_mode_serde_defaults() {
        // v268 (t_91a42416): an OLD config without the draw-mode key
        // loads CONTINUOUS (the pre-v268 behaviour — the
        // byte-identical-default promise at the storage layer); the mode
        // round-trips through serde.
        let c: Config = serde_json::from_str("{}").unwrap();
        assert_eq!(c.nb_draw_mode, 0, "missing key = continuous");
        let c2: Config = serde_json::from_str(r#"{"nb_draw_mode":1}"#).unwrap();
        assert_eq!(c2.nb_draw_mode, 1, "simple round-trips");
        let tree = serde_json::to_value(Config::default()).unwrap();
        assert_eq!(tree["nb_draw_mode"], 0, "Default writes continuous");
    }

    #[test]
    fn v271_config_vel_lane_h_serde_defaults() {
        // v271 (t_e1e33b3c): an OLD config without the lane-height key
        // loads the pre-v271 lane height (the byte-identical-default
        // promise at the storage layer — the v127 law is untouched until
        // the user resizes); the EXACT user geometry round-trips through
        // serde (the t_66272336 dock-geometry lesson).
        let c: Config = serde_json::from_str("{}").unwrap();
        assert_eq!(c.vel_lane_h, 30.0, "missing key = the pre-v271 lane height");
        let c2: Config = serde_json::from_str(r#"{"vel_lane_h":47.5}"#).unwrap();
        assert_eq!(c2.vel_lane_h, 47.5, "user height round-trips exactly");
        let tree = serde_json::to_value(Config::default()).unwrap();
        assert_eq!(tree["vel_lane_h"], 30.0, "Default writes the lane home");
    }

    // ── v391 (custom snap fractions 2/4, card t_d0a73f9f) ─────────────────

    /// R1: a Config carrying presets + custom picks round-trips exactly —
    /// serde is faithful (the stored law is applied at the App load/save
    /// boundaries, not inside serde); the App-level quit/relaunch chain is
    /// pinned in ui::tests::v391_custom_selection_survives_relaunch.
    #[test]
    fn v391_config_roundtrip_presets_and_selection() {
        let c = Config {
            snap_custom_presets: vec![32, 7, 16, 7, 0, 2048],
            snap_custom: Some(32),
            q_custom: Some(7),
            auto_snap_custom: Some(16),
            q_sub: 6,
            snap_sub: 2,
            ..Default::default()
        };
        let j = serde_json::to_string(&c).unwrap();
        let back: Config = serde_json::from_str(&j).unwrap();
        assert_eq!(back.snap_custom_presets, c.snap_custom_presets, "list rides as written");
        assert_eq!(back.snap_custom, Some(32));
        assert_eq!(back.q_custom, Some(7));
        assert_eq!(back.auto_snap_custom, Some(16));
        assert_eq!(back.q_sub, 6);
        assert_eq!(back.snap_sub, 2);
        // Defaults carry NOTHING (additive field law).
        let d = Config::default();
        assert!(d.snap_custom_presets.is_empty());
        assert_eq!(d.snap_custom, None);
        assert_eq!(d.q_custom, None);
        assert_eq!(d.auto_snap_custom, None);
    }

    /// R1 (golden OLD config): a file written by pre-v391 code — the
    /// current Default minus the four new keys — loads with EMPTY presets,
    /// NO custom picks and the SAME built-in selections. The removal is
    /// asserted so the golden is provably the old shape.
    #[test]
    fn v391_config_golden_old_loads_unchanged() {
        let base = Config {
            q_sub: 6,
            snap_sub: 2,
            auto_snap_sub: 4,
            metro_bpm: 140,
            ..Default::default()
        };
        let mut tree = serde_json::to_value(&base).unwrap();
        let obj = tree.as_object_mut().unwrap();
        for k in [
            "snap_custom_presets",
            "snap_custom",
            "q_custom",
            "auto_snap_custom",
        ] {
            assert!(obj.remove(k).is_some(), "golden must carry {k} before removal");
        }
        let old_json = serde_json::to_string(&tree).unwrap();
        let back: Config = serde_json::from_str(&old_json).unwrap();
        assert!(back.snap_custom_presets.is_empty(), "old file: no presets");
        assert_eq!(back.snap_custom, None);
        assert_eq!(back.q_custom, None);
        assert_eq!(back.auto_snap_custom, None);
        // Same selection as the file carried...
        assert_eq!(back.q_sub, 6);
        assert_eq!(back.snap_sub, 2);
        assert_eq!(back.auto_snap_sub, 4);
        assert_eq!(back.metro_bpm, 140);
        // ...resolving to the same built-in denominators (4*steps).
        assert_eq!(resolve_snap_denom(back.q_sub, None, &[]), 24);
        assert_eq!(resolve_snap_denom(back.snap_sub, None, &[]), 8);
        assert_eq!(resolve_snap_denom(back.auto_snap_sub, None, &[]), 16);
    }

    /// R2: the stored law — drop out-of-range (1..=1024), dedupe, sort
    /// ascending, cap at SNAP_CUSTOM_CAP (smallest denominators win).
    /// Total on empty and garbage input.
    #[test]
    fn v391_normalize_dedupe_sort_cap() {
        assert_eq!(SNAP_CUSTOM_CAP, 32, "the stated cap");
        assert!(normalize_snap_presets(&[]).is_empty());
        // invalid dropped (0, >1024, u32::MAX), dupes collapsed, ascending:
        assert_eq!(
            normalize_snap_presets(&[32, 4, 32, 0, 1025, 16, 1024, 9, 9, u32::MAX]),
            vec![4, 9, 16, 32, 1024]
        );
        // boundary values survive:
        assert_eq!(normalize_snap_presets(&[1, 1024]), vec![1, 1024]);
        // cap: 40 valid distinct -> the 32 SMALLEST win, descending input too:
        let n = normalize_snap_presets(&(1..=40).collect::<Vec<u32>>());
        assert_eq!(n.len(), SNAP_CUSTOM_CAP);
        assert_eq!(n, (1..=32).collect::<Vec<u32>>());
        assert_eq!(
            normalize_snap_presets(&(1..=40).rev().collect::<Vec<u32>>()),
            (1..=32).collect::<Vec<u32>>()
        );
    }

    /// R2: total resolution — built-in rows map to 4*steps; a stored
    /// out-of-table steps (hand-edited config) falls back to the default
    /// grid row (the sub_idx law); a custom pick resolves ONLY as a live
    /// preset member. Nothing dangles.
    #[test]
    fn v391_resolve_total_no_dangling() {
        // built-ins: steps -> whole-note denominator (the slice-a law).
        for (steps, den) in [(1u32, 4u32), (2, 8), (3, 12), (4, 16), (6, 24), (8, 32)] {
            assert_eq!(resolve_snap_denom(steps, None, &[]), den, "1/{den}");
        }
        // out-of-table stored steps -> default grid row (4 -> 1/16):
        for bad in [0u32, 5, 7, 99, u32::MAX] {
            assert_eq!(resolve_snap_denom(bad, None, &[]), 16, "steps {bad}");
        }
        // a live custom member wins:
        let presets = vec![7, 32];
        assert_eq!(resolve_snap_denom(4, Some(32), &presets), 32);
        assert_eq!(resolve_snap_denom(4, Some(7), &presets), 7);
        // dangling / invalid picks fall back to the built-in:
        assert_eq!(resolve_snap_denom(6, Some(99), &presets), 24);
        assert_eq!(resolve_snap_denom(6, Some(0), &presets), 24);
        assert_eq!(resolve_snap_denom(6, Some(1025), &presets), 24);
        assert_eq!(resolve_snap_denom(6, Some(32), &[]), 24, "empty preset list");
        // valid_snap_custom is the same law at the Option layer:
        assert_eq!(valid_snap_custom(Some(7), &presets), Some(7));
        assert_eq!(valid_snap_custom(Some(8), &presets), None);
        assert_eq!(valid_snap_custom(Some(0), &presets), None);
        assert_eq!(valid_snap_custom(Some(1025), &presets), None);
        assert_eq!(valid_snap_custom(None, &presets), None);
    }
}
