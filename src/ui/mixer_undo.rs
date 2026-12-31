//! v2200 (card t_99638d0b): Ctrl+Z for the mixer. Volume, gain, pan, mute,
//! solo, sidechain keys and their levels, routing, color and the master volume are
//! recorded as edits of the app history (docs/UNDO-DESIGN.md, "Edits").
//!
//! Only what the USER does is wrapped in [`App::mix_edit`]: mouse, keyboard,
//! Set value, MCP. MIDI bindings, automation playback and project load call
//! the plain setters, so a hardware fader never fills the history.

use super::{chain_row_sc_pick, App, MAX_LOOPS};
use crate::automation as au;
use crate::history::{Applied, Bus, Place, Scope};

/// Item number of an effect slot's sidechain sources; no parameter gets here.
const SLOT_KEYS: u32 = u32::MAX - 1;

/// One mixer control of a track (`Bus::Master` only has `Vol`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Ctl {
    Vol,
    Gain,
    Pan,
    Mute,
    Solo,
    Color,
    /// Which tracks key this one's sidechain.
    Keys,
    /// Where the audio goes.
    Route,
    /// Where the plugin's generated notes go.
    Notes,
    /// How loud one source track's key arrives here.
    KeyLevel(usize),
}

/// A control's value; the variant says which setter puts it back.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Mix {
    Vol(u8),
    Gain(u8),
    Pan(u8),
    Mute(bool),
    Solo(bool),
    Color(Option<u8>),
    Keys(u128),
    Route(u128, bool),
    Notes(Option<usize>),
    KeyLevel(usize, f32),
}

impl Ctl {
    /// The history's item number (`Scope::item`).
    fn item(self) -> u32 {
        match self {
            Ctl::Vol => 0,
            Ctl::Gain => 1,
            Ctl::Pan => 2,
            Ctl::Mute => 3,
            Ctl::Solo => 4,
            Ctl::Keys => 5,
            Ctl::Route => 6,
            Ctl::Notes => 7,
            Ctl::KeyLevel(s) => 8 + s as u32,
            Ctl::Color => u32::MAX,
        }
    }

    /// The mixer control an automation target names.
    fn of_target(t: usize, target: &str) -> Option<(Bus, Ctl)> {
        let ctl = match target {
            au::TARGET_MASTER_VOL => return Some((Bus::Master, Ctl::Vol)),
            au::TARGET_TRACK_VOL => Ctl::Vol,
            super::TARGET_PSEUDO_GAIN => Ctl::Gain,
            au::TARGET_TRACK_PAN => Ctl::Pan,
            au::TARGET_TRACK_MUTE => Ctl::Mute,
            au::TARGET_TRACK_SOLO => Ctl::Solo,
            _ => return None,
        };
        Some((Bus::Track(t), ctl))
    }
}

impl App {
    /// Run a user's change to one mixer control and record it for undo.
    /// Call it on every frame of a drag: the history folds them into one step.
    pub(super) fn mix_edit(&mut self, bus: Bus, ctl: Ctl, change: impl FnOnce(&mut Self)) {
        let old = self.mix_value(bus, ctl);
        change(self);
        let new = self.mix_value(bus, ctl);
        if old == new {
            return;
        }
        let label = self.mix_name(bus, ctl);
        self.hist.record(Scope { place: Place::Mixer(bus), item: ctl.item() }, label, old, new, put_back);
    }

    /// [`Self::mix_edit`] for a change addressed by automation target; targets
    /// outside the mixer just run.
    pub(super) fn mix_edit_target<R>(&mut self, t: usize, target: &str, change: impl FnOnce(&mut Self) -> R) -> R {
        let t = t.min(self.n_tracks - 1); // the clamp of `apply_target_value`
        let Some((bus, ctl)) = Ctl::of_target(t, target) else { return change(self) };
        let mut out = None;
        self.mix_edit(bus, ctl, |app| out = Some(change(app)));
        out.expect("mix_edit runs the change")
    }

