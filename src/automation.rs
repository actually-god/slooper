//! Automation assets: an absolute-value curve bound to a named target.
//!
//! An *automation asset* is the third asset kind next to audio and MIDI.
//! Conceptually it is one curve: nodes at (time, value) with a per-segment
//! curvature, plus a *target id* naming the control the curve drives
//! (`"track.vol"`, `"track.pan"`, `"synth:3"`, `"fx:1:2"`, `"master.tempo"`,
//! …). The asset itself stores NO track number — when a clip references the
//! asset, the curve acts on the track the CLIP sits in, so one saved asset
//! automates track 3 gain in one place and track 1 gain somewhere else
//! (the v0.11 requirement).
//!
//! Values are ABSOLUTE in the target's own unit (linear volume 0..2, pan
//! −1..+1, plugin parameters in the normalized 0..1 domain that the plugin
//! itself publishes through `getParameterDescription` — the documented,
//! host-visible value system), never percentages of a recent range.
//!
//! The evaluation function is allocation-free and f32-only so the realtime
//! thread can call it per block.

use serde::{Deserialize, Serialize};

/// v27: the v11 segment shapes, kept ONLY to load old `.slauto` files.
/// They collapse into the continuous [`Node::c`] curvature on load.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum LegacyShape {
    Linear,
    Smooth,
    Slow,
    Fast,
}

fn legacy_c(s: LegacyShape) -> f32 {
    match s {
        LegacyShape::Linear => 0.0,
        // The old symmetric S had no exact member of the curvature family;
        // a mild positive curve is the closest feel.
        LegacyShape::Smooth => 0.5,
        // c = ±1 ARE the old cubics exactly (see `warp`).
        LegacyShape::Slow => 1.0,
        LegacyShape::Fast => -1.0,
    }
}

/// One control point of the curve. `t` is a SAMPLE position inside the
/// asset (0 .. len_samples); `v` is the absolute target value.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Node {
    pub t: i64,
    pub v: f32,
    /// v27: CURVATURE of the segment LEADING INTO this node (from the
    /// previous one), one continuous value in −1..=1 — the ONE stored
    /// curvature truth every widget edits:
    /// * `0`  — straight line,
    /// * `+`  — fast away from the previous node, SOFT ARRIVAL here
    ///   (c = +1 is the old `Slow` cubic exactly),
    /// * `−`  — soft away from the previous node, RUSHING ARRIVAL here
    ///   (c = −1 is the old `Fast` cubic exactly).
    ///
    /// v264 (card t_0dc36e26) AMENDS the v27 ruling "a continuous dial
    /// INSTEAD OF A MODE MENU": users want a discrete curve TYPE as well
    /// as the amount. The storage stays this single continuous value —
    /// the bottom strip of the automation manager (and the piano-roll
    /// point strip) offers the named [`CURVE_TYPES`] presets at EXACTLY
    /// the c values above, the double-click cycles the same three, and
    /// the wheel over a node — hover, or HOLDING it — edits the amount
    /// live (0.1 per notch, clamp −1..=1). The menu overrules v27's
    /// "no menu" wording, never the storage model.
    #[serde(default, skip_serializing_if = "is_zero_c")]
    pub c: f32,
}

fn is_zero_c(c: &f32) -> bool {
    *c == 0.0
}

/// Wire format: accepts the new `c` and migrates legacy `s` shapes.
#[derive(Deserialize)]
struct NodeWire {
    t: i64,
    v: f32,
    #[serde(default)]
    c: Option<f32>,
    #[serde(default)]
    s: Option<LegacyShape>,
}

impl<'de> Deserialize<'de> for Node {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let w = NodeWire::deserialize(deserializer)?;
        Ok(Node {
            t: w.t,
            v: w.v,
            c: w.c.or(w.s.map(legacy_c)).unwrap_or(0.0).clamp(-1.0, 1.0),
        })
    }
}

/// A saved automation asset: target + curve. Stored as one `.slauto` JSON
/// file in a rack folder, listed in the rack's AUTOMATION section.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Automation {
    /// Target id, e.g. `"track.vol"` (see `describe_target`).
    pub target: String,
    /// Curve duration in samples at the project rate.
    pub len_samples: i64,
    /// Nodes sorted by `t` (invariant maintained by `normalize`).
    pub nodes: Vec<Node>,
}

impl Automation {
    /// Flat asset: constant `v` for `len` samples (start/end nodes).
    pub fn flat(target: impl Into<String>, v: f32, len: i64) -> Automation {
        let len = len.max(1);
        Automation {
            target: target.into(),
            len_samples: len,
            nodes: vec![Node { t: 0, v, c: 0.0 }, Node { t: len, v, c: 0.0 }],
        }
    }

    /// Sort nodes, clamp times into range and guarantee at least two nodes.
    pub fn normalize(&mut self, min_t: i64, max_v: f32) {
        self.len_samples = self.len_samples.max(1);
        for n in self.nodes.iter_mut() {
            n.t = n.t.clamp(0, self.len_samples);
            if max_v.is_finite() {
                n.v = n.v.clamp(-max_v, max_v);
            }
        }
        self.nodes.sort_by_key(|n| n.t);
        self.nodes.dedup_by(|a, b| a.t == b.t);
        if self.nodes.is_empty() {
            self.nodes.push(Node {
                t: 0,
                v: 0.0,
                c: 0.0,
            });
        }
        if self.nodes.len() == 1 {
            let v = self.nodes[0].v;
            self.nodes.push(Node {
                t: self.len_samples,
                v,
                c: 0.0,
            });
        }
        if self.nodes[0].t != 0 {
            let v = self.nodes[0].v;
            self.nodes.insert(0, Node { t: 0, v, c: 0.0 });
        }
        let _ = (min_t, max_v);
    }

