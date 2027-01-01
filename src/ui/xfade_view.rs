//! v3600 (card t_20d085f7): the automatic crossfades, drawn on the clips they
//! fade. A line is the gain the clip gets, full level at the top of its body.
//! Fades set by hand keep their shaded wedge: both are heard, so both show.

use super::*;
use crate::arrange::XfPair;
use crate::xfcurve::{weights, XfCurve, XfNode};

/// The crossfades that touch one lane, and the curve they follow.
pub(super) struct LaneFades {
    lane: usize,
    pairs: Vec<XfPair>,
    curve: XfCurve,
    nodes: Arc<[XfNode]>,
}

/// What playback does on lane `k` of track `t`: the same pairs, switch and
/// curve. `None` = automatic fades are off.
pub(super) fn of_lane(app: &App, t: usize, k: usize) -> Option<LaneFades> {
    let engine = &app.backend.engine;
    let cfg = engine.clip_xf_cfg();
    let (curve, nodes) = cfg.curve(t)?;
    let samples = |id: u32| app.assets.get(id as usize).map_or(0, |a| a.samples());
    let mut pairs = engine.played_pairs(&app.arr, t, &samples);
    pairs.retain(|p| p.from.0 == k || p.to.0 == k);
    Some(LaneFades { lane: k, pairs, curve, nodes: nodes.clone() })
}

impl LaneFades {
    /// Call for each clip of the lane, in order, once its body is painted;
    /// also for one out of view, since a clip that follows the tempo can sound
    /// past its drawn end. Two clips of one lane get both lines with the second
    /// body, which would cover them; a further body on top gets its part of
    /// them again. `x_of` maps timeline samples to x.
    pub(super) fn paint(&self, p: &egui::Painter, clip: usize, body: egui::Rect, x_of: &dyn Fn(u64) -> f32) {
        // As in `draw_asset_clip`: a flatter body is fill and outline only.
        if body.height() < 6.0 {
            return;
        }
        let here = |id: (usize, usize)| (id.0 == self.lane).then_some(id.1);
        let in_view = p.clip_rect().x_range().expand(2.0);
        for pair in &self.pairs {
            let view = match here(pair.from).max(here(pair.to)).cmp(&Some(clip)) {
                std::cmp::Ordering::Less => in_view.intersection(body.x_range()),
                std::cmp::Ordering::Equal => in_view,
                std::cmp::Ordering::Greater => continue,
            };
            let (start, end) = (x_of(pair.start), x_of(pair.end));
            let (from, to) = (start.max(view.min), end.min(view.max));
            if end - start <= 1.0 || to <= from {
                continue;
            }
            // A point per px of the part in view.
            let steps = (to - from).ceil().max(2.0) as usize;
            for (id, fade_in) in [(pair.from, false), (pair.to, true)] {
                if here(id).is_none() {
                    continue;
                }
                let line: Vec<egui::Pos2> = (0..=steps)
                    .map(|i| {
                        let x = egui::lerp(from..=to, i as f32 / steps as f32);
                        let (out_gain, in_gain) = weights(self.curve, &self.nodes, (x - start) / (end - start));
                        let gain = if fade_in { in_gain } else { out_gain };
                        egui::pos2(x, egui::lerp(body.max.y..=body.min.y, gain))
                    })
                    .collect();
                // The dark edge keeps the line readable on a loud waveform.
                p.add(egui::Shape::line(line.clone(), egui::Stroke::new(4.0, COL_PAD_HATCH)));
                p.add(egui::Shape::line(line, egui::Stroke::new(1.5, COL_SMAP_ROOT)));
            }
        }
    }
}
