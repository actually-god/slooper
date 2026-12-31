//! v2380: take slooper's edit keys from a plugin window (X11).
//!
//! The window that has the keyboard is usually the plugin's own child, so our
//! container never sees its keys. A passive key grab on the container does:
//! the server hands us the press whenever the container or anything inside it
//! has the keyboard. Only the published combos are grabbed. The keyboard goes
//! back to the plugin as soon as the press is read.

use std::ffi::{c_char, c_int, c_uint, c_ulong};
use std::time::{Duration, Instant};

use super::{Display, XFlush, XWindow};
use crate::vstedit::edit_keys::{self, Combo};
use egui::Key;

/// How often to look for a switched keyboard layout.
const LAYOUT_BEAT: Duration = Duration::from_millis(500);

/// X.h MappingNotify: the server changed the keyboard map.
pub(super) const MAPPING_NOTIFY: c_int = 34;

// X.h modifier bits, `AnyKey`, `AnyModifier`, `GrabModeAsync`.
const SHIFT: c_uint = 1;
const LOCK: c_uint = 1 << 1;
const CONTROL: c_uint = 1 << 2;
/// Num Lock, on every XKB keymap.
const MOD2: c_uint = 1 << 4;
/// Alt, the logo key, AltGr: never part of an edit key.
const OTHER_MODS: c_uint = 1 << 3 | 1 << 5 | 1 << 6 | 1 << 7;
const ANY_KEY: c_int = 0;
const ANY_MODIFIER: c_uint = 1 << 15;
const GRAB_ASYNC: c_int = 1;
/// XKB.h `XkbUseCoreKbd`.
const CORE_KBD: c_uint = 0x100;

/// XKBstr.h `XkbStateRec` (18 bytes); only the effective group is read.
#[repr(C, align(8))]
struct XkbState {
    group: u8,
    rest: [u8; 23],
}

#[link(name = "X11")]
extern "C" {
    fn XGrabKey(
        d: *mut Display,
        keycode: c_int,
        modifiers: c_uint,
        w: XWindow,
        owner_events: c_int,
        pointer_mode: c_int,
        keyboard_mode: c_int,
    ) -> c_int;
    fn XUngrabKey(d: *mut Display, keycode: c_int, modifiers: c_uint, w: XWindow) -> c_int;
    fn XUngrabKeyboard(d: *mut Display, time: c_ulong) -> c_int;
    fn XQueryKeymap(d: *mut Display, keys: *mut [c_char; 32]) -> c_int;
    fn XDisplayKeycodes(d: *mut Display, min: *mut c_int, max: *mut c_int) -> c_int;
    fn XRefreshKeyboardMapping(ev: *mut [u64; 24]) -> c_int;
    fn XkbGetState(d: *mut Display, device: c_uint, state: *mut XkbState) -> c_int;
    fn XkbKeycodeToKeysym(d: *mut Display, kc: u8, group: c_int, level: c_int) -> c_ulong;
}

/// Per-editor state; lives next to the editor's X connection.
///
/// SAFETY of its methods: `d` is the live connection owned by the calling
/// pump thread.
pub(super) struct KeyGrab {
    /// The published table these grabs were made from.
    generation: u64,
    group: c_int,
    looked_at: Option<Instant>,
    /// The key we took, until it is up: another press of it is a repeat.
    held: Option<u8>,
}

impl KeyGrab {
    pub(super) fn new() -> Self {
        Self { generation: 0, group: 0, looked_at: None, held: None }
    }

    /// One pump step of a live editor: keep the grabs up to date with the
    /// user's bindings and the keyboard layout.
    pub(super) unsafe fn tick(&mut self, d: *mut Display, win: XWindow) {
        if let Some(kc) = self.held {
            let mut down = [0 as c_char; 32];
            XQueryKeymap(d, &mut down);
            if down[kc as usize / 8] as u8 & (1 << (kc % 8)) == 0 {
                self.held = None;
            }
        }
        let now = Instant::now();
        let mut stale = self.generation != edit_keys::generation();
        if stale || self.looked_at.is_none_or(|t| now.duration_since(t) >= LAYOUT_BEAT) {
            self.looked_at = Some(now);
            let mut state = XkbState { group: 0, rest: [0; 23] };
            if XkbGetState(d, CORE_KBD, &mut state) == 0 && state.group as c_int != self.group {
                self.group = state.group as c_int;
                stale = true;
            }
        }
        if stale {
            self.generation = edit_keys::generation();
            self.grab(d, win);
        }
    }