    /// Evaluate the curve at sample offset `t` (clamped to the asset).
    /// O(n) over a handful of nodes — realtime-safe, allocation-free.
    pub fn eval(&self, t: i64) -> f32 {
        let nodes = &self.nodes;
        if nodes.is_empty() {
            return 0.0;
        }
        let t = t.clamp(0, self.len_samples);
        // First node at or after t.
        let hi = match nodes.binary_search_by(|n| n.t.cmp(&t)) {
            Ok(i) => return nodes[i].v,
            Err(i) => i,
        };
        if hi == 0 {
            return nodes[0].v;
        }
        if hi >= nodes.len() {
            return nodes[nodes.len() - 1].v;
        }
        let a = nodes[hi - 1];
        let b = nodes[hi];
        let span = (b.t - a.t).max(1) as f64;
        let u = ((t - a.t) as f64 / span).clamp(0.0, 1.0) as f32;
        let k = warp(b.c, u);
        a.v + (b.v - a.v) * k
    }

    /// The value this curve gives its target at timeline position `pos` when it
    /// plays in `clip`; `None` before the clip. The one rule for playback and
    /// export ([`clip_source_pos`]: window, repeat, hold after the end).
    /// v3090: a stretched clip plays the same part of the curve, slower or
    /// faster. Only the time read here scales; the nodes and the curve's
    /// length are shared with its other clips and stay as they are.
    pub fn in_clip(&self, clip: &crate::arrange::Clip, pos: i64) -> Option<f32> {
        let (mut cut, mut win, mut off) = (clip.cut, clip.play_len, pos - clip.pos as i64);
        if !clip.stretch.is_identity() && off >= 0 && self.len_samples > 0 {
            off = i64::try_from(clip.stretch.to_source(off as u64)).unwrap_or(i64::MAX);
            let (c, w) = self.stretched_window(clip);
            (cut, win) = (c, Some(w));
        }
        clip_source_pos(self.len_samples, cut, win, off).map(|t| self.eval(t))
    }

    /// v3090: first source sample and number of source samples a stretched clip
    /// plays. Splits round the cut, so a clip that should stop at the curve's
    /// end can come out a few samples past it; it would start over and hold the
    /// FIRST value from there on. Such a sliver is no repeat: stop at the end.
    fn stretched_window(&self, clip: &crate::arrange::Clip) -> (u64, u64) {
        const SLIVER: u64 = 16;
        let (len, cut) = (self.len_samples as u64, clip.cut);
        let win = clip.play_len.map_or(clip.avail(len), |w| clip.stretch.to_source(w));
        let end = cut.saturating_add(win);
        // The last time the curve ends inside the window.
        let turn = end - end % len;
        if turn == 0 || end - turn > SLIVER.max(clip.stretch.to_source(1)) {
            (cut, win)
        } else if turn > cut {
            (cut, turn - cut)
        } else {
            (turn - 1, 1)
        }
    }

    /// v2950: make `clip` play `window` samples by giving the CURVE more time,
    /// instead of repeating it. Returns the longer curve, with every node where
    /// it was and the last value held until a node is added, and the clip open
    /// to the curve's new end. `None` = nothing to extend: the window fits the
    /// curve as it is, or the clip already plays past its end, which is a loop.
    ///
    /// Other clips of the same asset see the longer curve too. One with no
    /// `play_len` keeps its old window with `Some(avail)`; one that loops would
    /// change its period, so it needs the curve in an asset of its own.
    pub fn extended(&self, clip: &crate::arrange::Clip, window: u64) -> Option<(Automation, crate::arrange::Clip)> {
        let avail = clip.avail(u64::try_from(self.len_samples).ok()?);
        if avail == 0 || window <= avail || clip.play_len.is_some_and(|l| l > avail) {
            return None;
        }
        let len_samples = i64::try_from(clip.cut.checked_add(window)?).ok()?;
        Some((Automation { len_samples, ..self.clone() }, crate::arrange::Clip { play_len: None, ..*clip }))
    }

    /// Value the target would hold at timeline position `pos` for a clip at
    /// `clip_pos` covering `play_len` source samples from `cut`, looping
    /// the curve with period `len_samples` (R4 semantics: the clip window
    /// CLIPS the asset, never stretches it).
    #[allow(dead_code)] // the R4 semantics pin reads it (v345: was pub)
    fn eval_at(&self, clip_pos: i64, pos: i64, cut: i64, play_len: i64) -> f32 {
        let rel = pos.saturating_sub(clip_pos).saturating_add(cut);
        let local = if self.len_samples.max(1) == 0 {
            0
        } else {
            rel % self.len_samples.max(1)
        };
        let _ = play_len;
        self.eval(local)
    }

    /// JSON encoding written to `.slauto` files.
    pub fn to_json(&self) -> Result<String, String> {
        serde_json::to_string_pretty(self).map_err(|e| e.to_string())
    }
    pub fn from_json(s: &str) -> Result<Automation, String> {
        serde_json::from_str(s).map_err(|e| e.to_string())
    }
}

/// Segment warp: map the linear `u` through a node's continuous curvature
/// `c` (−1..=1, see [`Node::c`]). Endpoints are exact and the curve is
/// monotonic for every `c`; c = ±1 are the legacy Slow/Fast cubics exactly,
/// c = 0 is the identity.
pub fn warp(c: f32, u: f32) -> f32 {
    warp_wide(c.clamp(-1.0, 1.0), u)
}

/// The one warp body, over the WIDE range −2..=+2 that only piano-roll
/// pitch curves use (`NBPt::c`; automation goes through [`warp`]).
/// Up to |c| = 1 the exponent is `1 + 2|c|`. From 1 to 2 it grows
/// geometrically from 3 to 384, so ±2 is a near-instant change.
pub fn warp_wide(c: f32, u: f32) -> f32 {
    let u = u.clamp(0.0, 1.0);
    let c = c.clamp(-2.0, 2.0);
    let m = c.abs();
    let e = if m <= 1.0 { 1.0 + 2.0 * m } else { 3.0 * (7.0 * (m - 1.0)).exp2() };
    if c >= 0.0 {
        // ease-out family: slope `e` at u=0, settling into the node.
        1.0 - (1.0 - u).powf(e)
    } else {
        // ease-in family: creeping away, rushing into the node.
        u.powf(e)
    }
}

