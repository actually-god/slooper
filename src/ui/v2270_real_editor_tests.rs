// v2270 (card t_557e2632): turn a knob in the window of real plugins, then
// Ctrl+Z and redo. It moves the mouse, so it only runs on a display that is
// named for it:
//
//   Xvfb :97 -screen 0 1600x1200x24 &
//   DISPLAY=:97 SLOOPER_TEST_MOUSE=:97 cargo test --lib v2270_hosted_real_ -- --ignored --nocapture
//
// The v2380_ tests press the keys with the plugin's window focused instead of
// slooper's. SLOOPER_TEST_PLUGIN=<path> tries another plugin of the same format.
// SLOOPER_TEST_SHOTS=<dir> also saves the window before, after, undone, redone.

use super::tests::{frame_keys, real_home, v377_combo, v377_rig};
use super::*;
use crate::vsthost::VstKind;
use std::ffi::{c_int, c_uint, c_ulong, c_void};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// A mouse and keyboard on a connection of their own (XTEST).
pub(super) struct Hand {
    d: *mut c_void,
    x11: libloading::Library,
    tst: libloading::Library,
}

impl Hand {
    pub(super) fn new() -> Self {
        unsafe {
            let x11 = libloading::Library::new("libX11.so.6").unwrap();
            let tst = libloading::Library::new("libXtst.so.6").unwrap();
            let open: libloading::Symbol<unsafe extern "C" fn(*const i8) -> *mut c_void> = x11.get(b"XOpenDisplay\0").unwrap();
            let d = open(std::ptr::null());
            assert!(!d.is_null(), "display");
            Self { d, x11, tst }
        }
    }

    fn flush(&self) {
        unsafe {
            let f: libloading::Symbol<unsafe extern "C" fn(*mut c_void) -> c_int> = self.x11.get(b"XFlush\0").unwrap();
            f(self.d);
        }
    }

    pub(super) fn to(&self, x: i32, y: i32) {
        unsafe {
            let f: libloading::Symbol<unsafe extern "C" fn(*mut c_void, c_int, c_int, c_int, c_ulong) -> c_int> =
                self.tst.get(b"XTestFakeMotionEvent\0").unwrap();
            f(self.d, -1, x, y, 0);
        }
        self.flush();
    }

    pub(super) fn button(&self, down: bool) {
        unsafe {
            let f: libloading::Symbol<unsafe extern "C" fn(*mut c_void, c_uint, c_int, c_ulong) -> c_int> =
                self.tst.get(b"XTestFakeButtonEvent\0").unwrap();
            f(self.d, 1, down as c_int, 0);
        }
        self.flush();
    }

    /// What a window manager does when the user clicks a window.
    fn focus(&self, xid: u64) {
        unsafe {
            let f: libloading::Symbol<unsafe extern "C" fn(*mut c_void, c_ulong, c_int, c_ulong) -> c_int> =
                self.x11.get(b"XSetInputFocus\0").unwrap();
            f(self.d, xid, 1, 0);
        }
        self.flush();
    }

    /// Ctrl(+Shift)+`letter`, typed into whatever has the keyboard.
    fn combo(&self, letter: char, shift: bool) {
        unsafe {
            let code: libloading::Symbol<unsafe extern "C" fn(*mut c_void, c_ulong) -> u8> =
                self.x11.get(b"XKeysymToKeycode\0").unwrap();
            let f: libloading::Symbol<unsafe extern "C" fn(*mut c_void, c_uint, c_int, c_ulong) -> c_int> =
                self.tst.get(b"XTestFakeKeyEvent\0").unwrap();
            let key = |sym: u64, down: bool| f(self.d, code(self.d, sym) as c_uint, down as c_int, 0);
            const CTRL: u64 = 0xffe3;
            const SHIFT: u64 = 0xffe1;
            key(CTRL, true);
            if shift {
                key(SHIFT, true);
            }
            key(letter as u64, true);
            key(letter as u64, false);
            if shift {
                key(SHIFT, false);
            }
            key(CTRL, false);
        }
        self.flush();
    }
}

