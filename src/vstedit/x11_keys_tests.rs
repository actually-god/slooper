// v2380 (card t_836a1f21): real key events into a real X server. A second
// connection plays the plugin: its child window inside our container selects
// the keyboard and has the focus, which is where the keys used to vanish.
// Each test starts its own Xvfb, so it needs no desktop and disturbs none.

use super::super::{
    drain_events, root_window, XCloseDisplay, XCreateSimpleWindow, XMapWindow, XNextEvent, XOpenDisplay, XPending,
    XSelectInput, XSync, FOCUS_CHANGE_MASK, KEY_PRESS_MASK, KEY_RELEASE_MASK, STRUCTURE_NOTIFY_MASK,
};
use super::*;
use crate::midi::MidiAction as A;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};

#[link(name = "X11")]
extern "C" {
    fn XSetInputFocus(d: *mut Display, w: XWindow, revert_to: c_int, time: c_ulong) -> c_int;
    fn XKeysymToKeycode(d: *mut Display, sym: c_ulong) -> u8;
    fn XGrabKeyboard(
        d: *mut Display,
        w: XWindow,
        owner_events: c_int,
        pointer_mode: c_int,
        keyboard_mode: c_int,
        time: c_ulong,
    ) -> c_int;
}

struct Rig {
    server: Child,
    name: String,
    host: *mut Display,
    plugin: *mut Display,
    container: XWindow,
    child: XWindow,
    keys: KeyGrab,
    xtst: libloading::Library,
}

const CTRL: c_ulong = 0xffe3;
const SHIFT_L: c_ulong = 0xffe1;
const ALT: c_ulong = 0xffe9;