/// v2600: the curvature whose [`warp_wide`] curve passes through `mid`
/// (0..=1) at its halfway point, so a dot on the curve can follow the
/// pointer. The ends of the range give the widest curvature, ±2.
pub fn curvature_through(mid: f32) -> f32 {
    // `warp_wide` at u = 0.5 is 0.5^e, or 1 - 0.5^e when it leads.
    let e = -(mid.min(1.0 - mid).max(0.0)).log2();
    let m = if e <= 3.0 { (e - 1.0) * 0.5 } else { 1.0 + (e / 3.0).log2() / 7.0 };
    m.clamp(0.0, 2.0).copysign(mid - 0.5)
}

/// v264 (card t_0dc36e26): the named curve TYPE law for per-node
/// curvature. Each type IS its `Node::c` value — the bottom strips of
/// the automation manager and the piano roll offer these buttons, the
/// canvas double-click cycles through exactly them, and the wheel
/// (hover or hold over the node) then edits the AMOUNT live. Keeping
/// one value home means a pin, a status echo and a button can never
/// disagree about what "settle" means.
pub const CURVE_TYPES: [(&str, f32); 3] = [
    // straight segment (amount 0)
    ("straight", 0.0),
    // ease-out: rushes away, soft arrival (a strong but not extreme +c)
    ("settle", 0.75),
    // ease-in: eases away, rushing arrival
    ("rush", -0.75),
];

/// Shape WORD for a curvature value — one home for the double-click
/// echo, the type strip highlight and the status lines.
pub fn shape_word(c: f32) -> &'static str {
    if c.abs() < 1e-6 {
        "straight"
    } else if c > 0.0 {
        "settle"
    } else {
        "rush"
    }
}

/// v26: one-click curve presets for the automation manager, so building a
/// useful curve takes ONE click instead of a node at a time. Times are
/// fractions of the asset length; values are fractions of the TARGET's own
/// range (0 = min, 1 = max), so "fade in" means mute -> +6 dB on volume
/// and left -> right on pan without any unit maths.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    FadeIn,
    FadeOut,
    Peak,
    Valley,
    EaseUp,
    EaseDown,
    Saw,
    Square,
    Sine,
}

impl Preset {
    pub const ALL: [Preset; 9] = [
        Preset::FadeIn,
        Preset::FadeOut,
        Preset::Peak,
        Preset::Valley,
        Preset::EaseUp,
        Preset::EaseDown,
        Preset::Saw,
        Preset::Square,
        Preset::Sine,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Preset::FadeIn => "fade in",
            Preset::FadeOut => "fade out",
            Preset::Peak => "peak",
            Preset::Valley => "valley",
            Preset::EaseUp => "ease up",
            Preset::EaseDown => "ease down",
            Preset::Saw => "saw",
            Preset::Square => "square",
            Preset::Sine => "sine",
        }
    }
}

/// Nodes for one preset (first t = 0, last t = len, values inside [lo, hi]).
/// `Saw`/`Square` use 1-sample ramps — they read as jumps on any realistic
/// zoom, and true vertical segments would break the sorted-t invariant.
/// v27: shapes are expressed with the CONTINUOUS curvature `c`, so the
/// results are smoother than the old enum-era presets for the same node
/// count (the sine is the flagship: 9 nodes fit sin to ±0.2 % of range).
pub fn preset_nodes(p: Preset, len: i64, lo: f32, hi: f32) -> Vec<Node> {
    let len = len.max(8);
    let v = |f: f32| lo + f * (hi - lo);
    let n = |u: f32, f: f32, c: f32| Node {
        t: (u * len as f32).round() as i64,
        v: v(f),
        c,
    };
    match p {
        Preset::FadeIn => vec![n(0.0, 0.0, 0.0), n(1.0, 1.0, 0.0)],
        Preset::FadeOut => vec![n(0.0, 1.0, 0.0), n(1.0, 0.0, 0.0)],
        // Hill: rush up into the peak (soft arrival), ease away from it.
        Preset::Peak => vec![n(0.0, 0.0, 0.0), n(0.5, 1.0, 0.85), n(1.0, 0.0, -0.85)],
        Preset::Valley => vec![n(0.0, 1.0, 0.0), n(0.5, 0.0, 0.85), n(1.0, 1.0, -0.85)],
        // Positive curvature = settle softly into the destination value.
        Preset::EaseUp => vec![n(0.0, 0.0, 0.0), n(1.0, 1.0, 0.85)],
        Preset::EaseDown => vec![n(0.0, 1.0, 0.0), n(1.0, 0.0, 0.85)],
        Preset::Saw => vec![
            n(0.0, 0.0, 0.0),
            n((len - 1) as f32 / len as f32, 1.0, 0.0),
            n(1.0, 0.0, 0.0),
        ],
        Preset::Square => vec![
            n(0.0, 0.0, 0.0),
            n(1.0 / len as f32, 1.0, 0.0),
            n(0.5, 1.0, 0.0),
            n(0.5 + 1.0 / len as f32, 0.0, 0.0),
            n(1.0, 0.0, 0.0),
        ],
        Preset::Sine => {
            // Eight 45-degree arcs, each warped by the min-max fitted
            // curvature (±0.06 across the zero crossings, ±0.47 around the
            // extremes): worst error 0.2 % of full range — vs 1.9 % for the
            // old 17-node smoothstep preset — with HALF the nodes to edit.
            const C: [f32; 8] = [0.06, 0.47, -0.47, -0.06, 0.06, 0.47, -0.47, -0.06];
            let mut out = Vec::with_capacity(9);
            for i in 0..8 {
                let u = i as f32 / 8.0;
                out.push(Node {
                    t: (u * len as f32).round() as i64,
                    v: v(0.5 + 0.5 * (std::f32::consts::TAU * u).sin()),
                    c: if i == 0 { 0.0 } else { C[i - 1] },
                });
            }
            out.push(Node {
                t: len,
                v: v(0.5),
                c: C[7],
            });
            out
        }
    }
}

