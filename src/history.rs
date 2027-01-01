//! v377 (card t_ab112cd0): the undo / redo history — a bounded, linear
//! stack, generic over the state it tracks. Design + scope:
//! docs/UNDO-DESIGN.md.
//!
//! v2060 (card t_29ba3c50): one stack holds two kinds of entry in the order
//! they happened: a SNAPSHOT of the tracked state `S`, and EDITS, which know
//! how to put back one object outside `S` (a plugin knob, a fader, a roll's
//! notes). An edit never touches anything but its own object, so undoing it
//! cannot rewind a knob that MIDI or automation moved in the meantime.
//!
//! Snapshots are taken AT REST: the owner compares its live state with
//! [`History::base`] every frame (cheap, no clone) and, once the state has
//! changed AND the gesture is over (no pointer button down), hands the new
//! state to [`History::commit`] — ONE undo entry per finished edit, however
//! many frames a drag lasted. Because the detector watches the state and
//! not the call sites, every edit path (keys, menus, drags, MCP) is covered
//! uniformly and no later edit can be silently reverted by an undo that
//! "forgot" it (linear history).
//!
//! Pure data — no egui, no engine — so the stack laws are unit-pinned here.

use std::any::Any;
use std::collections::VecDeque;

/// Snapshots and edits share one limit (oldest evicted first). This bounds
/// the number of gestures, not their byte size. For example, 100 snapshots
/// of 5 000 clips at 72 bytes each hold about 36 MB of clip data.
pub const HISTORY_CAP: usize = 100;

/// A mixer strip or effect chain: one track's, or the master bus's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bus {
    Track(usize),
    Master,
}

/// The object an edit belongs to; what [`History::forget`] selects by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// Volume, pan, mute, solo, sends, routing.
    Mixer(Bus),
    /// The slot list of one chain: add, remove, move, bypass.
    Chain(Bus),
    /// The inside of one effect slot: parameters, plugin state.
    Slot(Bus, usize),
    /// Which instrument a track has.
    Instrument(usize),
    /// The inside of a track's instrument: parameters, plugin state.
    Synth(usize),
    Tempo,
    /// One opened piano roll / automation editor. The number identifies the
    /// editing session, not the asset (a new roll has no asset yet).
    Roll(u64),
    Automation(u64),
    /// v3500: the clips, in a step that changes them together with something
    /// outside the snapshot. Alone they are in the snapshot.
    Clips,
    /// Sample-editor settings of an asset (by table index).
    Sample(usize),
    /// v3750: the drum machine's steps and their velocities.
    DrumGrid,
}

/// One undoable control: the object plus an item number its owner picks
/// (parameter index, which fader...). Changes to the same scope within one
/// gesture fold into one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scope {
    pub place: Place,
    pub item: u32,
}

/// What happened when an edit put a value back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Applied {
    Done,
    /// Not possible right now (plugin still loading, its state still being
    /// read): the entry stays where it is and the user can try again.
    Busy(String),
    /// Never possible again (the plugin died): the change is dropped.
    Gone(String),
}

/// Writes a value back into the object `scope` names.
pub type ApplyFn<T, V> = fn(&mut T, Scope, &V) -> Applied;

