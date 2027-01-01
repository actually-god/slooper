//! v50 R1: sample-editing engine — the per-sample "properties" feature
//! set common to clip-based DAWs, rendered OFFLINE into a new buffer.
//!
//! Feature set: reverse, ping-pong, per-asset pitch (coarse + fine
//! cents), a pitch-bend sweep across the clip, fade-in/out curves
//! (Lin/Sin/Exp/Log/Sq/Sqrt/Flat), and time stretch preserving pitch.
//!
//! Pipeline order (documented + pinned by tests):
//!
//! ```text
//! stretch -> pitch/bend -> reverse -> ping-pong -> fades.
//! ```
//!
//! Stretch first so pitch sees a stable length; fades last so they
//! always hug the audible head/tail regardless of what came before.
//!
//! v187: `SampleEdit` also carries the sampler's runtime LOOP region
//! (`loop_on` / `loop_start_ms` / `loop_end_ms`), persisted here per
//! asset because this is the per-asset settings struct the project JSON
//! stores. `render` NEVER reads those fields — looping is playback
//! behavior of the bundled sampler's voices, not an offline transform.
//!
//! v190: the runtime PAIR `attack_offset_ms` / `tail_cut_ms` (skip the
//! leading silence/click; truncate before the buffer end, SAMP-LP-2)
//! follows the same rule — `render` never reads them either. The sampler
//! voice starts and stops on the host-clamped window
//! (`synth::trim_window`, served through `SynthHostV1::load_trim`), and
//! its loop region is folded inside that window.

use serde::{Deserialize, Serialize};

/// Fade-curve shapes (the standard fade dropdown set plus extras).
/// `f(t)` maps t in [0,1] to gain, always 0 -> 1 for fade-in; fade-out
/// mirrors it (`1 - f` of the reversed axis is applied by the caller via
/// the same curve evaluated on the tail index).
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Curve {
    /// Straight line.
    Linear,
    /// Sine — smooth at both ends (the common default).
    Sin,
    /// Exponential — slow start.
    Exp,
    /// Logarithmic — fast start.
    Log,
    /// Squared (gentle quadratic).
    Sq,
    /// Square-root (front-loaded).
    Sqrt,
    /// Full instantly (gain 1 everywhere).
    Flat,
}

impl Curve {
    pub const ALL: [Curve; 7] = [
        Curve::Linear,
        Curve::Sin,
        Curve::Exp,
        Curve::Log,
        Curve::Sq,
        Curve::Sqrt,
        Curve::Flat,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Curve::Linear => "linear",
            Curve::Sin => "sine",
            Curve::Exp => "exp",
            Curve::Log => "log",
            Curve::Sq => "sq",
            Curve::Sqrt => "sqrt",
            Curve::Flat => "flat",
        }
    }
    /// Gain at t in [0,1]: 0 = silent, 1 = full.
    pub fn gain(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Curve::Linear => t,
            Curve::Sin => (t * std::f32::consts::FRAC_PI_2).sin(),
            Curve::Exp => t * t * t,
            Curve::Log => t.sqrt(),
            Curve::Sq => t * t,
            Curve::Sqrt => t.powf(0.75),
            Curve::Flat => 1.0,
        }
    }

    /// Interpolation progress for sample pitch bends, shared with the
    /// curve preview. Flat is a fade-only shape; treat it as Linear here.
    pub fn bend_progress(self, t: f32) -> f32 {
        if self == Curve::Flat { Curve::Linear.gain(t) } else { self.gain(t) }
    }
}

/// v2600 (card t_47d2e5d7): the shape of one fade, for the render, the
/// editor's drawing and the curve menus alike.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum FadeShape {
    Preset(Curve),
    /// Bent by hand: a curvature on the automation manager's curve law.
    Custom(f32),
}

impl FadeShape {
    fn new(preset: Curve, curvature: Option<f32>) -> Self {
        curvature.map_or(Self::Preset(preset), Self::Custom)
    }
    /// Gain at t in [0,1]: 0 = silent, 1 = full.
    pub fn gain(self, t: f32) -> f32 {
        match self {
            Self::Preset(curve) => curve.gain(t),
            Self::Custom(c) => crate::automation::warp_wide(c, t),
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Preset(curve) => curve.name(),
            Self::Custom(_) => "custom",
        }
    }
    /// The name, with the amount of a custom shape.
    pub fn label(self) -> String {
        match self {
            Self::Preset(curve) => curve.name().to_owned(),
            Self::Custom(c) => format!("custom {c:+.2}"),
        }
    }
}

/// Per-asset sample settings; stored in the project keyed by asset path.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct SampleEdit {
    pub reverse: bool,
    /// Append the reversed copy after the forward one (ping-pong loop).
    pub pingpong: bool,
    pub pitch_cents: f32,
    /// Pitch-bend offsets added on top of `pitch_cents`, evolving from
    /// start to end across the sample.
    pub bend_start_cents: f32,
    pub bend_end_cents: f32,
    /// Interpolation shape between the bend endpoints. Missing/Linear
    /// uses the legacy straight sweep. Flat is fade-only (Linear fallback).
    #[serde(default = "default_bend_shape", skip_serializing_if = "is_linear_shape")]
    pub bend_shape: Curve,
    /// Output length multiplier. 2.0 = twice as long.
    pub stretch: f32,
    /// true: WSOLA time stretch (pitch preserved, hardware-stretch
    /// style). false: plain resample (length and pitch ride together).
    pub preserve_pitch: bool,
    pub fade_in_ms: f32,
    pub fade_in: Curve,
    /// v2600: curvature of a fade bent by hand (`automation::warp_wide`,
    /// -2..=2). It replaces the preset above until a preset is picked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade_in_curvature: Option<f32>,
    pub fade_out_ms: f32,
    pub fade_out: Curve,
    /// v2600: see `fade_in_curvature`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade_out_curvature: Option<f32>,
    /// v187 (SAMP-LP-1): loop the sample while a sampler voice lives.
    /// This is a RUNTIME region — `render` deliberately never touches the
    /// loop fields, so offline sample-editing (clips, `se_save_as`) keeps
    /// exact one-shot playback; only the bundled sampler's voices loop,
    /// wrapping at `loop_end_ms` back to `loop_start_ms` (see
    /// `synth::set_host_loops` + `SynthHostV1::load_loop`). `loop` is a
    /// Rust keyword, hence `loop_on`.
    #[serde(default)]
    pub loop_on: bool,
    /// Loop start in ms from the buffer head (0 = head).
    #[serde(default)]
    pub loop_start_ms: f32,
    /// Loop end in ms from the buffer head; 0 = sentinel "to the end of
    /// the buffer". The host clamps the region to the buffer and enforces
    /// a minimum span (`synth::MIN_LOOP_FRAMES`).
    #[serde(default)]
    pub loop_end_ms: f32,
    /// v190 (SAMP-LP-2): attack offset in ms from the buffer head —
    /// leading silence/click is skipped: a sampler voice starts at this
    /// frame, before playback AND before any looping. Another RUNTIME
    /// field like the loop trio: `render` never reads it; the host
    /// clamps everything (`synth::trim_window`, `SynthHostV1::load_trim`)
    /// and folds the loop region into the remaining window.
    #[serde(default)]
    pub attack_offset_ms: f32,
    /// v190 (SAMP-LP-2): tail cut in ms truncated from the buffer end —
    /// a voice stops at `len - this` (frame-exact after the host's
    /// clamp), and the loop region can never extend into the cut tail.
    #[serde(default)]
    pub tail_cut_ms: f32,
    /// v195 (SAMP-LP-3): curve id shaping the LOOP-SEAM crossfade
    /// (docs/SAMPLER-XFADE.md § 7) — the same `XfCurve` id space as the
    /// map blend curve (§ 3: 0 linear, 1 sine, 2 cosine, 3 exp in,
    /// 4 exp out, 255 custom), evaluated PER SAMPLE across the seam span
    /// (`synths/sampler.rs` keeps the § 6 weight duplicate). Unlike the
    /// map curve this is per-asset runtime state living on the loop
    /// record (§ 7): it rides `synth::HostLoop::xf_curve` to the script
    /// through `SynthHostV1::load_loop_xf`, never the map bits.
    /// DEFAULT = 1 (`sine`, the one equal-power pair) — a seamless loop
    /// is the feature, so the shipped default must hold energy at the
    /// seam; old projects therefore get the crossfade, never a click.
    /// Inert unless the loop is ON and the track's map mode is not hard
    /// cutoff (§ 7: hard-cutoff maps never crossfade anywhere), and for
    /// regions too short to carry a crossfade (the script sizes the span
    /// and no-ops below its floor). 255 (custom) evaluates as linear
    /// until the § 4 node library reaches the seam — the same
    /// dangling-degradation law § 4: never a panic, never silence.
    #[serde(default = "default_loop_xf")]
    pub loop_xf_curve: u8,
    /// v195: library name of the custom seam curve — used ONLY when
    /// `loop_xf_curve == 255`, targeting the track's
    /// `SamplerMapSave.xf_curves` (§ 7's reuse of § 4's pair). Until a
    /// per-seam name-resolution transport lands, 255 at the seam
    /// evaluates the track's CURRENTLY SELECTED custom curve (the table
    /// `SynthHostV1::load_xf` serves) — with no custom selected the
    /// table is empty and the § 4 degradation law gives linear. Empty /
    /// dangling ⇒ linear. Persisted now so the selection survives.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub loop_xf_name: String,
    /// v442 (card t_64880107, sampler envelope series): per-recording
    /// amplitude envelope of a sampler VOICE (declick). `None` = UNSET /
    /// AUTO — the engine/default cards substitute the shipped value; a
    /// set value is an explicit user choice. NAMING: `attack_offset_ms`
    /// above SKIPS leading audio; these are amplitude-shape fields, hence
    /// the `env_` prefix. Runtime fields like the loop/trim set: `render`
    /// never reads them, the host clamps everything (`synth::env_params`)
    /// and serves them via `SynthHostV1::load_env`. Attack ramp length.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env_attack_ms: Option<f32>,
    /// v442: decay time from the attack peak down to `env_sustain`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env_decay_ms: Option<f32>,
    /// v442: sustain level 0..=1 (1 = no decay stage audible).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env_sustain: Option<f32>,
    /// v442: release ramp length on note-off / tail cut / buffer end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env_release_ms: Option<f32>,
    /// v442: shape id of the env ramps — the `XfCurve` id space (0 linear,
    /// 1 sine, 2 cosine, 3 exp in, 4 exp out, 5 log, 255 custom), reused,
    /// NOT a new enum. Unknown ids fold to linear in the host clamp.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env_curve: Option<u8>,
}

