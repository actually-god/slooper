//! v3750 (card t_1953fc27): painting and erasing drum steps with a drag, and
//! the undo step of every change to the drum grid (docs/UNDO-DESIGN.md, "Drum
//! grid"). `App::drum_grid` starts a stroke and paints the result.

use super::*;
use crate::history::{Applied, Place, Scope};

type Grid = Vec<Vec<u8>>;

/// One held button on the grid. What the press did to its own step decides
/// what the whole stroke does, so crossing a step twice changes nothing.
#[derive(Clone, Copy)]
pub(super) struct Stroke {
    button: egui::PointerButton,
    erase: bool,
    /// Where the swept path has got to; the press until `live`.
    at: egui::Pos2,
    /// Set once the pointer leaves egui's click radius. Until then the press
    /// is a click, and a shaky one near an edge must not hit the next step.
    live: bool,
    changed: bool,
    /// The press is in this frame, so moves before it do not count.
    fresh: bool,
    /// Last egui pass that saw the stroke. A gap means the grid was hidden.
    seen: u64,
}

impl App {
    /// THE way to change drum steps: one undo step per gesture. The caller
    /// saves. Returns true when a step changed.
    pub(super) fn drum_edit(&mut self, change: impl FnOnce(&mut Grid)) -> bool {
        let old = self.drum.grid.clone();
        change(&mut self.drum.grid);
        let changed = self.drum.grid != old;
        if changed {
            let scope = Scope { place: Place::DrumGrid, item: 0 };
            self.hist.record(scope, "drum pattern", old, self.drum.grid.clone(), put_back);
        }
        changed
    }

    /// Turn step `s` of pad `p` on at the pad's velocity, or off. A step that
    /// is already on keeps its velocity.
    fn drum_step_set(&mut self, p: usize, s: usize, pad: &DrumPad, erase: bool) -> bool {
        if erase {
            return self.drum_step_off(p, s);
        }
        self.drum.grid[p][s] == 0 && self.drum_edit(|g| g[p][s] = pad.vel.max(1))
    }

    /// Press or click on a step. Returns true when the grid needs saving now;
    /// a stroke is saved when it ends.
    pub(super) fn drum_step_input(&mut self, resp: &egui::Response, p: usize, s: usize, pad: &DrumPad) -> bool {
        use egui::PointerButton::{Primary, Secondary};
        if self.drum_stroke.is_some() {
            return false; // the release of a stroke is not a click of its own
        }
        let pressed = resp.ctx.input(|i| [Primary, Secondary].into_iter().find(|b| i.pointer.button_pressed(*b)));
        let held = pressed.filter(|_| resp.is_pointer_button_down_on());
        // A tap can start and end within one frame. Space and screen readers
        // click without any button.
        let tapped = if resp.clicked() { Some(Primary) } else { resp.secondary_clicked().then_some(Secondary) };
        let Some(button) = held.or(tapped) else { return false };
        let erase = button == Secondary || self.drum.grid[p][s] > 0;
        let changed = self.drum_step_set(p, s, pad, erase);
        // During playback only the step clock sounds the edit.
        if let Some(k) = pad.asset.filter(|_| !erase && !self.drum.playing) {
            self.audition_impulse(k, pad.vel.max(1));
        }
        if let Some(at) = held.and_then(|_| resp.ctx.input(|i| i.pointer.press_origin())) {
            let seen = resp.ctx.cumulative_pass_nr();
            self.drum_stroke = Some(Stroke { button, erase, at, live: false, changed, fresh: true, seen });
            return false;
        }
        changed
    }

    /// Advance the stroke over the steps painted this frame, as far as they
    /// show inside `clip`. Returns true when it ended with something to save.
    pub(super) fn drum_stroke_pass(&mut self, ctx: &egui::Context, pads: &[DrumPad], clip: egui::Rect) -> bool {
        let Some(mut stroke) = self.drum_stroke.take() else { return false };
        let now = ctx.cumulative_pass_nr();
        if stroke.seen + 1 < now {
            return stroke.changed;
        }
        stroke.seen = now;
        // Every move counts, not just the last one of a slow frame.
        let mut path = Vec::new();
        let mut waiting = std::mem::take(&mut stroke.fresh);
        let down = ctx.input(|i| {
            for ev in &i.events {
                match ev {
                    egui::Event::PointerButton { button, pressed, .. } if *button == stroke.button => {
                        if !pressed && !waiting {
                            return false;
                        }
                        waiting &= !pressed;
                    }
                    egui::Event::PointerMoved(at) if !waiting => path.push(*at),
                    _ => {}
                }
            }
            i.pointer.button_down(stroke.button)
        });
        let slop = ctx.options(|o| o.input_options.max_click_dist);
        for to in path {
            stroke.live |= to.distance(stroke.at) > slop;
            if !stroke.live {
                continue;
            }
            for k in 0..self.drum_probe.len() {
                let (p, s, rect) = self.drum_probe[k];
                if roll_segment_hits_rect(stroke.at, to, rect.intersect(clip)) {
                    stroke.changed |= self.drum_step_set(p, s, &pads[p], stroke.erase);
                }
            }
            stroke.at = to;
            ctx.request_repaint(); // the cells were painted before this
        }
        if down {
            self.drum_stroke = Some(stroke);
            return false;
        }
        stroke.changed
    }
}

/// The kit may have gained pads and the bar other steps since; neither is part
/// of the pattern's history.
fn put_back(app: &mut App, _: Scope, grid: &Grid) -> Applied {
    let rows = app.drum.grid.len().max(grid.len());
    app.drum.grid = grid.clone();
    app.drum.grid.resize(rows, Vec::new());
    app.drum.resize(app.drum.steps);
    app.save_config();
    Applied::Done
}
