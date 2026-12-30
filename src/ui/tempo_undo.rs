//! v2450 (card t_6e5891f6): Ctrl+Z for the bpm and beat boxes in the top bar.
//! For the first time section each box edit is an edit of its own
//! (docs/UNDO-DESIGN.md, "Tempo"); later sections are in the project snapshot.
//!
//! Tempo automation and MIDI bindings write the same boxes and record nothing.

use super::App;
use crate::history::{Applied, Place, Scope};

/// Which box. The number is the history's `Scope::item`.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Part {
    Bpm,
    Beats,
}

/// An edit being typed into a box. The box writes its text straight into the
/// app, so the value from before the first key is kept here.
#[derive(Clone, Copy)]
pub(super) struct Typed {
    part: Part,
    old: u32,
    new: u32,
}

impl App {
    fn tempo_box(&self, part: Part) -> u32 {
        match part {
            Part::Bpm => self.metro_bpm_parsed(),
            Part::Beats => self.metro_num_parsed(),
        }
    }

    /// A key changed the text of a box, which read `was` before it.
    pub(super) fn tempo_typed(&mut self, part: Part, was: u32) {
        let new = self.tempo_box(part);
        match &mut self.tempo_typing {
            Some(t) if t.part == part && t.new == was => t.new = new,
            // A first key, or something else wrote the box in between.
            t => *t = Some(Typed { part, old: was, new }),
        }
    }

    /// The typed value that is not in the history yet, if any. If a MIDI knob
    /// replaced it meanwhile, what the box shows is not the user's edit.
    fn tempo_edit_open(&self) -> Option<Typed> {
        self.tempo_typing.filter(|t| t.old != t.new && self.tempo_box(t.part) == t.new)
    }

    pub(super) fn tempo_unfiled(&self) -> bool {
        self.tempo_edit_open().is_some()
    }

    /// Commit the boxes: the end of a box edit, or undo during one.
    pub(super) fn commit_tempo_box(&mut self) {
        let edit = self.tempo_edit_open();
        self.tempo_typing = None;
        let Some(Typed { part, old, new }) = edit else {
            return self.commit_grid_tempo();
        };
        self.own_step(|app| {
            app.commit_grid_tempo();
            let (scope, name) = match part {
                Part::Bpm => (0, "tempo"),
                Part::Beats => (1, "beats per bar"),
            };
            app.hist.record(Scope { place: Place::Tempo, item: scope }, name, old, new, put_back);
        });
    }

    /// The boxes edited a later section, which is in the snapshot. File it now:
    /// the press that ended the edit may start a drag, and would share its step.
    /// A box can report the lost focus again in the next frame, when that drag
    /// is under way. Nothing changed then, and the drag must stay whole.
    pub(super) fn commit_section_edit(&mut self) {
        let was = self.tempo.clone();
        self.commit_section_boxes();
        if self.tempo != was && self.hist.base().is_some() {
            self.history_observe(false, true);
        }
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
        _ => app.metro_num = v.to_string(),
    }
    app.commit_grid_tempo();
    // An open bar 1 marker has its own copy, which it would commit again.
    if app.sec_edit.0 == 0 {
        app.sec_edit = (0, app.metro_bpm.clone(), app.metro_num.clone());
    }
    Applied::Done
}