/// v195 § 7 verbatim: the seam default is `sine` (id 1, equal-power) —
/// a per-field default, NOT a different enum.
fn default_loop_xf() -> u8 {
    1
}

fn default_bend_shape() -> Curve {
    Curve::Linear
}

fn is_linear_shape(c: &Curve) -> bool {
    *c == Curve::Linear
}

impl Default for SampleEdit {
    fn default() -> Self {
        Self {
            reverse: false,
            pingpong: false,
            pitch_cents: 0.0,
            bend_start_cents: 0.0,
            bend_end_cents: 0.0,
            bend_shape: Curve::Linear,
            stretch: 1.0,
            preserve_pitch: true,
            fade_in_ms: 0.0,
            fade_in: Curve::Sin,
            fade_in_curvature: None,
            fade_out_ms: 0.0,
            fade_out: Curve::Sin,
            fade_out_curvature: None,
            loop_on: false,
            loop_start_ms: 0.0,
            loop_end_ms: 0.0,
            attack_offset_ms: 0.0,
            tail_cut_ms: 0.0,
            loop_xf_curve: default_loop_xf(),
            loop_xf_name: String::new(),
            env_attack_ms: None,
            env_decay_ms: None,
            env_sustain: None,
            env_release_ms: None,
            env_curve: None,
        }
    }
}

impl SampleEdit {
    pub fn fade_in_shape(&self) -> FadeShape {
        FadeShape::new(self.fade_in, self.fade_in_curvature)
    }

    pub fn fade_out_shape(&self) -> FadeShape {
        FadeShape::new(self.fade_out, self.fade_out_curvature)
    }

    /// True when the edit would return the buffer untouched. Loop fields
    /// participate: a loop-only edit is NOT an identity edit (the
    /// runtime region must survive save/load and the pristine-buffer
    /// reset path), even though `render` leaves the buffer unchanged.
    pub fn is_identity(&self) -> bool {
        *self == SampleEdit::default()
    }

    /// True when [`render`] returns the same buffer for both: the sampler's
    /// loop, trim and envelope settings only act at playback.
    pub(crate) fn same_audio(&self, other: &Self) -> bool {
        let rendered = |e: &Self| {
            let d = Self::default();
            Self {
                loop_on: d.loop_on,
                loop_start_ms: d.loop_start_ms,
                loop_end_ms: d.loop_end_ms,
                attack_offset_ms: d.attack_offset_ms,
                tail_cut_ms: d.tail_cut_ms,
                loop_xf_curve: d.loop_xf_curve,
                loop_xf_name: d.loop_xf_name,
                env_attack_ms: None,
                env_decay_ms: None,
                env_sustain: None,
                env_release_ms: None,
                env_curve: None,
                ..e.clone()
            }
        };
        rendered(self) == rendered(other)
    }

    /// What is left once the audio itself holds what [`render`] did: the
    /// settings that only act at playback, and the stretch mode.
    pub(crate) fn baked(&self) -> Self {
        Self {
            preserve_pitch: self.preserve_pitch,
            loop_on: self.loop_on,
            loop_start_ms: self.loop_start_ms,
            loop_end_ms: self.loop_end_ms,
            attack_offset_ms: self.attack_offset_ms,
            tail_cut_ms: self.tail_cut_ms,
            loop_xf_curve: self.loop_xf_curve,
            loop_xf_name: self.loop_xf_name.clone(),
            env_attack_ms: self.env_attack_ms,
            env_decay_ms: self.env_decay_ms,
            env_sustain: self.env_sustain,
            env_release_ms: self.env_release_ms,
            env_curve: self.env_curve,
            ..Self::default()
        }
    }

    /// Includes saved loop settings even with looping off and explicit
    /// envelope overrides even if they currently sound the same as auto.
    pub(crate) fn has_sampler_settings(&self) -> bool {
        let defaults = Self::default();
        self.loop_on != defaults.loop_on
            || self.loop_start_ms != defaults.loop_start_ms
            || self.loop_end_ms != defaults.loop_end_ms
            || self.attack_offset_ms != defaults.attack_offset_ms
            || self.tail_cut_ms != defaults.tail_cut_ms
            || self.loop_xf_curve != defaults.loop_xf_curve
            || self.loop_xf_name != defaults.loop_xf_name
            || self.env_attack_ms.is_some()
            || self.env_decay_ms.is_some()
            || self.env_sustain.is_some()
            || self.env_release_ms.is_some()
            || self.env_curve.is_some()
    }
}

fn cubic_at(x: &[f32], pos: f64) -> f32 {
    // Catmull-Rom-ish cubic interpolation with edge clamping.
    let i = pos.floor();
    let f = (pos - i) as f32;
    let i = i as usize;
    let g = |k: isize| x[(k.max(0) as usize).min(x.len() - 1)];
    let (a, b, c, d) = (
        g(i as isize - 1),
        g(i as isize),
        g(i as isize + 1),
        g(i as isize + 2),
    );
    let p = -0.5 * a + 1.5 * b - 1.5 * c + 0.5 * d;
    let q = a - 2.5 * b + 2.0 * c - 0.5 * d;
    let r = -0.5 * a + 0.5 * c;
    ((p * f + q) * f + r) * f + b
}

