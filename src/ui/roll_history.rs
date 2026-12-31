//! v2240 (card t_eb1ed539): piano roll note edits in the app's one undo
//! history (docs/UNDO-DESIGN.md, "Piano roll").
//!
//! Every edit belongs to a SESSION: the stretch between two saves of one
//! roll. Edits of the current session exist only in the open roll, so they
//! are forgotten when it closes. A save ties the session to the asset it
//! wrote; from then on undo writes that asset, and the roll too if it still
//! shows it.

use super::*;
use crate::history::{Applied, Place, Scope};
use std::collections::HashMap;

/// The roll's side: what was last recorded, and which sessions it had.
#[derive(Default)]
pub(super) struct RollHist {
    /// The pattern as last recorded; `None` until first seen.
    base: Option<Arc<Pattern>>,
    /// Sessions since this buffer was opened; the last one is current.
    sessions: Vec<u64>,
    /// A click on the roll toolbar's Undo (`false`) or Redo (`true`). It runs
    /// once the roll is back in `App::piano_roll`.
    pub(super) step: Option<bool>,
}

impl RollHist {
    /// The buffer now holds another pattern: start over with a new session.
    pub(super) fn reset(&mut self) {
        *self = Self::default();
    }

    fn session(&self) -> Option<u64> {
        self.sessions.last().copied()
    }
}

/// The app's side, for one kind of editor (piano roll, automation).
#[derive(Default)]
pub(super) struct SessionLog {
    last_id: u64,
    /// Saved sessions and the asset each one was saved to. Asset removal and
    /// project load clear the history, so no edit ever looks up a stale one.
    saved: HashMap<u64, u32>,
    /// The session that was current at the last look.
    seen: Option<u64>,
    /// The asset last edited without an editor, and the session of that.
    direct: Option<(u32, u64)>,
}

impl SessionLog {
    pub(super) fn new_session(&mut self) -> u64 {
        self.last_id += 1;
        self.last_id
    }

    pub(super) fn save(&mut self, session: u64, asset: u32) {
        self.saved.insert(session, asset);
    }

    pub(super) fn saved_to(&self, session: u64) -> Option<u32> {
        self.saved.get(&session).copied()
    }

    /// The session for edits made straight on `asset`. It stays the same until
    /// another asset is edited, so the steps of one gesture fold together.
    pub(super) fn direct_session(&mut self, asset: u32) -> u64 {
        if let Some((_, session)) = self.direct.filter(|d| d.0 == asset) {
            return session;
        }
        let session = self.new_session();
        self.save(session, asset);
        self.direct = Some((asset, session));
        session
    }

    /// Look at the current session. `true` = it is another one than before, so
    /// some edits may be [`Self::lost`].
    pub(super) fn moved_to(&mut self, current: Option<u64>) -> bool {
        std::mem::replace(&mut self.seen, current) != current
    }

    /// Its editor is gone and nothing was saved.
    pub(super) fn lost(&self, session: u64) -> bool {
        self.seen != Some(session) && !self.saved.contains_key(&session)
    }
}

/// Equal content. Tempo (it mirrors the project's) and length (derived from
/// the notes) are not edits. Destructured so that a new field must be placed.
fn same_notes(a: &Pattern, b: &Pattern) -> bool {
    let Pattern {
        bpm: _, len_ticks: _, notes, ccs, press, bends, polys, bend_segs, glide_bends, glide_ch, note_bends,
    } = a;
    *notes == b.notes
        && *ccs == b.ccs
        && *press == b.press
        && *bends == b.bends
        && *polys == b.polys
        && *bend_segs == b.bend_segs
        && *glide_bends == b.glide_bends
        && *glide_ch == b.glide_ch
        && *note_bends == b.note_bends
}

/// Length of an edited pattern: up to the last note end, CC or pressure
/// message, and never below a sixteenth. Not rounded to whole bars.
pub(super) fn edited_len(pat: &Pattern) -> u32 {
    let notes = pat.notes.iter().map(|n| n.start + n.len.max(1));
    notes
        .chain(pat.ccs.iter().map(|m| m.at))
        .chain(pat.press.iter().map(|m| m.at))
        .max()
        .unwrap_or(0)
        .max(PPQ as u32 / 4)
}

/// Does the roll hold an edit that is not recorded yet?
pub(super) fn roll_hist_dirty(roll: &PianoRoll) -> bool {
    roll.hist.base.as_ref().is_some_and(|b| !same_notes(b, &roll.pat))
}

