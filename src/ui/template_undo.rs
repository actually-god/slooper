//! v2440 (card t_49425e7e): loading a track template, and its undo.
//!
//! A template replaces the instrument, the whole effect chain, volume, pan,
//! gain and color. All of them are parts of one gesture, so one Ctrl+Z brings
//! the old setup back. The chain half lives here; like the instrument
//! (`instrument_undo.rs`), the history keeps the chain that is NOT on the
//! track and undo and redo exchange the two.

use super::chain_edits::{reload_row, unload_row, Settings};
use super::mixer_undo::Ctl;
use super::{chain_row_from_save, App, ChainRow, MAX_LOOPS};
use crate::history::{Applied, Bus, Place, Scope};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Slots with the settings their plugins are loaded with.
type Slots = Vec<(ChainRow, Option<Settings>)>;

struct Chains {
    away: Cell<Option<Slots>>,
    /// The same for the slots on the track, kept for a plugin that never
    /// finishes loading: it has no newer settings.
    opened: RefCell<Vec<Option<Settings>>>,
    /// What the track's automation curves pointed at on the other side. An
    /// effect added after the load and undone again renumbers a curve whose
    /// slot the template did not have.
    curves: RefCell<Vec<(usize, String)>>,
}

/// The history value: the chain before the load, or the one after it.
#[derive(Clone)]
struct Side {
    chains: Rc<Chains>,
    after: bool,
}

impl PartialEq for Side {
    fn eq(&self, o: &Self) -> bool {
        Rc::ptr_eq(&self.chains, &o.chains) && self.after == o.after
    }
}

impl App {
    /// Put `new` on track `t` and return what was there. Bindings and curves
    /// name slots by number and keep their numbers, so they fit again when the
    /// old chain returns.
    fn chain_swap(&mut self, t: usize, new: Slots, opened: &RefCell<Vec<Option<Settings>>>) -> Slots {
        let mut loaded = opened.take().into_iter();
        let old = std::mem::take(&mut self.fx_rows[t]).into_iter().enumerate();
        let old = old
            .map(|(k, mut row)| {
                let window = self.fx_vst_editors.remove(&(t, k));
                let settings = unload_row(&mut row, window, loaded.next().flatten());
                (row, settings)
            })
            .collect();
        for (mut row, settings) in new {
            reload_row(&mut row, settings.clone(), self.sample_rate);
            self.fx_rows[t].push(row);
            opened.borrow_mut().push(settings);
        }
        // A slot may hold the same effect as before; it is still another one.
        self.close_fx_editors_of(t);
        self.rebuild_fx(t);
        // Windows and running window checks belong to the old slots.
        self.remap_fx_views(t, &|_| None);
        self.fx_save_pending = true;
        old
    }

    /// The curves on track `t` that drive an effect slot, with their targets.
    fn slot_curves(&self, t: usize) -> Vec<(usize, String)> {
        let clips = self.arr.tracks[t].lanes.iter().flat_map(|l| &l.clips);
        let ids: std::collections::BTreeSet<usize> = clips.map(|c| c.asset as usize).collect();
        let curves = ids.into_iter().map(|id| (id, self.curve_target(id).to_string()));
        curves.filter(|(_, target)| target.starts_with("fx:")).collect()
    }

    /// Exchange the targets of `curves` with the ones they have now.
    fn curves_swap(&mut self, curves: &mut [(usize, String)]) {
        let param = |target: &str| target.strip_prefix("fx:").and_then(|s| Some(s.split_once(':')?.1.to_string()));
        let mut touched = false;
        for (id, target) in curves {
            let now = self.curve_target(*id).to_string();
            // One the user has pointed at another control stays there.
            if now != *target && param(&now) == param(target) {
                self.retarget_curve(*id, std::mem::replace(target, now));
                touched = true;
            }
        }
        if touched {
            self.publish_auto_assets();
        }
    }

    pub(super) fn track_template_apply(&mut self, t: usize, name: &str) {
        let name = Self::sampler_preset_sanitize(name);
        let tpl = match Self::track_template_store().load_json::<crate::config::TrackTemplateSave>(&name) {
            Ok(tpl) => tpl,
            Err(e) => {
                self.status = format!("track template load failed: {e}");
                return;
            }
        };
        // Whatever the user changed until now is a step of its own.
        self.history_observe(false, true);

        // Fields first, then the rebuild path a project load uses (background
        // plugin load, script instance, default piano for MIDI tracks).
        let old = self.instrument_take(t);
        self.track_synth[t] = tpl.synth;
        self.track_synth_params[t] = tpl.synth_params;
        self.track_synth_state[t] = tpl.synth_state.as_deref().and_then(crate::config::b64_decode);
        self.rebuild_track_synth(t);
        self.tune_default_piano(t);
        self.instrument_record(t, old);

        let chains = Rc::new(Chains {
            away: Cell::new(None),
            opened: RefCell::default(),
            curves: RefCell::new(self.slot_curves(t)),
        });
        let rows = tpl.chain.iter().filter_map(chain_row_from_save).map(|r| (r, None)).collect();
        chains.away.set(Some(self.chain_swap(t, rows, &chains.opened)));
        let label = format!("{} effect chain", self.trk_phrase(t));
        let side = |after| Side { chains: chains.clone(), after };
        // The single-slot edits of `chain_edits.rs` are items 0 and 1.
        let scope = Scope { place: Place::Chain(Bus::Track(t)), item: 2 };
        self.hist.record(scope, label, side(false), side(true), apply);

        let bus = Bus::Track(t);
        self.mix_edit(bus, Ctl::Vol, |app| app.set_trk_vol(t, tpl.vol));
        self.mix_edit(bus, Ctl::Pan, |app| app.set_trk_pan(t, tpl.pan));
        self.mix_edit(bus, Ctl::Gain, |app| app.set_trk_gain(t, tpl.gain));
        self.mix_edit(bus, Ctl::Color, |app| app.set_trk_color(t, tpl.color));
        self.hist.seal_as(format!("{} template \u{201c}{name}\u{201d}", self.trk_phrase(t)));
        self.save_config();
        self.status = format!(
            "template \"{name}\" loaded onto {}: synth + {} fx",
            self.trk_phrase(t),
            self.fx_rows[t].len()
        );
    }
}

fn apply(app: &mut App, scope: Scope, side: &Side) -> Applied {
    let t = match scope.place {
        Place::Chain(Bus::Track(t)) if t < MAX_LOOPS => t,
        _ => return Applied::Gone("no such chain".into()),
    };
    let Some(back) = side.chains.away.take() else { return Applied::Gone("the chain is gone".into()) };
    side.chains.away.set(Some(app.chain_swap(t, back, &side.chains.opened)));
    app.curves_swap(&mut side.chains.curves.borrow_mut());
    app.save_config();
    Applied::Done
}
