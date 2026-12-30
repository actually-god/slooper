//! v2170 (card t_fc061bba): adding, removing, moving and muting a slot of an
//! effect chain, and their undo.
//!
//! The history keeps the OPERATION, not the chain before and after it: undoing
//! a mute must not rewind the knobs of the other slots. The user's click and
//! the undo run the same `chain_*` primitives below.
//!
//! A removed plugin is really gone (its instance and window close). What it
//! held is read on a worker thread, because asking a plugin for its state
//! waits on the plugin's own thread. Bringing it back never waits either: the
//! slot is there at once and reads "loading" until the new instance is in.

use super::{chain_row_label, App, ChainRow, FX_MASTER, MAX_LOOPS};
use crate::config::ValueBind;
use crate::history::{Applied, Bus, Place, Scope};
use crate::vsthost::{StageEntry, VstKind, VstPatch};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

/// What a hosted plugin is reopened with ([`crate::vsthost::open_pid`]'s
/// `saved` and `patch`); empty until the worker has read it.
pub(super) type Settings = Arc<OnceLock<(Vec<f32>, Option<VstPatch>)>>;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum ChainOp {
    Add(usize),
    Remove(usize),
    Move { from: usize, to: usize },
    Mute { slot: usize, on: bool },
}

/// One recorded chain operation and what it needs to go both ways.
struct ChainEdit {
    op: ChainOp,
    /// The slot while it is out of the chain.
    row: Cell<Option<ChainRow>>,
    /// Its plugin settings, kept after it returned: a slot that never
    /// finished loading has no newer ones.
    settings: RefCell<Option<Settings>>,
    /// Curves that lost their slot, with the target they had.
    curves: RefCell<Vec<(usize, String)>>,
    /// The value bindings before and after. They name slots by number and are
    /// part of the project snapshot; carrying them here keeps one click one step.
    binds: [Vec<ValueBind>; 2],
}

/// The history value: the chain with the operation done, or not.
#[derive(Clone)]
struct Side {
    edit: Rc<ChainEdit>,
    done: bool,
}

impl PartialEq for Side {
    fn eq(&self, o: &Self) -> bool {
        Rc::ptr_eq(&self.edit, &o.edit) && self.done == o.done
    }
}

/// What the user's action hands to [`App::chain_log`].
#[derive(Default)]
pub(super) struct Undoing {
    binds: Vec<ValueBind>,
    out: Option<Removed>,
}

pub(super) struct Removed {
    row: ChainRow,
    settings: Option<Settings>,
    curves: Vec<(usize, String)>,
}

fn bus(t: usize) -> Bus {
    if t == FX_MASTER {
        Bus::Master
    } else {
        Bus::Track(t)
    }
}

/// Where row `r` ends up when row `from` moves to `to`.
fn shifted(r: usize, from: usize, to: usize) -> usize {
    if r == from {
        to
    } else if from < r && r <= to {
        r - 1
    } else if to <= r && r < from {
        r + 1
    } else {
        r
    }
}

/// Close the removed plugin's window (this harvests a VST3 editor's last state
/// into the instance), then ask the instance what it holds.
pub(super) fn read_settings(
    window: Option<crate::vstedit::EditorWindow>,
    entry: impl FnOnce() -> Option<Arc<dyn StageEntry>> + Send + 'static,
    older: Option<Settings>,
    row: (Vec<f32>, Option<VstPatch>),
) -> Settings {
    let cell = Settings::default();
    let out = cell.clone();
    std::thread::spawn(move || {
        drop(window);
        let got = match entry() {
            Some(e) => e.live_patch(),
            None => older.map_or(row, |s| s.wait().clone()),
        };
        let _ = out.set(got);
    });
    cell
}

/// Load a plugin again once its settings have been read.
pub(super) fn reopen(
    path: &str,
    kind: VstKind,
    id: Option<&str>,
    sr: u32,
    settings: Settings,
) -> std::sync::mpsc::Receiver<Result<Arc<dyn StageEntry>, String>> {
    let (path, id) = (std::path::PathBuf::from(path), id.map(str::to_owned));
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let (params, patch) = settings.wait();
        let r = crate::vsthost::open_pid(&path, kind, id.as_deref(), sr, Some(params), patch.as_ref());
        let _ = tx.send(r.map(|l| l.entry));
        crate::wake::ping();
    });
    rx
}

/// Close the plugin of a slot that leaves its chain. `older` is what it was
/// last opened with, for one that never loaded.
pub(super) fn unload_row(
    row: &mut ChainRow,
    window: Option<crate::vstedit::EditorWindow>,
    older: Option<Settings>,
) -> Option<Settings> {
    let ChainRow::Vst { params, entry, open_rx, state, program, .. } = row else { return None };
    if let Some(e) = entry {
        *params = e.params().values();
        *program = e.current_program().map(|p| p as i32).or(*program);
    }
    let known = (
        params.clone(),
        (state.is_some() || program.is_some()).then(|| VstPatch {
            chunk: state.clone().unwrap_or_default(),
            params: Vec::new(),
            program: *program,
        }),
    );
    match (entry.take(), open_rx.take()) {
        (Some(e), _) => Some(read_settings(window, move || Some(e), older, known)),
        // Removed while loading: the load finishes on the worker.
        (None, Some(rx)) => Some(read_settings(window, move || rx.recv().ok()?.ok(), older, known)),
        (None, None) => older,
    }
}

