//! v188 (SAMP-XF-1): the sampler's crossfade-curve model — the single
//! host-side source of truth for crossfade weight pairs.
//!
//! Design authority: `docs/SAMPLER-XFADE.md` § 2/§ 3/§ 5. A crossfade
//! curve is a warp `f: [0,1] → [0,1]` (HIGH-side weight at blend
//! position `t`; 0 = fully LOW side, 1 = fully HIGH side) plus the rule
//! that forms the pair: every built-in is constant-sum (`w_lo = 1 − w_hi`)
//! EXCEPT `sine`, the one equal-power arm whose complement is `cos`.
//!
//! The sampler SCRIPT carries its own f64 duplicate of this table (script
//! synths compile standalone and cannot import host modules); both sides
//! agree to ≤1 ulp (§ 2 law), and `linear` is bit-exact on both sides by
//! construction — every arm's linear path returns `t` and `1 − t`
//! verbatim, never a re-derived equivalent (§ 6 default law).
//!
//! The u8 transport id (§ 3): bits 8..15 of the map-mode word
//! (`Instance::map_bits`); 0..=4 built-ins, 255 = custom. `Custom` is a
//! documented linear fallback until SAMP-XF-3 lands the node evaluation
//! (§ 5); a dangling/unknown id degrades to `linear` — never a panic,
//! never silence (§ 4 degradation law).

use serde::{Deserialize, Serialize};

/// u8 id of the `Custom` arm on the bit transport (§ 3).
pub const XF_CUSTOM_ID: u8 = 255;

/// The built-in crossfade blend shapes (+ the custom node model).
/// Serialization is the lowercase string form; the PERSISTED field in
/// `config::SamplerMapSave::xf_curve` is the u8 id (SAMPLER-XFADE § 4).
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum XfCurve {
    /// 0 — default everywhere; bit-exact identity with the pre-series
    /// engine (§ 6).
    Linear,
    /// 1 — sin/cos equal-power pair (the ONLY non-constant-sum arm).
    Sine,
    /// 2 — smoothstep law `(1 − cos πt) / 2`.
    Cosine,
    /// 3 — `(e^{4t} − 1) / (e⁴ − 1)`: slow start, rushes the HIGH side.
    ExpIn,
    /// 4 — mirror of `ExpIn`.
    ExpOut,
    /// 255 — user node curve (eval lands with SAMP-XF-3; linear until then).
    Custom,
}

impl XfCurve {
    /// Map a transport id (map bits 8..15) to an arm; unknown ids degrade
    /// to `Linear` (§ 4 degradation law).
    pub fn from_id(id: u8) -> XfCurve {
        match id {
            0 => XfCurve::Linear,
            1 => XfCurve::Sine,
            2 => XfCurve::Cosine,
            3 => XfCurve::ExpIn,
            4 => XfCurve::ExpOut,
            XF_CUSTOM_ID => XfCurve::Custom,
            _ => XfCurve::Linear,
        }
    }

    /// The transport id (inverse of `from_id` on the 0..=4 + 255 space).
    pub fn id(self) -> u8 {
        match self {
            XfCurve::Linear => 0,
            XfCurve::Sine => 1,
            XfCurve::Cosine => 2,
            XfCurve::ExpIn => 3,
            XfCurve::ExpOut => 4,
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

/// The ONLY place a crossfade weight pair may come from (§ 2): pure,
/// allocation-free, endpoint-exact `f(0)=0, f(1)=1`, and `Linear` returns
/// `t` / `1 − t` verbatim so the default reproduces the pre-series engine
/// bit-for-bit (§ 6). `nodes` are ignored until SAMP-XF-3 wires the custom
/// evaluation — `Custom` (like any dangling selection) degrades to
/// `Linear` (§ 4).
pub fn weights(curve: XfCurve, nodes: &[XfNode], t: f32) -> (f32, f32) {
    let _ = nodes; // XF-3 consumes the node table (SAMP-XF-1: linear fallback).
    let t = t.clamp(0.0, 1.0);
    match curve {
        XfCurve::Linear | XfCurve::Custom => (1.0 - t, t),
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
            (XfCurve::ExpIn, 3), (XfCurve::ExpOut, 4), (XfCurve::Custom, 255)];
        for (c, id) in ids {
            assert_eq!(c.id(), id, "{c:?} id");
            assert_eq!(XfCurve::from_id(id), c, "id {id} round-trip");
            assert!(!c.label().is_empty());
        }
        assert_eq!(XfCurve::label(XfCurve::ExpIn), "exp in");
        assert_eq!(XfCurve::label(XfCurve::ExpOut), "exp out");
        for bogus in [5u8, 42, 128, 254] {
            assert_eq!(XfCurve::from_id(bogus), XfCurve::Linear, "id {bogus}");
        }
        // The persisted form is the u8 (serde of the enum itself is the
        // lowercase string; SamplerMapSave stores the id, § 4).
        assert_eq!(serde_json::to_string(&XfCurve::ExpIn).unwrap(), "\"expin\"");
    }
}
