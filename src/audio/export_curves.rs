//! v2510: automation clips in an export. Playback evaluates every curve once per
//! audio block (`Proc::eval_automation`); an export reads the same clips here, at
//! timeline positions, so its values never depend on the playhead.
use super::{parse_plugin_target, PluginTarget};
use crate::arrange::Clip;
use crate::automation::Automation;
use crate::vsthost::StageEntry;

/// Samples between two readings of a curve; the level ramps in between, so a jump
/// (a mute, the start of a clip) does not click.
pub(super) const CURVE_STEP: usize = 256;

/// The automation clips one export plays, in the order playback walks them.
pub(super) struct ExportCurves<'a>(Vec<(usize, &'a Automation, Clip)>);

impl<'a> ExportCurves<'a> {
    /// `clips` = (track, clip) of any kind, in arrangement order.
    pub(super) fn new(
        autos: &'a [Option<std::sync::Arc<Automation>>],
        clips: impl Iterator<Item = (usize, Clip)>,
    ) -> Self {
        Self(clips.filter_map(|(t, c)| Some((t, autos.get(c.asset as usize)?.as_deref()?, c))).collect())
    }

    /// What drives `target` on track `t`.
    pub(super) fn track(&self, t: usize, target: &str) -> Curve<'a> {
        self.pick(|k, a| k == t && a.target == target)
    }

    /// What drives a project-wide `target`, whichever track holds the clip.
    pub(super) fn global(&self, target: &str) -> Curve<'a> {
        self.pick(|_, a| a.target == target)
    }

    /// v2540: what drives an instrument that the tracks `on` are bound to. A shared
    /// one follows the curves of all of them.
    pub(super) fn instrument(&self, on: impl Fn(usize) -> bool) -> Vec<ParamCurve<'a>> {
        self.params(|t, target| match target {
            PluginTarget::Synth(k) if on(t) => Some((k, false)),
            PluginTarget::SynthFull(k) if on(t) => Some((k, true)),
            _ => None,
        })
    }

    /// v2540: what drives the first `slots` slots of track `t`'s chain, by slot.
    pub(super) fn chain(&self, t: usize, slots: usize) -> Vec<Vec<ParamCurve<'a>>> {
        let slot = |row| {
            self.params(|on, target| match target {
                PluginTarget::Fx(r, k) if (on, r) == (t, row) => Some((k, false)),
                _ => None,
            })
        };
        (0..slots).map(slot).collect()
    }

    fn params(&self, on: impl Fn(usize, PluginTarget) -> Option<(usize, bool)>) -> Vec<ParamCurve<'a>> {
        let mut found: Vec<ParamCurve> = Vec::new();
        for &(t, a, c) in &self.0 {
            let Some((index, full)) = parse_plugin_target(&a.target).and_then(|target| on(t, target)) else { continue };
            match found.iter_mut().find(|p| p.index == index) {
                Some(p) => p.clips.push((a, c, full)),
                None => found.push(ParamCurve { index, clips: vec![(a, c, full)] }),
            }
        }
        found
    }

    fn pick(&self, on: impl Fn(usize, &Automation) -> bool) -> Curve<'a> {
        Curve(self.0.iter().filter(|(t, a, _)| on(*t, a)).map(|&(_, a, c)| (a, c)).collect())
    }
}

/// Every clip that drives one control.
pub(super) struct Curve<'a>(Vec<(&'a Automation, Clip)>);

impl Curve<'_> {
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The value at a timeline position; `None` before the first clip (the value
    /// set by hand applies). A later clip wins, like in playback.
    pub(super) fn at(&self, pos: u64) -> Option<f32> {
        self.0.iter().rev().find_map(|(a, c)| a.in_clip(c, pos as i64))
    }
}

/// Every clip that drives one parameter of an instrument or effect. The flag marks
/// a curve over the full range (`synth:<k>:full`).
pub(super) struct ParamCurve<'a> {
    index: usize,
    clips: Vec<(&'a Automation, Clip, bool)>,
}

/// Pass every driven parameter's value at a timeline position to `set`, as
/// (parameter, normalized value, full range). A later clip wins, like in playback;
/// before its first clip a parameter keeps the value set by hand.
pub(super) fn drive(curves: &[ParamCurve], pos: u64, mut set: impl FnMut(usize, f32, bool)) {
    for p in curves {
        let value = p.clips.iter().rev().find_map(|(a, c, full)| Some((a.in_clip(c, pos as i64)?, *full)));
        if let Some((v, full)) = value {
            set(p.index, v, full);
        }
    }
}

/// [`drive`] for a private copy of a hosted plugin.
pub(super) fn drive_plugin(curves: &[ParamCurve], pos: u64, copy: &dyn StageEntry) {
    drive(curves, pos, |k, v, _| copy.set_param_rt(k, v));
}

/// The last time up to `pos` at which a parameter got its first curve. A copy that
/// has played until `pos` no longer has the value set by hand from before it.
pub(super) fn last_start(curves: &[ParamCurve], pos: u64) -> u64 {
    let first = curves.iter().filter_map(|p| p.clips.iter().map(|c| c.1.pos).min());
    first.filter(|at| *at <= pos).max().unwrap_or(0)
}

/// A signal's level over an exported span.
pub(super) enum Level<'a> {
    Fixed(f32),
    /// By timeline position.
    Curve(Box<dyn Fn(u64) -> f32 + 'a>),
}

impl Level<'_> {
    /// The factor for the samples while they are summed. A curve needs the whole
    /// sum first: 1 here, then [`Self::ride`].
    pub(super) fn fixed(&self) -> f32 {
        match self {
            Level::Fixed(v) => *v,
            Level::Curve(_) => 1.0,
        }
    }

    /// Apply the curve to `buf`, whose first sample is at timeline position `from`.
    pub(super) fn ride(&self, buf: &mut [f32], from: u64) {
        let Level::Curve(at) = self else { return };
        let mut a = at(from);
        for (k, part) in buf.chunks_mut(CURVE_STEP).enumerate() {
            let b = at(from + ((k + 1) * CURVE_STEP) as u64);
            let step = (b - a) / CURVE_STEP as f32;
            for (i, x) in part.iter_mut().enumerate() {
                *x *= a + step * i as f32;
            }
            a = b;
        }
    }
}
