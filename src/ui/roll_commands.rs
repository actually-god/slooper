//! v1810 (card t_4a9e8844): the piano roll toolbar's Split, Join, Legato and
//! Zoom to fit. Each one works on the selected notes; all but Join take every
//! note when none is selected. An edit is one step in the roll's own undo.

use super::*;
use crate::midipat::{Note, NoteBend};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::RangeInclusive;

/// The roll's zoom ranges: its two sliders, the wheel and Zoom to fit.
pub(super) const ROLL_TIME_ZOOM: RangeInclusive<f32> = 30.0..=400.0;
pub(super) const ROLL_ROW_ZOOM: RangeInclusive<f32> = 6.0..=22.0;

fn end(n: &Note) -> u32 {
    n.start.saturating_add(n.len.max(1))
}

fn curve<'a>(pat: &'a Pattern, n: &Note) -> Option<&'a NoteBend> {
    n.bend.and_then(|c| pat.note_bends.get(c as usize)).filter(|nb| nb.active())
}

/// Give note `i` a curve of its own. Copied notes share one, and the copies
/// must keep theirs.
fn set_curve(pat: &mut Pattern, i: usize, nb: NoteBend) {
    pat.note_bends.push(nb);
    pat.notes[i].bend = Some(pat.note_bends.len() as u32 - 1);
}

fn selected(roll: &PianoRoll) -> BTreeSet<usize> {
    roll.sel_notes.iter().copied().filter(|&i| i < roll.pat.notes.len()).collect()
}

/// The selected notes, or every note when none is selected.
fn targets(roll: &PianoRoll) -> BTreeSet<usize> {
    let sel = selected(roll);
    if sel.is_empty() { (0..roll.pat.notes.len()).collect() } else { sel }
}

fn split_targets(roll: &PianoRoll) -> Vec<usize> {
    let at = roll.playhead_tick;
    let crosses = |&i: &usize| roll.pat.notes[i].start < at && at < end(&roll.pat.notes[i]);
    targets(roll).into_iter().filter(crosses).collect()
}

/// Why Split has nothing to do at the current playhead.
pub(super) fn split_blocker(roll: &PianoRoll) -> Option<&'static str> {
    if roll.pat.notes.is_empty() {
        Some(main_toolbar::NO_NOTES_IN_PATTERN)
    } else if !split_targets(roll).is_empty() {
        None
    } else if selected(roll).is_empty() {
        Some("no note crosses the playhead \u{b7} click the ruler to move it")
    } else {
        Some("no selected note crosses the playhead \u{b7} click the ruler to move it")
    }
}

/// Selected notes that share a pitch and channel, two or more per group, and
/// how many groups cannot join. A pattern cannot hold overlapping notes of
/// one pitch, so an unselected note inside a group's span keeps it apart.
fn join_groups(roll: &PianoRoll) -> (Vec<Vec<usize>>, usize) {
    let sel = selected(roll);
    let mut groups = BTreeMap::<_, (Vec<usize>, u32, u32)>::new();
    for &i in &sel {
        let n = &roll.pat.notes[i];
        let g = groups.entry((n.ch, n.note)).or_insert((Vec::new(), u32::MAX, 0));
        g.0.push(i);
        (g.1, g.2) = (g.1.min(n.start), g.2.max(end(n)));
    }
    groups.retain(|_, g| g.0.len() > 1);
    let all = groups.len();
    for (i, n) in roll.pat.notes.iter().enumerate() {
        let key = (n.ch, n.note);
        if !sel.contains(&i) && groups.get(&key).is_some_and(|g| (g.1..g.2).contains(&n.start)) {
            groups.remove(&key);
        }
    }
    let blocked = all - groups.len();
    (groups.into_values().map(|g| g.0).collect(), blocked)
}

/// Why Join has nothing to do.
pub(super) fn join_blocker(roll: &PianoRoll) -> Option<&'static str> {
    if selected(roll).is_empty() {
        return Some(main_toolbar::NO_NOTES_SELECTED);
    }
    match join_groups(roll) {
        (g, _) if !g.is_empty() => None,
        (_, 0) => Some("no two selected notes share a pitch and channel"),
        _ => Some("an unselected note of the same pitch lies between them \u{b7} select it too"),
    }
}

