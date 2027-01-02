//! v2180 (card t_d7f5e915): undo for the parameters of built-in (script)
//! effects and instruments, and of hosted plugins (v2270, card t_557e2632). The user's seams record here: the two editors,
//! the "Set value" box, presets and MCP. MIDI binds and automation write
//! through the same setters and are never recorded. See docs/UNDO-DESIGN.md.
use super::*;
use crate::history::{Applied, Bus, Place, Scope};
use crate::vsthost::{presets::{Pick, Revision}, StageEntry};

impl GuiTarget {
    pub(super) fn place(self) -> Place {
        match self {
            Self::Chain(t, s) => slot_place(t, s),
            Self::Synth(t) => Place::Synth(t),
        }
    }
}

fn apply_preset(app: &mut App, scope: Scope, revision: &Revision) -> Applied {
    let Some(e) = app.hosted_entry(scope.place) else {
        return app.loading_plugin(scope.place).unwrap_or_else(|| Applied::Gone("plugin is gone".into()));
    };
    let journal = &e.params().presets;
    if e.is_dead() { return Applied::Gone("the plugin has crashed".into()); }
    if journal.busy() { return Applied::Busy("plugin is changing preset".into()); }
    if !revision.matches(&*e) { return Applied::Gone("preset no longer belongs to this plugin".into()); }
    if !journal.restore(revision) { return Applied::Busy("plugin is busy".into()); }
    Applied::Done
}

/// Item number of a slot's host sidechain amount, which is not one of the
/// script's own parameters.
const DUCK: usize = u32::MAX as usize;

pub(super) fn slot_place(i: usize, slot: usize) -> Place {
    Place::Slot(if i == FX_MASTER { Bus::Master } else { Bus::Track(i) }, slot)
}

fn apply_param(app: &mut App, s: Scope, v: &f32) -> Applied {
    let k = s.item as usize;
    if let Some(done) = app.apply_hosted_param(s.place, k, *v) {
        return done;
    }
    let (ok, what) = match s.place {
        Place::Slot(bus, slot) => {
            let i = match bus {
                Bus::Track(t) => t,
                Bus::Master => FX_MASTER,
            };
            let ok = if k == DUCK {
                app.set_slot_sc_duck_amount(i, slot, *v)
            } else {
                app.apply_fx_script_native(i, slot, k, *v)
            };
            (ok, "effect")
        }
        Place::Synth(t) => (app.synth_is_bound(t) && app.apply_synth_script_native(t, k, *v), "instrument"),
        _ => (false, "control"),
    };
    if !ok {
        return Applied::Gone(format!("that {what} is gone"));
    }
    app.fx_save_pending = true;
    Applied::Done
}

impl App {
    /// The live native value of one script parameter; `None` for hosted
    /// plugins, empty places and unknown parameters.
    pub(super) fn script_param(&self, place: Place, k: usize) -> Option<f32> {
        match place {
            Place::Slot(bus, slot) => {
                let (rows, i) = match bus {
                    Bus::Track(t) => (self.fx_rows.get(t)?, t),
                    Bus::Master => (&self.master_fx_rows, FX_MASTER),
                };
                let ChainRow::Script { params, .. } = rows.get(slot)? else { return None };
                let saved = *params.get(k)?;
                Some(self.fx_live[i].get(slot).and_then(|f| f.as_ref()).map_or(saved, |f| f.param(k)))
            }
            Place::Synth(t) if !self.synth_is_bound(t) => None,
            Place::Synth(t) => match self.track_synth_inst.get(t)?.as_deref()? {
                SynthHandle::Script(i) => i.values().get(k).copied(),
                SynthHandle::Vst(_) => None,
            },
            _ => None,
        }
    }

    fn hosted_entry(&self, place: Place) -> Option<Arc<dyn crate::vsthost::StageEntry>> {
        match place {
            Place::Slot(Bus::Track(t), slot) => self.target_entry(GuiTarget::Chain(t, slot)),
            Place::Synth(t) => self.target_entry(GuiTarget::Synth(t)),
            _ => None,
        }
    }

