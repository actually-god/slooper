//! v2430 (card t_91169aef): choosing, swapping and removing a track's
//! instrument, and their undo.
//!
//! The history keeps the instrument that is NOT on the track, and undo and redo
//! both exchange the two. Like a removed effect (`chain_edits.rs`), a hosted
//! instrument is really unloaded: a worker reads its settings, another reopens
//! it, and the UI waits for neither. The outgoing one sounds until the load
//! lands.

use super::chain_edits::{read_settings, Settings};
use super::{scan_row, vst_synth_decode, App, GuiTarget, SynthHandle, MAX_LOOPS};
use crate::history::{Applied, Place, Scope};
use crate::vsthost::VstPatch;
use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Weak};

/// An instrument that is off its track.
pub(super) struct Held {
    stem: Option<String>,
    params: Vec<f32>,
    sample: Option<String>,
    state: Option<Vec<u8>>,
    program: i32,
    /// Hosted plugins only.
    settings: Option<Settings>,
    /// Its instance, which still plays if the next plugin has not loaded.
    inst: Option<Weak<SynthHandle>>,
}

/// The history value: the instrument before the change, or the one after it.
#[derive(Clone)]
struct Side {
    away: Rc<Cell<Option<Held>>>,
    after: bool,
}

impl PartialEq for Side {
    fn eq(&self, o: &Self) -> bool {
        Rc::ptr_eq(&self.away, &o.away) && self.after == o.after
    }
}

impl App {
    /// Is the live instance the instrument track `t` is bound to? It is not
    /// while another one loads, nor after that load failed.
    pub(super) fn synth_is_bound(&self, t: usize) -> bool {
        if self.vst_synth_open.get(t).is_none_or(|s| s.is_some()) {
            return false;
        }
        let Some(stem) = self.track_synth[t].as_deref().filter(|s| !s.is_empty()) else { return true };
        match (vst_synth_decode(stem), self.track_synth_inst[t].as_deref()) {
            (Some((_, path, id)), Some(SynthHandle::Vst(e))) => {
                e.path() == Path::new(path) && (id.is_none() || id == e.plugin_id())
            }
            (None, Some(SynthHandle::Script(_))) => true,
            _ => false,
        }
    }

    /// What the UI calls an instrument binding.
    pub(super) fn instrument_name(&self, stem: &str) -> String {
        let Some((_, path, id)) = vst_synth_decode(stem) else {
            return if stem.is_empty() { "piano" } else { stem }.to_string();
        };
        scan_row(&self.vst_scan, path, id).map(|e| e.name.clone()).unwrap_or_else(|| {
            Path::new(path).file_name().map_or_else(|| path.to_string(), |s| s.to_string_lossy().into_owned())
        })
    }

    /// Take the instrument off track `t` for another one. Whatever the user
    /// changed until now is a step of its own.
    pub(super) fn instrument_out(&mut self, t: usize) -> Held {
        if self.hist.base().is_some() {
            self.history_observe(false, true);
        }
        self.instrument_take(t)
    }

    /// [`Self::instrument_out`] inside a gesture its caller began.
    pub(super) fn instrument_take(&mut self, t: usize) -> Held {
        let live = self.target_entry(GuiTarget::Synth(t));
        let inst = self.track_synth_inst[t].as_ref().filter(|_| self.synth_is_bound(t)).map(Arc::downgrade);
        let window = self.vst_editors.remove(&t);
        self.vst_synth_open[t] = None;
        self.close_params_window(GuiTarget::Synth(t));
        self.synth_patch_params[t].clear();
        // A window check still running finishes but opens nothing.
        for (target, ..) in self.editor_probes.iter_mut().filter(|p| p.0 == GuiTarget::Synth(t)) {
            *target = GuiTarget::Synth(usize::MAX);
        }
        let mut h = Held {
            stem: self.track_synth[t].take(),
            params: std::mem::take(&mut self.track_synth_params[t]),
            sample: self.track_synth_sample[t].take(),
            state: self.track_synth_state[t].take(),
            program: std::mem::replace(&mut self.track_synth_program[t], -1),
            settings: None,
            inst,
        };
        let opened = self.synth_opened_with[t].take();
        if h.stem.as_deref().and_then(vst_synth_decode).is_some() {
            if let Some(e) = &live {
                h.params = e.params().values();
                h.program = e.current_program().map_or(h.program, |p| p as i32);
            }
            let program = (h.program >= 0).then_some(h.program);
            let patch = (h.state.is_some() || program.is_some()).then(|| VstPatch {
                chunk: h.state.clone().unwrap_or_default(),
                params: Vec::new(),
                program,
            });
            // The worker closes the window, which must not outlive its plugin:
            // while this binding reloads, that is not `live`.
            let shown = self.track_synth_inst[t].clone();
            let entry = move || {
                drop(shown);
                live
            };
            h.settings = Some(read_settings(window, entry, opened, (h.params.clone(), patch)));
        }
        h
    }