    unsafe fn grab(&self, d: *mut Display, win: XWindow) {
        XUngrabKey(d, ANY_KEY, ANY_MODIFIER, win);
        let (mut min, mut max) = (8, 255);
        XDisplayKeycodes(d, &mut min, &mut max);
        for kc in min..=max {
            for mods in [0, SHIFT, CONTROL, CONTROL | SHIFT] {
                for num in [0, MOD2] {
                    if combo(d, kc as u8, self.group, mods | num).and_then(edit_keys::action_for).is_some() {
                        for caps in [0, LOCK] {
                            XGrabKey(d, kc, mods | num | caps, win, 0, GRAB_ASYNC, GRAB_ASYNC);
                        }
                    }
                }
            }
        }
        XFlush(d);
    }

    /// Another keymap was loaded (`MappingNotify`).
    pub(super) unsafe fn keymap_changed(&mut self, ev: &mut [u64; 24]) {
        XRefreshKeyboardMapping(ev);
        self.generation = u64::MAX;
    }

    /// A KeyPress of the container: `true` = it was one of slooper's.
    pub(super) unsafe fn take(&mut self, d: *mut Display, win: XWindow, ev: &[u64; 24]) -> bool {
        // XKeyEvent: send_event@16, time@56, state@80, keycode@84. A sent
        // event is not the keyboard.
        if ev[2] as u32 != 0 {
            return false;
        }
        let (state, kc) = (ev[10] as u32, (ev[10] >> 32) as u8);
        let group = (state >> 13 & 3) as c_int;
        let Some(action) = combo(d, kc, group, state).and_then(edit_keys::action_for) else {
            return false;
        };
        XUngrabKeyboard(d, ev[7]);
        XFlush(d);
        let repeat = self.held.replace(kc) == Some(kc);
        edit_keys::pressed(win, action, repeat);
        true
    }
}

/// What the main window would call this press.
unsafe fn combo(d: *mut Display, kc: u8, group: c_int, mods: c_uint) -> Option<Combo> {
    if mods & OTHER_MODS != 0 {
        return None;
    }
    let (ctrl, shift) = (mods & CONTROL != 0, mods & SHIFT != 0);
    // A key the second layout does not list (Enter, F5) is as in the first.
    let sym = |level| match XkbKeycodeToKeysym(d, kc, group, level) {
        0 => XkbKeycodeToKeysym(d, kc, 0, level),
        s => s,
    };
    // On the keypad Num Lock picks the digit and Shift undoes that.
    let keypad = (0xff80..=0xffbd).contains(&sym(1));
    let level = shift ^ (keypad && mods & MOD2 != 0);
    let s = match sym(level as c_int) {
        0 => sym(0),
        s => s,
    };
    // X keycodes are the PC scan codes plus 8.
    let key = key_of(s).or_else(|| edit_keys::physical((kc as u32).checked_sub(8)?))?;
    Some(Combo::of_press(key, ctrl, shift))
}

/// keysymdef.h to egui, for the keys a shortcut can have.
fn key_of(sym: c_ulong) -> Option<Key> {
    Some(match sym {
        0x20..=0x7e => return Key::from_name((sym as u8 as char).encode_utf8(&mut [0; 4])),
        0xff09 | 0xfe20 => Key::Tab,
        0xff0d | 0xff8d => Key::Enter,
        0xff50 | 0xff95 => Key::Home,
        0xff51 | 0xff96 => Key::ArrowLeft,
        0xff52 | 0xff97 => Key::ArrowUp,
        0xff53 | 0xff98 => Key::ArrowRight,
        0xff54 | 0xff99 => Key::ArrowDown,
        0xff55 | 0xff9a => Key::PageUp,
        0xff56 | 0xff9b => Key::PageDown,
        0xff57 | 0xff9c => Key::End,
        0xff63 | 0xff9e => Key::Insert,
        0xffff | 0xff9f => Key::Delete,
        // Keypad signs and digits are their ASCII code plus 0xff80.
        0xffab..=0xffb9 => return key_of(sym - 0xff80),
        0xffbe..=0xffe0 => return Key::from_name(&format!("F{}", sym - 0xffbd)),
        0x1008_ff57 => Key::Copy,
        0x1008_ff58 => Key::Cut,
        0x1008_ff6d => Key::Paste,
        _ => return None,
    })
}

#[cfg(test)]
#[path = "x11_keys_tests.rs"]
mod tests;
