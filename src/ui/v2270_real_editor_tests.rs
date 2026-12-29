// v2270 (card t_557e2632): turn a knob in the window of real plugins, then
// Ctrl+Z and redo. It moves the mouse, so it only runs on a display that is
// named for it:
//
//   Xvfb :97 -screen 0 1600x1200x24 &
//   DISPLAY=:97 SLOOPER_TEST_MOUSE=:97 cargo test --lib v2270_hosted_real_ -- --ignored --nocapture
//
// SLOOPER_TEST_SHOTS=<dir> also saves the window before, after, undone, redone.

use super::tests::{frame_keys, real_home, v377_combo, v377_rig};
use super::*;
use crate::vsthost::VstKind;
use std::ffi::{c_int, c_uint, c_ulong, c_void};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// A mouse on a connection of its own (XTEST).
struct Hand {
    d: *mut c_void,
    x11: libloading::Library,
    tst: libloading::Library,
}

impl Hand {
    fn new() -> Self {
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

    fn to(&self, x: i32, y: i32) {
        unsafe {
            let f: libloading::Symbol<unsafe extern "C" fn(*mut c_void, c_int, c_int, c_int, c_ulong) -> c_int> =
                self.tst.get(b"XTestFakeMotionEvent\0").unwrap();
            f(self.d, -1, x, y, 0);
        }
        self.flush();
    }

    fn button(&self, down: bool) {
        unsafe {
            let f: libloading::Symbol<unsafe extern "C" fn(*mut c_void, c_uint, c_int, c_ulong) -> c_int> =
                self.tst.get(b"XTestFakeButtonEvent\0").unwrap();
            f(self.d, 1, down as c_int, 0);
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
fn idle(app: &mut App, ctx: &egui::Context, ms: u64) {
    for _ in 0..ms.div_ceil(10) {
        crate::vstedit::pump_clap_editors();
        frame_keys(app, ctx, vec![]);
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn turn_undo_redo(tag: &str, file: &str, kind: VstKind) {
    let display = std::env::var("DISPLAY").unwrap_or_default();
    if display.is_empty() || std::env::var("SLOOPER_TEST_MOUSE").ok() != Some(display) {
        eprintln!("skip {tag}: SLOOPER_TEST_MOUSE does not name this display");
        return;
    }
    let path = format!("{}/{file}", real_home());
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
    v377_combo(&mut app, &ctx, egui::Key::Z, false);
    eprintln!("{tag}: {}", app.status);
    idle(&mut app, &ctx, 1500);
    shot(tag, "3-undone");
    let undone = entry.params().values();
    assert_ne!(moved(&before, &turned), [0usize; 0], "{tag}: the drag moved a parameter");
    assert_eq!(moved(&before, &undone), [0usize; 0], "{tag}: undo restored every value");
    assert_eq!((app.hist.undo_len(), app.hist.redo_len()), (0, 1), "{tag}: the undo is not an edit");
    v377_combo(&mut app, &ctx, egui::Key::Z, true);
    idle(&mut app, &ctx, 1500);
    shot(tag, "4-redone");
    let redone = entry.params().values();
    for k in moved(&turned, &redone) {
        eprintln!("{tag}: redo set {} to {}", entry.descs()[k].name, redone[k]);
    }
    assert_eq!(moved(&turned, &redone), [0usize; 0], "{tag}: redo");
    assert_eq!((app.hist.undo_len(), app.hist.redo_len()), (1, 0));
    // An open window with audio running and nobody touching it.
    idle(&mut app, &ctx, 3000);
    assert_eq!(app.hist.undo_len(), 1, "{tag}: a plugin left alone makes no step");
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
    assert_eq!((app.hist.undo_len(), app.hist.redo_len()), (0, 1), "{tag}");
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
    turn_undo_redo("vst2", ".vst/DragonflyRoomReverb-vst.so", VstKind::V2);
}

#[test]
#[ignore = "slow-tier: drives the mouse in a real VST3 window (needs its own X display)"]
fn v2270_hosted_real_vst3_knob_undoes() {
    turn_undo_redo("vst3", ".vst3/DragonflyRoomReverb.vst3", VstKind::V3);
}

#[test]
#[ignore = "slow-tier: drives the mouse in a real CLAP window (needs its own X display)"]
fn v2270_hosted_real_clap_knob_undoes() {
    turn_undo_redo("clap", ".clap/CHOWTapeModel.clap", VstKind::Clap);
}
