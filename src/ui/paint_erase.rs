//! v1275: right-drag sweep delete on the arranger while Paint is on - the
//! lane twin of the piano roll's Shift+RMB sweep. v1311: holding Shift is
//! the same sweep without arming Paint. Asset files stay.

use super::*;

/// One right-button gesture, armed on press over a lane.
#[derive(Clone, Copy)]
pub(super) struct PaintErase {
    from: egui::Pos2,
    prev: egui::Pos2,
    /// Set once the pointer leaves egui's click radius. Until then the
    /// press is still a click and opens the clip menu.
    live: bool,
    removed: usize,
    /// v3520: it crossed clips on a read-only track, which stay.
    kept: bool,
    /// Armed with Shift held: live from the press, so it is never a click.
    shift: bool,
}

impl PaintErase {
    pub(super) fn new(at: egui::Pos2) -> Self {
        Self { from: at, prev: at, live: false, removed: 0, kept: false, shift: false }
    }

    pub(super) fn shift(at: egui::Pos2) -> Self {
        Self { live: true, shift: true, ..Self::new(at) }
    }

    /// The lane keeps its own right-click actions (menu, automation node
    /// removal) off a Shift gesture.
    pub(super) fn owns_click(&self) -> bool {
        self.shift
    }
}

/// Clips whose painted body the segment `a`-`b` touches. Needs every lane
/// rect of this frame, so it runs after the grid pass.
fn crossed(app: &App, a: egui::Pos2, b: egui::Pos2) -> Vec<ClipId> {
    let sr = app.sample_rate.max(1) as f64;
    let px = app.px_per_sec as f64;
    let mut ids = Vec::new();
    for ((t, k), lane_rect) in app.lane_rects.iter() {
        // Lanes scrolled under the ruler or past the bottom are not crossed.
        let seen = lane_rect.intersect(app.grid_vis);
        let Some(lane) = app.arr.tracks.get(*t).and_then(|tr| tr.lanes.get(*k)) else {
            continue;
        };
        let x0 = lane_rect.min.x - app.hscroll;
        for (c, clip) in lane.clips.iter().enumerate() {
            let end = clip.end(app.asset_len(clip.asset));
            let body = lane_clip_rect(*lane_rect, x_of(x0, clip.pos, sr, px), x_of(x0, end, sr, px));
            if roll_segment_hits_rect(a, b, body.intersect(seen)) {
                ids.push((*t, *k, c));
            }
        }
    }
    ids
}

/// Advance the armed gesture by one frame, and end it on release.
pub(super) fn pass(ctx: &egui::Context, app: &mut App) {
    // Taken out for the delete: `delete_clips` cancels every grid gesture.
    let Some(mut s) = app.paint_erase.take() else { return };
    let (at, down, shift) = ctx.input(|i| {
        (i.pointer.latest_pos(), i.pointer.secondary_down(), i.modifiers.shift)
    });
    if let Some(at) = at {
        let slop = ctx.options(|o| o.input_options.max_click_dist);
        if !s.live && at.distance(s.from) > slop {
            s.live = true;
            // A menu left open from an earlier click would act on stale clips.
            egui::Popup::close_all(ctx);
            app.grid_menu_anchor = None;
        }
        if s.live {
            // The roll's v860 rule: Shift up pauses a Shift sweep, and
            // `prev` still follows so resuming does not back-fill.
            let lifted = s.shift && !shift && !app.asset_paint;
            // Nothing is removed from under a floating window.
            if !lifted && !over_side_window(app, at) {
                let mut ids = crossed(app, s.prev, at);
                let all = ids.len();
                ids.retain(|id| !app.track_read_only(id.0));
                s.kept |= ids.len() < all;
                if !ids.is_empty() {
                    s.removed += app.delete_clips(&ids);
                }
            }
            s.prev = at;
            app.status = format!(
                "sweep delete \u{b7} {} clip(s) removed \u{b7} release to finish",
                s.removed
            );
        }
    }
    if down {
        if s.live {
            ctx.set_cursor_icon(ROLL_SWEEP_CURSOR);
        }
        app.paint_erase = Some(s);
        return;
    }
    if s.live {
        let kept = if s.kept { " \u{b7} clips on read-only tracks stay" } else { "" };
        app.status = format!("{} clip(s) removed (assets stay in the rack){kept}", s.removed);
    }
    if s.removed > 0 {
        // The whole sweep is one undo step.
        app.history_observe(false, true);
    }
}
