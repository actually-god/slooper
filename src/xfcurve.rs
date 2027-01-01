//! v188 (SAMP-XF-1): the sampler's crossfade-curve model — the single
//! host-side source of truth for crossfade weight pairs.
//!
//! Design authority: `docs/SAMPLER-XFADE.md` § 2/§ 3/§ 5. A crossfade
//! curve is a warp `f: [0,1] → [0,1]` (HIGH-side weight at blend
//! position `t`; 0 = fully LOW side, 1 = fully HIGH side) plus the rule
//! that forms the pair: every built-in is constant-sum (`w_lo = 1 − w_hi`)
//! EXCEPT the two equal-power arms: `sine` (complement `cos`) and `root`
//! (complement `sqrt(1 - t)`).
//!
//! The sampler SCRIPT carries its own f64 duplicate of this table (script
//! synths compile standalone and cannot import host modules); both sides
//! agree to ≤1 ulp (§ 2 law), and `linear` is bit-exact on both sides by
//! construction — every arm's linear path returns `t` and `1 − t`
//! verbatim, never a re-derived equivalent (§ 6 default law).
//!
//! The u8 transport id (§ 3): bits 8..15 of the map-mode word
//! (`Instance::map_bits`); 0..=6 built-ins (5 = `Log`, added by v219
//! CLIP-XF; 6 = `Root`, v2930), 255 = custom. The sampler script has no
//! arm for 5 or 6 and blends linearly there. With
//! SAMP-XF-3 (`load_xf` transport + the node tables below) the custom
//! arm evaluates a user curve through THIS module's `eval_custom` — the
//! same `automation::warp` law the automation manager uses, so host and
//! preview agree by construction (§ 5). A dangling selection (empty /
//! degenerate table) still degrades to `linear` — never a panic, never
//! silence (§ 4 degradation law); an unknown id likewise degrades.

use crate::automation::warp;
use crate::project::sanitize_name;
use serde::{Deserialize, Serialize};

/// § 5 node cap: the editor and `normalize` both enforce it; the
/// script-side receive buffer is larger (defensive).
pub const XF_MAX_NODES: usize = 32;

/// u8 id of the `Custom` arm on the bit transport (§ 3).
pub const XF_CUSTOM_ID: u8 = 255;

/// v3290: a track whose clip crossfades follow the global setting
/// (`Config::auto_xf_curve`) instead of a curve of its own. Not an arm: the
/// audio engine resolves it. Projects store `ProjTrack::clip_xf_global`.
pub const XF_GLOBAL_ID: u8 = 254;

/// The built-in crossfade blend shapes (+ the custom node model).
/// Serialization is the lowercase string form; the PERSISTED field in
/// `config::SamplerMapSave::xf_curve` is the u8 id (SAMPLER-XFADE § 4).
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum XfCurve {
    /// 0 — default everywhere; bit-exact identity with the pre-series
    /// engine (§ 6).
    Linear,
    /// 1 — sin/cos equal-power pair (constant power, not constant sum).
    Sine,
    /// 2 — smoothstep law `(1 − cos πt) / 2`.
    Cosine,
    /// 3 — `(e^{4t} − 1) / (e⁴ − 1)`: slow start, rushes the HIGH side.
    ExpIn,
    /// 4 — mirror of `ExpIn`.
    ExpOut,
    /// v219 (CLIP-XF) id 5 — `(1 + t(e⁴−1))^{1/4}`-shaped log law
    /// `ln(1 + t·(e⁴−1)) / ln(e⁴)`: fast start, eases into the HIGH side.
    /// Denominator is the numerator's OWN expression at t = 1, so t = 1
    /// divides a value by itself and lands on exactly 1.0 (`exp_in_den`
    /// family, endpoint law).
    Log,
    /// v2930 id 6: `sqrt(1 - t)` out, `sqrt(t)` in. Equal power like
    /// `Sine`, but the incoming side rises faster at the start.
    Root,
    /// 255 — user node curve (eval lands with SAMP-XF-3; linear until then).
    Custom,
}

impl XfCurve {
    /// Every arm that is complete without a node table, in id order.
    pub const BUILTINS: [XfCurve; 7] = [
        XfCurve::Linear,
        XfCurve::Sine,
        XfCurve::Cosine,
        XfCurve::ExpIn,
        XfCurve::ExpOut,
        XfCurve::Log,
        XfCurve::Root,
    ];

    /// Map a transport id (map bits 8..15) to an arm; unknown ids degrade
    /// to `Linear` (§ 4 degradation law).
    pub fn from_id(id: u8) -> XfCurve {
        match id {
            0 => XfCurve::Linear,
            1 => XfCurve::Sine,
            2 => XfCurve::Cosine,
            3 => XfCurve::ExpIn,
            4 => XfCurve::ExpOut,
            5 => XfCurve::Log,
            6 => XfCurve::Root,
            XF_CUSTOM_ID => XfCurve::Custom,
            _ => XfCurve::Linear,
        }
    }

    /// The transport id (inverse of `from_id` on the 0..=6 + 255 space).
    pub fn id(self) -> u8 {
        match self {
            XfCurve::Linear => 0,
            XfCurve::Sine => 1,
            XfCurve::Cosine => 2,
            XfCurve::ExpIn => 3,
            XfCurve::ExpOut => 4,
            XfCurve::Log => 5,
            XfCurve::Root => 6,
            XfCurve::Custom => XF_CUSTOM_ID,
        }
    }