    /// [`Self::script_param`], or a hosted plugin's normalized value.
    pub(super) fn live_param(&self, place: Place, k: usize) -> Option<f32> {
        self.script_param(place, k).or_else(|| {
            let e = self.hosted_entry(place)?;
            (k < e.params().len()).then(|| e.params().get(k))
        })
    }

    fn loading_plugin(&self, place: Place) -> Option<Applied> {
        let loading = match place {
            Place::Slot(Bus::Track(t), slot) => {
                matches!(self.fx_rows.get(t)?.get(slot)?, ChainRow::Vst { open_rx: Some(_), .. })
            }
            Place::Synth(t) => self.vst_synth_open.get(t)?.is_some(),
            _ => false,
        };
        loading.then(|| Applied::Busy("the plugin is still loading".into()))
    }

    /// Undo or redo on a hosted plugin; `None` if `place` holds none.
    fn apply_hosted_param(&mut self, place: Place, k: usize, v: f32) -> Option<Applied> {
        let Some(e) = self.hosted_entry(place) else { return self.loading_plugin(place) };
        if e.params().presets.busy() {
            return Some(Applied::Busy("plugin is changing preset".into()));
        }
        if e.is_dead() {
            return Some(Applied::Gone("the plugin has crashed".into()));
        }
        if k >= e.params().len() {
            return Some(Applied::Gone("the plugin no longer has that parameter".into()));
        }
        // The cell reaches the sound with the next block and an open editor
        // through its pump.
        e.set_param(k, v);
        if let Place::Slot(Bus::Track(t), slot) = place {
            if let Some(ChainRow::Vst { params, .. }) = self.fx_rows[t].get_mut(slot) {
                if let Some(p) = params.get_mut(k) {
                    *p = v;
                }
            }
        }
        self.fx_save_pending = true;
        Some(Applied::Done)
    }

    pub(super) fn pick_preset(&mut self, target: GuiTarget, e: &Arc<dyn StageEntry>, pick: Pick, label: String) {
        let Some(pair) = e.params().presets.pick(pick) else {
            self.status = "plugin is busy changing preset".into();
            return;
        };
        self.status = format!("{label} (loading…)");
        self.record_preset(target.place(), pair, label);
        self.preset_reply(target.place(), &**e);
    }

    fn record_preset(&mut self, place: Place, (old, new): (Revision, Revision), label: String) {
        self.hist.seal();
        self.hist.record(Scope { place, item: u32::MAX - 1 }, label, old, new, apply_preset);
        self.hist.seal();
    }

    fn preset_reply(&mut self, place: Place, e: &dyn StageEntry) {
        let Some(reply) = e.params().presets.take_reply() else { return };
        if let Err(err) = reply.result {
            if let Some(old) = reply.pick { self.hist.cancel_edit(&old); }
            self.status = format!("preset load FAILED: {err}");
            return;
        }
        if let Some(label) = self.status.strip_suffix(" (loading…)") {
            self.status = format!("{label} (live)");
        }
        self.sync_preset(place, e);
    }

    fn sync_preset(&mut self, place: Place, e: &dyn StageEntry) {
        let picked = e.current_program().map(|i| i as i32);
        match place {
            Place::Slot(Bus::Track(t), s) => {
                if let ChainRow::Vst { params, program, .. } = &mut self.fx_rows[t][s] {
                    *params = e.params().values();
                    *program = picked;
                }
            }
            Place::Synth(t) => {
                self.track_synth_params[t] = e.params().values();
                self.track_synth_program[t] = picked.unwrap_or(-1);
            }
            _ => return,
        }
        self.fx_save_pending = true;
    }

    /// Every hosted plugin in the project with its place.
    fn hosted_places(&self) -> impl Iterator<Item = (Place, &dyn crate::vsthost::StageEntry)> {
        let fx = self.fx_rows.iter().enumerate().flat_map(|(t, rows)| {
            rows.iter().enumerate().filter_map(move |(slot, r)| match r {
                ChainRow::Vst { entry: Some(e), .. } => Some((slot_place(t, slot), e.as_ref())),
                _ => None,
            })
        });
        let synths = self.track_synth_inst.iter().enumerate().filter_map(|(t, h)| match h.as_deref() {
            Some(SynthHandle::Vst(e)) if self.synth_is_bound(t) => Some((Place::Synth(t), e.as_ref())),
            _ => None,
        });
        fx.chain(synths)
    }

