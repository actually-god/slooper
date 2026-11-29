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

    #[test]
    fn v188_endpoints_and_sums() {
        // § 3 law: every built-in arm is endpoint-exact f(0)=0, f(1)=1.
        // t=0 is exactly (1,0) for ALL arms (sin 0 = 0, cos 0 = 1 are
        // exact); t=1 gives w_hi exactly 1.0 everywhere, w_lo exactly
        // 0.0 for the constant-sum arms — and for `sine` w_lo is cos of
        // the f32-rounded pi/2 (~-4.4e-8), asserted below a hair.
        for id in 0..=4u8 {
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
            let (lo1, hi1) = weights(c, &[], 1.4);
            assert_eq!(hi1, 1.0, "{c:?} clamp high");
        }
        // Constant-sum by law for every arm EXCEPT sine (§ 3): the pair
        // is literally (1 - h, h), so the complement is bitwise exact.
        for id in [0u8, 2, 3, 4] {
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
        for id in 0..=4u8 {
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
        assert!(near(lo, s2) && near(hi, s2), "sine 0.5 = {(lo, hi)}");
        let (lo, hi) = weights(XfCurve::Sine, &[], 0.25);
        assert!(near(hi, (std::f64::consts::PI / 8.0).sin()), "sine .25 hi {hi}");
        let (lo, hi) = weights(XfCurve::Sine, &[], 0.75);
        assert!(near(hi, (3.0 * std::f64::consts::PI / 8.0).sin()), "sine .75 hi {hi}");
        let (lo, hi) = weights(XfCurve::Cosine, &[], 0.5);
        assert_eq!((lo, hi), (0.5, 0.5));
        // e^4 - 1 reference; exp-in(0.5) = (e^2-1)/(e^4-1), (0.25) = (e^1-1)/(...)
        let e4m1 = (4.0f64).exp() - 1.0;
        let (lo, hi) = weights(XfCurve::ExpIn, &[], 0.5);
        assert!(near(hi, ((2.0f64).exp() - 1.0) / e4m1), "expin .5 hi {hi}");
        let (lo, hi) = weights(XfCurve::ExpIn, &[], 0.25);
        assert!(near(hi, ((1.0f64).exp() - 1.0) / e4m1), "expin .25 hi {hi}");
        assert!(hi < 0.033, "exp in must hug LOW: hi {hi}");
        let (lo, hi) = weights(XfCurve::ExpOut, &[], 0.5);
        assert!(near(hi, 1.0 - ((2.0f64).exp() - 1.0) / e4m1), "expout .5 hi {hi}");
        assert!(hi > 0.86 && lo < 0.14, "exp out leads HIGH at t=0.5: {(lo, hi)}");
        let (lo, hi) = weights(XfCurve::ExpOut, &[], 0.25);
        assert!(near(hi, 1.0 - ((3.0f64).exp() - 1.0) / e4m1), "expout .25 hi {hi}");
    }

    #[test]
    fn v188_custom_falls_back_linear() {
        // XF-1 law (§ 4/§ 5): Custom is the linear fallback until
        // SAMP-XF-3 wires the node eval; any node table changes nothing.
        let nodes = [
            XfNode { t: 0.0, v: 0.0, c: 0.0 },
            XfNode { t: 0.62, v: 0.25, c: 0.8 },
            XfNode { t: 1.0, v: 1.0, c: 0.0 },
        ];
        for t in [0.0f32, 0.1, 0.25, 0.5, 0.75, 0.9, 1.0] {
            assert_eq!(
                weights(XfCurve::Custom, &nodes, t),
                weights(XfCurve::Linear, &[], t),
                "custom must equal linear at t={t} (XF-1)"
            );
        }
    }
}
