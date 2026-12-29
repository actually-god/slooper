//! v2180 (card t_d7f5e915): undo for the parameters of built-in (script)
//! effects and instruments. The user's seams record here: the two editors,
//! the "Set value" box, presets and MCP. MIDI binds and automation write
//! through the same setters and are never recorded. See docs/UNDO-DESIGN.md.
use super::*;
use crate::history::{Applied, Bus, Place, Scope};

/// Item number of a slot's host sidechain amount, which is not one of the
/// script's own parameters.
const DUCK: usize = u32::MAX as usize;

pub(super) fn slot_place(i: usize, slot: usize) -> Place {
    Place::Slot(if i == FX_MASTER { Bus::Master } else { Bus::Track(i) }, slot)
}

fn apply_param(app: &mut App, s: Scope, v: &f32) -> Applied {
    let k = s.item as usize;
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
        Place::Synth(t) => (app.apply_synth_script_native(t, k, *v), "instrument"),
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
            Place::Synth(t) => match self.track_synth_inst.get(t)?.as_deref()? {
                SynthHandle::Script(i) => i.values().get(k).copied(),
                SynthHandle::Vst(_) => None,
            },
            _ => None,
        }
    }

    /// "Compressor threshold", for the undo status line.
    fn script_param_name(&self, place: Place, k: usize) -> String {
        let named = |name: &str, label: Option<&str>| format!("{name} {}", label.unwrap_or("setting"));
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
        let label = self.script_param_name(place, k);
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
    /// script parameter.
    pub(super) fn record_target(&mut self, track: usize, target: &str, write: impl FnOnce(&mut App) -> bool) -> bool {
        use crate::audio::{parse_plugin_target, PluginTarget};
        let t = track.min(self.n_tracks - 1);
        let at = parse_plugin_target(target).map(|p| match p {
            PluginTarget::Fx(slot, k) => (slot_place(t, slot), k),
            PluginTarget::Synth(k) | PluginTarget::SynthFull(k) => (Place::Synth(t), k),
        });
        let old = at.and_then(|(place, k)| self.script_param(place, k));
        let ok = write(self);
        if let (Some((place, k)), Some(old)) = (at, old) {
            if let Some(new) = self.script_param(place, k) {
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
