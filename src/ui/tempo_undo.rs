//! v2450: Ctrl+Z for the first time section's tempo, wherever the user
//! edits it: top bar boxes, bar 1 marker, "Set value", MCP. Each change is an
//! edit of its own (docs/UNDO-DESIGN.md, "Tempo"); later sections are in the
//! project snapshot.
//!
//! Tempo automation and MIDI bindings write the same boxes and record nothing.

use super::App;
use crate::history::{Applied, Place, Scope};

/// What changed. The number is the history's `Scope::item` and the index into
/// [`App::first_tempo`].
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Part {
    Bpm,
    Beats,
    BeatValue,
}

/// An edit being typed into a box. The box writes its text straight into the
/// app, so the value from before the first key is kept here.
#[derive(Clone, Copy)]
pub(super) struct Typed {
    part: Part,
    old: u32,
    new: u32,
}

/// A field of the open ruler marker. Its text is a copy, not the tempo itself.
#[derive(Clone, Copy)]
pub(super) struct MarkerField {
    pub part: Part,
    pub id: egui::Id,
    pub rect: egui::Rect,
}

impl App {
    /// Bpm, beats and beat value of the first section, as the boxes read now.
    pub(super) fn first_tempo(&self) -> [u32; 3] {
        [self.metro_bpm_parsed(), self.metro_num_parsed(), self.tempo.sections()[0].den]
    }

    /// Run a user's tempo change as one undo step, whichever section it is in.
    pub(super) fn tempo_edit<R>(&mut self, change: impl FnOnce(&mut Self) -> R) -> R {
        if self.tempo_unfiled() {
            self.commit_tempo_box(); // an MCP call while the user is typing
        }
        let out = self.own_step(|app| {
            let old = app.first_tempo();
            let out = change(app);
            app.record_tempo(old);
            out
        });
        // A later section is in the snapshot. File it now: the press that ended
        // a box edit may start a drag, and would share its step.
        if self.hist.base().is_some() {
            self.history_observe(false, true);
        }
        out
    }

    /// Commit what was typed in the open marker. Only the typed field counts: a
    /// MIDI knob or a tempo curve may have moved the other number since.
    pub(super) fn commit_marker(&mut self) {
        let Some(field) = self.sec_typed.take() else { return };
        let k = self.sec_edit.0;
        let Some(s) = self.tempo_now().sections().get(k).copied() else { return };
        let (mut bpm, mut num) = (s.bpm, s.num);
        match field.part {
            Part::Beats => num = self.sec_edit.2.trim().parse().unwrap_or(num),
            _ => bpm = self.sec_edit.1.trim().parse().unwrap_or(bpm),
        }
        self.set_tempo_section(k, bpm, num, s.den);
        self.refresh_section_boxes();
    }

    /// [`leave_on_press`] for the marker. Runs before anything is drawn: the
    /// mixer comes before the ruler and would already have used the press.
    pub(super) fn leave_marker_on_press(&mut self, ctx: &egui::Context) {
        let Some(field) = self.sec_typed else { return };
        let outside = ctx.input(|i| {
            i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !field.rect.contains(p))
        });
        if outside && ctx.memory(|m| m.has_focus(field.id)) {
            ctx.memory_mut(|m| m.surrender_focus(field.id));
            self.commit_marker();
        }
    }

    fn record_tempo(&mut self, old: [u32; 3]) {
        let new = self.first_tempo();
        for (part, name) in [(Part::Bpm, "tempo"), (Part::Beats, "beats per bar"), (Part::BeatValue, "beat value")] {
            let k = part as usize;
            if old[k] != new[k] {
                self.hist.record(Scope { place: Place::Tempo, item: k as u32 }, name, old[k], new[k], put_back);
            }
        }
    }

    /// A key changed the text of a box, which read `was` before it.
    pub(super) fn tempo_typed(&mut self, part: Part, was: u32) {
        let new = self.first_tempo()[part as usize];
        match &mut self.tempo_typing {
            Some(t) if t.part == part && t.new == was => t.new = new,
            // A first key, or something else wrote the box in between.
            t => *t = Some(Typed { part, old: was, new }),
        }
    }

    /// The typed value that is not in the history yet, if any. If a MIDI knob
    /// replaced it meanwhile, what the box shows is not the user's edit.
    fn tempo_edit_open(&self) -> Option<Typed> {
        self.tempo_typing.filter(|t| t.old != t.new && self.first_tempo()[t.part as usize] == t.new)
    }

    pub(super) fn tempo_unfiled(&self) -> bool {
        self.tempo_edit_open().is_some()
    }

    /// Commit the boxes: the end of a box edit, or undo during one.
    pub(super) fn commit_tempo_box(&mut self) {
        let edit = self.tempo_edit_open();
        self.tempo_typing = None;
        let Some(typed) = edit else {
            return self.commit_grid_tempo();
        };
        self.own_step(|app| {
            let mut old = app.first_tempo();
            old[typed.part as usize] = typed.old;
            app.commit_grid_tempo();
            app.record_tempo(old);
        });
    }
}

/// End a box edit on a press elsewhere. egui waits for a whole click, which a
/// drag never is, so the tempo step would land inside or after the drag's.
pub(super) fn leave_on_press(field: &egui::Response) {
    if field.has_focus() && !field.hovered() && field.ctx.input(|i| i.pointer.any_pressed()) {
        field.surrender_focus();
    }
}

fn put_back(app: &mut App, scope: Scope, v: &u32) -> Applied {
    match scope.item {
        0 => app.set_bpm_box(v.to_string()),
        1 => app.metro_num = v.to_string(),
        _ => {
            let s = app.tempo_now().sections()[0];
            let _ = app.tempo.set(0, s.bpm, s.num, *v, s.sub);
        }
    }
    app.commit_grid_tempo();
    Applied::Done
}
