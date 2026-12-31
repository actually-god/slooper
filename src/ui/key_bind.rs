//! One keyboard binding: a key plus optional Ctrl/Cmd and Shift. Learning,
//! matching, saving and every label that names a bound key go through here.

use super::{HISTORY_SLOTS, ROLL_EDIT_SLOTS, SAVE_SLOTS};
use crate::midi::MidiAction;
use egui::{Event, Key, Modifiers};

/// Fixed mixer-layout alias. Decode old saved assignments to this key so
/// they can be discarded after slot migration; never learn it as a shortcut.
pub(super) const MIXER_LAYOUT_KEY: Key = Key::F9;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct KeyBind {
    pub(super) key: Key,
    /// Ctrl or Cmd held.
    pub(super) ctrl: bool,
    pub(super) shift: bool,
}

impl KeyBind {
    pub(super) const fn bare(key: Key) -> Self {
        Self { key, ctrl: false, shift: false }
    }

    pub(super) const fn ctrl(key: Key) -> Self {
        Self { key, ctrl: true, shift: false }
    }

    /// The combo of one key press. `None` with Alt held: that press never
    /// matches a binding.
    pub(super) fn from_press(key: Key, m: &Modifiers) -> Option<Self> {
        (!m.alt).then_some(Self { key, ctrl: m.command || m.ctrl, shift: m.shift })
    }

    pub(super) fn unshifted(self) -> Self {
        Self { shift: false, ..self }
    }

    /// Owned by a hardcoded command, so no slot may hold it.
    pub(super) fn reserved(self) -> bool {
        !self.ctrl && self.key == MIXER_LAYOUT_KEY
    }

    /// Types, moves the cursor or edits in a focused text field. Ctrl+K does
    /// too in egui, but the palette has always taken it first.
    pub(super) fn used_by_text_fields(self) -> bool {
        if self.ctrl {
            matches!(
                self.key,
                Key::A | Key::C | Key::X | Key::V | Key::Z | Key::Y | Key::H | Key::U | Key::W
                    | Key::Enter | Key::Home | Key::End
                    | Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown
            )
        } else {
            !(Key::F1..=Key::F35).contains(&self.key)
        }
    }

    /// What the user reads: `J`, `Ctrl+J`, `Ctrl+Shift+J`.
    pub(super) fn label(self) -> String {
        self.prefixed(&key_display(self.key))
    }

    /// What the config file and MCP carry. A bare key is saved exactly as
    /// before combos existed.
    pub(super) fn saved(self) -> String {
        self.prefixed(&format!("{:?}", self.key))
    }

    fn prefixed(self, key: &str) -> String {
        let ctrl = if self.ctrl { "Ctrl+" } else { "" };
        let shift = if self.shift { "Shift+" } else { "" };
        format!("{ctrl}{shift}{key}")
    }

    /// Read a saved name back; modifiers in any order, `Cmd+` = `Ctrl+`.
    pub(super) fn parse(s: &str) -> Option<Self> {
        let (mut rest, mut ctrl, mut shift) = (s, false, false);
        loop {
            if let Some(r) = rest.strip_prefix("Ctrl+").or_else(|| rest.strip_prefix("Cmd+")) {
                (rest, ctrl) = (r, true);
            } else if let Some(r) = rest.strip_prefix("Shift+") {
                (rest, shift) = (r, true);
            } else {
                break;
            }
        }
        let key = Key::ALL.iter().copied().find(|k| bindable(*k) && format!("{k:?}") == rest)?;
        Some(Self { key, ctrl, shift })
    }
}

/// One event as a key press: key, modifiers, auto-repeat.
///
/// egui-winit never sends a key press for Ctrl+C/X/V: it sends a clipboard
/// event instead (also for a keyboard's Copy/Cut/Paste keys, and on Windows
/// for Ctrl+Insert, Shift+Insert and Shift+Delete). Those are read here as
/// Ctrl+C/X/V, so a slot bound to one works like any other. The event carries
/// no modifiers, so `held` (the input's own) tells Ctrl+Shift+C from Ctrl+C.
pub(super) fn press_event(e: &Event, held: Modifiers) -> Option<(Key, Modifiers, bool)> {
    let key = match e {
        Event::Key { key, pressed: true, repeat, modifiers, .. } => return Some((*key, *modifiers, *repeat)),
        Event::Copy => Key::C,
        Event::Cut => Key::X,
        Event::Paste(_) => Key::V,
        _ => return None,
    };
    Some((key, if held.command { held } else { Modifiers::COMMAND }, false))
}