/// Finish a note edit. `curved` = the pattern had pitch curves before it.
/// Returns the status clause of the same-pitch overlap rule, if it applied.
fn finish(roll: &mut PianoRoll, curved: bool) -> String {
    roll.changed = true;
    roll.sel_nb_pt = None;
    roll.nb_pts.clear();
    roll.note_press = None;
    let adj = roll_fix_overlaps(
        &mut roll.pat, &mut roll.sel_notes, &mut roll.sel_nb_pt, &mut roll.nb_pts,
        &mut roll.drag_notes, &mut roll.changed, &[],
    );
    if curved {
        roll.pat.bake_bends();
        roll.pat.compact_note_bends();
    }
    if adj.is_empty() { adj } else { format!(" \u{b7} {adj}") }
}

impl App {
    /// Cut the target notes at the playhead. Both halves of a selected note
    /// end up selected.
    pub(super) fn roll_split_notes(&mut self, roll: &mut PianoRoll) {
        if let Some(why) = split_blocker(roll) {
            self.status = format!("split: {why}");
            return;
        }
        let ids = split_targets(roll);
        let (at, had_sel) = (roll.playhead_tick, !selected(roll).is_empty());
        let curved = roll.pat.has_note_bends();
        for &i in &ids {
            let n = roll.pat.notes[i];
            let halves = curve(&roll.pat, &n).map(|nb| nb.split_at((at - n.start) as f32 / n.len as f32));
            roll.pat.notes[i].len = at - n.start;
            roll.pat.notes.push(Note { start: at, len: end(&n) - at, ..n });
            let right = roll.pat.notes.len() - 1;
            if let Some([a, b]) = halves {
                set_curve(&mut roll.pat, i, a);
                set_curve(&mut roll.pat, right, b);
            }
            if had_sel {
                roll.sel_notes.push(right);
            }
        }
        let adj = finish(roll, curved);
        self.status = format!("split {} note(s) at the playhead{adj}", ids.len());
    }

    /// Join the selected notes of each pitch and channel into the first one.
    pub(super) fn roll_join_notes(&mut self, roll: &mut PianoRoll) {
        if let Some(why) = join_blocker(roll) {
            self.status = format!("join: {why}");
            return;
        }
        let (groups, blocked) = join_groups(roll);
        let curved = roll.pat.has_note_bends();
        let (mut gone, mut dropped) = (Vec::new(), 0);
        for g in &groups {
            let notes = &roll.pat.notes;
            let first = *g.iter().min_by_key(|&&i| notes[i].start).unwrap();
            let n = notes[first];
            let stop = g.iter().map(|&i| end(&notes[i])).max().unwrap();
            let later: Vec<usize> = g.iter().copied().filter(|&i| i != first).collect();
            dropped += later.iter().filter(|&&i| curve(&roll.pat, &notes[i]).is_some()).count();
            let len = stop - n.start;
            let own = curve(&roll.pat, &n).map(|nb| nb.squeezed(n.len.max(1) as f32 / len as f32));
            roll.pat.notes[first].len = len;
            if let Some(nb) = own {
                set_curve(&mut roll.pat, first, nb);
            }
            gone.extend(later);
        }
        let joined = gone.len() + groups.len();
        gone.sort_unstable();
        for i in gone.into_iter().rev() {
            roll_remove_note_at(&mut roll.pat, &mut roll.sel_notes, &mut roll.sel_nb_pt, &mut roll.nb_pts, i);
        }
        let adj = finish(roll, curved);
        self.status = format!("joined {joined} notes into {}", groups.len());
        if dropped > 0 {
            self.status.push_str(&format!(" \u{b7} dropped {dropped} later pitch curve(s)"));
        }
        if blocked > 0 {
            self.status.push_str(&format!(" \u{b7} {blocked} pitch(es) left alone, an unselected note lies between"));
        }
        self.status.push_str(&adj);
    }