impl Rig {
    fn new() -> Option<Self> {
        let Ok(xtst) = (unsafe { libloading::Library::new("libXtst.so.6") }) else {
            eprintln!("skip: no libXtst");
            return None;
        };
        let server = Command::new("Xvfb")
            .args(["-displayfd", "1", "-screen", "0", "640x480x24", "-nolisten", "tcp"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        let Ok(mut server) = server else {
            eprintln!("skip: no Xvfb");
            return None;
        };
        let mut number = String::new();
        BufReader::new(server.stdout.take().unwrap()).read_line(&mut number).unwrap();
        let name = format!(":{}", number.trim());
        super::super::install_x_error_handler();
        unsafe {
            let c = std::ffi::CString::new(name.as_str()).unwrap();
            let (host, plugin) = (XOpenDisplay(c.as_ptr()), XOpenDisplay(c.as_ptr()));
            assert!(!host.is_null() && !plugin.is_null(), "Xvfb {name}");
            let container = XCreateSimpleWindow(host, root_window(host), 0, 0, 300, 200, 0, 0, 0);
            // As `decorate` does.
            XSelectInput(
                host,
                container,
                STRUCTURE_NOTIFY_MASK | KEY_PRESS_MASK | KEY_RELEASE_MASK | FOCUS_CHANGE_MASK,
            );
            XMapWindow(host, container);
            XSync(host, 0);
            let child = XCreateSimpleWindow(plugin, container, 0, 0, 300, 200, 0, 0, 0);
            XSelectInput(plugin, child, KEY_PRESS_MASK | KEY_RELEASE_MASK | FOCUS_CHANGE_MASK);
            XMapWindow(plugin, child);
            XSync(plugin, 0);
            let mut rig = Self { server, name, host, plugin, container, child, keys: KeyGrab::new(), xtst };
            rig.focus(child);
            while edit_keys::next().is_some() {}
            Some(rig)
        }
    }

    fn focus(&mut self, w: XWindow) {
        unsafe {
            XSetInputFocus(self.plugin, w, 1, 0);
            XSync(self.plugin, 0);
        }
        self.pump();
        self.plugin_events();
    }

    fn pump(&mut self) {
        unsafe {
            XSync(self.host, 0);
            let mut size = None;
            assert!(!drain_events(self.host, self.container, 1, 1, &mut size, &mut self.keys));
            self.keys.tick(self.host, self.container);
            XSync(self.host, 0);
        }
    }

    fn key(&self, sym: c_ulong, down: bool) {
        unsafe {
            let fake: libloading::Symbol<unsafe extern "C" fn(*mut Display, c_uint, c_int, c_ulong) -> c_int> =
                self.xtst.get(b"XTestFakeKeyEvent\0").unwrap();
            let kc = XKeysymToKeycode(self.plugin, sym);
            assert_ne!(kc, 0, "no key for {sym:#x}");
            fake(self.plugin, kc as c_uint, down as c_int, 0);
            XSync(self.plugin, 0);
        }
    }

    /// What the plugin's window got since the last look: `(type, sent by a
    /// program, words)`.
    fn plugin_events(&mut self) -> Vec<(u32, bool, [u64; 24])> {
        let mut got = Vec::new();
        unsafe {
            XSync(self.plugin, 0);
            while XPending(self.plugin) > 0 {
                let mut ev = [0u64; 24];
                XNextEvent(self.plugin, &mut ev);
                if ev[4] == self.child {
                    got.push((ev[0] as u32, ev[2] as u32 != 0, ev));
                }
            }
        }
        got
    }

    /// Key presses the plugin got since the last look.
    fn typed(&mut self) -> Vec<c_ulong> {
        let events = self.plugin_events();
        let sym = |ev: &[u64; 24]| unsafe { XkbKeycodeToKeysym(self.plugin, (ev[10] >> 32) as u8, 0, 0) };
        events.iter().filter(|e| e.0 == 2).map(|e| sym(&e.2)).collect()
    }

    /// Press `mods` + `sym` and let go: what slooper got, and which of the
    /// keys except the modifiers reached the plugin.
    fn tap(&mut self, mods: &[c_ulong], sym: c_ulong) -> (Vec<A>, Vec<c_ulong>) {
        self.typed();
        for m in mods {
            self.key(*m, true);
        }
        self.key(sym, true);
        self.pump();
        self.key(sym, false);
        for m in mods {
            self.key(*m, false);
        }
        self.pump();
        let keys = self.typed().into_iter().filter(|k| !mods.contains(k)).collect();
        (self.got(), keys)
    }

    fn got(&self) -> Vec<A> {
        std::thread::sleep(Duration::from_millis(55));
        edit_keys::deliver(self.container, |_| false);
        std::iter::from_fn(edit_keys::next).collect()
    }

    fn layout(&mut self, args: &[&str]) {
        let st = Command::new("setxkbmap").args(["-display", &self.name]).args(args).status().expect("setxkbmap");
        assert!(st.success(), "setxkbmap {args:?}");
        std::thread::sleep(Duration::from_millis(100));
        self.pump();
        // The plugin's own connection.
        unsafe {
            while XPending(self.plugin) > 0 {
                let mut ev = [0u64; 24];
                XNextEvent(self.plugin, &mut ev);
                XRefreshKeyboardMapping(&mut ev);
            }
        }
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        unsafe {
            XCloseDisplay(self.plugin);
            XCloseDisplay(self.host);
        }
        let _ = self.server.kill();
        let _ = self.server.wait();
        edit_keys::publish([None; 10]);
    }
}

fn publish(keys: &[(Key, bool, bool, A)]) {
    let mut table = [None; 10];
    for (slot, &(key, ctrl, shift, a)) in table.iter_mut().zip(keys) {
        *slot = Some((Combo { key, ctrl, shift }, a));
    }
    edit_keys::publish(table);
}

const DEFAULTS: [(Key, bool, bool, A); 6] = [
    (Key::Z, true, false, A::Undo),
    (Key::Z, true, true, A::Redo),
    (Key::Y, true, false, A::Redo),
    (Key::C, true, false, A::CopyClips),
    (Key::X, true, false, A::CutClips),
    (Key::V, true, false, A::PasteClips),
];

fn sym(c: char) -> c_ulong {
    c as c_ulong
}

#[test]
fn v2380_x11_edit_keys_leave_a_focused_plugin_child() {
    let Some(mut r) = Rig::new() else { return };
    // Control: without the grab the child keeps the key (the defect).
    edit_keys::publish([None; 10]);
    r.pump();
    assert_eq!(r.tap(&[CTRL], sym('z')), (vec![], vec![sym('z')]));

    publish(&DEFAULTS);
    r.pump();
    for (mods, c, a) in [
        (&[CTRL][..], 'z', A::Undo),
        (&[CTRL, SHIFT_L], 'z', A::Redo),
        (&[CTRL], 'y', A::Redo),
        (&[CTRL], 'c', A::CopyClips),
        (&[CTRL], 'x', A::CutClips),
        (&[CTRL], 'v', A::PasteClips),
    ] {
        assert_eq!(r.tap(mods, sym(c)), (vec![a], vec![]), "{c} {mods:x?}");
    }
    // Everything else is the plugin's, also right after one of ours.
    for (mods, c) in [
        (&[][..], 'z'), (&[], 'c'), (&[SHIFT_L], 'z'), (&[CTRL], 'a'), (&[CTRL], 's'), (&[CTRL, SHIFT_L], 'c'),
        (&[CTRL, ALT], 'z'), (&[ALT], 'z'), (&[], ' '), (&[], '5'),
    ] {
        assert_eq!(r.tap(mods, sym(c)), (vec![], vec![sym(c)]), "{c} {mods:x?}");
    }
}

/// The plugin must not be left with Ctrl held down, or be told by us that it
/// lost the keyboard.
#[test]
fn v2380_x11_the_plugin_gets_the_keyboard_back() {
    let Some(mut r) = Rig::new() else { return };
    publish(&DEFAULTS);
    r.pump();
    r.plugin_events();
    r.key(CTRL, true);
    r.key(sym('z'), true);
    r.pump();
    r.key(sym('z'), false);
    r.key(CTRL, false);
    r.pump();
    let ctrl_up = r.plugin_events();
    let keysym = |ev: &[u64; 24]| unsafe { XkbKeycodeToKeysym(r.plugin, (ev[10] >> 32) as u8, 0, 0) };
    assert!(ctrl_up.iter().any(|(t, _, ev)| *t == 3 && keysym(ev) == CTRL), "Ctrl's release");
    assert!(!ctrl_up.iter().any(|(t, sent, _)| matches!(t, 9 | 10) && *sent), "no focus event of ours");
}

#[test]
fn v2380_x11_edit_keys_work_with_the_container_focused() {
    let Some(mut r) = Rig::new() else { return };
    publish(&DEFAULTS);
    let container = r.container;
    r.focus(container);
    assert_eq!(r.tap(&[CTRL], sym('z')), (vec![A::Undo], vec![]));
    // The relay to the plugin's window goes on for the others.
    assert_eq!(r.tap(&[CTRL], sym('a')), (vec![], vec![sym('a')]));
    // Outside the plugin's window nothing is taken.
    let root = unsafe { root_window(r.host) };
    r.focus(root);
    assert_eq!(r.tap(&[CTRL], sym('z')), (vec![], vec![]));
}

/// The keys slooper cannot have, and that it has them again afterwards.
#[test]
fn v2380_x11_keys_out_of_reach() {
    let Some(mut r) = Rig::new() else { return };
    publish(&DEFAULTS);
    r.pump();
    let (z, undo) = (sym('z'), (vec![A::Undo], vec![]));
    unsafe {
        // The plugin's own key grab inside our window: ours comes first.
        let kc = XKeysymToKeycode(r.plugin, z) as c_int;
        XGrabKey(r.plugin, kc, CONTROL, r.child, 0, GRAB_ASYNC, GRAB_ASYNC);
        assert_eq!(r.tap(&[CTRL], z), undo, "a passive grab of the plugin's");
        XUngrabKey(r.plugin, kc, CONTROL, r.child);
        // The plugin holds the whole keyboard, as an open menu may.
        assert_eq!(XGrabKeyboard(r.plugin, r.child, 0, GRAB_ASYNC, GRAB_ASYNC, 0), 0);
        assert_eq!(r.tap(&[CTRL], z), (vec![], vec![z]), "the keyboard is grabbed");
        XUngrabKeyboard(r.plugin, 0);
        assert_eq!(r.tap(&[CTRL], z), undo);
        // A desktop shortcut on the same combo.
        let root = root_window(r.plugin);
        XGrabKey(r.plugin, kc, CONTROL, root, 0, GRAB_ASYNC, GRAB_ASYNC);
        assert_eq!(r.tap(&[CTRL], z), (vec![], vec![]), "the desktop has it");
        XUngrabKey(r.plugin, kc, CONTROL, root);
        assert_eq!(r.tap(&[CTRL], z), undo);
        // A window of the plugin's outside ours, such as a file dialog.
        let dialog = XCreateSimpleWindow(r.plugin, root, 320, 0, 100, 100, 0, 0, 0);
        XMapWindow(r.plugin, dialog);
        r.focus(dialog);
        assert_eq!(r.tap(&[CTRL], z), (vec![], vec![]), "another window has the keyboard");
        let child = r.child;
        r.focus(child);
        assert_eq!(r.tap(&[CTRL], z), undo);
    }
}

#[test]
fn v2380_x11_locks_do_not_hide_the_edit_keys() {
    let Some(mut r) = Rig::new() else { return };
    publish(&DEFAULTS);
    r.pump();
    for lock in [0xff7f, 0xffe5] {
        r.tap(&[], lock);
        assert_eq!(r.tap(&[CTRL], sym('z')), (vec![A::Undo], vec![]), "after {lock:#x}");
        assert_eq!(r.tap(&[CTRL, SHIFT_L], sym('z')), (vec![A::Redo], vec![]), "after {lock:#x}");
    }
}

#[test]
fn v2380_x11_edit_keys_follow_a_rebinding() {
    let Some(mut r) = Rig::new() else { return };
    publish(&DEFAULTS);
    r.pump();
    publish(&[(Key::F5, false, false, A::Undo), (Key::J, true, false, A::CopyClips), (Key::Plus, false, true, A::Redo)]);
    r.pump();
    assert_eq!(r.tap(&[CTRL], sym('z')), (vec![], vec![sym('z')]), "the old key is the plugin's again");
    assert_eq!(r.tap(&[], 0xffc2), (vec![A::Undo], vec![]), "F5");
    assert_eq!(r.tap(&[CTRL], sym('j')), (vec![A::CopyClips], vec![]));
    assert_eq!(r.tap(&[SHIFT_L], sym('=')), (vec![A::Redo], vec![]), "Shift+= types a plus");
}

#[test]
fn v2380_x11_a_held_key_repeats_undo_only() {
    let Some(mut r) = Rig::new() else { return };
    publish(&DEFAULTS);
    r.pump();
    for (c, a, many) in [('z', A::Undo, true), ('v', A::PasteClips, false)] {
        r.key(CTRL, true);
        r.key(sym(c), true);
        // The server repeats a held key.
        let until = Instant::now() + Duration::from_millis(1200);
        while Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
            r.pump();
        }
        r.key(sym(c), false);
        r.key(CTRL, false);
        r.pump();
        let got = r.got();
        assert!(got.iter().all(|g| *g == a), "{got:?}");
        assert_eq!(got.len() > 1, many, "{c}: {}", got.len());
        // Let go and pressed again, it is a new press.
        assert_eq!(r.tap(&[CTRL], sym(c)).0, [a]);
    }
}

#[test]
fn v2380_x11_edit_keys_follow_the_keyboard_layout() {
    let Some(mut r) = Rig::new() else { return };
    if Command::new("setxkbmap").arg("-version").stdout(Stdio::null()).status().is_err() {
        eprintln!("skip: no setxkbmap");
        return;
    }
    publish(&DEFAULTS);
    r.pump();
    // German: Z and Y trade places. XKeysymToKeycode finds the key by letter.
    r.layout(&["de"]);
    assert_eq!(r.tap(&[CTRL], sym('z')), (vec![A::Undo], vec![]));
    assert_eq!(r.tap(&[CTRL], sym('y')), (vec![A::Redo], vec![]));
    // Russian has no Latin letters: the key where Z is on a US keyboard.
    r.layout(&["ru"]);
    assert_eq!(r.tap(&[CTRL], 0x6d1), (vec![A::Undo], vec![]), "Cyrillic ya");
    assert_eq!(r.tap(&[CTRL], 0x6c6), (vec![], vec![0x6c6]), "Cyrillic ef is A");
}