    /// Edits made in a plugin's own window that the history has not filed yet.
    pub(super) fn hosted_edits_waiting(&self) -> bool {
        self.hosted_places().any(|(_, e)| e.params().has_gestures())
    }

    /// v2270: file the edits finished in plugin windows, one step each. A run
    /// of the wheel stays open until it rests, or until the user does
    /// something here (`all`).
    pub(super) fn file_hosted_edits(&mut self, all: bool) {
        // Replies belong to the instance, not the position it had when
        // requested. A move follows it, a removal cannot retarget it.
        let mut presets = Vec::new();
        for (place, e) in self.hosted_places() {
            let j = &e.params().presets;
            let reported = !j.busy() && e.as_any().downcast_ref::<crate::claphost::ClapStageEntry>()
                .is_some_and(|c| c.preset_reported());
            if reported || j.ready() { presets.push((place, reported)); }
        }
        for (place, reported) in presets {
            let Some(e) = self.hosted_entry(place) else { continue };
            if reported {
                if let Some(pair) = e.params().presets.pick(Pick::Report) {
                    self.record_preset(place, pair, format!("{} preset", e.name()));
                }
            }
            self.preset_reply(place, &*e);
        }
        if !self.hosted_edits_waiting() { return; }
        let mut found: Vec<_> = self
            .hosted_places()
            .flat_map(|(place, e)| e.params().take_gestures(all).into_iter().map(move |g| (place, g)))
            .collect();
        found.sort_by_key(|(_, g)| g.at);
        for (place, g) in found {
            if let Some(pair) = g.preset {
                if let Some(e) = self.hosted_entry(place) {
                    self.record_preset(place, pair, format!("{} preset", e.name()));
                    self.sync_preset(place, &*e);
                }
                continue;
            }
            self.hist.seal();
            for (k, old, new) in g.changes {
                self.record_param(place, k, old, new);
            }
            self.hist.seal();
            self.fx_save_pending = true;
        }
    }

    /// "Compressor threshold", for the undo status line.
    fn param_name(&self, place: Place, k: usize) -> String {
        let named = |name: &str, label: Option<&str>| format!("{name} {}", label.unwrap_or("setting"));
        if let Some(e) = self.hosted_entry(place) {
            return named(e.name(), e.descs().get(k).map(|d| d.name.as_str()));
        }
        let found = match place {
            Place::Slot(bus, slot) => {
                let i = if let Bus::Track(t) = bus { t } else { FX_MASTER };
                self.fx_live.get(i).and_then(|l| l.get(slot)?.as_ref()).map(|f| {
                    let d = f.editor_desc();
                    let own = d.params.get(k).map(|p| p.label.as_str());
                    named(&d.name, if k == DUCK { Some("sidechain amount") } else { own })
                })
            }
            Place::Synth(t) => {
                let stem = self.track_synth.get(t).and_then(|s| s.as_deref()).unwrap_or("piano");
                self.synth_registry
                    .desc(stem)
                    .map(|d| named(&d.name, d.params.get(k).map(|p| p.label.as_str())))
            }
            _ => None,
        };
        found.unwrap_or_else(|| "plugin setting".into())
    }

    /// The user (or an MCP client) moved parameter `k` from `old` to `new`.
    pub(super) fn record_param(&mut self, place: Place, k: usize, old: f32, new: f32) {
        if !new.is_finite() || (old == new && !self.hist.pending()) {
            return; // nothing moved, and no open drag to bring back to its start
        }
        let label = self.param_name(place, k);
        self.hist.record(Scope { place, item: k as u32 }, label, old, new, apply_param);
    }

    pub(super) fn record_duck(&mut self, i: usize, slot: usize, old: f32, new: f32) {
        self.record_param(slot_place(i, slot), DUCK, old, new);
    }

    /// Record the difference a whole-preset write made.
    pub(super) fn record_params(&mut self, place: Place, old: &[f32], new: &[f32]) {
        for (k, (o, n)) in old.iter().zip(new).enumerate().filter(|(_, (o, n))| o != n) {
            self.record_param(place, k, *o, *n);
        }
    }