    /// Exact picker labels (ASCII, glyph-safe; SAMPLER-XFADE § 3).
    pub fn label(self) -> &'static str {
        match self {
            XfCurve::Linear => "linear",
            XfCurve::Sine => "sine",
            XfCurve::Cosine => "cosine",
            XfCurve::ExpIn => "exp in",
            XfCurve::ExpOut => "exp out",
            XfCurve::Log => "log",
            XfCurve::Root => "root",
            XfCurve::Custom => "custom",
        }
    }
}

/// One custom-curve node (§ 5): normalized axis position `t`, HIGH-side
/// weight `v`, and the segment curvature `c ∈ [−1..=1]` with exactly the
/// `automation::Node::c` semantics. Nodes arrive from SAMP-XF-3; XF-1
/// carries the shape so the `weights` signature matches the § 2 contract.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
pub struct XfNode {
    pub t: f32,
    pub v: f32,
    pub c: f32,
}

/// e⁴ − 1 computed from the SAME expression the numerator uses, so t = 1
/// divides a value by itself and lands on exactly 1.0 (endpoint law).
fn exp_in_den() -> f32 {
    4.0f32.exp() - 1.0
}

/// ExpIn shape (shared by ExpOut's mirror).
fn exp_in(t: f32) -> f32 {
    (4.0f32 * t).exp() - 1.0
}

/// v219 (CLIP-XF): the Log arm's shape — `ln(1 + t·N)` with the SAME
/// `N = e⁴ − 1` the ExpIn arm builds, so both families span the same
/// [0,1] axis at the same steepness. The `weights` arm normalizes by
/// `log_in(1.0)` — the numerator's own expression at t = 1 — which is
/// what makes t = 1 endpoint-exact (X/X lands on exactly 1.0).
fn log_in(t: f32) -> f32 {
    (1.0 + t * (4.0f32.exp() - 1.0)).ln()
}

/// v193 (SAMP-XF-3): a named entry of the track's custom-curve library
/// (docs/SAMPLER-XFADE.md § 4: `SamplerMapSave.xf_curves`). Names are
/// track-unique (sanitize + " 2" collision suffix, § 5).
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
pub struct NamedXfCurve {
    pub name: String,
    pub nodes: Vec<XfNode>,
}

/// Sanitize a library name and make it unique among `curves` with the
/// " 2" / " 3" collision-suffix loop (§ 5, v172 collision idiom).
fn unique_curve_name(curves: &[NamedXfCurve], raw: &str) -> String {
    let base = sanitize_name(raw);
    if !curves.iter().any(|c| c.name == base) {
        return base;
    }
    let mut n = 2;
    loop {
        let cand = format!("{base} {n}");
        if !curves.iter().any(|c| c.name == cand) {
            return cand;
        }
        n += 1;
    }
}

/// § 5 normalize law — the custom-curve mirror of `Automation::normalize`
/// for the normalized [0,1] axis. No-op on an EMPTY table: empty means
/// "no custom selection resolved" and stays a degradation signal (§ 4).
/// Otherwise: sanitize every field (non-finite → 0, `t`/`v` clamp 0..1,
/// `c` clamp −1..=1), sort by `t`, dedup equal `t` KEEPING THE LATER
/// node, then force the endpoint law — first node (0, 0), last node
/// (1, 1), their `c` untouched (the arrival shape into t=1 is the whole
/// point, § 5). Interior `v` is clamped but never monotonic-forced (a
/// dip is a legal duck-crossfade). Cap `XF_MAX_NODES`: over budget, drop
/// the middle node repeatedly (endpoints never drop).
pub fn normalize(nodes: &mut Vec<XfNode>) {
    if nodes.is_empty() {
        return;
    }
    for n in nodes.iter_mut() {
        n.t = if n.t.is_finite() { n.t.clamp(0.0, 1.0) } else { 0.0 };
        n.v = if n.v.is_finite() { n.v.clamp(0.0, 1.0) } else { 0.0 };
        n.c = if n.c.is_finite() { n.c.clamp(-1.0, 1.0) } else { 0.0 };
    }
    nodes.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(core::cmp::Ordering::Equal));
    // dedup_by removes the LATER element (a) and keeps b — fold a into b
    // first so "keeps the later" survives dedup.
    nodes.dedup_by(|a, b| {
        if a.t == b.t {
            *b = *a;
            true
        } else {
            false
        }
    });
    let first = nodes.first_mut().unwrap();
    if first.t == 0.0 {
        first.v = 0.0;
    } else {
        nodes.insert(0, XfNode { t: 0.0, v: 0.0, c: 0.0 });
    }
    let last = nodes.len() - 1;
    if nodes[last].t == 1.0 {
        nodes[last].v = 1.0;
    } else {
        nodes.push(XfNode { t: 1.0, v: 1.0, c: 0.0 });
    }
    while nodes.len() > XF_MAX_NODES {
        let mid = nodes.len() / 2;
        nodes.remove(mid);
    }
}

/// v234 (OPT-R2): the PUBLISH-TIME finiteness law — a node table is safe
/// for per-sample evaluation (`eval_custom`) once EVERY field is finite.
/// The scan lives HERE, once per publish / per preview paint, NOT inside
/// `eval_custom` (which runs once per SAMPLE inside RT overlap windows):
/// the two publish seams — `Engine::set_clip_xf` (gate: an invalid table
/// publishes EMPTY, the § 4 degrade signal) and `synth::Instance::
/// set_map_nodes` (normalize, which sanitizes) — are THE enforcement
/// points, and `ui::xf_shape_preview` gates per paint so the preview
/// agrees with the engine law (§ 5 agreement-by-construction). Vacuously
/// true on an EMPTY table: empty is the degradation signal, not junk.
pub fn table_ok(nodes: &[XfNode]) -> bool {
    nodes.iter().all(|n| n.t.is_finite() && n.v.is_finite() && n.c.is_finite())
}