/// Known target ids that address a per-TRACK control (value semantics for
/// the UI; everything else carries its own index).
pub const TARGET_TRACK_VOL: &str = "track.vol";
/// v22: the per-track GAIN TRIM joins the automation domain (the mixer
/// strip enumerates it as a bindable source — evaluating it makes that
/// promise real). Values are LINEAR gain (1.0 = 0 dB; the strip shows dB).
pub const TARGET_TRACK_GAIN: &str = "track.gain";
pub const TARGET_TRACK_PAN: &str = "track.pan";
pub const TARGET_TRACK_MUTE: &str = "track.mute";
/// v215 (card t_0a148554): per-track SOLO value-bind target (≥0.5 =
/// soloed). Deliberately NOT in the automation-manager list (solo is a
/// momentary audition switch, not a curve target — per-bar solo curves
/// would make exports non-deterministic); the BIND picker and the value
/// dispatch know it directly.
pub const TARGET_TRACK_SOLO: &str = "track.solo";
pub const TARGET_MASTER_VOL: &str = "master.vol";
pub const TARGET_MASTER_TEMPO: &str = "master.tempo";

/// The tempo a [`TARGET_MASTER_TEMPO`] curve sets where its value is `v`: whole BPM.
pub fn curve_bpm(v: f32) -> u32 {
    (v.round() as i64).clamp(20, 300) as u32
}

/// Human-readable target name for windows and status lines. Plugin
/// v34 R11: where inside the CURVE a timeline position lands for one
/// automation clip. `off` is samples from the clip's first frame.
/// `None` = before the clip (silent — the manual control shows through).
/// Inside the clip window the source wraps (the R4 clip-window repeat);
/// past the window the LAST played source sample is held, so the target
/// keeps the value the curve ended on instead of snapping back.
/// All lengths are SOURCE samples; [`Automation::in_clip`] converts for a
/// stretched clip.
pub fn clip_source_pos(len_samples: i64, cut: u64, play_len: Option<u64>, off: i64) -> Option<i64> {
    if off < 0 || len_samples <= 0 {
        return None;
    }
    let avail = (len_samples - (cut as i64).min(len_samples)).max(1);
    let win = play_len.map(|w| w as i64).unwrap_or(avail).max(1);
    Some(if off >= win {
        // the LAST sample the window actually played
        (win - 1 + cut as i64).rem_euclid(len_samples)
    } else {
        (off + cut as i64).rem_euclid(len_samples)
    })
}

/// parameter names are resolved by the caller from the live entry; this is
/// the generic fallback.
pub fn describe_target(t: &str) -> String {
    match t {
        TARGET_TRACK_VOL => "track volume".into(),
        TARGET_TRACK_GAIN => "track gain".into(),
        TARGET_TRACK_PAN => "track pan".into(),
        TARGET_TRACK_MUTE => "track mute".into(),
        TARGET_TRACK_SOLO => "track solo".into(),
        TARGET_MASTER_VOL => "master volume".into(),
        TARGET_MASTER_TEMPO => "tempo (bpm)".into(),
        _ if t.starts_with("synth:") => {
            let k = &t["synth:".len()..];
            format!("synth param {}", k.strip_suffix(":full").unwrap_or(k))
        }
        _ if t.starts_with("fx:") => {
            let rest = &t["fx:".len()..];
            match rest.split_once(':') {
                Some((r, i)) => format!("effect row {r} param {i}"),
                None => format!("effect {rest}"),
            }
        }
        other => other.to_string(),
    }
}

/// Value range a target edits, for slider/number clamps in the manager.
/// `(min, max)`; plugin parameters are normalized 0..1 (their documented
/// host-visible domain).
pub fn target_range(t: &str) -> (f32, f32) {
    match t {
        TARGET_TRACK_VOL => (0.0, 2.0),
        // 127 on the gain strip = +10 dB = 3.162 linear; canvas clamp.
        TARGET_TRACK_GAIN => (0.0, 3.162),
        TARGET_TRACK_PAN => (-1.0, 1.0),
        TARGET_TRACK_MUTE => (0.0, 1.0),
        TARGET_TRACK_SOLO => (0.0, 1.0),
        TARGET_MASTER_VOL => (0.0, 2.0),
        TARGET_MASTER_TEMPO => (20.0, 300.0),
        _ => (0.0, 1.0),
    }
}

// ---- v30 R3: shape presets as FILES -------------------------------------
// The same system the effect user presets use: plain JSON files in
// `<data>/automation presets/`. The nine factory shapes are seeded there
// once at first launch (a MISSING file is re-seeded; anything present is
// the user's copy and stays untouched), so one list, one loader and one
// delete path cover factory and user presets alike. Nodes are stored
// NORMALISED — `u` is the fraction of the curve length, `v` the fraction
// of the target's min..max range — so one preset fits every target and
// length it is applied to.

const PRESET_DIR: &str = "automation presets";

pub fn presets_dir() -> std::path::PathBuf {
    crate::samples808::data_dir().join(PRESET_DIR)
}

fn preset_path(name: &str) -> std::path::PathBuf {
    presets_dir().join(format!("{}.json", crate::fx::sanitize_preset_name(name)))
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShapeNode {
    /// fraction of the curve length, 0..1
    pub u: f64,
    /// fraction of the target range, 0..1
    pub v: f64,
    #[serde(default, skip_serializing_if = "is_zero_c")]
    pub c: f32,
}

/// One normalised shape: every preset is just a node set that survives
/// retargeting and stretching.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShapePreset {
    pub nodes: Vec<ShapeNode>,
}

