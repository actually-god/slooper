//! v2490 (card t_ee60a424): automation curve edits in the app's one undo
//! history (docs/UNDO-DESIGN.md, "Automation curves").
//!
//! Sessions work as in the piano roll (`roll_history`): edits since the last
//! save exist only in the open editor and are forgotten when it closes. A save
//! ties them to the asset it wrote, and undo then writes that asset, plus the
//! editor if it still shows it.

use super::*;
use crate::automation::Automation;
use crate::history::{Applied, Place, Scope};

/// The editor's side: what was last recorded, and which sessions it had.
#[derive(Default)]
pub(super) struct AutoHist {
    /// The curve as last recorded; `None` until first seen.
    base: Option<Arc<Automation>>,
    /// Sessions since the editor was opened; the last one is current.
    sessions: Vec<u64>,
}

/// The form a curve has in its asset: sorted, inside its length, two nodes.
fn as_saved(curve: &Automation) -> Automation {
    let mut c = curve.clone();
    c.normalize(0, f32::INFINITY);
    c
}

impl AutoEdit {
    pub(super) fn curve(&self) -> Automation {
        Automation { target: self.target.clone(), len_samples: self.len_samples, nodes: self.nodes.clone() }
    }

    /// Does the editor hold an edit that is not recorded yet? A MIDI take
    /// counts once it has ended.
    pub(super) fn hist_dirty(&self) -> bool {
        !self.rec
            && self.hist.base.as_ref().is_some_and(|b| {
                b.target != self.target || b.len_samples != self.len_samples || b.nodes != self.nodes
            })
    }
}

/// Puts a whole curve back: into the asset if the session was saved, and into
/// the open editor if it shows that curve.
fn apply_curve(app: &mut App, scope: Scope, curve: &Arc<Automation>) -> Applied {
    let Place::Automation(session) = scope.place else {
        return Applied::Gone("not an automation edit".into());
    };
    let mut show = app.auto_edit.as_ref().is_some_and(|e| e.hist.sessions.contains(&session));
    let saved = app.auto_log.saved_to(session).map(|id| id as usize);
    if let Some(k) = saved {
        let Some(now) = app.assets.get(k).and_then(|a| a.automation.clone()) else {
            return Applied::Gone("the automation asset no longer exists".into());
        };
        // An editor that has drifted from the asset keeps what it shows.
        show = app
            .auto_edit
            .as_ref()
            .is_some_and(|e| (show || e.asset == Some(k)) && as_saved(&e.curve()) == *now);
        let auto = as_saved(curve);
        let written = auto.to_json().ok().and_then(|json| app.write_auto_asset_over(k, &auto, &json));
        if written.is_none() {
            return Applied::Busy("the automation file could not be written".into());
        }
        app.push_project();
    } else if !show {
        return Applied::Gone("the automation editor was closed without saving".into());
    }
    if let Some(ed) = app.auto_edit.as_mut().filter(|_| show) {
        let Automation { target, len_samples, nodes } = (**curve).clone();
        (ed.target, ed.len_samples, ed.nodes) = (target, len_samples, nodes);
        ed.hist.base = Some(curve.clone());
        ed.sel = ed.sel.min(ed.nodes.len().saturating_sub(1));
        ed.drag = None;
        ed.stroke.clear();
        // A saved curve moved together with its asset.
        ed.changed = saved.is_none();
    }
    Applied::Done
}

impl App {
    /// Record what changed in the editor since the last look; `true` = it did.
    /// The steps of a drag fold together until `history_observe` ends it.
    pub(super) fn auto_hist_observe(&mut self, ed: &mut AutoEdit) -> bool {
        if ed.hist.sessions.is_empty() {
            ed.hist.sessions.push(self.auto_log.new_session());
        }
        let Some(old) = ed.hist.base.clone() else {
            ed.hist.base = Some(Arc::new(ed.curve()));
            return false;
        };
        let Some(&session) = ed.hist.sessions.last().filter(|_| ed.hist_dirty()) else {
            return false;
        };
        let new = Arc::new(ed.curve());
        ed.hist.base = Some(new.clone());
        self.record_curve(session, ed.asset, old, new);
        true
    }

    /// The editor's part of `history_observe`: record its edit, and forget the
    /// unsaved edits of an editor that is gone.
    pub(super) fn auto_hist_tick(&mut self, pointer_down: bool, force: bool) {
        if let Some(mut ed) = self.auto_edit.take() {
            self.auto_hist_observe(&mut ed);
            self.auto_edit = Some(ed);
        }
        if force || !pointer_down {
            self.hist.seal();
        }
        let current = self.auto_edit.as_ref().and_then(|e| e.hist.sessions.last().copied());
        if self.auto_log.moved_to(current) {
            let log = &self.auto_log;
            self.hist.forget(|p| matches!(p, Place::Automation(s) if log.lost(s)));
        }
    }

