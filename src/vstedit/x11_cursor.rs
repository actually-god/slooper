//! v1521 (card t_27e60e3a): keep the pointer visible over plugin editors.
//!
//! A Wine-bridged editor can leave a fully TRANSPARENT cursor on its own X
//! window (Analog Lab V): the plugin's first `SetCursor(arrow)` lands on a
//! child HWND that has no X window, winex11 applies "no cursor" when the
//! pointer first enters, and later identical `SetCursor` calls are
//! de-duplicated, so it stays blank. A cursor on our container cannot help,
//! the deepest window's cursor wins. So the editor pump looks at what the
//! server is actually showing and replaces ONLY a blank image, on the
//! window that carries it. A plugin's own visible shapes are never touched,
//! and a hide while a button is held (knob drags) is left alone.

use std::ffi::{c_int, c_uint, c_ulong};
use std::time::{Duration, Instant};

use super::{root_window, Display, XFlush, XFree, XWindow};

/// Look this often; a blank cursor is replaced on the second sighting in a
/// row, so a momentary hide never gets overridden.
const INTERVAL: Duration = Duration::from_millis(200);
/// X.h `Button1Mask..Button5Mask`.
const ANY_BUTTON: c_uint = 0x1f00;
/// `Button1Mask..Button3Mask`: 4 and 5 are the wheel.
const DRAG_BUTTONS: c_uint = 0x0700;
/// cursorfont.h `XC_left_ptr` (libXcursor serves the themed arrow for it).
const XC_LEFT_PTR: c_uint = 68;

#[link(name = "X11")]
extern "C" {
    fn XQueryPointer(
        d: *mut Display,
        w: XWindow,
        root: *mut XWindow,
        child: *mut XWindow,
        root_x: *mut c_int,
        root_y: *mut c_int,
        win_x: *mut c_int,
        win_y: *mut c_int,
        mask: *mut c_uint,
    ) -> c_int;
    fn XCreateFontCursor(d: *mut Display, shape: c_uint) -> c_ulong;
    fn XDefineCursor(d: *mut Display, w: XWindow, cursor: c_ulong) -> c_int;
    fn XFreeCursor(d: *mut Display, cursor: c_ulong) -> c_int;
}

/// Leading fields of `XFixesCursorImage` (Xfixes.h); only read via pointer.
#[repr(C)]
struct CursorImage {
    x: i16,
    y: i16,
    width: u16,
    height: u16,
    xhot: u16,
    yhot: u16,
    cursor_serial: c_ulong,
    pixels: *const c_ulong,
}

struct Xfixes {
    query_version: unsafe extern "C" fn(*mut Display, *mut c_int, *mut c_int) -> c_int,
    image: unsafe extern "C" fn(*mut Display) -> *mut CursorImage,
}

/// Loaded at runtime so slooper gains no link-time dependency; without
/// libXfixes the guard is inert.
fn xfixes() -> Option<&'static Xfixes> {
    static LIB: std::sync::OnceLock<Option<Xfixes>> = std::sync::OnceLock::new();
    LIB.get_or_init(|| unsafe {
        let lib = libloading::Library::new("libXfixes.so.3").ok()?;
        let query_version = *lib.get(b"XFixesQueryVersion\0").ok()?;
        let image = *lib.get(b"XFixesGetCursorImage\0").ok()?;
        // Never unloaded: the fn pointers live for the whole process.
        std::mem::forget(lib);
        Some(Xfixes {
            query_version,
            image,
        })
    })
    .as_ref()
}

/// The deepest window under the pointer and the button state, but only when
/// the path to it runs through `editor` (so a window covering the editor,
/// or a pointer elsewhere, answers `None`).
unsafe fn window_under_pointer(d: *mut Display, editor: XWindow) -> Option<(XWindow, c_uint)> {
    let mut at = root_window(d);
    let mut inside = false;
    loop {
        let (mut root, mut child) = (0, 0);
        let (mut rx, mut ry, mut wx, mut wy, mut mask) = (0, 0, 0, 0, 0);
        if XQueryPointer(
            d, at, &mut root, &mut child, &mut rx, &mut ry, &mut wx, &mut wy, &mut mask,
        ) == 0
        {
            return None;
        }
        if child == 0 {
            return inside.then_some((at, mask));
        }
        at = child;
        inside |= at == editor;
    }
}

/// v2270: the mouse as the undo history's gesture finder needs it.
///
/// SAFETY: `d` is the live connection owned by the calling pump thread.
pub(super) unsafe fn mouse(d: *mut Display, editor: XWindow) -> crate::vstedit::knobs::Mouse {
    let (mut root, mut child, mut mask) = (0, 0, 0);
    let (mut rx, mut ry, mut wx, mut wy) = (0, 0, 0, 0);
    let known = XQueryPointer(
        d, root_window(d), &mut root, &mut child, &mut rx, &mut ry, &mut wx, &mut wy, &mut mask,
    ) != 0;
    crate::vstedit::knobs::Mouse {
        down: known && mask & DRAG_BUTTONS != 0,
        over: window_under_pointer(d, editor).is_some(),
    }
}

/// True when the cursor the server shows right now has no visible pixel.
unsafe fn cursor_is_blank(d: *mut Display, fx: &Xfixes) -> bool {
    let image = (fx.image)(d);
    if image.is_null() {
        return false;
    }
    let len = (*image).width as usize * (*image).height as usize;
    let blank = !(*image).pixels.is_null()
        && std::slice::from_raw_parts((*image).pixels, len)
            .iter()
            .all(|p| (*p >> 24) & 0xff == 0);
    XFree(image.cast());
    blank
}

/// Per-editor state; lives next to the editor's X connection.
pub(super) struct CursorGuard {
    next: Option<Instant>,
    seen_blank: bool,
    negotiated: bool,
}

impl CursorGuard {
    pub(super) fn new() -> Self {
        Self {
            next: None,
            seen_blank: false,
            negotiated: false,
        }
    }

    /// One pump step for the editor whose container is `editor`.
    ///
    /// SAFETY: `d` is the live connection owned by the calling pump thread.
    pub(super) unsafe fn tick(&mut self, d: *mut Display, editor: XWindow) {
        let now = Instant::now();
        if self.next.is_some_and(|t| now < t) {
            return;
        }
        self.next = Some(now + INTERVAL);
        let Some(fx) = xfixes() else { return };
        let target = match window_under_pointer(d, editor) {
            Some((w, mask)) if mask & ANY_BUTTON == 0 => w,
            _ => {
                self.seen_blank = false;
                return;
            }
        };
        if !self.negotiated {
            // The server rejects XFixes requests from a client that never
            // announced a version.
            let (mut major, mut minor) = (4, 0);
            self.negotiated = (fx.query_version)(d, &mut major, &mut minor) != 0;
            if !self.negotiated {
                return;
            }
        }
        if !cursor_is_blank(d, fx) {
            self.seen_blank = false;
            return;
        }
        if !std::mem::replace(&mut self.seen_blank, true) {
            return;
        }
        let arrow = XCreateFontCursor(d, XC_LEFT_PTR);
        XDefineCursor(d, target, arrow);
        XFreeCursor(d, arrow);
        XFlush(d);
        self.seen_blank = false;
    }
}

#[cfg(test)]
#[path = "x11_cursor_tests.rs"]
mod tests;
