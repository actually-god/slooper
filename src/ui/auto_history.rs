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
/// the open editor if it shows that curve. An edit made on the asset itself
/// (item 1) is put back exactly as it was recorded.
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
        let auto = if scope.item == 1 { (**curve).clone() } else { as_saved(curve) };
        let written = auto.to_json().ok().and_then(|json| app.write_auto_asset_over(k, &auto, &json));
        if written.is_none() {
            return Applied::Busy("the automation file could not be written".into());
        }
        // A grid node still held would write over what was just put back.
        app.auto_node = None;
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

/// Puts the clips back in a step that also changed something else.
fn apply_clips(app: &mut App, _: Scope, arr: &Arrangement) -> Applied {
    app.cancel_grid_gestures();
    app.arr = arr.clone();
    app.settle_clips();
    app.sel_clips.clear();
    app.sel_anchor = None;
    app.push_project();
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
        self.record_curve(Scope { place: Place::Automation(session), item: 0 }, ed.asset, old, new);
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
    /// v3500: recorded for undo; the steps of one gesture fold together.
    pub(super) fn edit_asset_curve<R>(&mut self, k: usize, edit: impl FnOnce(&mut Automation) -> Option<R>) -> Option<R> {
        let asset = self.assets.get_mut(k)?;
        let old = asset.automation.clone()?;
        let mut curve = old.clone();
        let done = edit(Arc::make_mut(&mut curve))?;
        asset.set_curve(curve);
        self.record_asset_curve(k, Some(old));
        Some(done)
    }

    /// v3500: run an edit that changes clips and curves as ONE undo step. The
    /// clips it is undone to are those of the last finished step.
    pub(super) fn clips_and_curves_step(&mut self, name: &str, edit: impl FnOnce(&mut App)) {
        self.hist.seal();
        let old = self.hist.base().map(|b| b.arr.clone());
        edit(self);
        if let Some(old) = old {
            self.hist.record(Scope { place: Place::Clips, item: 0 }, name, old, self.arr.clone(), apply_clips);
            self.settle_clips();
            self.hist.seal_as(name.into());
        }
    }

    /// The clips belong to a step of their own, not to a project snapshot.
    fn settle_clips(&mut self) {
        let arr = self.arr.clone();
        if let Some(b) = self.hist.base_mut() {
            b.arr = arr;
        }
    }

    /// v3500: the dragged clip edge was let go. An automation clip whose right
    /// edge went past the end of its curve gets a longer curve.
    pub(super) fn end_clip_edge(&mut self) {
        let Some(r) = self.clip_resize.take() else { return };
        if let Some((curve, clip)) = self.longer_curve(r) {
            self.clips_and_curves_step("extend automation", |app| app.extend_curve(r, curve, clip));
        }
        self.push_project();
    }

    /// v3500: the curve and clip that fill the edge drag `r`. `None` = it did
    /// not pass the curve's end, or the clip already repeated its curve before
    /// the drag: that one goes on repeating. A stretch adds no time to a curve.
    pub(super) fn longer_curve(&self, r: ClipResize) -> Option<(Automation, Clip)> {
        let clip = self.arr.tracks.get(r.t)?.lanes.get(r.lane)?.clips.get(r.c)?;
        let curve = self.assets.get(clip.asset as usize)?.automation.as_ref()?;
        if r.stretch0.is_some() || r.edge != 1 || r.end0 > clip.data_end(self.asset_len(clip.asset)) + clip.rounding() {
            return None;
        }
        curve.extended(&Clip { play_len: None, ..*clip }, clip.stretch.to_source(clip.play_len?))
    }

    /// v3500: give the dragged clip its longer curve. Its other clips keep
    /// what they play; if one of them repeats the curve, whose period is the
    /// curve's length, the dragged clip gets a copy of its own.
    pub(super) fn extend_curve(&mut self, r: ClipResize, longer: Automation, clip: Clip) {
        let k = clip.asset as usize;
        let alen = self.asset_len(clip.asset);
        let len = longer.len_samples;
        self.arr.tracks[r.t].lanes[r.lane].clips[r.c] = clip;
        let here = (r.t, r.lane, r.c);
        let mut others: Vec<&mut Clip> = Vec::new();
        for (t, tr) in self.arr.tracks.iter_mut().enumerate() {
            for (l, lane) in tr.lanes.iter_mut().enumerate() {
                let same = lane.clips.iter_mut().enumerate().filter(|(c, cl)| (t, l, *c) != here && cl.asset == clip.asset);
                others.extend(same.map(|(_, cl)| cl));
            }
        }
        let name = self.assets[k].name.clone();
        if others.iter().any(|c| c.play_len.is_some_and(|l| l > c.data_len(alen) + c.rounding())) {
            let own = (2..).map(|n| format!("{name}-{n}")).find(|own| self.assets.iter().all(|a| a.name != *own));
            let (id, own) = (self.assets.len() as u32, own.unwrap_or_default());
            self.status = format!(
                "automation: extended as \u{201c}{own}\u{201d} \u{b7} another clip repeats \u{201c}{name}\u{201d}"
            );
            self.assets.push(Asset::automation_asset(id, own, PathBuf::new(), Arc::new(longer), true).mark_project());
            self.arr.tracks[r.t].lanes[r.lane].clips[r.c].asset = id;
            return;
        }
        for c in others.into_iter().filter(|c| c.play_len.is_none()) {
            c.play_len = Some(c.data_len(alen));
        }
        self.edit_asset_curve(k, |curve| {
            *curve = longer;
            Some(())
        });
        self.keep_asset_curve(k);
        // The open editor follows, unless its length was changed there.
        if let Some(ed) = self.auto_edit.as_mut().filter(|e| e.asset == Some(k) && e.len_samples as u64 == alen) {
            ed.len_samples = len;
            if let Some(base) = ed.hist.base.as_mut() {
                Arc::make_mut(base).len_samples = len;
            }
        }
        self.status = format!("automation \u{201c}{name}\u{201d} extended \u{b7} click the new part to add nodes");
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

    /// An edit made straight on asset `k`, past any open editor: in the
    /// arranger, or MCP. `old` is the curve before it.
    pub(super) fn record_asset_curve(&mut self, k: usize, old: Option<Arc<Automation>>) {
        let new = self.assets.get(k).and_then(|a| a.automation.clone());
        if let (Some(old), Some(new)) = (old, new) {
            let session = self.auto_log.direct_session(k as u32);
            self.record_curve(Scope { place: Place::Automation(session), item: 1 }, Some(k), old, new);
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

    fn record_curve(&mut self, scope: Scope, asset: Option<usize>, old: Arc<Automation>, new: Arc<Automation>) {
        let label = match asset.and_then(|k| self.assets.get(k)) {
            Some(a) => format!("automation \u{201c}{}\u{201d}", a.name),
            None => "automation curve".to_string(),
        };
        self.hist.record(scope, label, old, new, apply_curve);
    }
}