    /// Make each target note end where the next later one starts. The last
    /// notes keep their length. A note stops early at an unselected note of
    /// its own pitch, which it may not overlap.
    pub(super) fn roll_legato(&mut self, roll: &mut PianoRoll) {
        let ids = targets(roll);
        let starts: BTreeSet<u32> = ids.iter().map(|&i| roll.pat.notes[i].start).collect();
        if starts.len() < 2 {
            self.status = "legato: no later note to reach \u{b7} lengths unchanged".into();
            return;
        }
        let mut lens = Vec::new();
        let mut short = 0;
        for &i in &ids {
            let n = roll.pat.notes[i];
            let Some(&next) = starts.range(n.start + 1..).next() else { continue };
            let same = roll.pat.notes.iter().filter(|m| (m.ch, m.note) == (n.ch, n.note));
            let stop = same.map(|m| m.start).filter(|&s| s > n.start && s < next).min();
            short += usize::from(stop.is_some());
            let len = stop.unwrap_or(next) - n.start;
            if len != n.len {
                lens.push((i, len));
            }
        }
        let mut adj = String::new();
        self.status = if lens.is_empty() {
            "legato: the notes already meet \u{b7} lengths unchanged".into()
        } else {
            let curved = roll.pat.has_note_bends();
            for &(i, len) in &lens {
                roll.pat.notes[i].len = len;
            }
            adj = finish(roll, curved);
            format!("legato: changed the length of {} note(s)", lens.len())
        };
        if short > 0 {
            self.status.push_str(&format!(" \u{b7} {short} stopped at an unselected note of the same pitch"));
        }
        self.status.push_str(&adj);
    }

    /// Set both zooms and both scrolls so the target notes, pitch curves
    /// included, fill the note grid. A view change only.
    pub(super) fn roll_zoom_to_fit(&mut self, roll: &mut PianoRoll) {
        let (Some(canvas), Some((area, grid_x0))) = (roll.canvas_rect, roll.wheel_vel.note_area) else {
            self.status = "zoom to fit: the piano roll is too small to show notes".into();
            return;
        };
        let ids = targets(roll);
        let notes = || ids.iter().map(|&i| &roll.pat.notes[i]);
        let (Some(t0), Some(t1)) = (notes().map(|n| n.start).min(), notes().map(end).max()) else { return };
        // Rows a note paints on: its own, and where its curve takes it.
        let (mut lo, mut hi) = (127.0f32, 0.0f32);
        for n in notes() {
            let cents = curve(&roll.pat, n).into_iter().flat_map(|nb| nb.pts.iter().map(|p| p.cents));
            for c in cents.chain([0.0]) {
                let row = (n.note as f32 + c / 100.0).clamp(0.0, 127.0);
                (lo, hi) = (lo.min(row), hi.max(row));
            }
        }
        let beats = |t: u32| t as f32 / PPQ as f32;
        let (span, rows) = (beats(t1 - t0), hi - lo + 1.0);
        // A scrollbar around the roll can come or go once the zoom changes,
        // which moves the grid's edge by its width.
        let pad = crate::kit::SCROLLBAR_W + 2.0;
        let fit = |room: f32, n: f32, zoom: RangeInclusive<f32>| {
            ((room - 2.0 * pad) / n).clamp(*zoom.start(), *zoom.end())
        };
        roll.px_per_beat = fit(area.width(), span, ROLL_TIME_ZOOM);
        roll.row_h = fit(area.height(), rows, ROLL_ROW_ZOOM);

        // Centred, except that notes too long to fit start at the left. The
        // scrolls stay inside their scrollbars.
        let left = area.min.x - grid_x0 + ((area.width() - span * roll.px_per_beat) * 0.5).max(pad);
        let last = beats(t1.max(roll.pat.len_ticks)) * roll.px_per_beat - (area.max.x - grid_x0);
        let px = (beats(t0) * roll.px_per_beat - left).clamp(0.0, last.max(0.0));
        roll.scroll_sec = (px / roll.px_per_beat) as f64 * 60.0 / roll.pat.bpm.max(20) as f64;
        let floor = canvas.max.y - crate::kit::SCROLLBAR_W;
        let top = 128.0 * roll.row_h - (floor - canvas.min.y).max(40.0);
        roll.vscroll_px = (area.center().y - floor + (lo + rows * 0.5) * roll.row_h).clamp(0.0, top.max(0.0));

        self.status = format!("zoomed to fit {} note(s)", ids.len());
        if span * roll.px_per_beat > area.width() || rows * roll.row_h > area.height() {
            self.status.push_str(" \u{b7} they need more room than the smallest zoom gives");
        }
    }
}