/// One object's old and new value, with the value type erased.
trait Change<T> {
    fn scope(&self) -> Scope;
    fn label(&self) -> &str;
    fn apply(&self, target: &mut T, redo: bool) -> Applied;
    fn is_noop(&self) -> bool;
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

struct Set<T, V> {
    scope: Scope,
    label: String,
    old: V,
    new: V,
    apply: ApplyFn<T, V>,
}

impl<T: 'static, V: PartialEq + 'static> Change<T> for Set<T, V> {
    fn scope(&self) -> Scope {
        self.scope
    }
    fn label(&self) -> &str {
        &self.label
    }
    fn apply(&self, target: &mut T, redo: bool) -> Applied {
        (self.apply)(target, self.scope, if redo { &self.new } else { &self.old })
    }
    fn is_noop(&self) -> bool {
        self.old == self.new
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// Everything one gesture changed outside the snapshot: one undo step.
pub struct Edits<T> {
    parts: Vec<Box<dyn Change<T>>>,
    /// What the whole step is called, if not after its first part.
    name: Option<String>,
    /// Why a part could not be put back although the rest was.
    lost: Option<String>,
}

impl<T> Edits<T> {
    /// What the status line calls this step.
    pub fn label(&self) -> String {
        if let Some(name) = &self.name {
            return name.clone();
        }
        let first = self.parts.first().map_or("", |p| p.label());
        match self.parts.len() {
            0 | 1 => first.to_string(),
            n => format!("{first} + {} more", n - 1),
        }
    }

    /// Put the old (`redo`: new) values back. Parts that are gone are
    /// dropped and the rest still applies. A busy part stops the run;
    /// repeating the whole step later is safe, since every part sets an
    /// absolute value.
    pub fn apply(&mut self, target: &mut T, redo: bool) -> Applied {
        let mut gone = None;
        let mut k = if redo { 0 } else { self.parts.len() };
        while if redo { k < self.parts.len() } else { k > 0 } {
            let at = if redo { k } else { k - 1 };
            let mut kept = true;
            match self.parts[at].apply(target, redo) {
                Applied::Done => {}
                Applied::Busy(why) => return Applied::Busy(why),
                Applied::Gone(why) => {
                    self.parts.remove(at);
                    gone = Some(why);
                    kept = false;
                }
            }
            if !redo {
                k -= 1;
            } else if kept {
                k += 1;
            }
        }
        match gone {
            Some(why) if self.parts.is_empty() => Applied::Gone(why),
            why => {
                self.lost = why;
                Applied::Done
            }
        }
    }

    /// Why the last [`Self::apply`] left a part out, for the status line.
    pub fn take_lost(&mut self) -> Option<String> {
        self.lost.take()
    }
}

enum Entry<S, T> {
    State(S),
    Edits(Edits<T>),
}

/// What [`History::step`] moved to.
pub enum Step<T> {
    /// [`History::base`] is now the state to restore.
    State,
    /// Run [`Edits::apply`], then hand both back to [`History::settle`].
    Edits(Edits<T>),
}

/// A linear undo/redo stack with a "base" = the last committed state.
/// `T` is what edits are applied to (the app); a stack that only keeps
/// snapshots leaves it out.
pub struct History<S: Clone, T = ()> {
    /// The last state the stack knows about; `None` until first seeded
    /// (the owner seeds lazily on its first observation, so a project that
    /// was assembled before the first frame starts with an EMPTY stack).
    base: Option<S>,
    undo: VecDeque<Entry<S, T>>,
    redo: Vec<Entry<S, T>>,
    /// Edits of the gesture still in progress; [`Self::seal`] ends it.
    open: Vec<Box<dyn Change<T>>>,
    /// Between `step` and `settle` of an edit: the setters it runs through
    /// must not record it again.
    replaying: bool,
}

impl<S: Clone, T> Default for History<S, T> {
    fn default() -> Self {
        History {
            base: None,
            undo: VecDeque::new(),
            redo: Vec::new(),
            open: Vec::new(),
            replaying: false,
        }
    }
}

impl<S: Clone, T> History<S, T> {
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
        self.open.clear();
        self.replaying = false;
    }

    /// A finished edit of the tracked state: the old base becomes an undo
    /// entry, `cur` the new base, and redo is dropped (standard
    /// linear-history law).
    pub fn commit(&mut self, cur: S) {
        self.seal();
        if let Some(prev) = self.base.replace(cur) {
            self.push_undo(Entry::State(prev));
        }
        self.redo.clear();
    }

    fn push_undo(&mut self, e: Entry<S, T>) {
        if self.undo.len() >= HISTORY_CAP {
            self.undo.pop_front();
        }
        self.undo.push_back(e);
    }

    /// The gesture is over: everything recorded during it becomes ONE entry
    /// and redo is dropped. Values that ended where they began leave no
    /// trace.
    pub fn seal(&mut self) {
        self.seal_named(None);
    }

    /// [`Self::seal`] for a gesture that changed many things at once and has
    /// a name of its own.
    pub fn seal_as(&mut self, name: String) {
        self.seal_named(Some(name));
    }

    fn seal_named(&mut self, name: Option<String>) {
        let mut parts = std::mem::take(&mut self.open);
        parts.retain(|p| !p.is_noop());
        if !parts.is_empty() {
            self.push_undo(Entry::Edits(Edits { parts, name, lost: None }));
            self.redo.clear();
        }
    }

    /// Is there a recorded change [`Self::seal`] would turn into an entry?
    pub fn pending(&self) -> bool {
        self.open.iter().any(|p| !p.is_noop())
    }

    /// Cancel a standalone asynchronous edit that the target refused. Its
    /// unique old handle still identifies it after other edits or moves.
    pub(crate) fn cancel_edit<V: PartialEq + 'static>(&mut self, old: &V)
    where T: 'static {
        self.undo.retain_mut(|entry| {
            let Entry::Edits(edits) = entry else { return true };
            let [part] = edits.parts.as_mut_slice() else { return true };
            part.as_any_mut().downcast_ref::<Set<T, V>>().is_none_or(|s| &s.old != old)
        });
    }