/// Fractional-index resample to EXACTLY `out_len` samples (linear ramp on
/// the read position, cubic on values).
fn resample_to(x: &[f32], out_len: usize) -> Vec<f32> {
    if x.is_empty() || out_len == 0 {
        return vec![0.0; out_len];
    }
    if x.len() == 1 {
        return vec![x[0]; out_len];
    }
    let ratio = (x.len() - 1) as f64 / out_len.max(2) as f64;
    (0..out_len)
        .map(|k| cubic_at(x, k as f64 * ratio))
        .collect()
}

/// WSOLA: raised-cosine overlap-add with best-continuity segment search
/// (no FFT). `factor` = output length / input length.
pub(crate) fn wsola(x: &[f32], factor: f64) -> Vec<f32> {
    if (factor - 1.0).abs() < 1e-3 {
        return x.to_vec();
    }
    wsola_to(x, (x.len() as f64 * factor).max(1.0) as usize).unwrap_or_else(|| x.to_vec())
}

/// v3080: [`wsola`] to EXACTLY `want` samples. The first window is a verbatim
/// copy, so an attack at the start stays sharp and in place. `None` when `x`
/// is too short to hold one window.
fn wsola_to(x: &[f32], want: usize) -> Option<Vec<f32>> {
    let n = x.len();
    // v63: short one-shots need smaller windows. Use the shorter of
    // the two spans so compression also has room for multiple frames.
    let w = (n.min(want) / 6).clamp(64, 2048) & !1;
    if n <= w {
        return None;
    }
    let h = w / 2;
    let search = h / 2;
    let mut out = Vec::with_capacity(want);
    out.extend_from_slice(&x[..w.min(want)]);
    let last = want.saturating_sub(w);
    while out.len() < want {
        // Anchor the analysis search to the synthesis schedule, not the
        // previous winner. Phase-aligned offsets on periodic input can
        // otherwise accumulate until the source end cuts the render short.
        let s = (out.len() - h).min(last);
        let base = ((n - w) as f64 * (s as f64 / last as f64)).round() as usize;
        let lo = base.saturating_sub(search);
        let hi = (base + search).min(n - w);
        let reference = &out[s..s + search];
        // v720: scale the near-tie bias with signal energy, so turning
        // the source down does not change which frames win the search.
        let ms = reference.iter().map(|&v| (v as f64).powi(2)).sum::<f64>() / search as f64;
        let pen = 1e-6 * ms.max(1e-30);
        let mut best = base;
        let mut best_score = f64::MAX;
        for cand in (lo..=hi).step_by(2).chain(std::iter::once(base)) {
            let err = reference.iter().zip(&x[cand..cand + search])
                .map(|(&a, &b)| (a as f64 - b as f64).powi(2)).sum::<f64>();
            let score = err + (cand.abs_diff(base) as f64).powi(2) * pen;
            if score < best_score {
                best_score = score;
                best = cand;
            }
        }

        // The final hop can be shorter than h. Crossfade the actual
        // overlap rather than clipping a window or padding a short render.
        let overlap = out.len() - s;
        let frame = &x[best..best + w];
        for (k, (dst, &src)) in out[s..].iter_mut().zip(frame).enumerate() {
            let angle = std::f32::consts::PI * k as f32 / (overlap - 1) as f32;
            let mix = 0.5 - 0.5 * angle.cos();
            *dst += mix * (src - *dst);
        }
        out.extend_from_slice(&frame[overlap..]);
    }
    Some(out)
}

/// v3080: all of `src` over exactly `want` samples at the same pitch. A
/// source of a few samples has no pitch to keep and is resampled.
pub(crate) fn stretch_to(src: &[f32], want: usize) -> Vec<f32> {
    if src.len() == want {
        return src.to_vec();
    }
    wsola_to(src, want).unwrap_or_else(|| resample_to(src, want))
}

/// v431 (tm-toggle-audio, docs/TEMPO-MAP-DESIGN.md § 7): piecewise
/// time-stretch for PRESERVE RHYTHM. `segs` = `(in_len, out_len)` pairs that
/// consume `src` front to back; segment `j` is stretched by
/// `out_len / in_len` (pitch preserved, ~1.0 copies verbatim) and laid at
/// the running output offset, so the result is EXACTLY `sum(out_len)`
/// samples. Seams: each stretched piece is rendered with pre/post-roll.
/// Its start lag is searched (+-`D`) against the previous piece's overhang
/// so the two are in phase. The overlap uses complementary raised-cosine
/// weights (the pieces are coherent, so amplitudes — not powers — sum to
/// unity: no dip, no click). Deterministic.
pub fn warp(src: &[f32], segs: &[(u64, u64)]) -> Vec<f32> {
    let xf_len: usize = 512; // seam crossfade length
    let search_d: usize = 384; // lag search radius
    let roll: usize = 2048; // pre/post-roll fed to WSOLA
    let total: usize = segs.iter().map(|s| s.1 as usize).sum();
    let mut out = vec![0.0f32; total];
    let fade_in = |k: usize, n: usize| 0.5 - 0.5 * (std::f32::consts::PI * (k as f32 + 0.5) / n as f32).cos();
    let (mut ai, mut oi) = (0usize, 0usize);
    let mut prev_tail: Vec<f32> = Vec::new();
    for (j, &(il, ol)) in segs.iter().enumerate() {
        let (il, ol) = (il as usize, ol as usize);
        let last = j + 1 == segs.len();
        let ident = il == 0 || il.abs_diff(ol) <= 1;
        let next_ident = segs.get(j + 1).is_none_or(|n| n.0.abs_diff(n.1) <= 1);
        // Two verbatim neighbours are already continuous: no seam at all.
        let xf = if last || (ident && next_ident) { 0 } else { xf_len.min(ol / 2).min(il / 2) };
        let factor = ol as f64 / il.max(1) as f64;
        let ext_src = if ident { xf } else { (xf as f64 / factor).ceil() as usize };
        let a = ai.min(src.len());
        let pre = a.min(roll);
        let b_end = (ai + il + ext_src).min(src.len()).max(a);
        let post = (src.len() - b_end).min(roll);
        let piece = &src[a - pre..b_end + post];
        let (y, pre_out) = if ident || piece.is_empty() {
            (piece.to_vec(), pre)
        } else {
            // Supply silence as context where the source has no real
            // pre/post-roll; seams inside the source use adjacent audio.
            let zp = if a == 0 { roll } else { 0 };
            let zq = if post < roll && b_end == src.len() { roll } else { 0 };
            let mut padded = Vec::with_capacity(zp + piece.len() + zq);
            padded.resize(zp, 0.0);
            padded.extend_from_slice(piece);
            padded.resize(zp + piece.len() + zq, 0.0);
            // Allow extra synthesis room if this segment's estimated
            // pre-roll and seam leave less than ol samples to copy.
            let need = ol + xf + (zp + pre) * 3 / 2 + 8;
            let mut f_try = factor;
            let mut y = wsola(&padded, f_try);
            for _ in 0..3 {
                let eff = y.len() as f64 / padded.len() as f64;
                if y.len() as f64 >= need as f64 * 0.999 || eff <= 0.0 {
                    break;
                }
                f_try *= need as f64 / y.len() as f64;
                y = wsola(&padded, f_try);
            }
            let eff = y.len() as f64 / padded.len() as f64;
            (y, ((zp + pre) as f64 * eff).round() as usize)
        };
        let mut start = pre_out;
        let head = prev_tail.len();
        if head > 0 {
            let lo = pre_out.saturating_sub(search_d);
            let hi = (pre_out + search_d).min(y.len().saturating_sub(head));
            let mut best = f64::MAX;
            let mut cand = lo;
            while cand <= hi {
                let mut err = 0.0f64;
                for (k, &pt) in prev_tail.iter().enumerate() {
                    let d = pt as f64 - y.get(cand + k).copied().unwrap_or(0.0) as f64;
                    err += d * d;
                }
                let score = err + (cand.abs_diff(pre_out) as f64).powi(2) * 1e-9;
                if score < best {
                    best = score;
                    start = cand;
                }
                cand += 1;
            }
        }
        for k in 0..ol {
            let v = y.get(start + k).copied().unwrap_or(0.0);
            let w = if k < head { fade_in(k, head) } else { 1.0 };
            let mut v = v * w;
            if k < head {
                v += prev_tail[k] * (1.0 - fade_in(k, head));
            }
            out[oi + k] = v;
        }
        prev_tail = (0..xf)
            .map(|k| y.get(start + ol + k).copied().unwrap_or(0.0))
            .collect();
        ai += il;
        oi += ol;
    }
    out
}