    fn instrument_put(&mut self, t: usize, h: Held) {
        self.track_synth[t] = h.stem;
        self.track_synth_params[t] = h.params;
        self.track_synth_sample[t] = h.sample;
        self.track_synth_state[t] = h.state;
        self.track_synth_program[t] = h.program;
        // The other one never got in, so this one still plays.
        let playing = h.inst.and_then(|w| w.upgrade());
        if let Some(i) = playing.filter(|i| self.track_synth_inst[t].as_ref().is_some_and(|c| Arc::ptr_eq(c, i))) {
            // A MIDI knob may have moved it meanwhile.
            let (params, state) = (&mut self.track_synth_params[t], &mut self.track_synth_state[t]);
            match &*i {
                SynthHandle::Script(s) => *params = s.values(),
                SynthHandle::Vst(e) => Self::refresh_landed_row(&**e, params, state),
            }
            return;
        }
        if let Some(settings) = h.settings {
            self.reopen_track_synth(t, settings);
            return;
        }
        self.rebuild_track_synth(t);
        self.tune_default_piano(t);
    }

    /// The piano of an unbound track is built with its defaults; give it the
    /// track's own settings.
    pub(super) fn tune_default_piano(&mut self, t: usize) {
        if self.track_synth[t].is_none() {
            if let Some(SynthHandle::Script(s)) = self.track_synth_inst[t].as_deref() {
                for (k, v) in self.track_synth_params[t].iter().enumerate() {
                    s.set_param(k, *v);
                }
            }
        }
    }

    /// Load the bound plugin with settings a worker may still be reading.
    fn reopen_track_synth(&mut self, t: usize, settings: Settings) {
        let stem = self.track_synth[t].clone().unwrap_or_default();
        let Some((kind, path, id)) = vst_synth_decode(&stem) else { return };
        let rx = super::chain_edits::reopen(path, kind, id, self.sample_rate.max(1), settings.clone());
        self.synth_opened_with[t] = Some(settings);
        self.vst_synth_open[t] = Some((stem, rx, false));
    }

    /// Record that the instrument just bound to `t` replaced `old`.
    pub(super) fn instrument_log(&mut self, t: usize, old: Held) {
        // Before the first frame (startup, project load) there is no history.
        if self.hist.base().is_none() {
            self.hist.forget(|p| p == Place::Synth(t));
            return;
        }
        self.instrument_record(t, old);
        self.hist.seal();
    }

    /// [`Self::instrument_log`] as one part of a larger gesture.
    pub(super) fn instrument_record(&mut self, t: usize, old: Held) {
        let was = self.instrument_name(old.stem.as_deref().unwrap_or(""));
        let now = self.instrument_name(self.track_synth[t].as_deref().unwrap_or(""));
        let label = format!("{} instrument {was} to {now}", self.trk_phrase(t));
        let away = Rc::new(Cell::new(Some(old)));
        let side = |after| Side { away: away.clone(), after };
        self.hist.record(Scope { place: Place::Instrument(t), item: 0 }, label, side(false), side(true), apply);
    }
}

fn apply(app: &mut App, scope: Scope, side: &Side) -> Applied {
    let t = match scope.place {
        Place::Instrument(t) if t < MAX_LOOPS => t,
        _ => return Applied::Gone("no such track".into()),
    };
    let Some(back) = side.away.take() else { return Applied::Gone("the instrument is gone".into()) };
    let script = back.stem.as_deref().filter(|s| vst_synth_decode(s).is_none());
    if let Some(s) = script.filter(|s| app.synth_registry.desc(s).is_none()) {
        let why = format!("\u{201c}{s}\u{201d} is no longer in the synths folder");
        // Older steps belong to the instrument that cannot come back.
        app.hist.forget(|p| p == Place::Synth(t) || p == Place::Instrument(t));
        return Applied::Gone(why);
    }
    let out = app.instrument_take(t);
    side.away.set(Some(out));
    app.instrument_put(t, back);
    app.save_config();
    Applied::Done
}
