//! v2510: automation clips in an export. Playback evaluates every curve once per
//! audio block (`Proc::eval_automation`); an export reads the same clips here, at
//! timeline positions, so its values never depend on the playhead.
use crate::arrange::Clip;
use crate::automation::Automation;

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
