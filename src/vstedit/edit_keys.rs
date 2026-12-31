//! v2380 (card t_836a1f21): undo, redo, copy, cut and paste pressed inside a
//! plugin's own window belong to slooper; every other key is the plugin's.
//!
//! The UI publishes which combos those are. The editor hosts take exactly
//! these from the plugin (`x11_keys.rs`, `win32_keys.rs`) and send the action
//! back. OS-neutral: the hosts supply the key events.

use crate::midi::MidiAction;
use egui::Key;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Give the plugin a chance to report a knob released just before the key:
/// it reads the mouse on its own connection, and a CLAP report can wait for
/// the next audio block. A known unfinished gesture waits longer.
const CATCH_UP: Duration = Duration::from_millis(50);

/// One key press, named as egui names it in the main window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Combo {
    pub(crate) key: Key,
    pub(crate) ctrl: bool,
    pub(crate) shift: bool,
}

impl Combo {
    /// The combo a press counts as. The main window gets a keyboard's Copy,
    /// Cut and Paste keys as Ctrl+C/X/V, and on Windows Ctrl+Insert,
    /// Shift+Delete and Shift+Insert as well (egui-winit).
    pub(super) fn of_press(key: Key, ctrl: bool, shift: bool) -> Self {
        let win = cfg!(windows);
        let clip = match key {
            Key::Cut => Some(Key::X),
            Key::Delete if win && shift => Some(Key::X),
            Key::Copy => Some(Key::C),
            Key::Insert if win && ctrl => Some(Key::C),
            Key::Paste => Some(Key::V),
            Key::Insert if win && shift => Some(Key::V),
            _ => None,
        };
        match clip {
            Some(key) => Self { key, ctrl: true, shift: ctrl && shift },
            None => Self { key, ctrl, shift },
        }
    }
}

/// Five actions, each with and without Shift.
pub(crate) type Table = [Option<(Combo, MidiAction)>; 10];

static TABLE: Mutex<Table> = Mutex::new([None; 10]);
/// Counts changes of [`TABLE`]; 0 = nothing published yet.
static GENERATION: AtomicU64 = AtomicU64::new(0);
static PRESSED: Mutex<VecDeque<MidiAction>> = Mutex::new(VecDeque::new());

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The combos to take from plugin windows. Called every frame.
pub(crate) fn publish(table: Table) {
    let mut now = lock(&TABLE);
    if *now != table {
        *now = table;
        GENERATION.fetch_add(1, Ordering::Release);
    }
}

#[cfg(unix)]
pub(super) fn generation() -> u64 {
    GENERATION.load(Ordering::Acquire)
}

/// What `press` runs, or `None` when it is the plugin's.
pub(super) fn action_for(press: Combo) -> Option<MidiAction> {
    lock(&TABLE).iter().flatten().find(|(c, _)| *c == press).map(|(_, a)| *a)
}

struct Waiting {
    window: u64,
    at: Instant,
    action: MidiAction,
}

thread_local! {
    static WAITING: RefCell<Vec<Waiting>> = const { RefCell::new(Vec::new()) };
}

/// `action`'s key went down in editor `window`. A held key repeats undo and
/// redo only, as in the main window. Runs on that editor's pump thread.
pub(super) fn pressed(window: u64, action: MidiAction, repeat: bool) {
    if repeat && !matches!(action, MidiAction::Undo | MidiAction::Redo) {
        return;
    }
    WAITING.with_borrow_mut(|w| w.push(Waiting { window, at: Instant::now(), action }));
}

/// Send the UI the actions pressed in `window`, oldest first. `unfiled(age)`:
/// an edit made before the key was pressed is still on its way to the undo
/// history, so the key has to wait for it.
pub(super) fn deliver(window: u64, unfiled: impl Fn(Duration) -> bool) {
    WAITING.with_borrow_mut(|w| {
        while let Some(i) = w.iter().position(|p| p.window == window) {
            let age = w[i].at.elapsed();
            if age < CATCH_UP || unfiled(age) {
                return;
            }
            lock(&PRESSED).push_back(w.remove(i).action);
            crate::wake::ping();
        }
    });
}

/// The editor is gone, and with it the keys it had not sent.
pub(super) fn forget(window: u64) {
    // `Err`: an editor closed by its thread's exit.
    let _ = WAITING.try_with(|w| w.borrow_mut().retain(|p| p.window != window));
}

/// The next action pressed in a plugin window.
pub(crate) fn next() -> Option<MidiAction> {
    lock(&PRESSED).pop_front()
}

/// The key at a position of the US keyboard, by its PC scan code. The main
/// window falls back to it when the layout gives the key no Latin letter.
pub(super) fn physical(scan: u32) -> Option<Key> {
    const ROWS: [(u32, &str); 4] =
        [(2, "1234567890-="), (16, "QWERTYUIOP[]"), (30, "ASDFGHJKL;'`"), (43, "\\ZXCVBNM,./")];
    ROWS.iter().find_map(|(first, keys)| {
        let i = scan.checked_sub(*first)? as usize;
        Key::from_name(keys.get(i..=i)?)
    })
}

#[cfg(test)]
pub(crate) fn press_for_test(action: MidiAction) {
    lock(&PRESSED).push_back(action);
}

#[cfg(test)]
#[path = "edit_keys_tests.rs"]
mod tests;