    /// Correct recorded values in place, after something they name by number
    /// was renumbered without an edit of its own.
    pub fn revise<V: PartialEq + 'static>(&mut self, mut fix: impl FnMut(Place, &mut V))
    where
        T: 'static,
    {
        let filed = self.undo.iter_mut().chain(self.redo.iter_mut()).filter_map(|e| match e {
            Entry::State(_) => None,
            Entry::Edits(e) => Some(&mut e.parts),
        });
        for part in filed.flatten().chain(self.open.iter_mut()) {
            if let Some(set) = part.as_any_mut().downcast_mut::<Set<T, V>>() {
                fix(set.scope.place, &mut set.old);
                fix(set.scope.place, &mut set.new);
            }
        }
    }

    /// Drop every edit made to the places `gone` selects: they can no longer
    /// be put back. Snapshots are never affected.
    pub fn forget(&mut self, gone: impl Fn(Place) -> bool) {
        let mut keep = |e: &mut Entry<S, T>| match e {
            Entry::State(_) => true,
            Entry::Edits(e) => {
                e.parts.retain(|p| !gone(p.scope().place));
                !e.parts.is_empty()
            }
        };
        self.undo.retain_mut(&mut keep);
        self.redo.retain_mut(&mut keep);
        self.open.retain(|p| !gone(p.scope().place));
    }

    /// Step back (`redo`: forward) over the newest entry.
    pub fn step(&mut self, redo: bool) -> Option<Step<T>> {
        self.seal();
        let e = if redo { self.redo.pop() } else { self.undo.pop_back() }?;
        match e {
            Entry::State(s) => {
                if let Some(cur) = self.base.replace(s) {
                    self.push_opposite(Entry::State(cur), redo);
                }
                Some(Step::State)
            }
            Entry::Edits(e) => {
                self.replaying = true;
                Some(Step::Edits(e))
            }
        }
    }

    /// File an edit entry away after it was applied.
    pub fn settle(&mut self, e: Edits<T>, redo: bool, applied: &Applied) {
        self.replaying = false;
        match applied {
            Applied::Done => self.push_opposite(Entry::Edits(e), redo),
            Applied::Busy(_) => self.push_opposite(Entry::Edits(e), !redo),
            Applied::Gone(_) => {}
        }
    }

    /// An undone entry goes onto the redo stack, a redone one back onto undo.
    fn push_opposite(&mut self, e: Entry<S, T>, redo: bool) {
        if redo {
            self.push_undo(e);
        } else {
            self.redo.push(e);
        }
    }

    pub fn undo_len(&self) -> usize {
        self.undo.len()
    }