/// Evaluate a custom node curve at blend position `t` — the HIGH-side
/// weight. The table MUST be `normalize`d (sorted, ≥2, endpoints exact;
/// the publish path in `synth::Instance::set_map_nodes` guarantees it).
/// Structure and arithmetic MIRROR `Automation::eval` verbatim (binary
/// search for the first node at/after `t`, exact-hit returns the node
/// value, segment warp `warp(b.c, u)` with `u` divided in f64 then
/// cast) — so a curve built from the same nodes evaluates identically
/// through both engines (pin `v193_custom_eval_matches_automation`
/// asserts bit-equality on an exact-representable sample grid).
/// Returns `None` (degrade to linear, § 4) for degenerate tables: fewer
/// than 2 nodes. v234 (OPT-R2): finiteness is NO LONGER re-scanned here —
/// `eval_custom` runs once per SAMPLE inside RT overlap windows
/// (`arrange::xf_ramp`); the publish seams validate ONCE via
/// `table_ok` (`Engine::set_clip_xf` gate + the sampler seam's normalize),
/// so a non-finite table can never reach the RT or the offline renders.
/// Allocation-free, RT-safe: O(log n), zero per-node validation.
pub fn eval_custom(nodes: &[XfNode], t: f32) -> Option<f32> {
    if nodes.len() < 2 {
        return None;
    }
    let t = t.clamp(0.0, 1.0);
    let hi = match nodes.binary_search_by(|n| n.t.partial_cmp(&t).unwrap_or(core::cmp::Ordering::Equal))
    {
        Ok(i) => return Some(nodes[i].v),
        Err(i) => i,
    };
    if hi == 0 {
        return Some(nodes[0].v);
    }
    if hi >= nodes.len() {
        return Some(nodes[nodes.len() - 1].v);
    }
    let a = nodes[hi - 1];
    let b = nodes[hi];
    let span = b.t as f64 - a.t as f64;
    if span <= 0.0 {
        return Some(b.v);
    }
    let u = ((t as f64 - a.t as f64) / span).clamp(0.0, 1.0) as f32;
    let k = warp(b.c, u);
    Some(a.v + (b.v - a.v) * k)
}

/// § 5 library API (host-side; the XF-4 UI wraps these with its status
/// echoes). `add_curve` sanitizes/uniques the name, normalizes the node
/// table, pushes the entry, and returns the FINAL name.
pub fn add_curve(curves: &mut Vec<NamedXfCurve>, raw_name: &str, nodes: Vec<XfNode>) -> String {
    let mut nodes = nodes;
    normalize(&mut nodes);
    let name = unique_curve_name(curves, raw_name);
    curves.push(NamedXfCurve { name: name.clone(), nodes });
    name
}

/// Look up a library entry's (already normalized) node table.
pub fn curve_nodes<'a>(curves: &'a [NamedXfCurve], name: &str) -> Option<&'a [XfNode]> {
    curves.iter().find(|c| c.name == name).map(|c| c.nodes.as_slice())
}

/// Rename an entry in place (sanitize + collision suffix). Returns the
/// FINAL new name, or `None` when `old` names no entry. Caller keeps the
/// selection following (rename can never strand a selection, § 5) — see
/// `config::SamplerMapSave::rename_xf_curve`.
pub fn rename_curve(curves: &mut [NamedXfCurve], old: &str, raw_new: &str) -> Option<String> {
    let idx = curves.iter().position(|c| c.name == old)?;
    // Uniqueness ignores the entry being renamed (renaming "a" to "a" is
    // a no-op, not a collision with itself).
    let name = unique_curve_name(
        &curves.iter().enumerate().filter(|(i, _)| *i != idx).map(|(_, c)| c.clone()).collect::<Vec<_>>(),
        raw_new,
    );
    curves[idx].name = name.clone();
    Some(name)
}

/// Remove an entry by name; true = an entry was removed. Selection
/// fallback (§ 5) lives in `config::SamplerMapSave::delete_xf_curve`.
pub fn delete_curve(curves: &mut Vec<NamedXfCurve>, name: &str) -> bool {
    match curves.iter().position(|c| c.name == name) {
        Some(i) => {
            curves.remove(i);
            true
        }
        None => false,
    }
}

