//! v1521 pins. They drive a PRIVATE Xvfb server, never the user's session
//! (the pins move the pointer), and skip where Xvfb or libXfixes is not installed.

use std::ffi::CString;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};

use super::super::{XCloseDisplay, XCreateSimpleWindow, XMapWindow, XOpenDisplay, XSync};
use super::*;

#[link(name = "X11")]
extern "C" {
    fn XWarpPointer(
        d: *mut Display,
        src: XWindow,
        dst: XWindow,
        src_x: c_int,
        src_y: c_int,
        src_w: c_uint,
        src_h: c_uint,
        x: c_int,
        y: c_int,
    ) -> c_int;
    fn XCreateBitmapFromData(
        d: *mut Display,
        w: XWindow,
        data: *const u8,
        width: c_uint,
        height: c_uint,
    ) -> c_ulong;
    fn XCreatePixmapCursor(
        d: *mut Display,
        source: c_ulong,
        mask: c_ulong,
        fg: *mut [u64; 2],
        bg: *mut [u64; 2],
        x: c_uint,
        y: c_uint,
    ) -> c_ulong;
}

/// cursorfont.h `XC_hand2`: a plugin's own visible shape.
const XC_HAND2: c_uint = 60;

struct Xvfb {
    server: Child,
    d: *mut Display,
}

impl Drop for Xvfb {
    fn drop(&mut self) {
        unsafe { XCloseDisplay(self.d) };
        let _ = self.server.kill();
        let _ = self.server.wait();
    }
}

fn xvfb() -> Option<Xvfb> {
    xfixes()?;
    let mut server = Command::new("Xvfb")
        .args(["-displayfd", "1", "-nolisten", "tcp", "-screen", "0"])
        .arg("800x600x24")
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut line = String::new();
    BufReader::new(server.stdout.take()?)
        .read_line(&mut line)
        .ok()?;
    let name = CString::new(format!(":{}", line.trim())).ok()?;
    let d = unsafe { XOpenDisplay(name.as_ptr().cast()) };
    assert!(!d.is_null(), "private Xvfb came up but refused us");
    Some(Xvfb { server, d })
}

unsafe fn window(d: *mut Display, parent: XWindow, x: c_int, size: c_int) -> XWindow {
    let w = XCreateSimpleWindow(d, parent, x, 0, size, size, 0, 0, 0);
    XMapWindow(d, w);
    w
}

unsafe fn blank_cursor(d: *mut Display, on: XWindow) {
    let empty = [0u8; 8];
    let bits = XCreateBitmapFromData(d, on, empty.as_ptr(), 8, 8);
    let mut colour = [0u64; 2];
    let mut colour_bg = [0u64; 2];
    let c = XCreatePixmapCursor(d, bits, bits, &mut colour, &mut colour_bg, 0, 0);
    XDefineCursor(d, on, c);
}

unsafe fn point_at(d: *mut Display, x: c_int, y: c_int) {
    XWarpPointer(d, 0, root_window(d), 0, 0, 0, 0, x, y);
    XSync(d, 0);
}

unsafe fn serial(d: *mut Display) -> c_ulong {
    let image = (xfixes().expect("libXfixes").image)(d);
    assert!(!image.is_null());
    let s = (*image).cursor_serial;
    XFree(image.cast());
    s
}

unsafe fn blank_now(d: *mut Display) -> bool {
    let fx = xfixes().expect("libXfixes");
    let (mut major, mut minor) = (4, 0);
    (fx.query_version)(d, &mut major, &mut minor);
    cursor_is_blank(d, fx)
}

/// Enough pump steps to pass both sightings.
unsafe fn pump(guard: &mut CursorGuard, d: *mut Display, editor: XWindow) {
    for _ in 0..3 {
        guard.tick(d, editor);
        std::thread::sleep(INTERVAL + Duration::from_millis(20));
    }
    XSync(d, 0);
}