/// Start loading the plugin of a slot that returns to its chain.
pub(super) fn reload_row(row: &mut ChainRow, settings: Option<Settings>, sr: u32) {
    if let (ChainRow::Vst { path, kind, plugin_id, open_rx, .. }, Some(s)) = (row, settings) {
        *open_rx = Some(reopen(path, *kind, plugin_id.as_deref(), sr.max(48_000), s));
    }
}

impl App {
    fn chain_rows_mut(&mut self, t: usize) -> &mut Vec<ChainRow> {
        if t == FX_MASTER {
            &mut self.master_fx_rows
        } else {
            &mut self.fx_rows[t]
        }
    }

    fn chain_rebuild(&mut self, t: usize) {
        if t == FX_MASTER {
            self.rebuild_master_fx();
        } else {
            self.rebuild_fx(t);
        }
    }

    /// Bindings, curves and windows follow their slot. They only exist on
    /// tracks: the master chain has no automation and no plugins.
    fn chain_remap(&mut self, t: usize, map: &dyn Fn(usize) -> Option<usize>) -> String {
        if t == FX_MASTER {
            return String::new();
        }
        self.remap_fx_rows(t, map).note()
    }

    /// Take slot `k` out of the chain. Returns it and the status-line note.
    pub(super) fn chain_take(&mut self, t: usize, k: usize) -> (Removed, String) {
        self.chain_take_with(t, k, None)
    }

    fn chain_take_with(&mut self, t: usize, k: usize, older: Option<Settings>) -> (Removed, String) {
        let mut row = self.chain_rows_mut(t).remove(k);
        let window = self.fx_vst_editors.remove(&(t, k));
        let settings = unload_row(&mut row, window, older);
        let doomed = format!("fx:{k}:");
        let mut curves: Vec<(usize, String)> = Vec::new();
        for (id, a) in self.assets.iter().enumerate() {
            if let Some(c) = a.automation.as_ref().filter(|c| c.target.starts_with(&doomed)) {
                curves.push((id, c.target.clone()));
            }
        }
        // The editors of the other slots stay open.
        let (kept, rest) = std::mem::take(&mut self.fx_editors).into_iter().partition(|e| e.loop_i == t && e.slot != k);
        self.fx_editors = rest;
        self.chain_rebuild(t);
        let note = self.chain_remap(t, &|r| match r.cmp(&k) {
            std::cmp::Ordering::Less => Some(r),
            std::cmp::Ordering::Equal => None,
            std::cmp::Ordering::Greater => Some(r - 1),
        });
        self.fx_editors_after_removal(t, k, kept);
        // Curves of other tracks were left alone.
        curves.retain(|(id, _)| self.curve_target(*id).starts_with("fx:gone:"));
        (Removed { row, settings, curves }, note)
    }

    pub(super) fn curve_target(&self, id: usize) -> &str {
        self.assets.get(id).and_then(|a| a.automation.as_ref()).map_or("", |c| c.target.as_str())
    }

    /// Put a removed slot back at `k`.
    fn chain_put(&mut self, t: usize, k: usize, r: Removed) {
        let Removed { mut row, settings, curves } = r;
        reload_row(&mut row, settings, self.sample_rate);
        let k = k.min(self.chain_rows_mut(t).len());
        self.chain_rows_mut(t).insert(k, row);
        self.chain_rebuild(t);
        self.chain_remap(t, &|r| Some(if r < k { r } else { r + 1 }));
        let mut touched = false;
        for (id, target) in curves {
            // One the user has pointed elsewhere since stays there.
            if self.curve_target(id).starts_with("fx:gone:") {
                self.retarget_curve(id, target);
                touched = true;
            }
        }
        if touched {
            self.publish_auto_assets();
        }
    }

    /// Move slot `from` to position `to`. Returns the status-line note.
    pub(super) fn chain_shift(&mut self, t: usize, from: usize, to: usize) -> String {
        let row = self.chain_rows_mut(t).remove(from);
        self.chain_rows_mut(t).insert(to, row);
        self.chain_rebuild(t);
        self.chain_remap(t, &|r| Some(shifted(r, from, to)))
    }

    /// Mute or unmute slot `k`. Returns its name, or `None` without such a slot.
    pub(super) fn chain_mute(&mut self, t: usize, k: usize, on: bool) -> Option<String> {
        let row = self.chain_rows_mut(t).get_mut(k)?;
        let (ChainRow::Script { bypass, .. } | ChainRow::Vst { bypass, .. }) = row;
        *bypass = on;
        let label = chain_row_label(row);
        self.chain_rebuild(t);
        Some(label)
    }