/// Puts a whole pattern back: into the asset if the session was saved, and
/// into the open roll if it shows that pattern.
fn apply_notes(app: &mut App, scope: Scope, pat: &Arc<Pattern>) -> Applied {
    let Place::Roll(session) = scope.place else {
        return Applied::Gone("not a piano roll edit".into());
    };
    let mut pat = (**pat).clone();
    let mut show = app.piano_roll.as_ref().is_some_and(|r| r.hist.sessions.contains(&session));
    if let Some(id) = app.roll_log.saved_to(session) {
        let Some(now) = app.assets.get(id as usize).and_then(|a| a.pattern.clone()) else {
            return Applied::Gone("the MIDI asset no longer exists".into());
        };
        // A roll that has drifted from the file (an MCP edit went past it)
        // keeps what it shows.
        show = app
            .piano_roll
            .as_ref()
            .is_some_and(|r| (show || r.edit_asset == Some(id)) && same_notes(&r.pat, &now));
        pat.bpm = now.bpm;
        if !app.update_piano_roll_asset(&mut pat, id) {
            return Applied::Busy(app.status.to_string());
        }
    } else if !show {
        return Applied::Gone("the piano roll was closed without saving".into());
    }
    if let Some(roll) = app.piano_roll.as_mut().filter(|_| show) {
        pat.bpm = roll.pat.bpm;
        roll.hist.base = Some(Arc::new(pat.clone()));
        roll.pat = pat;
        roll.changed = true;
        roll.sel_notes.clear();
        roll.drag_notes.clear();
        roll.gesture = RollGesture::None;
        roll.sel_bend = None;
        roll.sel_nb_pt = None;
    }
    Applied::Done
}

impl App {
    /// Record the roll's finished edit, if there is one: ONE step per gesture,
    /// so a held button waits unless `force` is set.
    pub(super) fn roll_hist_observe(&mut self, roll: &mut PianoRoll, pointer_down: bool, force: bool) {
        if roll.hist.sessions.is_empty() {
            roll.hist.sessions.push(self.roll_log.new_session());
        }
        let Some(old) = roll.hist.base.clone() else {
            roll.hist.base = Some(Arc::new(roll.pat.clone()));
            return;
        };
        if (pointer_down && !force) || same_notes(&old, &roll.pat) {
            return;
        }
        let mut new = roll.pat.clone();
        new.len_ticks = edited_len(&new); // the roll updates its own later in the frame
        let new = Arc::new(new);
        roll.hist.base = Some(new.clone());
        if let Some(session) = roll.hist.session() {
            self.record_notes(session, roll.edit_asset, old, new);
            self.hist.seal();
        }
    }

    /// The open roll's part of `history_observe`: record its edit, and forget
    /// the unsaved edits of a roll that is gone.
    pub(super) fn roll_hist_tick(&mut self, pointer_down: bool, force: bool) {
        if let Some(mut roll) = self.piano_roll.take() {
            self.roll_hist_observe(&mut roll, pointer_down, force);
            self.piano_roll = Some(roll);
        }
        let current = self.piano_roll.as_ref().and_then(|r| r.hist.session());
        if self.roll_log.moved_to(current) {
            let log = &self.roll_log;
            self.hist.forget(|p| matches!(p, Place::Roll(s) if log.lost(s)));
        }
    }

    fn record_notes(&mut self, session: u64, asset: Option<u32>, old: Arc<Pattern>, new: Arc<Pattern>) {
        let label = match asset.and_then(|id| self.assets.get(id as usize)) {
            Some(a) => format!("notes in \u{201c}{}\u{201d}", a.name),
            None => "piano roll notes".to_string(),
        };
        self.hist.record(Scope { place: Place::Roll(session), item: 0 }, label, old, new, apply_notes);
    }

    /// An edit written straight to a MIDI asset (MCP), past any open roll.
    pub(super) fn record_asset_notes(&mut self, id: u32, old: Arc<Pattern>, new: Arc<Pattern>) {
        let session = self.roll_log.new_session();
        self.roll_log.save(session, id);
        self.record_notes(session, Some(id), old, new);
    }

    /// Tests: the pattern as it is now is where the roll's history begins.
    #[cfg(test)]
    pub(super) fn roll_rebase(&mut self) {
        if let Some(r) = self.piano_roll.as_mut() {
            r.hist.reset();
        }
        self.roll_hist_tick(false, true);
    }

    /// SAVE: into the asset being edited, else a new asset with a clip on
    /// `track`. `false` = nothing was written (the status line says why).
    pub(super) fn roll_save(&mut self, roll: &mut PianoRoll, track: usize) -> bool {
        self.roll_hist_observe(roll, false, true);
        let id = match roll.edit_asset {
            Some(id) => self.update_piano_roll_asset(&mut roll.pat, id).then_some(id),
            None => self.save_piano_roll(&mut roll.pat, track),
        };
        // Saving sorts the notes and trims overlaps; that is not an edit.
        roll.hist.base = Some(Arc::new(roll.pat.clone()));
        let (Some(id), Some(session)) = (id, roll.hist.session()) else {
            return false;
        };
        self.roll_log.save(session, id);
        roll.hist.sessions.push(self.roll_log.new_session());
        true
    }
}
