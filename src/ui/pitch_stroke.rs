//! One freehand pitch stroke on a piano-roll note, from the button going down
//! to the note's new curve. The gesture itself lives in `roll_body`.

use super::{fit_best_segment, fit_node, fit_rec, NB_FIT_EPS};
use crate::midipat::{NoteBend, NB_MAX_PTS};

/// How close (px) a pitch stroke must come to a note's end, or to its curve,
/// to count as on it.
pub(super) const NB_GRAB_PX: f32 = 4.0;
/// Room one stroke sample needs beside its neighbour, in note lengths: a step
/// of the file (1/1000) for the point, one for a join.
const NB_SAMPLE_DT: f32 = 2.1e-3;

/// `c`, or the pitch the curve has at `t` when the pen is on it.
pub(super) fn on_curve(old: Option<&NoteBend>, t: f32, c: f32, px_per_cent: f32) -> f32 {
    let at = old.map_or(0.0, |nb| nb.cents_at(t));
    if ((c - at) * px_per_cent).abs() <= NB_GRAB_PX { at } else { c }
}

/// Move a pitch stroke's pen to `t`. `live[0]` is where the button went down
/// and stays; the stroke runs from there to the pen, in either direction, so
/// moving back takes samples off again.
pub(super) fn extend(live: &mut Vec<(f32, f32)>, t: f32, c: f32) {
    let Some(&(from, _)) = live.first() else { return };
    let kept = live[1..].iter().take_while(|p| {
        if t > from { p.0 > from && p.0 < t } else { p.0 < from && p.0 > t }
    });
    let kept = 1 + kept.count();
    live.truncate(kept);
    if live.last().is_some_and(|p| (p.0 - t).abs() >= 1e-4) {
        live.push((t, c));
    } else if live.len() > 1 {
        live[kept - 1].1 = c;
    }
}

/// The note's curve with the part under the stroke redrawn, the largest miss
/// against the stroke and the pitch at its release. `land` is the pitch of
/// the note the stroke was released on.
pub(super) fn redraw(
    old: Option<&NoteBend>,
    live: &[(f32, f32)],
    land: Option<f32>,
    simple: bool,
    px_per_cent: f32,
) -> Result<(NoteBend, f32, f32), &'static str> {
    const SHORT: &str = "curve too short \u{b7} drag a longer stroke across the note";
    let old = old.filter(|nb| nb.active());
    let mut pts = live.to_vec();
    let (Some(&(from, _)), Some(end)) = (live.first(), pts.last_mut()) else { return Err(SHORT) };
    let back = end.0 < from;
    end.1 = land.unwrap_or_else(|| {
        if end.0 > 0.0 && end.0 < 1.0 { on_curve(old, end.0, end.1, px_per_cent) } else { end.1 }
    });
    let end_c = end.1;
    if back {
        pts.reverse();
    }
    // An old point closer than the file can tell apart IS the stroke's edge.
    let last = pts.len() - 1;
    for i in [0, last] {
        let (t, c) = pts[i];
        let near = old.into_iter().flat_map(|nb| &nb.pts).map(|p| p.t)
            .filter(|p| (p - t).abs() < 1.1e-3)
            .min_by(|a, b| (a - t).abs().total_cmp(&(b - t).abs()));
        if let (Some(nb), Some(p)) = (old, near) {
            pts[i] = (p, if c == nb.cents_at(t) { nb.cents_at(p) } else { c });
        }
    }
    let (lo, hi) = (pts[0].0, pts[last].0);
    // Two points and a join at each side.
    if hi - lo < 1.5 * NB_SAMPLE_DT {
        return Err(SHORT);
    }
    let mut prev = lo;
    let mut i = 0;
    pts.retain(|p| {
        i += 1;
        let keep = i == 1 || i == last + 1 || p.0 - prev >= NB_SAMPLE_DT && hi - p.0 >= NB_SAMPLE_DT;
        if keep {
            prev = p.0;
        }
        keep
    });
    let last = pts.len() - 1;
    // A note without a curve is flat; its two end points keep the curve's
    // dots on the whole note. A stroke over all of it needs nothing kept.
    let base = match old {
        _ if lo == 0.0 && hi == 1.0 => Default::default(),
        Some(nb) => nb.clone(),
        None => NoteBend::new([(0.0, 0.0), (1.0, 0.0)]),
    };
    // Simple is one segment. Continuous takes the points it needs, fewer
    // when the rest of the curve leaves no room. A curvature anywhere makes
    // the whole curve shaped, which can cost a smooth curve extra points, so
    // the same points without one are tried too.
    let mut best: Option<(NoteBend, f32)> = None;
    let mut room = if simple { 2 } else { NB_MAX_PTS };
    while room >= 2 {
        let mut fit = if simple {
            let (c, _, _) = fit_best_segment(&pts, 0, last);
            vec![fit_node(pts[0], 0.0), fit_node(pts[last], c)]
        } else {
            fit_rec(&pts, 0, last, NB_FIT_EPS, room)
        };
        room = fit.len() - 1;
        for _ in 0..2 {
            if let Some(nb) = base.splice(&fit) {
                let err = pts[1..last].iter().map(|&(t, c)| (nb.cents_at(t) - c).abs()).fold(0.0, f32::max);
                if best.as_ref().is_none_or(|b| err < b.1) {
                    best = Some((nb, err));
                }
            }
            if simple && best.is_some() || best.as_ref().is_some_and(|b| b.1 <= NB_FIT_EPS) {
                room = 0;
                break;
            }
            fit.iter_mut().for_each(|p| p.c = None);
        }
    }
    best.map(|(nb, err)| (nb, err, end_c)).ok_or(
        "pitch curve unchanged \u{b7} no room for this stroke: a curve holds 16 points \u{b7} draw over a longer part",
    )
}