fn clamp01(x: f64) -> f64 {
    x.clamp(0.0, 1.0)
}

impl ShapePreset {
    /// Normalise an editor node set (samples + target units) to 0..1.
    pub fn from_nodes(nodes: &[Node], len: i64, rmin: f32, rmax: f32) -> Self {
        let len = len.max(1) as f64;
        let span = (rmax - rmin).max(1e-9) as f64;
        ShapePreset {
            nodes: nodes
                .iter()
                .map(|n| ShapeNode {
                    u: clamp01(n.t.max(0) as f64 / len),
                    v: clamp01((n.v as f64 - rmin as f64) / span),
                    c: n.c,
                })
                .collect(),
        }
    }
    /// The concrete node set for one (length, target-range) pair.
    pub fn apply(&self, len: i64, rmin: f32, rmax: f32) -> Vec<Node> {
        self.nodes
            .iter()
            .map(|n| Node {
                t: (n.u * len as f64).round() as i64,
                v: rmin + (n.v as f32) * (rmax - rmin),
                c: n.c,
            })
            .collect()
    }
}

/// Preset names available on disk, sorted (missing dir = empty list).
pub fn list_presets() -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(presets_dir()) {
        for e in rd.flatten() {
            let Some(n) = e.file_name().to_str().map(str::to_string) else {
                continue;
            };
            if let Some(name) = n.strip_suffix(".json") {
                if !name.is_empty() {
                    out.push(name.to_string());
                }
            }
        }
    }
    out.sort();
    out
}

pub fn load_preset(name: &str) -> Option<ShapePreset> {
    let raw = std::fs::read_to_string(preset_path(name)).ok()?;
    serde_json::from_str(&raw).ok()
}

pub fn save_preset(name: &str, sp: &ShapePreset) -> std::io::Result<()> {
    std::fs::create_dir_all(presets_dir())?;
    let json = serde_json::to_string_pretty(sp).map_err(std::io::Error::other)?;
    std::fs::write(preset_path(name), json)
}

pub fn delete_preset(name: &str) -> std::io::Result<()> {
    std::fs::remove_file(preset_path(name))
}