/// The key a menu row names after its label: `  (Ctrl+C)`, or nothing when
/// the action is unbound.
pub(super) fn menu_key(keys: &[Option<KeyBind>], a: MidiAction) -> String {
    keys[MidiAction::idx(a)].map_or_else(String::new, |k| format!("  ({})", k.label()))
}

/// The same after a sentence, such as a hover text: ` (Ctrl+S)`.
pub(super) fn tip_key(keys: &[Option<KeyBind>], a: MidiAction) -> String {
    keys[MidiAction::idx(a)].map_or_else(String::new, |k| format!(" ({})", k.label()))
}

/// A status echo's next step: ` · Ctrl+Z undoes the stroke`, or nothing when
/// the action is unbound.
pub(super) fn echo_key(keys: &[Option<KeyBind>], a: MidiAction, does: &str) -> String {
    keys[MidiAction::idx(a)].map_or_else(String::new, |k| format!(" \u{b7} {} {does}", k.label()))
}

/// The bound key inside a sentence, or `unbound` in its place.
pub(super) fn key_or(keys: &[Option<KeyBind>], a: MidiAction, unbound: &str) -> String {
    keys[MidiAction::idx(a)].map_or_else(|| unbound.to_owned(), KeyBind::label)
}

/// ` · Ctrl+Y or Ctrl+Shift+Z redoes`: the redo row's key, and Shift with the
/// undo key unless that combo runs something else (see `undo_combo`).
pub(super) fn redo_echo(keys: &[Option<KeyBind>]) -> String {
    let shifted = keys[MidiAction::idx(MidiAction::Undo)]
        .filter(|k| !k.shift)
        .map(|k| KeyBind { shift: true, ..k })
        .filter(|k| !keys.contains(&Some(*k)));
    let redo = keys[MidiAction::idx(MidiAction::Redo)];
    let names: Vec<String> = redo.into_iter().chain(shifted).map(KeyBind::label).collect();
    if names.is_empty() { String::new() } else { format!(" \u{b7} {} redoes", names.join(" or ")) }
}

/// The binding a press stands for: Shift is ignored on a plain key unless
/// some slot is bound to exactly that Shift combo.
pub(super) fn effective(keys: &[Option<KeyBind>], press: KeyBind) -> KeyBind {
    if press.shift && !press.ctrl && !keys.contains(&Some(press)) { press.unshifted() } else { press }
}

/// Which of undo, redo, copy, cut and paste a press runs. Shift with the undo
/// key is redo, unless a slot is bound to that.
pub(super) fn edit_action(keys: &[Option<KeyBind>], press: KeyBind) -> Option<MidiAction> {
    // An old table may hold Ctrl+C or Ctrl+S for undo or redo, from when those
    // were fixed to another command: that command still wins.
    let hit = effective(keys, press);
    if let Some(&slot) = ROLL_EDIT_SLOTS.iter().chain(&SAVE_SLOTS).find(|&&s| keys[s] == Some(hit)) {
        return match MidiAction::ALL[slot] {
            a @ (MidiAction::CopyClips | MidiAction::CutClips | MidiAction::PasteClips) => Some(a),
            _ => None,
        };
    }
    let [undo, redo] = HISTORY_SLOTS.map(|s| keys[s]);
    if undo == Some(press) {
        Some(MidiAction::Undo)
    } else if redo == Some(press)
        || (press.shift && undo == Some(press.unshifted()) && !keys.contains(&Some(press)))
    {
        Some(MidiAction::Redo)
    } else {
        None
    }
}

pub(super) fn is_modifier(k: Key) -> bool {
    matches!(
        k,
        Key::ShiftLeft | Key::ShiftRight | Key::ControlLeft | Key::ControlRight
            | Key::AltLeft | Key::AltRight | Key::SuperLeft | Key::SuperRight
    )
}

/// Can a cell learn it? Delete clears a binding, Escape cancels, Backspace
/// always deletes, and egui turns the clipboard keys into clipboard events.
pub(super) fn bindable(k: Key) -> bool {
    !is_modifier(k)
        && !matches!(k, Key::Delete | Key::Backspace | Key::Escape | Key::Copy | Key::Cut | Key::Paste)
}

/// Short display form of a key.
pub(super) fn key_display(k: Key) -> String {
    match k {
        Key::Space => "space".into(),
        Key::Equals => "=".into(),
        Key::Plus => "+".into(),
        Key::Minus => "-".into(),
        other => {
            let name = format!("{other:?}");
            name.strip_prefix("Num").map(str::to_owned).unwrap_or(name)
        }
    }
}