    /// `chain.pick` with a position: the slot it just appended moves there.
    /// Same undo step as the add.
    pub(super) fn place_added_row(&mut self, t: usize, from: usize, to: usize) {
        let label = chain_row_label(&self.chain_rows_mut(t)[from]);
        let undoing = Undoing { binds: self.value_binds.clone(), out: None };
        self.chain_shift(t, from, to);
        self.chain_log(t, ChainOp::Move { from, to }, &label, undoing);
        self.save_config();
    }

    /// Call before a chain edit: whatever changed until now is its own step.
    pub(super) fn chain_begin(&mut self) -> Undoing {
        if self.hist.base().is_some() {
            self.history_observe(false, true);
        }
        Undoing { binds: self.value_binds.clone(), out: None }
    }

    /// Call after a chain edit. Before the first frame (startup, project load)
    /// there is no history yet and nothing is recorded.
    pub(super) fn chain_log(&mut self, t: usize, op: ChainOp, label: &str, u: Undoing) {
        if self.hist.base().is_none() {
            return;
        }
        let (row, settings, curves) = match u.out {
            Some(r) => (Some(r.row), r.settings, r.curves),
            None => (None, None, Vec::new()),
        };
        let edit = Rc::new(ChainEdit {
            op,
            row: Cell::new(row),
            settings: RefCell::new(settings),
            curves: RefCell::new(curves),
            binds: [u.binds, self.value_binds.clone()],
        });
        self.settle_binds();
        let verb = match op {
            ChainOp::Add(_) => "add",
            ChainOp::Remove(_) => "remove",
            ChainOp::Move { .. } => "move",
            ChainOp::Mute { on: true, .. } => "mute",
            ChainOp::Mute { on: false, .. } => "unmute",
        };
        let chain = if t == FX_MASTER { "MASTER".into() } else { self.trk_phrase(t) };
        let label = format!("{verb} \u{201c}{label}\u{201d} on the {chain} chain");
        // The one gesture with two chain edits is an add followed by a move.
        let item = u32::from(matches!(op, ChainOp::Move { .. }));
        let side = |done| Side { edit: edit.clone(), done };
        self.hist.record(Scope { place: Place::Chain(bus(t)), item }, label, side(false), side(true), apply);
    }

    /// The bindings a chain edit renumbered belong to its own step, not to a
    /// project snapshot.
    fn settle_binds(&mut self) {
        let binds = self.value_binds.clone();
        if let Some(b) = self.hist.base_mut() {
            b.value_binds = binds;
        }
    }

    /// The chain changed in a way undo cannot follow (rescan).
    pub(super) fn chain_forget(&mut self, t: usize) {
        let b = bus(t);
        self.hist.forget(|p| p == Place::Chain(b) || matches!(p, Place::Slot(x, _) if x == b));
    }

    /// A landed plugin knows its settings better than the row does: a state
    /// read after the removal, or a preset no parameter showed.
    pub(super) fn refresh_landed_row(
        e: &dyn StageEntry,
        params: &mut Vec<f32>,
        state: &mut Option<Vec<u8>>,
    ) {
        // A fresh pick has none and must stay so: saved values are pushed
        // into the plugin on the next load.
        if !params.is_empty() {
            *params = e.params().values();
        }
        // Only VST3 rows save their state.
        if e.kind() == VstKind::V3 {
            if let Some(chunk) = e.chunk() {
                *state = Some(chunk);
            }
        }
    }
}

fn apply(app: &mut App, scope: Scope, side: &Side) -> Applied {
    let t = match scope.place {
        Place::Chain(Bus::Track(t)) if t < MAX_LOOPS => t,
        Place::Chain(Bus::Master) => FX_MASTER,
        _ => return Applied::Gone("no such chain".into()),
    };
    let (edit, done) = (&side.edit, side.done);
    let len = app.chain_rows_mut(t).len();
    let gone = || Applied::Gone("the slot is gone".into());
    match edit.op {
        ChainOp::Add(k) | ChainOp::Remove(k) => {
            if done == matches!(edit.op, ChainOp::Add(_)) {
                let Some(row) = edit.row.take() else { return gone() };
                let (settings, curves) = (edit.settings.borrow().clone(), edit.curves.take());
                app.chain_put(t, k, Removed { row, settings, curves });
            } else {
                if k >= len {
                    return gone();
                }
                let (out, _) = app.chain_take_with(t, k, edit.settings.take());
                edit.row.set(Some(out.row));
                edit.settings.replace(out.settings);
                edit.curves.replace(out.curves);
            }
        }
        ChainOp::Move { from, to } => {
            if from.max(to) >= len {
                return gone();
            }
            let (from, to) = if done { (from, to) } else { (to, from) };
            app.chain_shift(t, from, to);
        }
        ChainOp::Mute { slot, on } => {
            if app.chain_mute(t, slot, on == done).is_none() {
                return gone();
            }
        }
    }
    app.value_binds = edit.binds[usize::from(done)].clone();
    app.settle_binds();
    app.fx_save_pending = true;
    app.save_config();
    Applied::Done
}

impl Undoing {
    pub(super) fn removed(mut self, r: Removed) -> Self {
        self.out = Some(r);
        self
    }
}
