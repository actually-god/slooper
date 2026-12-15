//! v377 (card t_ab112cd0): the undo / redo history — a bounded, linear
//! snapshot stack, generic over the state it tracks. Design + scope:
//! docs/UNDO-DESIGN.md.
//!
//! The model is SNAPSHOT-AT-REST: the owner compares its live state with
//! [`History::base`] every frame (cheap, no clone) and, once the state has
//! changed AND the gesture is over (no pointer button down), hands the new
//! state to [`History::commit`] — ONE undo entry per finished edit, however
//! many frames a drag lasted. Because the detector watches the state and
//! not the call sites, every edit path (keys, menus, drags, MCP) is covered
//! uniformly and no later edit can be silently reverted by an undo that
//! "forgot" it (linear history).
//!
//! Pure data — no egui, no engine — so the stack laws are unit-pinned here.

use std::collections::VecDeque;

/// Entries kept per stack (oldest evicted first). Each entry is one full
/// snapshot, so memory is bounded by `HISTORY_CAP × snapshot size` (an
/// arrangement clip is 72 bytes — `size_of::<Clip>()` measured 2026-12-15:
/// 5 000 clips × 100 entries ≈ 36 MB of clip data at the cap, plus the
/// snapshot's other fields).
pub const HISTORY_CAP: usize = 100;

/// A linear undo/redo stack with a "base" = the last committed state.
#[derive(Debug, Clone)]
pub struct History<S: Clone> {
    /// The last state the stack knows about; `None` until first seeded
    /// (the owner seeds lazily on its first observation, so a project that
    /// was assembled before the first frame starts with an EMPTY stack).
    base: Option<S>,
    undo: VecDeque<S>,
    redo: Vec<S>,
}

impl<S: Clone> Default for History<S> {
    fn default() -> Self {
        History {
            base: None,
            undo: VecDeque::new(),
            redo: Vec::new(),
        }
    }
}

impl<S: Clone> History<S> {
    /// The committed base, if seeded.
    pub fn base(&self) -> Option<&S> {
        self.base.as_ref()
    }

    /// Mutable base — for owners that must normalise a field that moves
    /// without being a user edit (the piano roll's tempo-mirrored bpm).
    pub fn base_mut(&mut self) -> Option<&mut S> {
        self.base.as_mut()
    }

    /// First observation: adopt `s` as the base without an entry.
    pub fn seed(&mut self, s: S) {
        self.base = Some(s);
    }

    /// Forget everything (project load, asset-id remap): the next
    /// observation re-seeds.
    pub fn reset(&mut self) {
        self.base = None;
        self.undo.clear();
        self.redo.clear();
    }

    /// A finished edit: the old base becomes an undo entry, `cur` the new
    /// base, and redo is dropped (standard linear-history law).
    pub fn commit(&mut self, cur: S) {
        if let Some(prev) = self.base.replace(cur) {
            if self.undo.len() >= HISTORY_CAP {
                self.undo.pop_front();
            }
            self.undo.push_back(prev);
        }
        self.redo.clear();
    }

    /// Step back: the previous state becomes the base (and is returned);
    /// the state left behind goes onto the redo stack.
    pub fn undo(&mut self) -> Option<&S> {
        let prev = self.undo.pop_back()?;
        if let Some(cur) = self.base.replace(prev) {
            self.redo.push(cur);
        }
        self.base.as_ref()
    }

    /// Step forward again.
    pub fn redo(&mut self) -> Option<&S> {
        let next = self.redo.pop()?;
        if let Some(cur) = self.base.replace(next) {
            if self.undo.len() >= HISTORY_CAP {
                self.undo.pop_front();
            }
            self.undo.push_back(cur);
        }
        self.base.as_ref()
    }

    pub fn undo_len(&self) -> usize {
        self.undo.len()
    }

    pub fn redo_len(&self) -> usize {
        self.redo.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v377_history_commit_undo_redo_round_trip() {
        let mut h: History<i32> = History::default();
        h.seed(0);
        h.commit(1);
        h.commit(2);
        assert_eq!((h.undo_len(), h.redo_len()), (2, 0));
        assert_eq!(h.undo().copied(), Some(1));
        assert_eq!(h.undo().copied(), Some(0));
        assert_eq!(h.undo().copied(), None, "bottom of the stack");
        assert_eq!(h.base().copied(), Some(0));
        assert_eq!(h.redo().copied(), Some(1));
        assert_eq!(h.redo().copied(), Some(2));
        assert_eq!(h.redo().copied(), None);
        assert_eq!((h.undo_len(), h.redo_len()), (2, 0));
    }

    #[test]
    fn v377_history_new_edit_drops_redo() {
        let mut h: History<i32> = History::default();
        h.seed(0);
        h.commit(1);
        h.undo();
        assert_eq!(h.redo_len(), 1);
        h.commit(5);
        assert_eq!(h.redo_len(), 0, "a fresh edit forks history: redo is gone");
        assert_eq!(h.undo().copied(), Some(0));
    }

    #[test]
    fn v377_history_is_bounded_oldest_first() {
        let mut h: History<usize> = History::default();
        h.seed(0);
        for i in 1..=HISTORY_CAP + 25 {
            h.commit(i);
        }
        assert_eq!(h.undo_len(), HISTORY_CAP);
        let mut last = None;
        while let Some(s) = h.undo() {
            last = Some(*s);
        }
        assert_eq!(last, Some(25), "the 25 oldest entries were evicted");
    }

    #[test]
    fn v377_history_reset_forgets_and_reseeds() {
        let mut h: History<i32> = History::default();
        h.seed(0);
        h.commit(1);
        h.reset();
        assert!(h.base().is_none());
        assert_eq!((h.undo_len(), h.redo_len()), (0, 0));
        assert!(h.undo().is_none());
        // commit on an unseeded stack just adopts the base (no phantom entry)
        h.commit(7);
        assert_eq!(h.undo_len(), 0);
        assert_eq!(h.base().copied(), Some(7));
    }
}
