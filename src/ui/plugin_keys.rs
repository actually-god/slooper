//! v2380 (card t_836a1f21): the undo, redo, copy, cut and paste keys pressed
//! in a plugin's own window do here what they do in the main window.

use super::{key_bind, App, KeyBind, HISTORY_SLOTS, ROLL_EDIT_SLOTS};
use crate::midi::MidiAction;
use crate::vstedit::edit_keys::{self, Combo, Table};

impl App {
    /// Tell the plugin windows which keys are slooper's, and run those pressed
    /// there since the last frame.
    pub(super) fn plugin_window_keys(&mut self) {
        edit_keys::publish(self.plugin_key_table());
        while let Some(a) = edit_keys::next() {
            // A text field here does not count: the user is not typing in it.
            if self.keys_claimed() {
                continue;
            }
            match a {
                MidiAction::Undo | MidiAction::Redo => self.history_step(a == MidiAction::Redo),
                _ if self.piano_roll.as_ref().is_some_and(|r| r.focused) => {
                    if let Some(mut roll) = self.piano_roll.take() {
                        self.roll_clipboard_key(a, &mut roll);
                        self.piano_roll = Some(roll);
                    }
                }
                _ => self.clipboard_key(a, None),
            }
        }
    }

    pub(super) fn plugin_key_table(&self) -> Table {
        let mut table = [None; 10];
        let [copy, cut, paste, ..] = ROLL_EDIT_SLOTS;
        let keys = self.bound_keys();
        let actions = HISTORY_SLOTS.into_iter().chain([copy, cut, paste]);
        for (slots, index) in table.chunks_mut(2).zip(actions) {
            let Some(bind) = self.short_keys[index] else { continue };
            for (slot, press) in slots.iter_mut().zip([bind, KeyBind { shift: true, ..bind }]) {
                let KeyBind { key, ctrl, shift } = press;
                *slot = key_bind::edit_action(&keys, press).map(|a| (Combo { key, ctrl, shift }, a));
            }
        }
        table
    }
}