/// The ONLY place a crossfade weight pair may come from (§ 2): pure,
/// allocation-free, endpoint-exact `f(0)=0, f(1)=1`, and `Linear` returns
/// `t` / `1 − t` verbatim so the default reproduces the pre-series engine
/// bit-for-bit (§ 6). `Custom` (v193, SAMP-XF-3) evaluates the node table
/// through `eval_custom` (constant-sum pair, § 3 table); a degenerate
/// table (empty / <2 nodes — v234: a non-finite table is already emptied
/// by the `table_ok` publish gate) degrades to `Linear` exactly —
/// the § 4 law that a dangling selection never panics and never silences.
pub fn weights(curve: XfCurve, nodes: &[XfNode], t: f32) -> (f32, f32) {
    let t = t.clamp(0.0, 1.0);
    match curve {
        XfCurve::Linear => (1.0 - t, t),
        XfCurve::Custom => match eval_custom(nodes, t) {
            Some(h) => (1.0 - h, h),
            None => (1.0 - t, t),
        },
        XfCurve::Sine => {
            let a = std::f32::consts::FRAC_PI_2 * t;
            (a.cos(), a.sin())
        }
        XfCurve::Cosine => {
            let h = (1.0 - (std::f32::consts::PI * t).cos()) * 0.5;
            (1.0 - h, h)
        }
        XfCurve::ExpIn => {
            let h = exp_in(t) / exp_in_den();
            (1.0 - h, h)
        }
        XfCurve::ExpOut => {
            let h = 1.0 - exp_in(1.0 - t) / exp_in_den();
            (1.0 - h, h)
        }
        XfCurve::Log => {
            // Denominator = `log_in`'s own expression at t = 1 → endpoint
            // exactness by self-division (see the `exp_in_den` law above).
            let h = log_in(t) / log_in(1.0);
            (1.0 - h, h)
        }
        XfCurve::Root => ((1.0 - t).sqrt(), t.sqrt()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v188_ids_and_labels() {
        // Transport ids are the § 3 table, round-trip, and unknown ids
        // degrade to linear (255 stays custom).
        let ids = [(XfCurve::Linear, 0u8), (XfCurve::Sine, 1), (XfCurve::Cosine, 2),
            (XfCurve::ExpIn, 3), (XfCurve::ExpOut, 4), (XfCurve::Log, 5),
            (XfCurve::Root, 6), (XfCurve::Custom, 255)];
        for (c, id) in ids {
            assert_eq!(c.id(), id, "{c:?} id");
            assert_eq!(XfCurve::from_id(id), c, "id {id} round-trip");
            assert!(!c.label().is_empty());
        }
        assert_eq!(XfCurve::label(XfCurve::ExpIn), "exp in");
        assert_eq!(XfCurve::label(XfCurve::ExpOut), "exp out");
        // Ids 5 (`Log`, v219) and 6 (`Root`, v2930) are arms now; the
        // roster keeps testing genuine unknowns (degrade to linear).
        for bogus in [7u8, 42, 128, 254] {
            assert_eq!(XfCurve::from_id(bogus), XfCurve::Linear, "id {bogus}");
        }
        // The persisted form is the u8 (serde of the enum itself is the
        // lowercase string; SamplerMapSave stores the id, § 4).
        assert_eq!(serde_json::to_string(&XfCurve::ExpIn).unwrap(), "\"expin\"");
    }

    #[test]
    fn v188_endpoints_and_sums() {
        // § 3 law: every built-in arm is endpoint-exact f(0)=0, f(1)=1.
        // t=0 is exactly (1,0) for ALL arms (sin 0 = 0, cos 0 = 1 are
        // exact); t=1 gives w_hi exactly 1.0 everywhere, w_lo exactly
        // 0.0 for the constant-sum arms — and for `sine` w_lo is cos of
        // the f32-rounded pi/2 (~-4.4e-8), asserted below a hair.
        // v219 added id 5 (`Log`), v2930 id 6 (`Root`).
        for id in 0..=6u8 {
            let c = XfCurve::from_id(id);
            assert_eq!(weights(c, &[], 0.0), (1.0, 0.0), "{c:?} t=0");
            let (lo, hi) = weights(c, &[], 1.0);
            assert_eq!(hi, 1.0, "{c:?} t=1 w_hi");
            if id == 1 {
                assert!(lo.abs() < 1e-6, "sine t=1 w_lo {lo}");
            } else {
                assert_eq!(lo, 0.0, "{c:?} t=1 w_lo");
            }
            // Out-of-range inputs clamp, never NaN (engine guard parity).
            let (lo0, hi0) = weights(c, &[], -0.25);
            assert_eq!((lo0, hi0), (1.0, 0.0), "{c:?} clamp low");
            let (_, hi1) = weights(c, &[], 1.4);
            assert_eq!(hi1, 1.0, "{c:?} clamp high");
        }
        // Constant-sum by law for every arm EXCEPT sine and root (§ 3): the pair
        // is literally (1 - h, h), so the complement is bitwise exact.
        for id in [0u8, 2, 3, 4, 5] {
            let c = XfCurve::from_id(id);
            for i in 0..=64 {
                let t = i as f32 / 64.0;
                let (lo, hi) = weights(c, &[], t);
                assert_eq!(lo, 1.0 - hi, "{c:?} t={t}");
            }
        }
    }

    #[test]
    fn v188_monotonic_sweep() {
        // § 3: every built-in is monotonic. w_hi never decreases, w_lo
        // never increases (sine's cos arm included — it is sin that is
        // flat near t=1, cos still falls). Equal consecutive values are
        // allowed: fine steps can land inside one f32 ulp.
        for id in 0..=6u8 {
            let c = XfCurve::from_id(id);
            let mut prev = weights(c, &[], 0.0);
            for i in 1..=256 {
                let t = i as f32 / 256.0;
                let w = weights(c, &[], t);
                assert!(w.1 >= prev.1, "{c:?} w_hi fell at t={t}: {:?} < {:?}", w.1, prev.1);
                assert!(w.0 <= prev.0, "{c:?} w_lo rose at t={t}: {:?} > {:?}", w.0, prev.0);
                prev = w;
            }
        }
    }

    #[test]
    fn v188_mid_values() {
        // Table spots with independent hand-computed expectations.
        // Linear is EXACT (pure arithmetic); the libm arms get 2e-6 —
        // the cross-OS tolerance law is about ASSERTS on sin/cos/exp
        // (Windows vs glibc libm differ in the last bit).
        let near = |a: f32, b: f64| ((a as f64) - b).abs() < 2e-6;
        let (lo, hi) = weights(XfCurve::Linear, &[], 0.25);
        assert_eq!((lo, hi), (0.75, 0.25));
        let (lo, hi) = weights(XfCurve::Sine, &[], 0.5);
        let s2 = (2.0f64).sqrt() / 2.0;
        assert!(near(lo, s2) && near(hi, s2), "sine 0.5 = {lo}, {hi}");
        let (_, hi) = weights(XfCurve::Sine, &[], 0.25);
        assert!(near(hi, (std::f64::consts::PI / 8.0).sin()), "sine .25 hi {hi}");
        let (_, hi) = weights(XfCurve::Sine, &[], 0.75);
        assert!(near(hi, (3.0 * std::f64::consts::PI / 8.0).sin()), "sine .75 hi {hi}");
        let (lo, hi) = weights(XfCurve::Cosine, &[], 0.5);
        assert_eq!((lo, hi), (0.5, 0.5));
        // e^4 - 1 reference; exp-in(0.5) = (e^2-1)/(e^4-1), (0.25) = (e^1-1)/(...)
        let e4m1 = (4.0f64).exp() - 1.0;
        let (_, hi) = weights(XfCurve::ExpIn, &[], 0.5);
        assert!(near(hi, ((2.0f64).exp() - 1.0) / e4m1), "expin .5 hi {hi}");
        let (_, hi) = weights(XfCurve::ExpIn, &[], 0.25);
        assert!(near(hi, ((1.0f64).exp() - 1.0) / e4m1), "expin .25 hi {hi}");
        assert!(hi < 0.033, "exp in must hug LOW: hi {hi}");
        let (lo, hi) = weights(XfCurve::ExpOut, &[], 0.5);
        assert!(near(hi, 1.0 - ((2.0f64).exp() - 1.0) / e4m1), "expout .5 hi {hi}");
        assert!(hi > 0.86 && lo < 0.14, "exp out leads HIGH at t=0.5: {lo}, {hi}");
        let (_, hi) = weights(XfCurve::ExpOut, &[], 0.25);
        assert!(near(hi, 1.0 - ((3.0f64).exp() - 1.0) / e4m1), "expout .25 hi {hi}");
    }

    #[test]
    fn v188_custom_falls_back_linear() {
        // § 4 degradation law in its XF-3-accurate form: `Custom` with NO
        // valid node table (empty, or a degenerate <2-node table) falls
        // back to linear EXACTLY — the law that shipped with XF-1 stays
        // the degradation contract. A valid table now evaluates through
        // the nodes (v193: see v193_custom_eval_matches_automation).
        let nodes = [
            XfNode { t: 0.0, v: 0.0, c: 0.0 },
            XfNode { t: 0.62, v: 0.25, c: 0.8 },
            XfNode { t: 1.0, v: 1.0, c: 0.0 },
        ];
        for t in [0.0f32, 0.1, 0.25, 0.5, 0.75, 0.9, 1.0] {
            assert_eq!(
                weights(XfCurve::Custom, &[], t),
                weights(XfCurve::Linear, &[], t),
                "empty custom table must equal linear at t={t}"
            );
            assert_eq!(
                weights(XfCurve::Custom, &nodes[..1], t),
                weights(XfCurve::Linear, &[], t),
                "1-node custom table must equal linear at t={t}"
            );
        }
        // The same doc-example table, normalized (§ 5 — already endpoint-
        // exact), does NOT evaluate linearly mid-axis (S-curve hugs LOW).
        let mut norm = nodes.to_vec();
        normalize(&mut norm);
        let (_, hi) = weights(XfCurve::Custom, &norm, 0.5);
        assert!(hi < 0.3 && hi > 0.2, "doc S-curve at t=0.5 must sit near 0.25, got {hi}");
    }

    #[test]
    fn v219_log_arm_endpoints_monotone_mid() {
        // v219 (CLIP-XF): the `Log` arm obeys every built-in law, and its
        // shape is the fast-start mirror of ExpIn on the same N = e⁴ − 1
        // steepness budget.
        // Endpoint law BY CONSTRUCTION: h(0) = ln(1)/ln(1+N) = 0 exactly;
        // h(1) = X/X = 1 exactly (numerator and denominator are the same
        // expression, so no libm last-bit can move them apart).
        assert_eq!(weights(XfCurve::Log, &[], 0.0), (1.0, 0.0));
        let (lo, hi) = weights(XfCurve::Log, &[], 1.0);
        assert_eq!(hi, 1.0, "log t=1 w_hi exact");
        assert_eq!(lo, 0.0, "log t=1 w_lo exact");
        // Constant-sum pair, bitwise, across a power-of-two sweep.
        let mut prev = weights(XfCurve::Log, &[], 0.0).1;
        for i in 0..=64 {
            let t = i as f32 / 64.0;
            let (lo, hi) = weights(XfCurve::Log, &[], t);
            assert_eq!(lo, 1.0 - hi, "log constant-sum t={t}");
            assert!(hi >= prev, "log w_hi monotone at t={t}");
            prev = hi;
        }
        // Mid shape: ln(1 + N/2)/ln(1 + N) — hand reference in f64, 2e-6
        // cross-OS libm tolerance (the v188_mid_values law). Fast-start:
        // must sit well ABOVE linear's 0.5 (that is what makes it log).
        let e4m1 = (4.0f64).exp() - 1.0;
        let want = (1.0 + 0.5 * e4m1).ln() / (1.0 + e4m1).ln();
        let (_, hi) = weights(XfCurve::Log, &[], 0.5);
        assert!(((hi as f64) - want).abs() < 2e-6, "log .5 mid {hi} vs {want}");
        assert!(hi > 0.7, "log must hug HIGH at mid: {hi}");
        // Quarter: still climbing fast (vs ExpIn's hug-LOW < 0.033).
        let want = (1.0 + 0.25 * e4m1).ln() / (1.0 + e4m1).ln();
        let (_, hi) = weights(XfCurve::Log, &[], 0.25);
        assert!(((hi as f64) - want).abs() < 2e-6, "log .25 mid {hi} vs {want}");
        assert!(hi > 0.4, "log leads HIGH at t=0.25: {hi}");
        // Transport/id/label/serde surface of the new arm (v188 family):
        assert_eq!(XfCurve::Log.id(), 5);
        assert_eq!(XfCurve::from_id(5), XfCurve::Log);
        assert_eq!(XfCurve::label(XfCurve::Log), "log");
        assert_eq!(serde_json::to_string(&XfCurve::Log).unwrap(), "\"log\"");
    }

    /// v2930: `Root` is the square-root equal-power pair on its own id.
    /// Outgoing gain is sqrt(1 - t), incoming is sqrt(t), and their squares
    /// sum to 1 across the overlap. Every older id still means what saved
    /// projects stored.
    #[test]
    fn v2930_root_is_square_root_equal_power() {
        let root = XfCurve::from_id(6);
        assert_eq!(root.id(), 6, "root owns transport id 6");
        assert_eq!(root.label(), "root");
        assert_eq!(serde_json::to_string(&root).unwrap(), "\"root\"");
        assert_eq!(serde_json::from_str::<XfCurve>("\"root\"").unwrap(), root);

        // Endpoints are exact: sqrt is correctly rounded on every platform.
        assert_eq!(weights(root, &[], 0.0), (1.0, 0.0));
        assert_eq!(weights(root, &[], 1.0), (0.0, 1.0));
        // Midpoint: both sides at 1/sqrt(2), about -3 dB.
        let (out, inc) = weights(root, &[], 0.5);
        assert_eq!(out, inc, "the pair crosses at the midpoint");
        assert!((out - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-6, "midpoint {out}");
        // A quarter in, sine gives 0.383 incoming where root gives 0.5, so a
        // relabelled sine fails here although its power is constant too.
        let (out, inc) = weights(root, &[], 0.25);
        assert_eq!(inc, 0.5, "incoming at a quarter");
        assert!((out - 0.75f32.sqrt()).abs() < 1e-6, "outgoing at a quarter: {out}");

        for i in 0..=1000 {
            let t = i as f32 / 1000.0;
            let (out, inc) = weights(root, &[], t);
            assert!((out as f64 - (1.0 - t as f64).sqrt()).abs() < 1e-6, "outgoing at t={t}: {out}");
            assert!((inc as f64 - (t as f64).sqrt()).abs() < 1e-6, "incoming at t={t}: {inc}");
            let power = out * out + inc * inc;
            assert!((power - 1.0).abs() < 1e-6, "power at t={t}: {power}");
        }

        // Saved ids and names keep their meaning.
        for (id, curve, name) in [
            (0u8, XfCurve::Linear, "linear"),
            (1, XfCurve::Sine, "sine"),
            (2, XfCurve::Cosine, "cosine"),
            (3, XfCurve::ExpIn, "expin"),
            (4, XfCurve::ExpOut, "expout"),
            (5, XfCurve::Log, "log"),
            (255, XfCurve::Custom, "custom"),
        ] {
            assert_eq!(XfCurve::from_id(id), curve, "id {id}");
            assert_eq!(curve.id(), id, "{curve:?}");
            assert_eq!(serde_json::to_string(&curve).unwrap(), format!("\"{name}\""));
        }
    }

    #[test]
    fn v193_custom_eval_matches_automation() {
        // Acceptance R1: a >=3-node custom curve evaluates IDENTICALLY to
        // the automation.rs engine at sample points. Build the same shape
        // both ways on a power-of-two grid (every k/1024 is exact in f32,
        // so the mirrored f64/u division lands bit-identical) and compare
        // EVERY sample point exactly.
        use crate::automation::{Automation, Node};
        let len = 1024i64;
        // S-curve with a mid dip and every curvature family (0, +soft,
        // −rush, ±1 legacy cubics) exercised across four segments.
        let grid: [(i64, f32, f32); 5] = [
            (0, 0.0, 0.0),
            (256, 0.1, -0.8),
            (512, 0.0, 0.8), // the legal dip (duck-crossfade, § 5)
            (768, 0.9, 1.0),
            (1024, 1.0, -1.0),
        ];
        let auto = Automation {
            target: "xf".into(),
            len_samples: len,
            nodes: grid.iter().map(|(t, v, c)| Node { t: *t, v: *v, c: *c }).collect(),
        };
        let mut xf: Vec<XfNode> = grid
            .iter()
            .map(|(t, v, c)| XfNode { t: *t as f32 / len as f32, v: *v, c: *c })
            .collect();
        normalize(&mut xf); // endpoint law is a no-op on this table
        assert_eq!(xf.len(), grid.len(), "endpoint law must not grow an endpoint-exact table");
        let mut checked = 0usize;
        for k in 0..=len {
            let t = k as f32 / len as f32;
            let want = auto.eval(k);
            let got = weights(XfCurve::Custom, &xf, t).1;
            assert_eq!(got.to_bits(), want.to_bits(), "t={k}/{len}: xf {got:?} vs auto {want:?}");
            // Constant-sum pair law (§ 3): w_lo is the bitwise complement.
            assert_eq!(weights(XfCurve::Custom, &xf, t).0, 1.0 - want);
            checked += 1;
        }
        assert_eq!(checked, (len + 1) as usize);
        // Endpoints exact even through unnormalized junk order (§ 5 law):
        normalize(&mut xf);
        assert_eq!(weights(XfCurve::Custom, &xf, 0.0), (1.0, 0.0));
        assert_eq!(weights(XfCurve::Custom, &xf, 1.0), (0.0, 1.0));
        assert_eq!(weights(XfCurve::Custom, &xf, -2.0), (1.0, 0.0));
        assert_eq!(weights(XfCurve::Custom, &xf, 3.0), (0.0, 1.0));
    }

    #[test]
    fn v193_normalize_endpoint_dedup_and_cap() {
        // § 5 normalize law, each clause on its own table.
        // Unsorted + missing endpoints + out-of-range fields:
        let mut v = vec![
            XfNode { t: 0.62, v: 2.0, c: 3.0 },
            XfNode { t: 1.0, v: 0.4, c: -2.0 }, // t=1 exists -> its v FORCES to 1, c keeps (clamped)
            XfNode { t: 0.2, v: -1.0, c: 0.5 }, // v clamps to 0
        ];
        normalize(&mut v);
        assert_eq!(v[0], XfNode { t: 0.0, v: 0.0, c: 0.0 }, "inserted (0,0) head");
        assert_eq!((v[1].t, v[1].v, v[1].c), (0.2, 0.0, 0.5));
        assert_eq!((v[2].t, v[2].v, v[2].c), (0.62, 1.0, 1.0), "t/v/c clamped");
        let last = *v.last().unwrap();
        assert_eq!((last.t, last.v), (1.0, 1.0), "endpoint v forced");
        assert_eq!(last.c, -2.0_f32.clamp(-1.0, 1.0), "endpoint c editable but clamped");
        // Dedup keeps the LATER node on equal t:
        let mut v = vec![
            XfNode { t: 0.0, v: 0.0, c: 0.0 },
            XfNode { t: 0.5, v: 0.1, c: 0.9 },
            XfNode { t: 0.5, v: 0.7, c: -0.5 },
            XfNode { t: 1.0, v: 1.0, c: 0.0 },
        ];
        normalize(&mut v);
        assert_eq!(v.len(), 3, "equal-t pair merged into one interior node");
        assert_eq!((v[1].t, v[1].v, v[1].c), (0.5, 0.7, -0.5), "equal-t dedup keeps the LATER node");
        // Single interior node gains both endpoints -> 3-node S-capable shape.
        let mut v = vec![XfNode { t: 0.5, v: 0.25, c: 0.0 }];
        normalize(&mut v);
        assert_eq!(v.iter().map(|n| n.t).collect::<Vec<_>>(), vec![0.0, 0.5, 1.0]);
        // Cap 32: 40 spread nodes -> 32, endpoints survive, order stays.
        let mut v: Vec<XfNode> = (0..40).map(|i| XfNode { t: i as f32 / 39.0, v: 0.5, c: 0.0 }).collect();
        normalize(&mut v);
        assert_eq!(v.len(), XF_MAX_NODES);
        assert_eq!((v[0].t, v[0].v), (0.0, 0.0));
        assert_eq!((v.last().unwrap().t, v.last().unwrap().v), (1.0, 1.0));
        assert!(v.windows(2).all(|w| w[0].t < w[1].t), "normalized table is sorted-unique");
        // Endpoint law FORCES an existing t=0 head's v to 0 (a hand-built
        // or legacy table with a non-zero start weight still starts LOW):
        let mut v = vec![
            XfNode { t: 0.0, v: 0.5, c: 0.3 },
            XfNode { t: 1.0, v: 1.0, c: 0.0 },
        ];
        normalize(&mut v);
        assert_eq!((v[0].t, v[0].v), (0.0, 0.0), "existing t=0 head gets v FORCED to 0");
        assert_eq!(v[0].c, 0.3, "endpoint c stays editable");
        // EMPTY stays EMPTY — the degradation signal (§ 4).
        let mut e: Vec<XfNode> = vec![];
        normalize(&mut e);
        assert!(e.is_empty());
        // Non-finite junk sanitizes (never propagates NaN through eval).
        let mut v = vec![
            XfNode { t: 0.0, v: 0.0, c: 0.0 },
            XfNode { t: f32::NAN, v: f32::INFINITY, c: f32::NAN },
            XfNode { t: 1.0, v: 1.0, c: 0.0 },
        ];
        normalize(&mut v);
        assert!(v.iter().all(|n| n.t.is_finite() && n.v.is_finite() && n.c.is_finite()));
    }

    #[test]
    fn v193_custom_degrades_never_nan() {
        // § 4 never-panic never-NaN law. v234 (OPT-R2) RETARGET: the
        // per-call finiteness scan moved OUT of `eval_custom` (it ran per
        // sample inside RT overlap windows); the law now lives at the
        // PUBLISH seams — `Engine::set_clip_xf` empties a non-finite
        // table (pins in the audio tests) and normalize — the sampler
        // seam — sanitizes it. What stays pinned HERE: (1) a hand-fed
        // garbage slice never PANICS (the binary search is NaN-tolerant),
        // and (2) every table that went through `normalize` — i.e.
        // everything a publish seam can forward to a per-sample consumer
        // — yields finite weights, all day long.
        let junk = [
            XfNode { t: 0.0, v: f32::NAN, c: 0.0 },
            XfNode { t: 1.0, v: 1.0, c: 0.0 },
        ];
        let _ = weights(XfCurve::Custom, &junk, 0.0); // never panics
        let mut t = 0.0f32;
        while t <= 1.0 {
            let mut fixed = junk.to_vec();
            normalize(&mut fixed);
            let (lo, hi) = weights(XfCurve::Custom, &fixed, t);
            assert!(lo.is_finite() && hi.is_finite() && lo >= 0.0 && hi <= 1.0);
            t += 0.25;
        }
        // Degenerate table with a zero-width segment still answers.
        assert_eq!(eval_custom(&[XfNode { t: 0.5, v: 0.5, c: 0.0 }, XfNode { t: 0.5, v: 0.2, c: 0.0 }], 0.5), Some(0.2));
    }

    /// v234 (OPT-R2): the publish-time validation predicate's law.
    #[test]
    fn v234_table_ok_law() {
        use XfNode as N;
        assert!(table_ok(&[]), "empty is the § 4 degrade signal, not invalid data");
        assert!(table_ok(&[N { t: 0.0, v: 0.0, c: 0.0 }, N { t: 1.0, v: 1.0, c: 0.0 }]));
        assert!(!table_ok(&[N { t: f32::NAN, v: 0.0, c: 0.0 }]));
        assert!(!table_ok(&[N { t: 0.0, v: f32::INFINITY, c: 0.0 }]));
        assert!(!table_ok(&[N { t: 0.0, v: 0.0, c: f32::NEG_INFINITY }]));
        // Publish-seam law: normalize output ALWAYS passes the gate.
        let mut junk = vec![N { t: f32::NAN, v: f32::INFINITY, c: f32::NAN }];
        normalize(&mut junk);
        assert!(!junk.is_empty() && table_ok(&junk));
    }

    /// v234 (OPT-R2): `eval_custom` must never re-validate node
    /// finiteness — the RT twins call it per sample inside overlap
    /// windows. The § 4 empty/<2-node degradation guard STAYS. Active
    /// scan of the function body between split markers; every needle is
    /// concat-split so this test's own text can never satisfy it.
    #[test]
    fn v234_eval_custom_never_scans_nodes() {
        let src = include_str!("xfcurve.rs");
        let start = src
            .find(concat!("pub fn eval_", "custom("))
            .expect("eval_custom present");
        let body = &src[start
            ..start
                + src[start..]
                    .find(concat!("/// § 5 library", " API"))
                    .expect("end marker")];
        assert_eq!(
            body.matches(concat!("is_", "finite")).count(),
            0,
            "eval_custom must not scan finiteness (publish-time law, v234)"
        );
        assert_eq!(
            body.matches(concat!("nodes.len() < ", "2")).count(),
            1,
            "the § 4 empty/<2-node degradation guard must stay"
        );
    }

    #[test]
    fn v193_library_pure_ops() {
        // add / list / rename / delete on a bare Vec (§ 5 host law; the
        // SamplerMapSave methods layer the selection rules on top).
        let mut lib: Vec<NamedXfCurve> = vec![];
        let nodes = || vec![
            XfNode { t: 0.0, v: 0.0, c: 0.0 },
            XfNode { t: 0.5, v: 0.9, c: 0.0 },
            XfNode { t: 1.0, v: 1.0, c: 0.0 },
        ];
        assert_eq!(add_curve(&mut lib, " soft hold ", nodes()), "soft hold", "trim via sanitize");
        assert_eq!(add_curve(&mut lib, "soft hold", nodes()), "soft hold 2", "collision suffix loop");
        assert_eq!(add_curve(&mut lib, "soft hold", nodes()), "soft hold 3");
        assert_eq!(add_curve(&mut lib, "a/b", nodes()), "a-b", "separator -> '-' (sanitize_name)");
        // add normalizes the table:
        assert_eq!(add_curve(&mut lib, "raw", vec![XfNode { t: 0.5, v: 0.3, c: 0.0 }]), "raw");
        assert_eq!(lib[4].name, "raw");
        assert_eq!(lib[4].nodes.len(), 3, "add normalizes: endpoints added");
        assert_eq!(rename_curve(&mut lib, "nope", "x"), None);
        assert_eq!(rename_curve(&mut lib, "raw", "raw").as_deref(), Some("raw"), "self-rename no-op");
        assert_eq!(rename_curve(&mut lib, "raw", "soft hold").as_deref(), Some("soft hold 4"), "rename collides -> suffix");
        assert!(curve_nodes(&lib, "soft hold 4").unwrap().len() == 3, "nodes survive rename");
        assert!(curve_nodes(&lib, "raw").is_none());
        assert!(!delete_curve(&mut lib, "raw"), "second delete = not found");
        assert!(delete_curve(&mut lib, "soft hold 4"));
        assert_eq!(lib.len(), 4);
        assert_eq!(curve_nodes(&lib, "soft hold").unwrap().len(), 3);
    }
}