fn shot(plugin: &str, when: &str) {
    if let Ok(dir) = std::env::var("SLOOPER_TEST_SHOTS") {
        let out = format!("{dir}/{plugin}-{when}.png");
        let _ = std::process::Command::new("import").args(["-window", "root", &out]).status();
    }
}

/// Frames, with the CLAP pump this thread owns in tests.
pub(super) fn idle(app: &mut App, ctx: &egui::Context, ms: u64) {
    for _ in 0..ms.div_ceil(10) {
        crate::vstedit::pump_clap_editors();
        frame_keys(app, ctx, vec![]);
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Is this display ours to move the mouse on?
pub(super) fn mouse_display(tag: &str) -> bool {
    let display = std::env::var("DISPLAY").unwrap_or_default();
    let ours = !display.is_empty() && std::env::var("SLOOPER_TEST_MOUSE").ok() == Some(display);
    if !ours {
        eprintln!("skip {tag}: SLOOPER_TEST_MOUSE does not name this display");
    }
    ours
}

fn turn_undo_redo(tag: &str, file: &str, kind: VstKind, in_plugin: bool) {
    if !mouse_display(tag) {
        return;
    }
    let path = std::env::var("SLOOPER_TEST_PLUGIN").unwrap_or_else(|_| format!("{}/{file}", real_home()));
    if !std::path::Path::new(&path).exists() {
        eprintln!("skip {tag}: {path} is not installed");
        return;
    }
    let (mut app, ctx, _) = v377_rig(tag);
    app.show_rack = false;
    let entry = crate::vsthost::open(std::path::Path::new(&path), kind, 48_000, None).expect("opens").entry;
    app.fx_rows[0].push(ChainRow::Vst {
        bypass: false,
        sc_srcs: 0,
        path: path.clone(),
        kind,
        plugin_id: None,
        name: entry.name().to_string(),
        params: entry.params().values(),
        entry: Some(entry.clone()),
        state: None,
        open_rx: None,
        program: None,
    });
    // The audio thread.
    let stop = Arc::new(AtomicBool::new(false));
    let audio = std::thread::spawn({
        let (entry, stop) = (entry.clone(), stop.clone());
        move || {
            let mut out = [0.0f32; 512];
            while !stop.load(Ordering::Relaxed) {
                entry.process(&[0.0; 512], &mut out);
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    });
    app.open_plugin_gui_now(GuiTarget::Chain(0, 0), &entry);
    for _ in 0..100 {
        idle(&mut app, &ctx, 50);
        if app.fx_vst_editors.get(&(0, 0)).is_none_or(|w| w.painted() || w.open_failed()) {
            break;
        }
    }
    let w = app.fx_vst_editors.get(&(0, 0)).expect("window");
    assert!(w.painted(), "{tag}: the window opened: {}", app.status);
    idle(&mut app, &ctx, 1500);
    let (width, height) = app.fx_vst_editors[&(0, 0)].editor_size();
    app.hist.reset();
    idle(&mut app, &ctx, 100);
    let before = entry.params().values();
    shot(tag, "1-before");
    // No window manager: the window is at 0,0. Drag across it until a knob
    // answers.
    let hand = Hand::new();
    let xid = app.fx_vst_editors[&(0, 0)].xid();
    if in_plugin {
        hand.focus(xid);
    }
    let history = |app: &mut App, redo: bool| {
        if in_plugin {
            hand.combo('z', redo);
        } else {
            v377_combo(app, &ctx, egui::Key::Z, redo);
        }
    };
    let mut knob = (0, 0);
    'found: for y in (30..height - 10).step_by(24) {
        for x in (16..width - 10).step_by(24) {
            hand.to(x, y);
            idle(&mut app, &ctx, 20);
            hand.button(true);
            idle(&mut app, &ctx, 30);
            for d in [6, 14, 24, 36] {
                hand.to(x + d / 2, (y - d).max(1));
                idle(&mut app, &ctx, 20);
            }
            assert_eq!(app.hist.undo_len(), 0, "{tag}: no step while the button is held");
            hand.button(false);
            idle(&mut app, &ctx, 120);
            if app.hist.undo_len() > 0 {
                eprintln!("{tag}: knob at {x},{y}");
                knob = (x, y);
                break 'found;
            }
        }
    }
    hand.to(1590, 1190);
    idle(&mut app, &ctx, 1000);
    let turned = entry.params().values();
    shot(tag, "2-turned");
    assert_eq!(app.hist.undo_len(), 1, "{tag}: one drag, one step");
    let moved = |a: &[f32], b: &[f32]| (0..a.len()).filter(|&k| (a[k] - b[k]).abs() > 1e-3).collect::<Vec<_>>();
    for k in moved(&before, &turned) {
        eprintln!("{tag}: {} {} -> {}", entry.descs()[k].name, before[k], turned[k]);
    }
    history(&mut app, false);
    eprintln!("{tag}: {}", app.status);
    idle(&mut app, &ctx, 1500);
    shot(tag, "3-undone");
    let undone = entry.params().values();
    assert_ne!(moved(&before, &turned), [0usize; 0], "{tag}: the drag moved a parameter");
    assert_eq!(moved(&before, &undone), [0usize; 0], "{tag}: undo restored every value");
    assert_eq!((app.hist.undo_len(), app.hist.redo_len()), (0, 1), "{tag}: the undo is not an edit");
    history(&mut app, true);
    idle(&mut app, &ctx, 1500);
    shot(tag, "4-redone");
    let redone = entry.params().values();
    for k in moved(&turned, &redone) {
        eprintln!("{tag}: redo set {} to {}", entry.descs()[k].name, redone[k]);
    }
    assert_eq!(moved(&turned, &redone), [0usize; 0], "{tag}: redo");
    assert_eq!((app.hist.undo_len(), app.hist.redo_len()), (1, 0));
    if in_plugin {
        // The key right after the mouse button, faster than the plugin reads
        // the mouse.
        hand.to(knob.0, knob.1);
        idle(&mut app, &ctx, 100);
        hand.button(true);
        idle(&mut app, &ctx, 50);
        hand.to(knob.0 - 5, knob.1 + 20);
        idle(&mut app, &ctx, 100);
        hand.button(false);
        hand.combo('z', false);
        hand.to(1590, 1190);
        idle(&mut app, &ctx, 1500);
        assert_eq!(moved(&turned, &entry.params().values()), [0usize; 0], "{tag}: undo right after a drag: {}", app.status);
        assert_eq!((app.hist.undo_len(), app.hist.redo_len()), (1, 1), "{tag}: {}", app.status);
        // Copy, paste and cut act on the selected clip.
        let clips = |app: &App| app.arr.tracks[0].lanes.iter().map(|l| l.clips.len()).sum::<usize>();
        app.sel_clips = vec![(0, 0, 0)];
        // Showing the clip's row rounds its gain, a step of its own.
        idle(&mut app, &ctx, 300);
        let steps = app.hist.undo_len();
        for (key, n) in [('c', 1), ('v', 2), ('x', 1)] {
            hand.combo(key, false);
            idle(&mut app, &ctx, 300);
            assert_eq!(clips(&app), n, "{tag}: Ctrl+{key}: {}", app.status);
        }
        assert!(app.clipboard.is_some(), "{tag}: {}", app.status);
        for _ in 0..2 {
            hand.combo('z', false);
            idle(&mut app, &ctx, 300);
        }
        assert_eq!((clips(&app), app.hist.undo_len(), app.hist.redo_len()), (1, steps, 2), "{tag}: {}", app.status);
        app.sel_clips.clear();
        idle(&mut app, &ctx, 100);
        assert!((1..=2).contains(&steps), "{tag}: unexpected history depth {steps}");
        if steps == 2 {
            app.undo_project();
        }
        // A rebound key moves here as well. Undoing the rebinding, the newest
        // step, brings the old key back.
        app.arm_key_slot(MidiAction::idx(MidiAction::Undo));
        v377_combo(&mut app, &ctx, egui::Key::U, false);
        idle(&mut app, &ctx, 300);
        assert_eq!(app.hist.undo_len(), 2, "{tag}");
        for (key, left) in [('z', 2), ('u', 1), ('u', 1), ('z', 0)] {
            hand.combo(key, false);
            idle(&mut app, &ctx, 1500);
            assert_eq!(app.hist.undo_len(), left, "{tag}: Ctrl+{key}: {}", app.status);
        }
        assert_eq!(moved(&before, &entry.params().values()), [0usize; 0], "{tag}: {}", app.status);
        hand.combo('y', false);
        idle(&mut app, &ctx, 1500);
        assert_eq!(moved(&turned, &entry.params().values()), [0usize; 0], "{tag}: Ctrl+Y: {}", app.status);
    }
    // An open window with audio running and nobody touching it.
    idle(&mut app, &ctx, 3000);
    assert_eq!(app.hist.undo_len(), 1, "{tag}: a plugin left alone makes no step");
    let redos = app.hist.redo_len();
    // With no audio block running (a bypassed slot), the window itself must
    // hand the undone value to the plugin.
    stop.store(true, Ordering::Relaxed);
    audio.join().unwrap();
    v377_combo(&mut app, &ctx, egui::Key::Z, false);
    idle(&mut app, &ctx, 1500);
    shot(tag, "5-undone-without-audio");
    assert_eq!(moved(&before, &entry.params().values()), [0usize; 0], "{tag}: undo without audio holds");
    if kind != VstKind::V3 {
        let unsent = (0..before.len()).filter(|&k| entry.params().pending(k).is_some()).count();
        assert_eq!(unsent, 0, "{tag}: the plugin has the value");
    }
    assert_eq!((app.hist.undo_len(), app.hist.redo_len()), (0, redos + 1), "{tag}");
    // This thread pumps the CLAP window, so `close` could not wait for it.
    let mut w = app.fx_vst_editors.remove(&(0, 0)).unwrap();
    assert!(crate::vstedit::request_wm_delete(w.xid()));
    for _ in 0..40 {
        idle(&mut app, &ctx, 50);
        if w.is_closed() {
            break;
        }
    }
    assert!(w.is_closed(), "{tag}: the window closed");
    w.close();
    std::mem::forget(entry);
}

#[test]
#[ignore = "slow-tier: drives the mouse in a real VST2 window (needs its own X display)"]
fn v2270_hosted_real_vst2_knob_undoes() {
    turn_undo_redo("vst2", ".vst/DragonflyRoomReverb-vst.so", VstKind::V2, false);
}

#[test]
#[ignore = "slow-tier: drives the mouse in a real VST3 window (needs its own X display)"]
fn v2270_hosted_real_vst3_knob_undoes() {
    turn_undo_redo("vst3", ".vst3/DragonflyRoomReverb.vst3", VstKind::V3, false);
}

#[test]
#[ignore = "slow-tier: drives the mouse in a real CLAP window (needs its own X display)"]
fn v2270_hosted_real_clap_knob_undoes() {
    turn_undo_redo("clap", ".clap/CHOWTapeModel.clap", VstKind::Clap, false);
}

#[test]
#[ignore = "slow-tier: types into a real VST2 window (needs its own X display)"]
fn v2380_real_vst2_window_undoes_its_own_knob() {
    turn_undo_redo("vst2", ".vst/DragonflyRoomReverb-vst.so", VstKind::V2, true);
}

#[test]
#[ignore = "slow-tier: types into a real VST3 window (needs its own X display)"]
fn v2380_real_vst3_window_undoes_its_own_knob() {
    turn_undo_redo("vst3", ".vst3/DragonflyRoomReverb.vst3", VstKind::V3, true);
}

#[test]
#[ignore = "slow-tier: types into a real CLAP window (needs its own X display)"]
fn v2380_real_clap_window_undoes_its_own_knob() {
    turn_undo_redo("clap", ".clap/CHOWTapeModel.clap", VstKind::Clap, true);
}