/// Rate-table resolution for shaped pitch bends (512 steps spans the sweep;
/// the legacy linear path keeps its own exact loop).
const BEND_SHAPE_STEPS: usize = 512;

/// Render a nonlinear bend. Pitch specifies source frames per output
/// frame, so the mean of *rate*, not of cents, sets the duration. Integrate
/// the linearly interpolated rate table to span the source without cutting
/// the ramp short or holding the ending pitch for an extra tail.
fn render_shaped_bend(src: &[f32], p0: f32, p1: f32, shape: Curve) -> Vec<f32> {
    let rates: [f64; BEND_SHAPE_STEPS + 1] = std::array::from_fn(|i| {
        let progress = shape.bend_progress(i as f32 / BEND_SHAPE_STEPS as f32) as f64;
        let cents = p0 as f64 + (p1 as f64 - p0 as f64) * progress;
        2f64.powf(cents / 1200.0)
    });
    let mut area = [0.0; BEND_SHAPE_STEPS + 1];
    for (i, pair) in rates.windows(2).enumerate() {
        area[i + 1] = area[i] + (pair[0] + pair[1]) * 0.5;
    }
    let frames_per_step = (src.len() - 1) as f64 / area[BEND_SHAPE_STEPS];
    let duration = frames_per_step * BEND_SHAPE_STEPS as f64;
    if !duration.is_finite() {
        return src.to_vec();
    }
    (0..(duration.ceil() as usize).max(1))
        .map(|i| {
            let t = i as f64 / frames_per_step;
            let step = (t as usize).min(BEND_SHAPE_STEPS - 1);
            let f = t - step as f64;
            let a = rates[step];
            let within_step = f * (a + 0.5 * f * (rates[step + 1] - a));
            cubic_at(src, (area[step] + within_step) * frames_per_step)
        })
        .collect()
}