    /// The editor's curve was written to asset `id`.
    pub(super) fn auto_hist_saved(&mut self, ed: &mut AutoEdit, id: u32) {
        self.auto_hist_observe(ed);
        self.hist.seal();
        if let Some(&session) = ed.hist.sessions.last() {
            self.auto_log.save(session, id);
        }
        ed.hist.sessions.push(self.auto_log.new_session());
    }

    /// v3460: change asset `k`'s curve from the arranger. `None` = not changed.
    /// The caller ends the edit with [`App::keep_asset_curve`].
    pub(super) fn edit_asset_curve<R>(&mut self, k: usize, edit: impl FnOnce(&mut Automation) -> Option<R>) -> Option<R> {
        let asset = self.assets.get_mut(k)?;
        let mut curve = asset.automation.clone()?;
        let done = edit(Arc::make_mut(&mut curve))?;
        asset.set_curve(curve);
        Some(done)
    }

    /// The arranger edit is complete: publish it, and write the project's own
    /// file. What could not be written there goes out with the project save.
    pub(super) fn keep_asset_curve(&mut self, k: usize) {
        if let Some(a) = self.assets.get_mut(k) {
            let _ = a.keep_curve();
        }
        self.push_project();
    }

    /// The dragged grid node was let go.
    pub(super) fn end_node_drag(&mut self, t: usize, lane: usize, c: usize) {
        let clip = self.arr.tracks.get(t).and_then(|tr| tr.lanes.get(lane)).and_then(|l| l.clips.get(c));
        if let Some(k) = clip.map(|c| c.asset as usize) {
            // A press that moved nothing leaves the curve as it is.
            self.edit_asset_curve(k, |curve| {
                (!curve.nodes.is_sorted_by_key(|n| n.t)).then(|| curve.nodes.sort_by_key(|n| n.t))
            });
            self.keep_asset_curve(k);
        }
        self.auto_node = None;
        self.status = "automation: node edited \u{b7} drag dots, click to add, RMB deletes, wheel bends".into();
    }

    /// An edit made straight on asset `k`, past any open editor: the wheel on
    /// an arranger curve, or MCP. `old` is the curve before it.
    pub(super) fn record_asset_curve(&mut self, k: usize, old: Option<Arc<Automation>>) {
        let new = self.assets.get(k).and_then(|a| a.automation.clone());
        if let (Some(old), Some(new)) = (old, new) {
            let session = self.auto_log.direct_session(k as u32);
            self.record_curve(session, Some(k), old, new);
        }
    }

    /// Track `t`'s effect slots were renumbered without an edit (a script left
    /// the folder). Saved curves that only this track plays were retargeted,
    /// so their recorded versions are renumbered the same way.
    pub(super) fn renumber_curve_steps(&mut self, t: usize, map: &dyn Fn(usize) -> Option<usize>) {
        use crate::audio::{parse_plugin_target, PluginTarget};
        let (log, arr) = (&self.auto_log, &self.arr);
        let only_on_t = |id: u32| {
            let mut tracks = arr.tracks.iter().enumerate();
            tracks.all(|(i, tr)| tr.lanes.iter().any(|l| l.clips.iter().any(|c| c.asset == id)) == (i == t))
        };
        self.hist.revise(|place, curve: &mut Arc<Automation>| {
            let Place::Automation(session) = place else { return };
            let Some(PluginTarget::Fx(slot, param)) = parse_plugin_target(&curve.target) else { return };
            if map(slot) != Some(slot) && log.saved_to(session).is_some_and(only_on_t) {
                Arc::make_mut(curve).target = match map(slot) {
                    Some(to) => format!("fx:{to}:{param}"),
                    None => format!("fx:gone:{param}"),
                };
            }
        });
    }

    fn record_curve(&mut self, session: u64, asset: Option<usize>, old: Arc<Automation>, new: Arc<Automation>) {
        let label = match asset.and_then(|k| self.assets.get(k)) {
            Some(a) => format!("automation \u{201c}{}\u{201d}", a.name),
            None => "automation curve".to_string(),
        };
        self.hist.record(Scope { place: Place::Automation(session), item: 0 }, label, old, new, apply_curve);
    }
}