/// Container -> bridge wrapper -> Wine window, as hosted.
unsafe fn hosted(d: *mut Display) -> (XWindow, XWindow) {
    let editor = window(d, root_window(d), 0, 300);
    let wrapper = window(d, editor, 0, 300);
    let wine = window(d, wrapper, 0, 300);
    (editor, wine)
}

#[test]
fn v1521_blank_cursor_in_the_editor_becomes_visible() {
    let Some(x) = xvfb() else {
        eprintln!("skip: no Xvfb or libXfixes");
        return;
    };
    unsafe {
        let (editor, wine) = hosted(x.d);
        blank_cursor(x.d, wine);
        point_at(x.d, 100, 100);
        assert!(blank_now(x.d), "fixture must start blank");
        let mut guard = CursorGuard::new();
        guard.tick(x.d, editor);
        assert!(blank_now(x.d), "one sighting must not override");
        pump(&mut guard, x.d, editor);
        assert!(!blank_now(x.d), "pointer still invisible over the editor");
    }
}

#[test]
fn v1521_plugin_cursor_shape_is_kept() {
    let Some(x) = xvfb() else {
        eprintln!("skip: no Xvfb or libXfixes");
        return;
    };
    unsafe {
        let (editor, wine) = hosted(x.d);
        let hand = XCreateFontCursor(x.d, XC_HAND2);
        XDefineCursor(x.d, wine, hand);
        point_at(x.d, 100, 100);
        let before = serial(x.d);
        pump(&mut CursorGuard::new(), x.d, editor);
        assert_eq!(before, serial(x.d), "the plugin's own cursor was replaced");
    }
}

#[test]
fn v1521_hidden_cursor_during_a_drag_stays_hidden() {
    let Some(x) = xvfb() else {
        eprintln!("skip: no Xvfb or libXfixes");
        return;
    };
    unsafe {
        let Ok(lib) = libloading::Library::new("libXtst.so.6") else {
            eprintln!("skip: no libXtst");
            return;
        };
        // libXtst hooks XCloseDisplay: unloading it first would segfault.
        let xtst = std::mem::ManuallyDrop::new(lib);
        let button: libloading::Symbol<
            unsafe extern "C" fn(*mut Display, c_uint, c_int, c_ulong) -> c_int,
        > = xtst.get(b"XTestFakeButtonEvent\0").expect("XTest");
        let (editor, wine) = hosted(x.d);
        blank_cursor(x.d, wine);
        point_at(x.d, 100, 100);
        button(x.d, 1, 1, 0);
        XSync(x.d, 0);
        pump(&mut CursorGuard::new(), x.d, editor);
        assert!(blank_now(x.d), "a knob drag's hidden cursor was overridden");
        button(x.d, 1, 0, 0);
        XSync(x.d, 0);
        pump(&mut CursorGuard::new(), x.d, editor);
        assert!(!blank_now(x.d), "released: the pointer must come back");
    }
}

#[test]
fn v1521_other_windows_are_left_alone() {
    let Some(x) = xvfb() else {
        eprintln!("skip: no Xvfb or libXfixes");
        return;
    };
    unsafe {
        let (editor, _) = hosted(x.d);
        let other = window(x.d, root_window(x.d), 400, 200);
        blank_cursor(x.d, other);
        point_at(x.d, 450, 100);
        pump(&mut CursorGuard::new(), x.d, editor);
        assert!(blank_now(x.d), "a window outside the editor was changed");
    }
}

#[test]
fn v1521_every_editor_pump_runs_the_guard() {
    let calls = include_str!("x11.rs")
        .lines()
        .filter(|l| {
            let l = l.trim_start();
            !l.starts_with("//") && l.starts_with("self.cursor.tick(self.d, self.win);")
        })
        .count();
    assert_eq!(calls, 3, "VST2, VST3 and CLAP pumps must each guard the cursor");
}