/// Render `src` (mono, at `sr`) through `e`. Deterministic; identity
/// edits clone. See module docs for the pipeline order.
pub fn render(src: &[f32], sr: u32, e: &SampleEdit) -> Vec<f32> {
    if src.is_empty() || e.is_identity() {
        return src.to_vec();
    }
    let sr = sr.max(1) as f64;
    let mut buf: Vec<f32> = src.to_vec();

    // 1) stretch.
    let st = if e.stretch.is_finite() {
        e.stretch.clamp(0.05, 20.0)
    } else {
        1.0
    };
    if (st - 1.0).abs() > 1e-3 {
        buf = if e.preserve_pitch {
            wsola(&buf, st as f64)
        } else {
            resample_to(&buf, ((buf.len() as f64) * st as f64).max(1.0) as usize)
        };
    }

    // 2) pitch + bend sweep. Sample-window semantics: pitch is
    // a PLAYBACK-RATE change, so the buffer length follows the rate
    // (one octave up = half as long). The bend ramp spans the output.
    let p0 = e.pitch_cents + e.bend_start_cents;
    let p1 = e.pitch_cents + e.bend_end_cents;
    let bent = p0.abs() > 0.01 || p1.abs() > 0.01;
    if bent && buf.len() > 2 {
        if p0 != p1 && !matches!(e.bend_shape, Curve::Linear | Curve::Flat) {
            buf = render_shaped_bend(&buf, p0, p1, e.bend_shape);
        } else {
            // Keep the exact operations (including f32 endpoint math),
            // rounding and stop condition for legacy/Linear projects.
            let n = buf.len();
            let avg = 0.5 * (p0 + p1) as f64;
            let exp_len = ((n as f64) / (2f64).powf(avg / 1200.0)).max(1.0) as usize;
            let mut out = Vec::with_capacity(exp_len + 8);
            let mut pos = 0.0f64;
            let mut k = 0usize;
            while pos + 2.0 < n as f64 && k <= exp_len * 2 + 8 {
                let tt = (k as f64 / exp_len.max(1) as f64).clamp(0.0, 1.0);
                let cents = p0 as f64 + (p1 - p0) as f64 * tt;
                out.push(cubic_at(&buf, pos));
                pos += (2f64).powf(cents / 1200.0);
                k += 1;
            }
            if out.is_empty() {
                out.push(buf[0]);
            }
            buf = out;
        }
    }

    // 3) reverse.
    if e.reverse {
        buf.reverse();
    }

    // 4) ping-pong: forward then reversed.
    if e.pingpong && buf.len() > 1 {
        let mut pp = Vec::with_capacity(buf.len() * 2);
        pp.extend_from_slice(&buf);
        pp.extend(buf.iter().rev().copied());
        buf = pp;
    }

    // 5) fades.
    let ms2n = |ms: f32, len: usize| -> usize {
        if ms.is_finite() && ms > 0.0 {
            ((ms as f64 * sr / 1000.0) as usize).min(len)
        } else {
            0
        }
    };
    let (fade_in, fade_out) = (e.fade_in_shape(), e.fade_out_shape());
    let n_in = ms2n(e.fade_in_ms, buf.len());
    for (k, v) in buf.iter_mut().enumerate().take(n_in) {
        *v *= fade_in.gain(k as f32 / n_in.max(1) as f32);
    }
    let n_out = ms2n(e.fade_out_ms, buf.len());
    let ntot = buf.len();
    for k in 0..n_out {
        let idx = ntot - 1 - k;
        buf[idx] *= fade_out.gain(k as f32 / n_out.max(1) as f32);
    }
    buf
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(n: usize, freq_hz: f32, sr: u32) -> Vec<f32> {
        (0..n)
            .map(|i| (2.0 * std::f32::consts::PI * freq_hz * i as f32 / sr as f32).sin())
            .collect()
    }
    fn zc_freq(x: &[f32], sr: u32) -> f32 {
        let mut z = 0.0f32;
        for w in x.windows(2) {
            if w[0] <= 0.0 && w[1] > 0.0 {
                z += 1.0;
            }
        }
        z / (x.len() as f32 / sr as f32)
    }

    #[test]
    fn identity_is_a_clone() {
        let s: Vec<f32> = vec![0.25, -0.1, 0.8, 0.0];
        // sr 0 -> render keeps the guard path.
        assert_eq!(render(&s, 0, &SampleEdit::default()), s);
    }

    #[test]
    fn reverse_flips() {
        let s: Vec<f32> = (0..64).map(|i| i as f32).collect();
        let o = render(
            &s,
            48000,
            &SampleEdit {
                reverse: true,
                ..Default::default()
            },
        );
        assert_eq!(o.first(), Some(&63.0));
        assert_eq!(o.last(), Some(&0.0));
    }

    #[test]
    fn pingpong_doubles_and_mirrors() {
        let s: Vec<f32> = (0..100).map(|i| i as f32).collect();
        let o = render(
            &s,
            48000,
            &SampleEdit {
                pingpong: true,
                ..Default::default()
            },
        );
        assert_eq!(o.len(), 200);
        assert_eq!(o[100], 99.0);
        assert_eq!(o[199], 0.0);
        assert_eq!(&o[..100], &s[..]);
    }

    #[test]
    fn fade_in_curves_have_expected_shapes() {
        let s = vec![1.0f32; 4800]; // 100 ms @ 48k
        for c in Curve::ALL {
            let e = SampleEdit {
                fade_in_ms: 100.0,
                fade_in: c,
                ..Default::default()
            };
            let o = render(&s, 48000, &e);
            assert!(o[0].abs() < 1e-6 || c == Curve::Flat, "{c:?} head silent");
            assert!(o[s.len() - 1] > 0.99, "{c:?} tail ~full");
            assert!(o[2400] > 0.0 && o[2400] <= 1.0, "{c:?} mid in range");
        }
        // linear mid is exactly half.
        let o = render(
            &s,
            48000,
            &SampleEdit {
                fade_in_ms: 100.0,
                fade_in: Curve::Linear,
                ..Default::default()
            },
        );
        assert!((o[2400] - 0.5).abs() < 0.01);
    }

    #[test]
    fn fade_out_silences_the_tail() {
        let s = vec![1.0f32; 4800];
        let o = render(
            &s,
            48000,
            &SampleEdit {
                fade_out_ms: 50.0,
                fade_out: Curve::Linear,
                ..Default::default()
            },
        );
        assert!(o[4799].abs() < 0.01);
        assert!((o[4799 - 2400] - 1.0).abs() < 1e-6, "before the fade: full");
    }

    #[test]
    fn pitch_up_octave_doubles_zero_crossings() {
        let s = sine(48000, 220.0, 48000);
        let o = render(
            &s,
            48000,
            &SampleEdit {
                pitch_cents: 1200.0,
                ..Default::default()
            },
        );
        let f = zc_freq(&o, 48000);
        assert!((f - 440.0).abs() < 12.0, "got {f}");
    }

    #[test]
    fn pitch_bend_sweeps_upward() {
        let s = sine(48000, 200.0, 48000);
        let o = render(
            &s,
            48000,
            &SampleEdit {
                bend_start_cents: 0.0,
                bend_end_cents: 1200.0,
                ..Default::default()
            },
        );
        let q = o.len() / 4;
        let head = zc_freq(&o[..q], 48000);
        let tail = zc_freq(&o[3 * q..], 48000);
        assert!(tail > head * 1.5, "sweep up: {head} -> {tail}");
    }

    #[test]
    fn v1095_bend_shape_legacy_exact_and_roundtrip() {
        // Fractional offsets also pin the legacy f32 average/delta math.
        let old = r#"{"reverse":false,"pingpong":false,"pitch_cents":57.1,
            "bend_start_cents":-37.2,"bend_end_cents":1123.4,"stretch":1.0,
            "preserve_pitch":true,"fade_in_ms":0.0,"fade_in":"Sin",
            "fade_out_ms":0.0,"fade_out":"Sin"}"#;
        let edit: SampleEdit = serde_json::from_str(old).unwrap();
        let linear = SampleEdit { bend_shape: Curve::Linear, ..edit.clone() };
        assert_eq!(edit, linear);
        assert!(!serde_json::to_value(&linear).unwrap().as_object().unwrap().contains_key("bend_shape"));

        let src = sine(8192, 200.0, 48000);
        let start = 57.1f32 - 37.2;
        let end = 57.1f32 + 1123.4;
        let expected_frames = (src.len() as f64 / 2f64.powf((start + end) as f64 / 2400.0)) as usize;
        let mut pos = 0.0;
        let mut legacy = Vec::new();
        for i in 0..=expected_frames * 2 + 8 {
            if pos + 2.0 >= src.len() as f64 { break; }
            legacy.push(cubic_at(&src, pos));
            let t = (i as f64 / expected_frames as f64).min(1.0);
            pos += 2f64.powf((start as f64 + (end - start) as f64 * t) / 1200.0);
        }
        assert_eq!(render(&src, 48000, &edit), legacy);
        assert_eq!(render(&src, 48000, &linear), legacy);

        let shaped = SampleEdit { bend_shape: Curve::Exp, ..linear };
        let json = serde_json::to_value(&shaped).unwrap();
        assert_eq!(json["bend_shape"], "Exp");
        let restored: SampleEdit = serde_json::from_value(json).unwrap();
        assert_eq!(restored, shaped);
        assert_eq!(render(&src, 48000, &restored), render(&src, 48000, &shaped));
    }

    #[test]
    fn v1095_bend_shape_changes_mid_pitch_but_keeps_both_rates() {
        // A sine makes the midpoint frequency directly measurable. A
        // sample-index ramp reveals the consumed source frames per output
        // frame near both ends, independently of tone-period quantization.
        let sine = sine(48000, 200.0, 48000);
        let ramp: Vec<_> = (0..48000).map(|i| i as f32).collect();
        let mid_hz = |buf: &[f32]| zc_freq(&buf[3 * buf.len() / 8..5 * buf.len() / 8], 48000);
        for (start, end) in [(0.0, 1200.0), (1200.0, 0.0)] {
            let linear = SampleEdit { bend_start_cents: start, bend_end_cents: end, ..Default::default() };
            let shaped = SampleEdit { bend_shape: Curve::Exp, ..linear.clone() };
            let delta_hz = mid_hz(&render(&sine, 48000, &shaped)) - mid_hz(&render(&sine, 48000, &linear));
            assert!(delta_hz * (start - end).signum() > 30.0, "midpoint must stay closer to start: {delta_hz} Hz");
            let pos = render(&ramp, 48000, &shaped);
            let n = pos.len();
            let head = (pos[32] - pos[8]) / 24.0;
            let tail = (pos[n - 8] - pos[n - 32]) / 24.0;
            assert!((head - 2f32.powf(start / 1200.0)).abs() < 0.01, "start rate: {head}");
            assert!((tail - 2f32.powf(end / 1200.0)).abs() < 0.01, "end rate: {tail}");
            assert!(pos[n - 1] > 47996.0, "bend should span source: {}", pos[n - 1]);
        }
    }

    #[test]
    fn stretch_compress_changes_length() {
        let s: Vec<f32> = sine(48000, 200.0, 48000)
            .into_iter()
            // add noise so WSOLA has real material to align on
            .map(|v| v + 0.3 * (v * 913.7).sin())
            .collect();
        let e = SampleEdit {
            stretch: 1.6,
            preserve_pitch: true,
            ..Default::default()
        };
        let o = render(&s, 48000, &e);
        let ratio = o.len() as f32 / s.len() as f32;
        assert!((ratio - 1.6).abs() < 0.25, "stretch ratio {ratio}");
    }

    #[test]
    fn stretch_no_pitch_preserve_acts_as_resample() {
        let s = sine(48000, 300.0, 48000);
        let o = render(
            &s,
            48000,
            &SampleEdit {
                stretch: 2.0,
                preserve_pitch: false,
                ..Default::default()
            },
        );
        assert!((o.len() as f32 / s.len() as f32 - 2.0).abs() < 0.02);
        assert!((zc_freq(&o, 48000) - 150.0).abs() < 6.0, "pitch halves");
    }

    /// v431: piecewise warp lays EXACT output lengths, passes ratio-1
    /// segments through verbatim and joins stretched pieces without a step.
    #[test]
    fn v431_warp_exact_lengths_identity_and_seam() {
        let x = sine(96_000, 440.0, 48_000);
        // all-identity: byte-for-byte the source.
        let same = warp(&x, &[(48_000, 48_000), (48_000, 48_000)]);
        assert_eq!(same.len(), x.len());
        assert!(same.iter().zip(&x).all(|(a, b)| a.to_bits() == b.to_bits()), "identity warp copies");
        // identity then 4/3 stretch: exact total, bounded seam step.
        let y = warp(&x, &[(48_000, 48_000), (48_000, 64_000)]);
        assert_eq!(y.len(), 112_000);
        let slope = 2.0 * std::f32::consts::PI * 440.0 / 48_000.0;
        let worst = y[47_000..49_000].windows(2).fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()));
        assert!(worst < 2.0 * slope, "seam step {worst} vs slope {slope}");
        let pk = y.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!(pk < 1.05, "no amplitude pile-up at the seam: {pk}");
        // pitch kept in the stretched half (zero crossings per second).
        let f = zc_freq(&y[60_000..104_000], 48_000);
        assert!((f - 440.0).abs() < 0.08 * 440.0, "pitch {f}");
        // compress too (3/4): exact length.
        assert_eq!(warp(&x, &[(48_000, 48_000), (48_000, 36_000)]).len(), 84_000);
    }

    #[test]
    fn v63_wsola_periodic_tone_hits_target() {
        // Pure sine = the WSOLA tie-break torture case: every
        // period-aligned candidate scores (near) zero continuity error,
        // and a naive strict-less scan picked the EARLIEST tie every
        // frame, creeping the analysis cursor backwards — a "compressed"
        // stretch rendered LONGER than the source. Exact ratios remain
        // unreachable on a pure tone by design (WSOLA aligns to the
        // period; forcing `target` hops through a periodic signal would
        // click every frame). What MUST hold — and what v50 violated:
        // compression shrinks, expansion grows, pitch survives.
        for factor in [0.6f64, 0.86, 1.4] {
            let s = sine(48_000, 220.0, 48_000);
            let o = render(
                &s,
                48_000,
                &SampleEdit {
                    stretch: factor as f32,
                    preserve_pitch: true,
                    ..Default::default()
                },
            );
            let ratio = o.len() as f64 / s.len() as f64;
            if factor < 1.0 {
                assert!(ratio < 1.0, "periodic compress {factor}: grew to {ratio}");
            } else {
                assert!(ratio > 1.05, "periodic expand {factor}: shrank to {ratio}");
            }
            let (f0, f) = (zc_freq(&s, 48_000), zc_freq(&o, 48_000));
            assert!((f - f0).abs() < 0.08 * f0, "pitch kept: {f0} -> {f}");
        }
    }

    #[test]
    fn v1156_keep_pitch_lengthens_periodic_sample() {
        let sr = 48_000;
        let src: Vec<f32> = (0..96_000).map(|i| (i as f32 * 0.05).sin() * 0.4).collect();
        let edit = SampleEdit { stretch: 1.1509, preserve_pitch: true, ..Default::default() };
        let out = render(&src, sr, &edit);
        assert!(out.len() > src.len(), "stretch ×{}: {} -> {} frames", edit.stretch, src.len(), out.len());

        // The added portion must still carry the original tone, not a
        // pitch-shifted resample or a zero-padded tail.
        let tail = &out[src.len()..];
        assert!(tail.iter().any(|sample| sample.abs() > 0.2), "stretched tail is silent");
        let original_hz = zc_freq(&src, sr);
        let tail_hz = zc_freq(tail, sr);
        assert!((tail_hz - original_hz).abs() < 0.08 * original_hz,
            "pitch changed: {original_hz} -> {tail_hz} Hz");
    }

    /// v720: the same clip must stretch the same way at ANY level. The v63
    /// tie-break penalty was absolute while the continuity error scales with
    /// gain^2, so quiet material lost the tie-break (longer output, different
    /// frame alignment). Measured pre-fix: 220 Hz tone + noise, factor 0.86,
    /// 48000 -> 41984 samples at unit gain, 42304 at gain <= 0.3.
    #[test]
    fn v720_wsola_length_and_alignment_independent_of_gain() {
        let mut st = 777u32;
        let base: Vec<f32> = (0..48_000)
            .map(|i| {
                st = st.wrapping_mul(1664525).wrapping_add(1013904223);
                let n = (st >> 8) as f32 / 8_388_608.0 - 1.0;
                0.3 * n + 0.5 * (i as f32 * 2.0 * std::f32::consts::PI * 220.0 / 48_000.0).sin()
            })
            .collect();
        let edit = |f: f32| SampleEdit { stretch: f, preserve_pitch: true, ..Default::default() };
        for factor in [0.86f32, 0.6, 1.3] {
            let r1 = render(&base, 48_000, &edit(factor));
            let ratio = r1.len() as f64 / base.len() as f64;
            assert!((ratio - factor as f64).abs() < 0.08, "unit-gain ratio {factor}: {ratio}");
            let peak = r1.iter().fold(0.0f32, |m, v| m.max(v.abs()));
            for g in [0.3f32, 0.03, 1e-3] {
                let xs: Vec<f32> = base.iter().map(|v| v * g).collect();
                let rg = render(&xs, 48_000, &edit(factor));
                assert_eq!(rg.len(), r1.len(), "factor {factor} gain {g}: length differs with level");
                let worst = rg.iter().zip(&r1).fold(0.0f32, |m, (a, b)| m.max((a - g * b).abs()));
                assert!(worst < 1e-2 * g * peak.max(1e-3), "factor {factor} gain {g}: alignment differs, worst {worst}");
            }
        }
    }

    #[test]
    fn v63_wsola_short_oneshot_hits_target() {
        // The v50 stall class: a 100 ms one-shot (4800 samples) cannot
        // host a 2048-sample window with room to search — the cursor
        // clamped and re-stamped the last frame until the allocation was
        // exhausted, so "compress to 0.86" rendered 1.29x LONGER. Short
        // buffers now shrink the WSOLA window and must land near the
        // requested multiplier. Noise-dominant material: no periodicity
        // for WSOLA to snap to, so the analysis hop tracks `target` and
        // the ratio is tight (pure tones CANNOT pin the ratio —
        // period-snapping frames the hop; that case lives in
        // v63_wsola_periodic_tone_hits_target).
        for factor in [0.6f64, 0.86, 1.3] {
            let mut st = 12345u32;
            let s: Vec<f32> = (0..4800)
                .map(|i| {
                    st = st
                        .wrapping_mul(1664525)
                        .wrapping_add(1013904223);
                    let n = (st >> 8) as f32 / 8_388_608.0 - 1.0;
                    0.6 * n
                        + 0.5 * (i as f32 * 2.0 * std::f32::consts::PI * 220.0 / 48_000.0).sin()
                })
                .collect();
            let o = render(
                &s,
                48_000,
                &SampleEdit {
                    stretch: factor as f32,
                    preserve_pitch: true,
                    ..Default::default()
                },
            );
            let ratio = o.len() as f64 / s.len() as f64;
            assert!(
                (ratio - factor).abs() < 0.16,
                "one-shot stretch {factor}: ratio {ratio} ({})",
                o.len()
            );
            // And it must still SOUND like the source: a plain resample
            // would move the tone's energy to f0/factor; WSOLA keeps it
            // at f0. Zero-crossing density is meaningless under the
            // noise term, so measure spectral energy (Goertzel) instead.
            let f0 = 220.0f32;
            let at = |x: &[f32], freq: f32| {
                let w = 2.0f64 * std::f64::consts::PI * (freq as f64) / 48_000.0f64;
                let coeff = 2.0 * w.cos();
                let (mut s1, mut s2) = (0.0f64, 0.0f64);
                for &v in x {
                    let s0 = v as f64 + coeff * s1 - s2;
                    s2 = s1;
                    s1 = s0;
                }
                s1 * s1 + s2 * s2 - coeff * s1 * s2
            };
            // The regression class this guards: the keep-pitch path
            // silently degenerating into a plain resample. Render the
            // resample reference (preserve_pitch=false) and require the
            // WSOLA output to be a different signal — while the
            // reference itself proves the pitch DID move there (probe
            // sanity: Goertzel energy follows f0/factor on the
            // resampled audio, and stays near f0 on the WSOLA audio).
            let o2 = render(
                &s,
                48_000,
                &SampleEdit {
                    stretch: factor as f32,
                    preserve_pitch: false,
                    ..Default::default()
                },
            );
            let identical = o.len() == o2.len()
                && o.iter().zip(o2.iter()).all(|(a, b)| (a - b).abs() < 1e-6);
            assert!(
                !identical,
                "keep-pitch stretch degenerated to a resample at {factor}"
            );
            assert!(
                at(&o2, f0 / factor as f32) > at(&o2, f0) * 4.0,
                "resample reference must move the pitch ({factor})"
            );
            assert!(
                at(&o, f0) > at(&o2, f0) * 4.0,
                "keep-pitch output must retain f0 energy the resample loses ({factor}): \
                 wsola p({f0})={:.3e} vs resample p({f0})={:.3e}",
                at(&o, f0),
                at(&o2, f0)
            );
        }
    }

    #[test]
    fn pipeline_order_is_stable() {
        // reverse + pingpong + fades: fades hug the FINAL head/tail.
        let s = vec![1.0f32; 2400];
        let e = SampleEdit {
            reverse: true,
            pingpong: true,
            fade_in_ms: 100.0,
            fade_in: Curve::Linear,
            fade_out_ms: 100.0,
            fade_out: Curve::Linear,
            ..Default::default()
        };
        let o = render(&s, 48000, &e);
        assert_eq!(o.len(), 4800);
        assert!(o[0].abs() < 1e-6);
        assert!(o[4799].abs() < 1e-6);
    }

    // ===================== v187 acceptance pins (SAMP-LP-1) =====================
    //
    // Loop params ride SampleEdit (per-asset, project JSON). They must
    // round-trip, old projects must load untouched, and render() must
    // never touch them (clips stay one-shots — looping is a sampler
    // voice runtime behavior; card t_d1583352).

    #[test]
    fn v187_sampleedit_loop_json_roundtrip() {
        let e = SampleEdit {
            loop_on: true,
            loop_start_ms: 12.5,
            loop_end_ms: 340.25,
            // + a normal edit, so the loop fields ride a real edit set.
            fade_in_ms: 10.0,
            ..Default::default()
        };
        let j = serde_json::to_string(&e).unwrap();
        let back: SampleEdit = serde_json::from_str(&j).unwrap();
        assert_eq!(back, e, "loop fields lost in JSON round-trip");
        // The three fields must actually be in the serialized form
        // (persistence is the acceptance criterion, not just equality).
        for needle in ["\"loop_on\":true", "\"loop_start_ms\":12.5", "\"loop_end_ms\":340.25"] {
            assert!(j.contains(needle), "JSON lacks {needle}: {j}");
        }
    }

    #[test]
    fn v187_sampleedit_old_json_defaults() {
        // A project saved before v187: no loop or trim (v190) fields at
        // all. It must load as OFF (serde defaults), never error, never loop.
        let old = r#"{"reverse":true,"pingpong":true,"pitch_cents":100.0,
            "bend_start_cents":0.0,"bend_end_cents":0.0,"stretch":1.0,
            "preserve_pitch":true,"fade_in_ms":0.0,"fade_in":"Sin",
            "fade_out_ms":0.0,"fade_out":"Sin"}"#;
        let e: SampleEdit = serde_json::from_str(old).unwrap();
        assert!(e.reverse && e.pingpong && (e.pitch_cents - 100.0).abs() < 1e-6, "old fields kept");
        assert!(!e.loop_on && e.loop_start_ms == 0.0 && e.loop_end_ms == 0.0, "old project = OFF");
        assert!(e.attack_offset_ms == 0.0 && e.tail_cut_ms == 0.0, "old project = untrimmed");
    }

    #[test]
    fn v187_render_ignores_loop_fields() {
        // Loop ON with a real region must leave the offline render a
        // byte-exact clone (identity path), and must not perturb any of
        // the transforms that DO render.
        let s: Vec<f32> = (0..640).map(|i| (i as f32 * 0.13).sin()).collect();
        let looped = SampleEdit {
            loop_on: true,
            loop_start_ms: 4.0,
            loop_end_ms: 8.0,
            ..Default::default()
        };
        assert_eq!(render(&s, 48000, &looped), s, "loop-only edit must render untouched");
        // Combined with a real transform: identical to that transform
        // alone (the loop fields are inert in this code path).
        let base = SampleEdit { reverse: true, fade_out_ms: 5.0, ..Default::default() };
        let both = SampleEdit { reverse: true, fade_out_ms: 5.0, loop_on: true, loop_start_ms: 2.0, loop_end_ms: 4.0, ..Default::default() };
        assert_eq!(render(&s, 48000, &both), render(&s, 48000, &base), "loop fields perturbed render");
    }

    // ===================== v190 acceptance pins (SAMP-LP-2) =====================
    //
    // Attack/tail trim fields ride SampleEdit (per-asset, project JSON)
    // exactly like the loop trio: round-trip, old projects load them as
    // 0.0, and render() must never touch them — the trim window is
    // runtime playback behavior of the bundled sampler's voices
    // (card t_22ddd221).

    #[test]
    fn v190_sampleedit_trim_json_roundtrip() {
        let e = SampleEdit {
            attack_offset_ms: 3.5,
            tail_cut_ms: 12.25,
            // + a runtime loop field, so the trio and the pair persist together.
            loop_on: true,
            ..Default::default()
        };
        let j = serde_json::to_string(&e).unwrap();
        let back: SampleEdit = serde_json::from_str(&j).unwrap();
        assert_eq!(back, e, "trim fields lost in JSON round-trip");
        // The fields must actually be in the serialized form (persistence
        // is the acceptance criterion, not just equality).
        for needle in ["\"attack_offset_ms\":3.5", "\"tail_cut_ms\":12.25", "\"loop_on\":true"] {
            assert!(j.contains(needle), "JSON lacks {needle}: {j}");
        }
    }

    #[test]
    fn v190_render_ignores_trim_fields() {
        // A trim-only edit must render a byte-exact clone (the fields are
        // runtime-only), and must not perturb the transforms that DO
        // render — same law as the loop trio above.
        let s: Vec<f32> = (0..640).map(|i| (i as f32 * 0.13).sin()).collect();
        let trimmed = SampleEdit {
            attack_offset_ms: 10.0,
            tail_cut_ms: 20.0,
            ..Default::default()
        };
        assert_eq!(render(&s, 48000, &trimmed), s, "trim-only edit must render untouched");
        let base = SampleEdit { reverse: true, fade_in_ms: 5.0, ..Default::default() };
        let both = SampleEdit { reverse: true, fade_in_ms: 5.0, attack_offset_ms: 8.0, tail_cut_ms: 4.0, ..Default::default() };
        assert_eq!(render(&s, 48000, &both), render(&s, 48000, &base), "trim fields perturbed render");
    }

    // ===================== v442 acceptance pins (sampler env model) =====================

    #[test]
    fn v442_env_fields_default_unset_and_old_json_loads() {
        let d = SampleEdit::default();
        assert!(
            d.env_attack_ms.is_none()
                && d.env_decay_ms.is_none()
                && d.env_sustain.is_none()
                && d.env_release_ms.is_none()
                && d.env_curve.is_none(),
            "default = every env field UNSET/auto"
        );
        // A pre-v442 project (carries even v195 loop fields) loads clean.
        let old = r#"{"reverse":false,"pingpong":false,"pitch_cents":0.0,
            "bend_start_cents":0.0,"bend_end_cents":0.0,"stretch":1.0,
            "preserve_pitch":true,"fade_in_ms":0.0,"fade_in":"Sin",
            "fade_out_ms":0.0,"fade_out":"Sin","loop_on":true,"tail_cut_ms":4.0}"#;
        let e: SampleEdit = serde_json::from_str(old).expect("old JSON must load");
        assert!(e.loop_on && e.tail_cut_ms == 4.0, "old fields kept");
        assert_eq!(e.env_attack_ms, None);
        assert_eq!(e.env_curve, None);
        assert!(!e.is_identity(), "loop edit stays non-identity");
        // Explicit null also reads as unset.
        let e2: SampleEdit = serde_json::from_str(
            &old.replace("\"loop_on\":true", "\"loop_on\":true,\"env_sustain\":null"),
        )
        .unwrap();
        assert_eq!(e2.env_sustain, None);
    }

    #[test]
    fn v442_env_fields_serde_round_trip_and_unset_not_serialized() {
        let d = serde_json::to_string(&SampleEdit::default()).unwrap();
        assert!(!d.contains("env_"), "unset env fields must not serialize: {d}");
        let e = SampleEdit {
            env_attack_ms: Some(1.5),
            env_decay_ms: Some(20.0),
            env_sustain: Some(0.75),
            env_release_ms: Some(8.25),
            env_curve: Some(1),
            ..Default::default()
        };
        assert!(!e.is_identity(), "an env-only edit is NOT identity (must persist)");
        let j = serde_json::to_string(&e).unwrap();
        for needle in ["\"env_attack_ms\":1.5", "\"env_decay_ms\":20.0", "\"env_sustain\":0.75", "\"env_release_ms\":8.25", "\"env_curve\":1"] {
            assert!(j.contains(needle), "missing {needle} in {j}");
        }
        let back: SampleEdit = serde_json::from_str(&j).unwrap();
        assert_eq!(back, e, "round trip");
        // A partially set record keeps unset fields unset.
        let part = SampleEdit { env_release_ms: Some(3.0), ..Default::default() };
        let back: SampleEdit = serde_json::from_str(&serde_json::to_string(&part).unwrap()).unwrap();
        assert_eq!(back, part);
        assert_eq!(back.env_attack_ms, None);
    }

    #[test]
    fn v442_render_ignores_env_fields() {
        let s: Vec<f32> = (0..640).map(|i| (i as f32 * 0.13).sin()).collect();
        let env = SampleEdit {
            env_attack_ms: Some(5.0),
            env_decay_ms: Some(9.0),
            env_sustain: Some(0.5),
            env_release_ms: Some(7.0),
            env_curve: Some(2),
            ..Default::default()
        };
        assert_eq!(render(&s, 48000, &env), s, "env-only edit must render untouched");
        let base = SampleEdit { reverse: true, fade_in_ms: 5.0, ..Default::default() };
        let both = SampleEdit { env_attack_ms: Some(5.0), env_curve: Some(4), ..base.clone() };
        assert_eq!(render(&s, 48000, &both), render(&s, 48000, &base), "env fields perturbed render");
    }

    // ===================== v195 acceptance pins (SAMP-LP-3) =====================
    //
    // The seam-shape selection (§ 7) persists on the same loop record.
    // Its default is `sine` (id 1) via the serde default fn — energy at
    // the seam is the whole feature, so old projects that loop must NOT
    // keep the v187 click. Offline render stays untouched by all loop
    // runtime fields (the v187 law, extended to the new pair).

    #[test]
    fn v195_loop_xf_serde_default_is_sine() {
        // § 7 verbatim law: the seam default is id 1 (sine = equal
        // power), reached BOTH by the Default impl and by loading JSON
        // that predates the field (old projects get the crossfade).
        assert_eq!(SampleEdit::default().loop_xf_curve, 1, "Default must carry sine");
        assert!(SampleEdit::default().loop_xf_name.is_empty(), "name default empty");
        // Full pre-v195 shape (v187-era loop record, no seam pair):
        // every v187 field present, the two v195 fields absent.
        let pre_v195 = r#"{"reverse":false,"pingpong":false,"pitch_cents":0.0,
            "bend_start_cents":0.0,"bend_end_cents":0.0,"stretch":1.0,
            "preserve_pitch":true,"fade_in_ms":0.0,"fade_in":"Sin",
            "fade_out_ms":0.0,"fade_out":"Sin",
            "loop_on":true,"loop_start_ms":10.0,"loop_end_ms":30.0}"#;
        let e: SampleEdit = serde_json::from_str(pre_v195).unwrap();
        assert_eq!(e.loop_xf_curve, 1, "pre-v195 loop project must default to sine seam");
        assert!(e.loop_xf_name.is_empty(), "pre-v195 name must default empty");
    }

    #[test]
    fn v195_loop_xf_json_roundtrip() {
        let e = SampleEdit {
            loop_on: true,
            loop_start_ms: 10.0,
            loop_end_ms: 30.0,
            loop_xf_curve: 2,
            loop_xf_name: "soft hold".into(),
            ..Default::default()
        };
        let j = serde_json::to_string(&e).unwrap();
        for needle in ["\"loop_xf_curve\":2", "\"loop_xf_name\":\"soft hold\""] {
            assert!(j.contains(needle), "JSON lacks {needle}: {j}");
        }
        let back: SampleEdit = serde_json::from_str(&j).unwrap();
        assert_eq!(back, e, "seam fields lost in round-trip");
        // Empty name is skipped, and the sine default serializes (it is
        // a real choice, not a skip-default): a hand-written curve 0
        // must survive as 0, not be swallowed into the field default.
        let lin = SampleEdit { loop_on: true, loop_xf_curve: 0, ..Default::default() };
        let jl = serde_json::to_string(&lin).unwrap();
        assert!(jl.contains("\"loop_xf_curve\":0"), "explicit linear must serialize: {jl}");
        assert!(!jl.contains("loop_xf_name"), "empty name must be skipped: {jl}");
        assert_eq!(serde_json::from_str::<SampleEdit>(&jl).unwrap().loop_xf_curve, 0, "linear fold");
    }

    #[test]
    fn v195_render_ignores_loop_xf_fields() {
        // The seam pair is runtime-only like the v187 trio: an offline
        // render with them set (loop ON or OFF) stays byte-exact.
        let s: Vec<f32> = (0..640).map(|i| (i as f32 * 0.13).sin()).collect();
        let base = SampleEdit { fade_in_ms: 3.0, ..Default::default() };
        let seam = SampleEdit {
            loop_on: true,
            loop_start_ms: 5.0,
            loop_end_ms: 20.0,
            loop_xf_curve: 4,
            loop_xf_name: "hold".into(),
            fade_in_ms: 3.0,
            ..Default::default()
        };
        assert_eq!(render(&s, 48000, &seam), render(&s, 48000, &base), "seam fields perturbed render");
    }

    /// v2600: a project from before custom shapes renders as it did, and
    /// saving one adds nothing an older version would not know.
    #[test]
    fn v2600_projects_with_preset_fades_are_unchanged() {
        let s: Vec<f32> = (0..4800).map(|i| (i as f32 * 0.13).sin()).collect();
        for c in Curve::ALL {
            let saved = format!(
                r#"{{"reverse":false,"pingpong":false,"pitch_cents":0.0,"bend_start_cents":0.0,
                "bend_end_cents":0.0,"stretch":1.0,"preserve_pitch":true,"fade_in_ms":40.0,
                "fade_in":"{c:?}","fade_out_ms":25.0,"fade_out":"{c:?}"}}"#
            );
            let e: SampleEdit = serde_json::from_str(&saved).unwrap();
            let mut want = s.clone();
            for (k, v) in want.iter_mut().take(1920).enumerate() {
                *v *= c.gain(k as f32 / 1920.0);
            }
            for (k, v) in want.iter_mut().rev().take(1200).enumerate() {
                *v *= c.gain(k as f32 / 1200.0);
            }
            assert_eq!(render(&s, 48_000, &e), want, "{c:?}");
            assert!(!serde_json::to_string(&e).unwrap().contains("curvature"), "{c:?}");
        }
    }
}