/// Seed the factory shapes (the v26 one-click set) into the preset
/// folder — ONLY where a file is missing; user copies are never touched.
pub fn seed_factory_presets() {
    let _ = std::fs::create_dir_all(presets_dir());
    for p in Preset::ALL {
        let f = preset_path(p.label());
        if f.exists() {
            continue;
        }
        // Generate in the normalised domain directly: len 1e6 samples,
        // range 0..1 — `from_nodes` then maps to exact u/v fractions.
        let nodes = preset_nodes(p, 1_000_000, 0.0, 1.0);
        let sp = ShapePreset::from_nodes(&nodes, 1_000_000, 0.0, 1.0);
        if let Ok(json) = serde_json::to_string_pretty(&sp) {
            let _ = std::fs::write(f, json);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn auto(nodes: Vec<Node>) -> Automation {
        let len = nodes.last().map(|n| n.t.max(1)).unwrap_or(1);
        Automation {
            target: "track.vol".into(),
            len_samples: len,
            nodes,
        }
    }

    #[test]
    fn v11_eval_linear_interpolates_absolute_values() {
        // volume ramp 0.2 -> 1.7 over 1000 samples: absolute, not %.
        let a = auto(vec![
            Node {
                t: 0,
                v: 0.2,
                c: 0.0,
            },
            Node {
                t: 1000,
                v: 1.7,
                c: 0.0,
            },
        ]);
        assert!((a.eval(0) - 0.2).abs() < 1e-6);
        assert!((a.eval(500) - 0.95).abs() < 1e-4, "mid {}", a.eval(500));
        assert!((a.eval(1000) - 1.7).abs() < 1e-6);
        assert!((a.eval(9999) - 1.7).abs() < 1e-6, "clamped past the end");
    }

    #[test]
    fn v2600_curvature_goes_through_the_halfway_point() {
        for i in 0..=1000 {
            let mid = i as f32 / 1000.0;
            let c = curvature_through(mid);
            assert!((warp_wide(c, 0.5) - mid).abs() < 1e-4, "{mid}: c {c}");
        }
        assert_eq!(curvature_through(0.5), 0.0, "straight");
    }

    #[test]
    fn v11_shapes_warp_endpoints_and_mid() {
        // v27: the shape enum became the continuous curvature; the legacy
        // extremes are the exact cubics, 0 is linear, monotone throughout.
        for c in [-1.0, -0.5, 0.0, 0.5, 1.0] {
            assert!(warp(c, 0.0).abs() < 1e-6, "c={c} at 0");
            assert!((warp(c, 1.0) - 1.0).abs() < 1e-6, "c={c} at 1");
            let mut prev = -1.0;
            for i in 0..=100 {
                let u = i as f32 / 100.0;
                let k = warp(c, u);
                assert!(k >= prev - 1e-6, "c={c} monotone at {u}");
                prev = k;
            }
        }
        assert!((warp(0.0, 0.5) - 0.5).abs() < 1e-6, "0 is linear");
        assert!((warp(1.0, 0.5) - 0.875).abs() < 1e-5, "+1 = old Slow cubic");
        assert!(
            (warp(-1.0, 0.5) - 0.125).abs() < 1e-5,
            "-1 = old Fast cubic"
        );
        assert!(warp(0.6, 0.5) > 0.5, "positive leads");
        assert!(warp(-0.6, 0.5) < 0.5, "negative lags");
    }

    /// v27: legacy `s` shapes in old .slauto files migrate to curvature;
    /// new saves write `c` (and omit it when straight).
    #[test]
    fn v27_legacy_shape_migrates_to_curvature() {
        let legacy = r#"{"target":"track.vol","len_samples":100,
            "nodes":[{"t":0,"v":0.0},{"t":50,"v":1.0,"s":"slow"},{"t":100,"v":0.0,"s":"fast"}]}"#;
        let a = Automation::from_json(legacy).unwrap();
        assert_eq!(a.nodes[1].c, 1.0);
        assert_eq!(a.nodes[2].c, -1.0);
        // old "smooth" becomes the documented mild positive curvature
        let legacy2 = r#"{"target":"track.vol","len_samples":100,
            "nodes":[{"t":0,"v":0.0},{"t":100,"v":1.0,"s":"smooth"}]}"#;
        assert!((Automation::from_json(legacy2).unwrap().nodes[1].c - 0.5).abs() < 1e-6);
        // round-trip keeps c and no longer writes s
        let j = a.to_json().unwrap();
        assert!(j.contains("\"c\": 1.0"), "{j}");
        assert!(!j.contains("\"s\""), "{j}");
        let b = Automation::from_json(&j).unwrap();
        assert_eq!(b.nodes[1].c, 1.0);
    }

    /// v27: the 9-node curvature sine beats the old 17-node preset by a
    /// wide margin — max error < 0.4 % of the target's full range.
    #[test]
    fn v27_sine_preset_fidelity() {
        let len = 96_000i64;
        let nodes = preset_nodes(Preset::Sine, len, 0.0, 2.0);
        assert_eq!(nodes.len(), 9);
        let a = Automation {
            target: "track.vol".into(),
            len_samples: len,
            nodes,
        };
        let mut worst = 0.0f32;
        for i in 0..=2000 {
            let t = (i as f64 / 2000.0 * len as f64) as i64;
            let u = t as f64 / len as f64;
            let want = 1.0 + (2.0 * std::f64::consts::PI * u).sin();
            worst = worst.max((a.eval(t) - want as f32).abs());
        }
        assert!(worst < 0.008, "sine max error {worst} of range 2.0");
    }

    #[test]
    fn v11_clip_window_loops_without_stretching() {
        // R4 semantics: a clip window CLIPS the curve; half-length clips
        // still see the ORIGINAL ramp, and the curve repeats per asset len.
        let a = auto(vec![
            Node {
                t: 0,
                v: 0.0,
                c: 0.0,
            },
            Node {
                t: 1000,
                v: 1.0,
                c: 0.0,
            },
        ]);
        assert!((a.eval_at(0, 500, 0, 500) - 0.5).abs() < 1e-5);
        assert!(
            (a.eval_at(0, 1000, 0, 1000) - 0.0).abs() < 1e-5,
            "wraps at the asset len"
        );
        assert!(
            (a.eval_at(10, 610, 100, 400) - 0.7).abs() < 1e-5,
            "cut shifts the window"
        );
    }

    #[test]
    fn v11_json_roundtrip_and_flat() {
        let mut a = Automation::flat("track.pan", -0.25, 2400);
        a.nodes.push(Node {
            t: 1200,
            v: 0.5,
            c: 0.5,
        });
        a.normalize(0, f32::INFINITY);
        let j = a.to_json().unwrap();
        let b = Automation::from_json(&j).unwrap();
        assert_eq!(b.target, "track.pan");
        assert_eq!(b.nodes.len(), 3);
        assert!((b.eval(1200) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn v11_normalize_pins_ends_and_dedups() {
        let mut a = Automation {
            target: "track.vol".into(),
            len_samples: 100,
            nodes: vec![Node {
                t: 50,
                v: 0.5,
                c: 0.0,
            }],
        };
        a.normalize(0, f32::INFINITY);
        // Endpoints pinned; the user node at 50 is kept (it is flat there,
        // but the editor must not silently drop user control points).
        assert_eq!(a.nodes.len(), 3);
        assert_eq!(a.nodes[0].t, 0);
        assert_eq!(a.nodes[0].v, 0.5);
        assert_eq!(a.nodes[1].t, 50);
        assert_eq!(a.nodes.last().unwrap().t, 100);
        assert_eq!(a.nodes.last().unwrap().v, 0.5);
    }

    #[test]
    fn v11_target_helpers() {
        assert_eq!(describe_target("track.vol"), "track volume");
        assert_eq!(describe_target("fx:2:3"), "effect row 2 param 3");
        assert_eq!(target_range(TARGET_MASTER_TEMPO), (20.0, 300.0));
        assert_eq!(target_range("synth:5"), (0.0, 1.0));
    }

    /// v26: every preset is a VALID automation curve: ends pinned at
    /// 0/len, strictly increasing times, values inside the target range —
    /// and the representative shapes actually shape.
    #[test]
    fn v26_preset_nodes_shapes() {
        for p in Preset::ALL {
            let nodes = preset_nodes(p, 96_000, 0.0, 2.0);
            assert!(nodes.len() >= 2, "{}: node count", p.label());
            assert_eq!(nodes.first().unwrap().t, 0, "{}: start", p.label());
            assert_eq!(nodes.last().unwrap().t, 96_000, "{}: end", p.label());
            for w in nodes.windows(2) {
                assert!(w[1].t > w[0].t, "{}: times strictly sorted", p.label());
            }
            for n in &nodes {
                assert!(
                    n.v >= -1e-6 && n.v <= 2.0 + 1e-6,
                    "{}: value {} out of range",
                    p.label(),
                    n.v
                );
            }
            let a = Automation {
                target: "track.vol".into(),
                len_samples: 96_000,
                nodes,
            };
            match p {
                Preset::FadeIn => assert!(a.eval(24_000) < a.eval(72_000)),
                Preset::Peak => assert!(a.eval(48_000) > 1.9 && a.eval(0) < 0.1),
                Preset::Valley => assert!(a.eval(48_000) < 0.1 && a.eval(0) > 1.9),
                Preset::Sine => {
                    assert_eq!(a.nodes.len(), 9, "v27 curvature sine");
                    assert!((a.eval(24_000) - 2.0).abs() < 0.01, "sine peak");
                    assert!((a.eval(72_000) - 0.0).abs() < 0.01, "sine trough");
                    assert!((a.eval(0) - 1.0).abs() < 1e-3, "sine starts mid-range");
                }
                Preset::Square => {
                    assert!(a.eval(24_000) > 1.9 && a.eval(72_000) < 0.1);
                }
                _ => {}
            }
        }
    }

    const BAR: i64 = 96_000;

    /// One bar at 120 bpm with a bend in the middle.
    fn v2950_bar() -> Automation {
        let n = |t, v, c| Node { t, v, c };
        auto(vec![n(0, 0.2, 0.0), n(BAR / 4, 1.0, 0.5), n(BAR, 0.6, -0.75)])
    }

    /// v2950 (card t_cb80425a): a one-bar curve extended to two gains a real
    /// second bar: held at first, and a node put there plays.
    #[test]
    fn v2950_extended_curve_holds_then_takes_a_node() {
        let (one, clip) = (v2950_bar(), crate::arrange::Clip::new(0, 1_000));
        let at = |a: &Automation, c: &crate::arrange::Clip, t: i64| a.in_clip(c, 1_000 + t).unwrap();
        let (mut two, wide) = one.extended(&clip, 2 * BAR as u64).expect("extends");
        assert_eq!((two.len_samples, wide.span(two.len_samples as u64)), (2 * BAR, 2 * BAR as u64));
        assert_eq!((&two.nodes, &two.target), (&one.nodes, &one.target), "the nodes stay where they were");
        for t in (0..BAR).step_by(997) {
            assert_eq!(at(&two, &wide, t), at(&one, &clip, t), "first bar at {t}");
        }
        for t in (BAR..3 * BAR).step_by(997) {
            assert_eq!(at(&two, &wide, t), 0.6, "held at {t}");
        }
        two.nodes.push(Node { t: BAR * 3 / 2, v: 1.4, c: 0.0 });
        two.normalize(0, f32::INFINITY);
        assert_eq!(two.nodes[..3], one.nodes[..], "saving moves no node");
        assert_eq!(two.nodes.len(), 4);
        assert!((at(&two, &wide, BAR * 5 / 4) - 1.0).abs() < 1e-4, "halfway to the new node");
        for t in [BAR * 3 / 2, BAR * 2 - 1, BAR * 3] {
            assert_eq!(at(&two, &wide, t), 1.4, "the new node's value at {t}");
        }
    }

    /// v2950: a trimmed clip is extended from its own start, and a loop or a
    /// window the curve already fills is left alone.
    #[test]
    fn v2950_extend_respects_trims_and_leaves_loops_alone() {
        use crate::arrange::Clip;
        let one = v2950_bar();
        let (bar, cut) = (BAR as u64, 24_000);
        for play_len in [None, Some(10_000), Some(bar - cut)] {
            let clip = Clip { cut, play_len, gain: 0.5, color: Some(3), ..Clip::new(7, 500) };
            let (two, wide) = one.extended(&clip, 2 * bar).expect("extends");
            assert_eq!(two.len_samples as u64, cut + 2 * bar, "{play_len:?}");
            assert_eq!(wide, Clip { play_len: None, ..clip }, "{play_len:?}");
            assert_eq!(wide.span(two.len_samples as u64), 2 * bar, "{play_len:?}");
        }
        let open = Clip::new(7, 500);
        let looped = Clip { play_len: Some(2 * bar), ..open };
        for (clip, window) in [
            (open, bar),                         // fits
            (open, 1),                           // a trim
            (looped, 3 * bar),                   // a loop, made longer
            (Clip { cut: bar, ..open }, 2 * bar), // nothing of the curve left
            (Clip { cut, ..open }, u64::MAX),    // no such length
        ] {
            assert_eq!(one.extended(&clip, window), None, "{clip:?} to {window}");
        }
        // The loop still starts over, and holds after its window.
        assert_eq!(one.in_clip(&looped, 500 + BAR), Some(0.2));
        assert_eq!(one.in_clip(&looped, 500 + BAR * 5 / 4), Some(1.0));
        assert_eq!(one.in_clip(&looped, 500 + BAR * 9), Some(one.eval(BAR - 1)));
    }

    /// v3090 (card t_ad95ad32): a stretched clip plays its curve over the new
    /// length: the midpoint moves along, both end values stay, nothing repeats.
    #[test]
    fn v3090_stretch_moves_the_midpoint_and_keeps_both_ends() {
        use crate::arrange::Clip;
        const LEN: u64 = 1_000;
        let n = |t, v, c| Node { t, v, c };
        let a = auto(vec![n(0, 0.2, 0.0), n(500, 1.0, 0.5), n(1_000, 0.6, -0.75)]);
        let a = Automation { len_samples: LEN as i64, ..a };
        let before = a.clone();
        // The whole curve, and the trimmed 200..800 of it.
        for clip in [Clip::new(0, 5_000), Clip { cut: 200, play_len: Some(600), ..Clip::new(0, 5_000) }] {
            let at = |c: &Clip, t: u64| a.in_clip(c, (c.pos + t) as i64).unwrap();
            let old = clip.span(LEN);
            let (first, last) = (at(&clip, 0), at(&clip, old - 1));
            for new in [1, 7, old / 2, old - 1, old, old + 1, 2 * old, 3 * old + 1, 1_000 * old] {
                let c = clip.stretch_right_to(clip.pos + new, LEN);
                assert_eq!(c.span(LEN), new);
                assert_eq!(a.in_clip(&c, c.pos as i64 - 1), None, "{new}: silent before the clip");
                assert_eq!(at(&c, 0), first, "{new}: first value");
                for t in [new, new + 1, 50 * new] {
                    assert_eq!(at(&c, t), last, "{new}: last value, held at {t}");
                }
                for k in 0..=100 {
                    let t = (new - 1) * k / 100;
                    let source = (t as f64 * old as f64 / new as f64).round().min(old as f64 - 1.0);
                    assert_eq!(at(&c, t), at(&clip, source as u64), "{new}: sample {t}");
                }
                if new % 2 == 0 {
                    assert_eq!(at(&c, new / 2), 1.0, "{new}: the bend is in the middle");
                }
            }
            // The left edge: the same curve, ending where it did.
            let c = clip.stretch_left_to(clip.pos - old, LEN);
            assert_eq!((at(&c, 0), at(&c, old), at(&c, 2 * old - 1)), (first, 1.0, last));
        }
        assert_eq!(a, before, "the source nodes do not change");
        // Extending (v2950) is the other way to a longer clip: new time after
        // the curve, which keeps its speed.
        let clip = Clip::new(0, 5_000);
        let (longer, wide) = a.extended(&clip, 2 * LEN).unwrap();
        let slower = clip.stretch_right_to(clip.pos + 2 * LEN, LEN);
        assert_eq!((wide.span(2 * LEN), slower.span(LEN)), (2 * LEN, 2 * LEN));
        assert_eq!((longer.in_clip(&wide, 5_500), a.in_clip(&slower, 6_000)), (Some(1.0), Some(1.0)));
        assert_eq!(longer.in_clip(&wide, 6_000), Some(0.6), "the extended curve is over after its own length");
    }

    /// v3090: stretching never turns a window into a loop, whatever the trims
    /// and the rounding, and a clip that loops keeps its number of repeats.
    #[test]
    fn v3090_stretch_adds_no_loop_and_keeps_one() {
        use crate::arrange::Clip;
        let mut seed = 11u64;
        let mut rnd = move |n: u64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (seed >> 33) % n
        };
        for i in 0..5_000 {
            let len = 2 + rnd(5_000);
            // Rising, so a repeat shows up as a fall.
            let ramp = auto(vec![Node { t: 0, v: 0.0, c: 0.0 }, Node { t: len as i64, v: 1.0, c: 0.0 }]);
            let ramp = Automation { len_samples: len as i64, ..ramp };
            let open = Clip { cut: rnd(len), ..Clip::new(0, 100) };
            let c = open.stretch_right_to(100 + 1 + rnd(20_000), len);
            // Any trim of the stretched clip, its full length included.
            let full = c.data_len(len).max(1);
            let c = match rnd(3) {
                0 => c,
                1 => Clip { play_len: Some(full), ..c },
                _ => Clip { play_len: Some(1 + rnd(full)), ..c },
            };
            let mut prev = 0.0;
            for k in 0..=66 {
                let v = ramp.in_clip(&c, (100 + c.span(len) * k / 64) as i64).unwrap();
                assert!(v >= prev, "{i}: {v} after {prev} at {k}/64 of {c:?}, curve {len}");
                prev = v;
            }
        }
        // Split again and again, down to single samples: the last piece still
        // ends on the last value, for one turn and for three.
        for i in 0..4_000 {
            let len = 500 + rnd(5_000);
            let ramp = auto(vec![Node { t: 0, v: 0.0, c: 0.0 }, Node { t: len as i64, v: 1.0, c: 0.0 }]);
            let ramp = Automation { len_samples: len as i64, ..ramp };
            let clip = Clip { play_len: [None, Some(len), Some(3 * len)][rnd(3) as usize], ..Clip::new(0, 100) };
            let longest = [2_000, 40_000, 9_000_000][rnd(3) as usize];
            let whole = clip.stretch_right_to(300 + rnd(longest), len);
            let end = whole.end(len);
            // Within the rounding of the cuts: a few samples of either side.
            let slack = (12.0 + 4.0 * whole.stretch.to_source(1) as f32) / len as f32;
            let mut piece = whole;
            while piece.span(len) > 1 {
                let room = piece.span(len) - 1;
                let at = piece.pos + 1 + rnd(room).max(rnd(room));
                piece = piece.split_at(at, len).unwrap().1;
                assert_eq!(piece.end(len), end);
                let held = ramp.in_clip(&piece, end as i64 + 10).unwrap();
                assert!(held >= 1.0 - slack, "{i}: holds {held} after {piece:?}, curve {len}");
            }
        }
        // Two and a half turns stay two and a half turns.
        let ramp = auto(vec![Node { t: 0, v: 0.0, c: 0.0 }, Node { t: 1_000, v: 1.0, c: 0.0 }]);
        let ramp = Automation { len_samples: 1_000, ..ramp };
        let c = Clip { play_len: Some(2_500), ..Clip::new(0, 0) }.stretch_right_to(5_000, 1_000);
        for (t, v) in [(0, 0.0), (1_000, 0.5), (2_000, 0.0), (3_000, 0.5), (4_000, 0.0), (4_500, 0.25), (9_999, 0.499)] {
            assert!((ramp.in_clip(&c, t).unwrap() - v).abs() < 1e-6, "{t}");
        }
    }

    /// v345 (card t_096e194e) dead-pub-surface pin: `is_plugin_target` is
    /// GONE — the predicate lives inline at its five production sites (the
    /// BIND picker + value dispatch); `eval_at` (R4 clip-window semantics)
    /// stays private. Needles concat!-split (vacuity doctrine).
    #[test]
    fn v345_dead_surface_automation() {
        let src = include_str!("automation.rs");
        assert!(
            !src.contains(concat!("fn ", "is_plugin_target(")),
            "is_plugin_target retired (v345)"
        );
        assert!(
            !src.contains(concat!("pub fn ", "eval_at(")),
            "eval_at must stay private (v345)"
        );
        assert!(src.contains(concat!("fn ", "eval_at(&self")));
    }
}