    fn mix_value(&self, bus: Bus, ctl: Ctl) -> Mix {
        let e = &self.backend.engine;
        let Bus::Track(t) = bus else { return Mix::Vol(self.master_midi) };
        match ctl {
            Ctl::Vol => Mix::Vol(self.trk_vol[t]),
            Ctl::Gain => Mix::Gain(self.trk_gain[t]),
            Ctl::Pan => Mix::Pan(self.trk_pan[t]),
            Ctl::Mute => Mix::Mute(!e.track_on(t)),
            Ctl::Solo => Mix::Solo(e.track_solo(t)),
            Ctl::Color => Mix::Color(self.trk_color[t]),
            Ctl::Keys => Mix::Keys(self.sc_send[t]),
            Ctl::Route => Mix::Route(self.trk_route[t], self.trk_route_master[t]),
            Ctl::Notes => Mix::Notes(e.note_dest(t)),
            Ctl::KeyLevel(s) => Mix::KeyLevel(s, self.sc_recv_gain[t * MAX_LOOPS + s]),
        }
    }

    fn mix_name(&self, bus: Bus, ctl: Ctl) -> String {
        let Bus::Track(t) = bus else { return "master volume".into() };
        let what = match ctl {
            Ctl::Vol => "volume",
            Ctl::Gain => "gain",
            Ctl::Pan => "pan",
            Ctl::Mute => "mute",
            Ctl::Solo => "solo",
            Ctl::Color => "color",
            Ctl::Keys => "sidechain",
            Ctl::Route => "route",
            Ctl::Notes => "plugin notes",
            Ctl::KeyLevel(s) => return format!("{} sidechain level of {}", self.trk_phrase(t), self.trk_tag(s)),
        };
        format!("{} {what}", self.trk_phrase(t))
    }

    /// The user picks which tracks key ONE effect (0 = the track's own keys).
    pub(super) fn edit_slot_keys(&mut self, t: usize, k: usize, mask: u128) {
        let keys = |app: &Self| app.fx_rows[t].get(k).and_then(chain_row_sc_pick);
        let old = keys(self);
        self.set_slot_sc_src(t, k, mask);
        if let (Some(old), Some(new)) = (old, keys(self)) {
            let label = format!("{} effect {} sidechain", self.trk_phrase(t), k + 1);
            let scope = Scope { place: Place::Slot(Bus::Track(t), k), item: SLOT_KEYS };
            self.hist.record(scope, label, old, new, put_slot_keys);
        }
    }

    /// The one write home for a sidechain key's level (UI copy + engine).
    pub(super) fn set_sc_level(&mut self, t: usize, s: usize, g: f32) {
        self.sc_recv_gain[t * MAX_LOOPS + s] = g;
        self.backend.engine.set_sc_recv_gain(t, s, g);
    }

    /// Mute or unmute at once. A queued `Cmd` would leave the old value
    /// readable right after the click.
    pub(super) fn set_mute(&mut self, t: usize, muted: bool) {
        self.backend.engine.set_track_on(t, !muted);
    }
}

fn put_back(app: &mut App, scope: Scope, v: &Mix) -> Applied {
    let Place::Mixer(Bus::Track(t)) = scope.place else {
        if let Mix::Vol(v) = *v {
            app.set_master_midi(v);
        }
        return Applied::Done;
    };
    match *v {
        Mix::Vol(v) => app.set_trk_vol(t, v),
        Mix::Gain(v) => app.set_trk_gain(t, v),
        Mix::Pan(v) => app.set_trk_pan(t, v),
        Mix::Mute(m) => {
            // Like the button: a running automation take captures the move.
            app.note_auto(t, au::TARGET_TRACK_MUTE, if m { 1.0 } else { 0.0 });
            app.set_mute(t, m);
        }
        Mix::Solo(on) => app.backend.engine.set_track_solo(t, on),
        Mix::Color(c) => app.set_trk_color(t, c),
        Mix::Keys(m) => app.set_sc_send_mask(t, m),
        Mix::Route(m, master) => app.set_track_route(t, m, master),
        Mix::KeyLevel(s, g) => app.set_sc_level(t, s, g),
        Mix::Notes(d) => {
            if !app.backend.engine.set_note_dest(t, d) {
                return Applied::Gone("the plugin notes would loop".into());
            }
        }
    }
    app.levels_dirty = true; // saved once no button is down
    Applied::Done
}

fn put_slot_keys(app: &mut App, scope: Scope, mask: &u128) -> Applied {
    match scope.place {
        Place::Slot(Bus::Track(t), k) if app.fx_rows[t].get(k).is_some() => {
            app.set_slot_sc_src(t, k, *mask);
            Applied::Done
        }
        _ => Applied::Gone("the effect is gone".into()),
    }
}