    /// Run a "Set value" write to `target` and record what it did to a
    /// plugin parameter.
    pub(super) fn record_target(&mut self, track: usize, target: &str, write: impl FnOnce(&mut App) -> bool) -> bool {
        use crate::audio::{parse_plugin_target, PluginTarget};
        let t = track.min(self.n_tracks - 1);
        let at = parse_plugin_target(target).map(|p| match p {
            PluginTarget::Fx(slot, k) => (slot_place(t, slot), k),
            PluginTarget::Synth(k) | PluginTarget::SynthFull(k) => (Place::Synth(t), k),
        });
        let old = at.and_then(|(place, k)| self.live_param(place, k));
        let ok = write(self);
        if let (Some((place, k)), Some(old)) = (at, old) {
            if let Some(new) = self.live_param(place, k) {
                self.record_param(place, k, old, new);
            }
        }
        ok
    }

    /// Run one MCP call as an undo step of its own. A frame runs up to 16
    /// queued calls, and the user may be dragging something meanwhile.
    pub(super) fn own_step<R>(&mut self, call: impl FnOnce(&mut App) -> R) -> R {
        if self.hist.base().is_some() {
            self.history_observe(false, true);
        }
        let r = call(self);
        self.hist.seal();
        r
    }

    /// Write one script-instrument parameter in its native unit: live
    /// instance and saved table (twin of `apply_fx_script_native`).
    pub(super) fn apply_synth_script_native(&mut self, t: usize, k: usize, v: f32) -> bool {
        let Some(Some(h)) = self.track_synth_inst.get(t).cloned() else { return false };
        let SynthHandle::Script(i) = h.as_ref() else { return false };
        if k >= i.values().len() {
            return false;
        }
        i.set_param(k, v);
        self.track_synth_params[t] = i.values();
        true
    }

    /// Call in the frame an editor control changed a value. Typing in a value
    /// box and turning the wheel have no button to hold, so the first change
    /// opens a gesture that [`Self::edit_gesture`] closes.
    pub(super) fn hold_edit(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| !i.pointer.any_down() && !i.pointer.any_released()) {
            let focus = ctx.memory(|m| m.focused());
            self.edit_hold.get_or_insert(focus);
        }
    }

    /// Is a gesture still changing values? Asked once per frame, before the
    /// widgets run. Besides a held button that is:
    /// * the release frame: a slider still follows the pointer in it, so its
    ///   edits close at the start of the next frame, pressed again or not;
    /// * typing in one value box, or one run of the wheel (it ends after 0.4 s
    ///   of rest), until a press.
    pub(super) fn edit_gesture(&mut self, ctx: &egui::Context) -> bool {
        // The root has no pointer or text focus for a native sample drag.
        if ctx.viewport_id() == egui::ViewportId::ROOT && sample_edit_window::editing(ctx) && !user_acted(ctx) {
            return true;
        }
        let (down, pressed, released, wheel) = ctx.input(|i| {
            let p = &i.pointer;
            (p.any_down(), p.any_pressed(), p.any_released(), i.time_since_last_scroll() < 0.4)
        });
        let held = self.edit_hold;
        self.edit_hold = held.filter(|at| {
            !pressed && *at == ctx.memory(|m| m.focused()) && (wheel || ctx.text_edit_focused())
        });
        if std::mem::replace(&mut self.edit_released, released) || held != self.edit_hold {
            self.hist.seal();
        }
        down || (self.hist.pending() && (released || self.edit_hold.is_some()))
    }
}

/// Did the user act in this frame? A script canvas may also move its own
/// parameters while it animates; that is not an edit.
pub(super) fn user_acted(ctx: &egui::Context) -> bool {
    use egui::Event as E;
    ctx.input(|i| {
        i.pointer.any_down()
            || i.pointer.any_released()
            || i.events.iter().any(|e| {
                matches!(e, E::Key { .. } | E::Text(_) | E::Paste(_) | E::MouseWheel { .. } | E::AccessKitActionRequest(_))
            })
    })
}