    pub fn redo_len(&self) -> usize {
        self.redo.len()
    }
}

impl<S: Clone, T: 'static> History<S, T> {
    /// A user changed something outside the snapshot. Call it on every frame
    /// of a drag: until the gesture is sealed, the first `old` and the last
    /// `new` of each scope are kept.
    pub fn record<V: PartialEq + 'static>(
        &mut self,
        scope: Scope,
        label: impl Into<String>,
        old: V,
        new: V,
        apply: ApplyFn<T, V>,
    ) {
        if self.replaying {
            return;
        }
        for part in self.open.iter_mut().filter(|p| p.scope() == scope) {
            if let Some(set) = part.as_any_mut().downcast_mut::<Set<T, V>>() {
                set.new = new;
                return;
            }
        }
        self.open.push(Box::new(Set { scope, label: label.into(), old, new, apply }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stack that only holds snapshots.
    impl<S: Clone> History<S> {
        /// Step back: the previous state becomes the base (and is returned);
        /// the state left behind goes onto the redo stack.
        pub fn undo(&mut self) -> Option<&S> {
            self.step(false)?;
            self.base.as_ref()
        }

        /// Step forward again.
        pub fn redo(&mut self) -> Option<&S> {
            self.step(true)?;
            self.base.as_ref()
        }
    }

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

    // ---- v2060 (card t_29ba3c50): snapshots and edits in one order ----

    /// The tracked state is an i32; edits write `Rig::knobs`.
    #[derive(Default)]
    struct Rig {
        knobs: [i32; 4],
        answer: Option<Applied>,
        writes: Vec<i32>,
    }
    type Log = History<i32, Rig>;

    fn knob(k: u32) -> Scope {
        Scope { place: Place::Slot(Bus::Track(0), k as usize), item: 7 }
    }

    fn write(r: &mut Rig, s: Scope, v: &i32) -> Applied {
        let Place::Slot(_, k) = s.place else { panic!("wrong scope {s:?}") };
        if let Some(a) = r.answer.clone().filter(|_| k == 0) {
            return a;
        }
        r.knobs[k] = *v;
        r.writes.push(*v);
        Applied::Done
    }

    fn turn(h: &mut Log, r: &mut Rig, k: u32, to: i32) {
        let old = std::mem::replace(&mut r.knobs[k as usize], to);
        h.record(knob(k), format!("knob {k}"), old, to, write);
    }

    /// One Ctrl+Z / Ctrl+Y; `None` = nothing to do.
    fn go(h: &mut Log, r: &mut Rig, redo: bool) -> Option<Applied> {
        Some(match h.step(redo)? {
            Step::State => Applied::Done,
            Step::Edits(mut e) => {
                let a = e.apply(r, redo);
                h.settle(e, redo, &a);
                a
            }
        })
    }

    fn at(h: &Log, r: &Rig) -> (i32, i32, i32) {
        (*h.base().unwrap(), r.knobs[0], r.knobs[1])
    }

    #[test]
    fn v2060_mixed_entries_walk_newest_first_and_back() {
        let (mut h, mut r) = (Log::default(), Rig::default());
        h.seed(0);
        h.commit(1);
        turn(&mut h, &mut r, 0, 10);
        h.commit(2); // seals the knob before its own entry
        turn(&mut h, &mut r, 1, 20);
        h.seal();
        assert_eq!((h.undo_len(), at(&h, &r)), (4, (2, 10, 20)));
        let mut seen = vec![];
        while go(&mut h, &mut r, false).is_some() {
            seen.push(at(&h, &r));
        }
        assert_eq!(seen, [(2, 10, 0), (1, 10, 0), (1, 0, 0), (0, 0, 0)]);
        seen.clear();
        while go(&mut h, &mut r, true).is_some() {
            seen.push(at(&h, &r));
        }
        assert_eq!(seen, [(1, 0, 0), (1, 10, 0), (2, 10, 0), (2, 10, 20)]);
        assert_eq!((h.undo_len(), h.redo_len()), (4, 0));
    }

    #[test]
    fn v2060_a_gesture_is_one_entry_however_many_controls_it_moves() {
        let (mut h, mut r) = (Log::default(), Rig::default());
        for f in 1..=5 {
            turn(&mut h, &mut r, 0, f);
            turn(&mut h, &mut r, 1, f * 10); // a linked control, every frame
            assert_eq!((h.undo_len(), h.pending()), (0, true), "nothing lands mid-drag");
        }
        h.seal();
        assert_eq!((h.undo_len(), h.pending()), (1, false));
        let Some(Step::Edits(mut e)) = h.step(false) else { panic!("an edit entry") };
        assert_eq!(e.label(), "knob 0 + 1 more");
        let a = e.apply(&mut r, false);
        h.settle(e, false, &a);
        assert_eq!(r.knobs[..2], [0, 0], "back to where the drag began");
        go(&mut h, &mut r, true);
        assert_eq!(r.knobs[..2], [5, 50], "to where it ended");
        // the next gesture on the same control is a new step
        turn(&mut h, &mut r, 0, 9);
        h.seal();
        assert_eq!(h.undo_len(), 2);
    }

    #[test]
    fn v2060_a_drag_back_to_its_start_keeps_redo() {
        let (mut h, mut r) = (Log::default(), Rig::default());
        turn(&mut h, &mut r, 0, 5);
        go(&mut h, &mut r, false);
        turn(&mut h, &mut r, 1, 3);
        turn(&mut h, &mut r, 1, 0);
        assert!(!h.pending());
        h.seal();
        assert_eq!((h.undo_len(), h.redo_len()), (0, 1), "nothing changed");
        turn(&mut h, &mut r, 1, 3);
        h.seal();
        assert_eq!((h.undo_len(), h.redo_len()), (1, 0), "a real edit forks history");
    }

    #[test]
    fn v2060_bound_and_reset_cover_every_kind() {
        let (mut h, mut r) = (Log::default(), Rig::default());
        h.seed(0);
        for i in 1..=HISTORY_CAP as i32 {
            h.commit(i);
            turn(&mut h, &mut r, 0, i);
            h.seal();
        }
        assert_eq!(h.undo_len(), HISTORY_CAP, "both kinds share one bound");
        while go(&mut h, &mut r, false).is_some() {}
        let half = HISTORY_CAP as i32 / 2;
        assert_eq!(at(&h, &r), (half, half, 0), "the oldest half was evicted");
        go(&mut h, &mut r, true);
        turn(&mut h, &mut r, 1, 1);
        h.reset();
        assert_eq!((h.undo_len(), h.redo_len(), h.pending()), (0, 0, false));
    }

    #[test]
    fn v2060_forget_drops_only_that_place() {
        let (mut h, mut r) = (Log::default(), Rig::default());
        h.seed(0);
        turn(&mut h, &mut r, 0, 1);
        h.commit(1);
        turn(&mut h, &mut r, 0, 2);
        turn(&mut h, &mut r, 1, 2); // one gesture, two slots
        h.seal();
        turn(&mut h, &mut r, 0, 3);
        h.seal();
        go(&mut h, &mut r, false); // one of slot 0's entries sits on redo
        turn(&mut h, &mut r, 0, 4); // and one is still open
        h.forget(|p| p == Place::Slot(Bus::Track(0), 0));
        assert_eq!((h.undo_len(), h.redo_len(), h.pending()), (2, 0, false));
        go(&mut h, &mut r, false);
        assert_eq!(at(&h, &r), (1, 4, 0), "slot 1 still undoes, slot 0 is left alone");
        go(&mut h, &mut r, false);
        assert_eq!(at(&h, &r), (0, 4, 0), "so does the snapshot");
    }

    #[test]
    fn v2060_busy_keeps_the_step_and_gone_drops_it() {
        let (mut h, mut r) = (Log::default(), Rig::default());
        turn(&mut h, &mut r, 0, 5);
        h.seal();
        for redo in [false, true] {
            r.answer = Some(Applied::Busy("loading".into()));
            let before = (h.undo_len(), h.redo_len());
            assert_eq!(go(&mut h, &mut r, redo), r.answer);
            assert_eq!((h.undo_len(), h.redo_len()), before, "still there to retry");
            r.answer = None;
            assert_eq!(go(&mut h, &mut r, redo), Some(Applied::Done));
        }
        // a dead part leaves its gesture; the live one still undoes and redoes
        turn(&mut h, &mut r, 0, 6);
        turn(&mut h, &mut r, 1, 6);
        h.seal();
        r.answer = Some(Applied::Gone("crashed".into()));
        assert_eq!(go(&mut h, &mut r, false), Some(Applied::Done));
        assert_eq!((r.knobs[1], h.redo_len()), (0, 1));
        assert_eq!(go(&mut h, &mut r, false), r.answer, "nothing left of the older step");
        assert_eq!((h.undo_len(), h.redo_len()), (0, 1), "dropped, and redo survives");
    }

    #[test]
    fn v2060_replaying_an_edit_does_not_record_it_again() {
        let (mut h, mut r) = (Log::default(), Rig::default());
        turn(&mut h, &mut r, 0, 5);
        let Some(Step::Edits(mut e)) = h.step(false) else { panic!("an edit entry") };
        let a = e.apply(&mut r, false);
        h.record(knob(0), "setter", 5, 0, write); // what a recording setter does
        h.settle(e, false, &a);
        assert_eq!((h.undo_len(), h.redo_len(), h.pending()), (0, 1, false));
        turn(&mut h, &mut r, 0, 8);
        assert!(h.pending(), "recording is back on");
    }
}
