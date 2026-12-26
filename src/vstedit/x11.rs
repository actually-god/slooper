//! Hosting VST2 custom editor windows (X11 embedding).
//!
//! # The standard protocol (VST2.4 spec, verified against Ardour, Carla,
//! JUCE, LMMS and yabridge host implementations)
//!
//! * `effEditOpen` (opcode 14) takes a native window handle in `ptr`. On
//!   X11 that is the **XID** of the parent window cast to a pointer; the
//!   plugin creates its editor window as a child of it (reparenting works
//!   because X object IDs are server-global — the plugin uses its own X
//!   connection and the window manager keeps decorating our container).
//! * `effEditIdle` (opcode 19) must be pumped from the GUI thread at a
//!   steady rate while the editor is open; FLTK- and DPF-based editors run
//!   their event handling from it.
//! * `effEditGetRect` (opcode 13) receives an `ERect**` — the plugin writes
//!   the address of its rect there; `ERect` holds 16-bit
//!   `top/left/bottom/right`. The host sizes its container to it; that is
//!   the resize path for fixed-size editors, while VST2.4 resizable plugins
//!   additionally call back with `audioMasterSizeWindow`.
//! * `effEditClose` (opcode 15) must be dispatched before the plugin is
//!   unloaded; the editor thread owns that ordering.
//!
//! The open is VERIFIED, not trusted: the plugin must either reparent a
//! child window with real geometry into the container or paint pixels on
//! it (compared against a sentinel background — never "non-black", the
//! container's own background is not content). Nothing appearing within
//! ~3 s means the editor is refused, the window destroyed, and the UI
//! falls back to sliders — a blank, dead panel is never left on screen.
//! The container pumps X events and honours `WM_DELETE_WINDOW` /
//! `DestroyNotify`, so the window-manager close button always works.
//!
//! THREADING: every plugin control-plane call — instantiation included —
//! runs on ONE shared "vst2-gui" thread (see `vsthost::open`), while the
//! audio thread keeps processing. This is not optional: GUI toolkits
//! (JUCE's `MessageManager`, FLTK) bind their global event loop to the
//! thread that first touches the plugin and silently refuse to show any
//! window opened elsewhere. Opening editors on a per-editor thread while
//! instantiation ran on the UI thread left every JUCE editor permanently
//! unmapped (the v10.2 "no plugin GUIs at all" report). One thread makes
//! the affinity assumption true by construction; editors are pumped
//! there in rotation (verify + idle) as state machines rather than
//! blocking loops, so several editors coexist.
//!
//! VST3 editors ARE hosted here since v0.12 — but not through the running
//! instance: the `vst3-host` realtime runner confines the plugin to its
//! processing thread. The runner owns the sounding instance; the editor
//! embeds a SHADOW instance of the same plugin (see `Editor3` below),
//! which never processes audio and reports its edits back into the shared
//! parameter cells. The crate's own `EmbeddedEditor` is unused: it wants
//! an egui parent window, while slooper hosts every generation in its own
//! verified-paint X11 container.

use std::ffi::{c_void, CString};
use std::os::raw::{c_int, c_long, c_ulong};
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::vsthost::Vst2Handle;
use super::ClapEditorReq;

/// v1521: replaces a blank cursor over an editor (see the module docs).
#[path = "x11_cursor.rs"]
mod cursor;
use cursor::CursorGuard;

// ------------------------------------------------------------------ xlib FFI
#[repr(C)]
struct Display {
    _private: [u8; 0],
}
type XWindow = u64;
type Atom = u64;

#[link(name = "X11")]
extern "C" {
    fn XOpenDisplay(name: *const i8) -> *mut Display;
    fn XCloseDisplay(d: *mut Display) -> c_int;
    fn XCreateSimpleWindow(
        d: *mut Display,
        parent: XWindow,
        x: c_int,
        y: c_int,
        w: c_int,
        h: c_int,
        border: c_int,
        border_color: u64,
        background: u64,
    ) -> XWindow;
    fn XDestroyWindow(d: *mut Display, w: XWindow) -> c_int;
    fn XDestroySubwindows(d: *mut Display, w: XWindow) -> c_int;
    fn XMapWindow(d: *mut Display, w: XWindow) -> c_int;
    fn XRaiseWindow(d: *mut Display, w: XWindow) -> c_int;
    fn XSelectInput(d: *mut Display, w: XWindow, mask: u64) -> c_int;
    fn XStoreName(d: *mut Display, w: XWindow, name: *const i8) -> c_int;
    fn XInternAtom(d: *mut Display, name: *const i8, only_if_exists: c_int) -> Atom;
    fn XSetWMProtocols(d: *mut Display, w: XWindow, protocols: *mut Atom, count: c_int) -> c_int;
    fn XChangeProperty(
        d: *mut Display,
        w: XWindow,
        property: Atom,
        type_: Atom,
        format: c_int,
        mode: c_int,
        data: *const u8,
        nelements: c_int,
    ) -> c_int;
    fn XSync(d: *mut Display, discard: c_int) -> c_int;
    fn XFlush(d: *mut Display) -> c_int;
    fn XPending(d: *mut Display) -> c_int;
    fn XNextEvent(d: *mut Display, ev: *mut [u64; 24]) -> c_int;
    fn XResizeWindow(d: *mut Display, w: XWindow, width: c_int, height: c_int) -> c_int;
    fn XQueryTree(
        d: *mut Display,
        w: XWindow,
        root: *mut XWindow,
        parent: *mut XWindow,
        children: *mut *mut XWindow,
        n_children: *mut c_int,
    ) -> c_int;
    fn XFree(data: *mut c_void) -> c_int;
    fn XGetGeometry(
        d: *mut Display,
        w: XWindow,
        root: *mut XWindow,
        x: *mut c_int,
        y: *mut c_int,
        ww: *mut u32,
        hh: *mut u32,
        border: *mut u32,
        depth: *mut u32,
    ) -> c_int;
    fn XGetWindowAttributes(d: *mut Display, w: XWindow, attrs: *mut XWindowAttributes) -> c_int;
    /// v36: WM size restrictions. `XSetWMNormalHints` writes WM_NORMAL_HINTS
    /// so a window manager refuses resizes the plugin cannot follow;
    /// `XGetWMNormalHints` reads them back (pinned from a second X
    /// connection, the same short-lived-probe pattern as `request_wm_delete`).
    fn XSetWMNormalHints(d: *mut Display, w: XWindow, hints: *const XSizeHints) -> c_int;
    #[allow(dead_code)] // read back only from the v36 pins (test-only probe)
    fn XGetWMNormalHints(
        d: *mut Display,
        w: XWindow,
        hints_return: *mut XSizeHints,
        supplied_return: *mut c_long,
    ) -> c_int;
    fn XChangeWindowAttributes(
        d: *mut Display,
        w: XWindow,
        valuemask: c_ulong,
        attrs: *mut XSetWinAttrs,
    ) -> c_int;
    fn XSetErrorHandler(
        handler: Option<extern "C" fn(*mut c_void, *mut c_void) -> c_int>,
    ) -> Option<extern "C" fn(*mut c_void, *mut c_void) -> c_int>;
    fn XSendEvent(
        d: *mut Display,
        w: XWindow,
        propagate: c_int,
        mask: u64,
        ev: *const u64,
    ) -> c_int;
}

extern "C" fn x_error_noop(_display: *mut c_void, _event: *mut c_void) -> c_int {
    // X races (a plugin window vanishing mid-query) must never kill the
    // host; standard practice for plugin wrappers.
    0
}

/// Install the process-wide no-op X error handler (v16). The default
/// Xlib handler calls `exit()` — a `BadMatch` from an editor-window race
/// (XGetImage on a just-destroyed window — reproduced in the v16 perf
/// probe) took the whole app down. Plugin hosting runs on a dedicated
/// thread with dozens of foreign windows under a WM/compositor; a dead
/// window must be a no-op, not a funeral. Idempotent; called before any
/// editor display is created.
fn install_x_error_handler() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe {
        XSetErrorHandler(Some(x_error_noop));
    });
}

/// Live editor windows across both generations (the pump thread reads
/// this through `vsthost::gui_tx` to pick its tick: fast while editors
/// exist, idle-cost-zero while none do).
static EDITORS_ACTIVE: AtomicUsize = AtomicUsize::new(0);

/// v259/v266: CLAP editors live on the clap-gui OWNER thread (`App::update`
/// no longer pumps them); the UI needs to know when to keep frames coming
/// even with no animation.
static CLAP_EDITORS_ACTIVE: AtomicUsize = AtomicUsize::new(0);

/// How many CLAP editor windows the clap-gui owner thread is pumping right now.
pub(crate) fn clap_editors_active() -> usize {
    CLAP_EDITORS_ACTIVE.load(Ordering::Relaxed)
}

/// How many plugin editor windows the GUI thread is serving right now.
pub fn editors_active() -> usize {
    EDITORS_ACTIVE.load(Ordering::Relaxed)
}

// X11 event masks (X.h). v0.11 NOTE: this constant used to read `1 << 20`,
// which is SubstructureRedirectMask -- the container never actually
// received StructureNotify events, and WM-driven resizes went unnoticed
// (close-button handling survived only because ClientMessage delivery is
// not mask-gated). 1 << 17 is the real StructureNotifyMask.
const STRUCTURE_NOTIFY_MASK: u64 = 1 << 17;
const KEY_PRESS_MASK: u64 = 1 << 0;
const KEY_RELEASE_MASK: u64 = 1 << 1;
const FOCUS_CHANGE_MASK: u64 = 1 << 21;
// X protocol event codes (XSendEvent(7X)): 17 DestroyNotify, 18 UnmapNotify,
// 21 ReparentNotify, 22 ConfigureNotify, 33 ClientMessage. (An earlier
// comment block here called 18 "ReparentNotify" — 18 is UnmapNotify.)
const EVENT_KEY_PRESS: i32 = 2;
const EVENT_KEY_RELEASE: i32 = 3;
const EVENT_FOCUS_IN: i32 = 9;
const EVENT_FOCUS_OUT: i32 = 10;
const EVENT_EXPOSE: i32 = 12;
const EVENT_DESTROY_NOTIFY: i32 = 17;
const EVENT_REPARENT_NOTIFY: i32 = 21;
const EVENT_CONFIGURE_NOTIFY: i32 = 22;
const EVENT_CLIENT_MESSAGE: i32 = 33;

// VST2.4 editor resize negotiation (aeff.h).
const EFF_EDIT_CAN_SIZE: i32 = 79;
const EFF_EDIT_SIZE: i32 = 78;

/// Distinctive container background. The "did the plugin paint?" probe
/// compares pixels against THIS, never against black: the old probe
/// treated the window's own grey background as painted content, so a
/// broken plugin that never drew a pixel was accepted and the user got a
/// permanent blank panel (the amsynth report, 2026-10). Black is equally
/// unusable — a mapped-but-never-exposed window reads all-zero under a
/// compositing manager, indistinguishable from drawn black.
const CONTAINER_BG: u64 = 0x2A16B4;

/// v36: `XSizeHints` (X11/Xutil.h) — the WM_NORMAL_HINTS payload. Layout
/// must match the C struct exactly: one `long` then the int block
/// (position/size, min, max, resize increments, aspect pairs, base size,
/// gravity).
#[repr(C)]
struct XSizeHints {
    flags: c_long,
    x: c_int,
    y: c_int,
    width: c_int,
    height: c_int,
    min_width: c_int,
    min_height: c_int,
    max_width: c_int,
    max_height: c_int,
    width_inc: c_int,
    height_inc: c_int,
    min_aspect_x: c_int,
    min_aspect_y: c_int,
    max_aspect_x: c_int,
    max_aspect_y: c_int,
    base_width: c_int,
    base_height: c_int,
    win_gravity: c_int,
}
const PMIN_SIZE: c_long = 1 << 4;
const PMAX_SIZE: c_long = 1 << 5;

/// v36: pin the editor container's WM size hints. A fixed-size plugin
/// editor gets PMinSize|PMaxSize locked to its own rect, so dragging the
/// WM frame can no longer expose the sentinel (blue) background — the
/// reported "VST windows just add blue background" on resize — because
/// the WM refuses the resize outright. `None` releases the pin (only
/// ever written for plugins that never advertise resizing).
unsafe fn lock_wm_size(d: *mut Display, win: XWindow, size: Option<(i32, i32)>) {
    let mut h: XSizeHints = std::mem::zeroed();
    h.flags = PMIN_SIZE | PMAX_SIZE;
    match size {
        Some((w, hh)) => {
            let (w, hh) = (w.max(1), hh.max(1));
            h.min_width = w;
            h.min_height = hh;
            h.max_width = w;
            h.max_height = hh;
            h.base_width = w;
            h.base_height = hh;
        }
        None => {
            // Release: hints present but effectively unbounded (max 0 =
            // "unset" per convention every WM honours).
            h.min_width = 1;
            h.min_height = 1;
            h.base_width = 1;
            h.base_height = 1;
        }
    }
    XSetWMNormalHints(d, win, &h);
    XFlush(d);
}

// VST2 editor opcodes (aeff.h / vestige.h, cross-checked against the
// vendored vst2 crate's OpCode enum).
const EFF_EDIT_OPEN: i32 = 14;
const EFF_EDIT_CLOSE: i32 = 15;
const EFF_EDIT_IDLE: i32 = 19;

/// Opaque XImage handle (ZPixmap snapshot of the editor container).
#[repr(C)]
struct XImage {
    _private: [u8; 0],
}

#[link(name = "X11")]
extern "C" {
    fn XGetImage(
        d: *mut Display,
        w: XWindow,
        x: c_int,
        y: c_int,
        w2: u32,
        h2: u32,
        planemask: u64,
        format: c_int,
    ) -> *mut XImage;
    fn XGetPixel(img: *mut XImage, x: c_int, y: c_int) -> u64;
    fn XDestroyImage(img: *mut XImage) -> c_int;
}

/// `XWindowAttributes` (X11/X.h) treated as an opaque 136-byte buffer on
/// x86_64: we read only two fields, `width` (offset 8) and `map_state`
/// (offset 92), whose layout is pinned by the `v102_xattr_map_state_pin`
/// test against the live X server. Declaring the real field types instead
/// would depend on a 40-year-old header layout staying frozen.
#[repr(C, align(8))]
struct XWindowAttributes {
    raw: [u8; 136],
}

/// Prefix of Xutil.h `XSetWindowAttributes` — only the members we ever
/// request via the value mask are read by Xlib, and the layout through
/// `override_redirect` is exactly the C one (5 × unsigned long, then
/// two Bools). v24: the crash-guard probe sets `override_redirect` so
/// the WM never touches the throwaway window: no frame, no taskbar
/// entry, no focus steal, and — the user-visible half of the v23
/// regression — no flash of a window that exists only to crash.
#[repr(C)]
struct XSetWinAttrs {
    background_pixmap: c_ulong,
    background_pixel: c_ulong,
    border_pixmap: c_ulong,
    border_pixel: c_ulong,
    event_mask: c_long,
    do_not_use: c_int,
    override_redirect: c_int,
}

/// X.h `CWOverrideRedirect`.
const CW_OVERRIDE_REDIRECT: c_ulong = 1 << 8;

/// v24: set once in the crash-guard probe child: editor containers are
/// created INITIALLY UNMAPPED, so a safety check can never paint a
/// window the user sees (the "opens, closes, opens again" flash). The
/// plugin still creates, attaches, and maps its OWN view child — which
/// is what actually runs the display-enumeration and toolkit bootstrap
/// the guard exists to catch (ADLplug's findDisplays SIGSEGV) — the
/// plugin simply draws into an unmapped parent nobody can see.
/// (An off-screen position is NOT an option here: this Xwayland recenters
/// every window on the screen regardless of override_redirect —
/// measured, v24.) Regular host windows are untouched: slooper never
/// maps the container itself, so normal opens behave exactly as before.
static PROBE_MODE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn probe_mode() -> bool {
    PROBE_MODE.load(Ordering::SeqCst)
}

/// Mark this process as a throwaway editor probe (call before any
/// window exists; `probe_child` does).
pub fn enter_probe_mode() {
    PROBE_MODE.store(true, Ordering::SeqCst);
}

/// Test seam: set probe mode, return the previous value.
pub fn set_probe_mode(v: bool) -> bool {
    PROBE_MODE.swap(v, Ordering::SeqCst)
}

/// Test hook (v24): is container `xid` currently mapped/visible? The
/// crash-guard contract is that a probe container NEVER reports `true`
/// (it is created unmapped); a normal host container reports `true`
/// once it paints. `None` if the window is gone.
pub fn container_is_viewable(xid: u64) -> Option<bool> {
    if !x11_available() {
        return None;
    }
    unsafe {
        let d = XOpenDisplay(ptr::null());
        if d.is_null() {
            return None;
        }
        let mut attrs = XWindowAttributes::new();
        let got = XGetWindowAttributes(d, xid as XWindow, &mut attrs) != 0;
        let viewable = got && attrs.map_state() == IS_VIEWABLE;
        XCloseDisplay(d);
        if got {
            Some(viewable)
        } else {
            None
        }
    }
}

/// Make `win` WM-invisible (override-redirect). Call BEFORE `XMapWindow`.
unsafe fn hide_from_wm(d: *mut Display, win: XWindow) {
    let attrs = XSetWinAttrs {
        background_pixmap: 0,
        background_pixel: 0,
        border_pixmap: 0,
        border_pixel: 0,
        event_mask: 0,
        do_not_use: 0,
        override_redirect: 1,
    };
    XChangeWindowAttributes(d, win, CW_OVERRIDE_REDIRECT, &attrs as *const _ as *mut _);
}

/// X.h map-state enum.
const IS_VIEWABLE: i32 = 2;

impl XWindowAttributes {
    fn new() -> Self {
        Self { raw: [0; 136] }
    }
    fn width(&self) -> i32 {
        i32::from_ne_bytes(self.raw[8..12].try_into().unwrap())
    }
    fn map_state(&self) -> i32 {
        i32::from_ne_bytes(self.raw[92..96].try_into().unwrap())
    }
}

/// True when `win` exists and is currently mapped/visible (a plugin
/// child that was created and resized but never MAPPED is not evidence
/// of a live editor — the amsynth "solid blue forever" report: its
/// editor throws mid-build and leaves an unmapped sized child that
/// `XGetGeometry` alone happily accepted).
unsafe fn is_viewable(d: *mut Display, win: XWindow) -> bool {
    let mut attrs = XWindowAttributes::new();
    XGetWindowAttributes(d, win, &mut attrs) != 0
        && attrs.map_state() == IS_VIEWABLE
        && attrs.width() > 0
}

/// Drain and DISPATCH every pending X event on `d`, returning true when
/// one of them says the window must close: a `WM_DELETE_WINDOW` client
/// message (the window manager's close button), or the container's own
/// DestroyNotify (xkill / forced close).
///
/// The old pump broke on `XNextEvent`'s return value — XNextEvent returns
/// 0 on SUCCESS, so every event it read was popped off the queue and
/// dropped before the match, and the close button did nothing (the
/// "cannot close plugin window" report). XNextEvent blocking is not a
/// risk either: the caller only calls it while `XPending > 0`.
/// Pump the container's event queue. Returns true when the user closed
/// the editor. `resized` collects the newest CONTAINER size change (the
/// window manager's answer to the user dragging the frame). Keyboard and
/// focus events are forwarded to the plugin's top child window with
/// `send_event=True`: child-window toolkits (JUCE and friends) sit behind
/// an unmanaged X window that never receives the WM's focus, so without
/// this relay their editors are click-but-not-type deaf (v0.11 R1b).
unsafe fn drain_events(
    d: *mut Display,
    win: XWindow,
    wm_protocols: Atom,
    wm_delete: Atom,
    resized: &mut Option<(u32, u32)>,
) -> bool {
    let mut drained = 0;
    while XPending(d) > 0 && drained < 256 {
        let mut ev = [0u64; 24];
        XNextEvent(d, &mut ev);
        drained += 1;
        match (ev[0] as u32) as i32 {
            EVENT_KEY_PRESS | EVENT_KEY_RELEASE | EVENT_FOCUS_IN | EVENT_FOCUS_OUT => {
                // Relay to the plugin's own top window (XKeyEvent window
                // field lives at byte 32 -> ev[4]; send_event at byte 16).
                if let Some((k, _, _)) = first_sized_child(d, win) {
                    ev[4] = k;
                    ev[2] = 1;
                    XSendEvent(d, k, 0, 0, ev.as_ptr());
                }
            }
            EVENT_CONFIGURE_NOTIFY if ev[5] == win => {
                // XConfigureEvent: window@40 -> ev[5], width@64 -> ev[8],
                // height@72 -> ev[9]. Only OUR window's resizes.
                *resized = Some((ev[8] as u32, ev[9] as u32));
            }
            EVENT_EXPOSE => {
                // Direct-draw plugins run their OWN Xlib connection and
                // receive their own Expose events; nothing to relay.
            }
            EVENT_CLIENT_MESSAGE => {
                // XClientMessageEvent on x86_64: message_type atom
                // (unsigned long) at byte 40 -> ev[5]; data.l[0]
                // at byte 56 -> ev[7].
                if ev[5] == wm_protocols && ev[7] == wm_delete {
                    return true;
                }
            }
            EVENT_DESTROY_NOTIFY => {
                // XDestroyWindowEvent: the destroyed window is at byte 32.
                if ev[4] == win {
                    return true;
                }
            }
            EVENT_CONFIGURE_NOTIFY | EVENT_REPARENT_NOTIFY => {
                // Container resizes and plugin window churn: the child
                // count and rect refresh in the caller track them.
            }
            _ => {}
        }
    }
    false
}

/// Send a `WM_DELETE_WINDOW` client message to an X window from a fresh
/// connection — exactly what a window manager does when the user clicks
/// the close button. Used by the editor close-button regression pins.
pub fn request_wm_delete(xid: u64) -> bool {
    unsafe {
        let d = XOpenDisplay(ptr::null());
        if d.is_null() {
            return false;
        }
        XSetErrorHandler(Some(x_error_noop));
        let wm_delete = XInternAtom(d, c"WM_DELETE_WINDOW".as_ptr(), 0);
        let wm_protocols = XInternAtom(d, c"WM_PROTOCOLS".as_ptr(), 0);
        // XClientMessageEvent as u64 words (x86_64): [0] type (ClientMessage
        // = 33, int), [2] send_event, [4] window, [5] message_type,
        // [6] format = 32, [7] data.l[0] = the protocol atom.
        let mut ev = [0u64; 24];
        ev[0] = EVENT_CLIENT_MESSAGE as u64;
        ev[2] = 1;
        ev[4] = xid;
        ev[5] = wm_protocols;
        ev[6] = 32;
        ev[7] = wm_delete;
        XSendEvent(d, xid, 0, 0, ev.as_ptr());
        XFlush(d);
        XCloseDisplay(d);
        true
    }
}

/// True when a corner probe of `win` holds any pixel that is neither the
/// sentinel background nor the all-zero "nothing painted yet" state —
/// proof the plugin painted DIRECTLY on the container (VSTGUI-style
/// editors never create a child window, so child polling alone
/// false-negatives them).
///
/// v16: guarded — an unmapped/0×0 window answers `XGetImage` with
/// `BadMatch`, and even with the no-op error handler installed the probe
/// is pointless there; skip the round-trip instead.
unsafe fn container_painted(d: *mut Display, win: XWindow) -> bool {
    const ALL_PLANES: u64 = !0u64;
    const Z_PIXMAP: c_int = 2;
    if !is_viewable(d, win) {
        return false;
    }
    let img = XGetImage(d, win, 0, 0, 24, 24, ALL_PLANES, Z_PIXMAP);
    if img.is_null() {
        return false;
    }
    let mut hit = false;
    for y in 0..24 {
        for x in 0..24 {
            let p = XGetPixel(img, x, y);
            if p != CONTAINER_BG && p != 0 {
                hit = true;
                break;
            }
        }
        if hit {
            break;
        }
    }
    XDestroyImage(img);
    hit
}

/// v287 (card t_ac31c384): server-side CONTENT pixel count of a window —
/// grid-sampled pixels that are neither the sentinel background nor black.
/// The Verify flag counts a merely-mapped sized child as `painted`, which
/// is exactly the blue-sentinel failure class (a JUCE child that maps but
/// never draws); this census is the honest "did the plugin draw"
/// measurement and the rig for the failure-class pin. Child windows are
/// composited into the parent's image by the server, so the container
/// alone is enough.
// (NOT #[cfg(test)]: the seam pins split source at the first `#[cfg(test)]`.)
#[allow(dead_code)]
unsafe fn content_pixels(d: *mut Display, win: XWindow, w: u32, h: u32) -> u64 {
    const ALL_PLANES: u64 = !0u64;
    const Z_PIXMAP: c_int = 2;
    if !is_viewable(d, win) || w == 0 || h == 0 {
        return 0;
    }
    let img = XGetImage(d, win, 0, 0, w, h, ALL_PLANES, Z_PIXMAP);
    if img.is_null() {
        return 0;
    }
    let mut content = 0u64;
    let step = 7;
    let mut y = 0;
    while y < h as i32 {
        let mut x = 0;
        while x < w as i32 {
            let p = XGetPixel(img, x, y);
            if p != CONTAINER_BG && p != 0 {
                content += 1;
            }
            x += step;
        }
        y += step;
    }
    XDestroyImage(img);
    content
}

/// Shared state between an `EditorWindow` handle and its `Editor` running
/// on the VST GUI thread.
#[derive(Clone)]
struct Shared {
    stop: Arc<AtomicBool>,
    closed: Arc<AtomicBool>,
    open_failed: Arc<AtomicBool>,
    painted: Arc<AtomicBool>,
    children: Arc<AtomicUsize>,
    width: Arc<AtomicI32>,
    height: Arc<AtomicI32>,
    xid: Arc<AtomicUsize>,
    /// v20 (VST3 editors): the shadow's serialized component state, captured
    /// at teardown when the user changed something. The host harvests it via
    /// `EditorWindow::take_state` and rebuilds the sounding instance, so a
    /// preset picked inside the plugin's own GUI reaches the audio.
    state: Arc<Mutex<Option<Vec<u8>>>>,
    /// v23: alongside the chunk, the shadow's own (parameter id,
    /// normalized value) list at harvest time. VST3 chunks legally omit
    /// normalized values, and the v23 sweep showed 15+ local plugins whose
    /// chunk does — rebuilds must re-apply the model values or every knob
    /// move silently reverts when the window closes.
    params: SharedPatch,
}

use super::SharedPatch;
use super::{edit_rect, edit_rect_locked, id_cell_index, route_param_edits3};

impl Shared {
    fn new() -> Self {
        Self {
            stop: Arc::new(AtomicBool::new(false)),
            closed: Arc::new(AtomicBool::new(false)),
            open_failed: Arc::new(AtomicBool::new(false)),
            state: Arc::new(Mutex::new(None)),
            params: Arc::new(Mutex::new(None)),
            painted: Arc::new(AtomicBool::new(false)),
            children: Arc::new(AtomicUsize::new(0)),
            width: Arc::new(AtomicI32::new(0)),
            height: Arc::new(AtomicI32::new(0)),
            xid: Arc::new(AtomicUsize::new(0)),
        }
    }
}

/// A hosted VST2 editor. Every editor operation (open, idle pump, resize,
/// close) runs on the ONE shared VST GUI thread (see `vsthost::open`) —
/// the same thread that instantiated the plugin, because GUI toolkits
/// bind their event loop to that thread and nowhere else.
pub struct EditorWindow {
    path: String,
    /// v85: the identity string the window was opened with
    /// (`{plugin} — track N [fx M]`) — every status echo about THIS
    /// window (open, refused-to-draw, close) must name it.
    identity: String,
    stop: Arc<AtomicBool>,
    closed: Arc<AtomicBool>,
    open_failed: Arc<AtomicBool>,
    /// The plugin's editor window appeared and was sized — real pixels.
    painted: Arc<AtomicBool>,
    children: Arc<AtomicUsize>,
    width: Arc<AtomicI32>,
    height: Arc<AtomicI32>,
    /// The host container's XID (0 until the GUI thread creates it).
    xid: Arc<AtomicUsize>,
    /// v20: VST3 shadow-editor state hand-off (see `Shared::state`).
    state: Arc<Mutex<Option<Vec<u8>>>>,
    /// v23: shadow parameter hand-off (see `Shared::params`).
    params: SharedPatch,
}

impl EditorWindow {
    /// v20: take the VST3 shadow's state chunk if the user changed the
    /// plugin through its own GUI (presets, patch data beyond automatable
    /// params). Non-empty ONLY after a VST3 editor retired with changes;
    /// VST2 editors edit the live instance and never produce one.
    pub fn take_state(&mut self) -> Option<Vec<u8>> {
        self.state.lock().ok().and_then(|mut c| c.take())
    }

    /// v23: take the FULL harvest — state chunk plus the shadow's own
    /// parameter values at teardown. VST3 chunks legitimately omit
    /// normalized parameter values (the sweep: 15+ local plugins do), so a
    /// chunk-only rebuild reverted every knob move the window had just
    /// applied. The host rebuilds with the chunk FIRST and these values
    /// SECOND, which reproduces the closed window exactly for both vendor
    /// families. `None` when nothing was harvested (VST2, unchanged).
    pub fn take_patch(&mut self) -> Option<crate::vsthost::VstPatch> {
        super::assemble_patch(&self.state, &self.params)
    }

    /// v22: non-destructive peek at the harvested chunk (see `take_state`).
    /// With real-time harvesting the chunk is ALREADY current while the
    /// window is open; the host polls this to persist it, and `take_state`
    /// at reap only needs to trigger the instance rebuild.
    pub fn state_snapshot(&self) -> Option<Vec<u8>> {
        self.state.lock().ok().and_then(|c| c.clone())
    }

    /// Plugin path this editor was opened for (stale-editor detection).
    pub fn path(&self) -> &str {
        &self.path
    }
    /// v85: identity the window carries (plugin name + track/slot) — the
    /// honest subject for status echoes; empty only for handles created
    /// before this field existed (there are none).
    pub fn identity(&self) -> &str {
        &self.identity
    }
    /// v1290: rename the open window (a track rename). The write runs on the
    /// GUI thread, which owns every editor window.
    pub fn retitle(&mut self, title: &str) {
        self.identity = title.to_string();
        let (xid, closed) = (self.xid.clone(), self.closed.clone());
        let full = super::identity_title(title);
        crate::vsthost::post(move || {
            let win = xid.load(Ordering::SeqCst) as XWindow;
            if win != 0 && !closed.load(Ordering::SeqCst) {
                unsafe { write_title(win, &full) };
            }
        });
    }
    /// True once the editor has retired (user closed the window, the
    /// plugin refused to open, or [`Self::close`] completed).
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }
    /// The plugin accepted `effEditOpen` but its editor returned failure
    /// (or it created no window at all).
    pub fn open_failed(&self) -> bool {
        self.open_failed.load(Ordering::SeqCst)
    }
    /// Current container size (0 until created; updated by the pump on
    /// plugin `request_resize` and on accepted user drags).
    pub fn width(&self) -> i32 {
        self.width.load(Ordering::SeqCst)
    }
    pub fn height(&self) -> i32 {
        self.height.load(Ordering::SeqCst)
    }
    /// True once the plugin's own editor window has been seen mapped with
    /// real geometry (the container is showing live plugin UI, not a
    /// blank panel). False while waiting, or forever on broken editors.
    pub fn painted(&self) -> bool {
        self.painted.load(Ordering::SeqCst)
    }
    /// Windows the plugin has parented into our container. Zero a while
    /// after opening means the plugin did not create an editor.
    pub fn child_count(&self) -> usize {
        self.children.load(Ordering::SeqCst)
    }
    /// Editor size as last reported by the plugin (`effEditGetRect`).
    pub fn editor_size(&self) -> (i32, i32) {
        (
            self.width.load(Ordering::SeqCst),
            self.height.load(Ordering::SeqCst),
        )
    }
    /// The host container window's XID, or 0 before the GUI thread has
    /// created it (integration tests / WM-protocol close injection).
    pub fn xid(&self) -> u64 {
        self.xid.load(Ordering::SeqCst) as u64
    }
    /// Retire the editor: ask the GUI thread to close it and wait (with a
    /// bound) for the `effEditClose` + window teardown to finish, so the
    /// plugin instance may be dropped safely afterwards. Idempotent.
    pub fn close(&mut self) {
        super::close_handshake(&self.stop, &self.closed, &self.path);
    }
}

impl Drop for EditorWindow {
    fn drop(&mut self) {
        // Wait so `effEditClose` finishes before the plugin instance may
        // be dropped by the caller.
        self.close();
    }
}

/// Open a VST2 plugin's editor in a new X11 window. `ae` is the raw
/// `AEffect` dispatcher handle from `vsthost`; the GUI thread keeps
/// using it, so the plugin instance must outlive the returned handle
/// (slooper closes editors before unloading, see `ui.rs`).
pub fn open_editor(
    handle: &Vst2Handle,
    path: &str,
    title: &str,
    cells: Arc<crate::vsthost::VstParams>,
    ncell: usize,
) -> Result<EditorWindow, String> {
    if !x11_available() {
        return Err("no X11 display (VST2 editors need X11/XWayland)".into());
    }
    let shared = Shared::new();
    let ae = *handle;
    let title = title.to_string();
    // v85: the handle keeps its own copy — the GUI thread closure moves
    // `title`, and status echoes need the identity after the open returns.
    let identity = title.clone();
    let s2 = shared.clone();
    // v270 (card t_36d000e8): creation is QUEUED on the GUI thread and
    // the handle returns IMMEDIATELY. The blocking `on_gui_thread` wait
    // here froze the whole app until the editor mapped — the "frozen
    // until the plugin GUI renders" tail of the load report (and it made
    // the embed-parent wrap on win32 safe only by accident: there the
    // wait WAS the happens-before edge; here the flags carry the verdict
    // exactly like the CLAP async twin `clap_post`). The verify watchdog
    // + the reaper adjudicate; a handle that never paints is reaped
    // honestly, a failed creation lands in `open_failed`.
    crate::vsthost::post(move || {
        REG.with(|reg| {
            // SAFETY: runs on the GUI thread, the sole owner of all
            // editor state (see module docs).
            if let Some(e) = unsafe { make_editor(ae, &title, s2, cells, ncell) } {
                reg.borrow_mut().push(e);
            }
        });
    });
    Ok(EditorWindow {
        path: path.to_string(),
        identity,
        stop: shared.stop.clone(),
        closed: shared.closed.clone(),
        open_failed: shared.open_failed.clone(),
        painted: shared.painted.clone(),
        children: shared.children.clone(),
        width: shared.width.clone(),
        height: shared.height.clone(),
        xid: shared.xid.clone(),
        state: shared.state.clone(),
        params: shared.params.clone(),
    })
}

/// v1290: the decorate title pair on a short-lived connection of its own.
unsafe fn write_title(win: XWindow, title_full: &str) {
    let d = XOpenDisplay(std::ptr::null());
    if d.is_null() {
        return;
    }
    if let Ok(cname) = CString::new(title_full) {
        XStoreName(d, win, cname.as_ptr());
    }
    let net_wm_name = XInternAtom(d, c"_NET_WM_NAME".as_ptr(), 0);
    let utf8_string = XInternAtom(d, c"UTF8_STRING".as_ptr(), 0);
    let tb = title_full.as_bytes();
    XChangeProperty(d, win, net_wm_name, utf8_string, 8, 0, tb.as_ptr(), tb.len() as c_int);
    XCloseDisplay(d);
}

// ---------------------------------------------------------------- registry
//
// The live editors, owned exclusively by the VST GUI thread; every
// `pump_editors` call advances their state machines once (the shared
// 30 ms cadence the toolkits expect from `effEditIdle`).

thread_local! {
    static REG: std::cell::RefCell<Vec<Editor>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// One step for every open editor; retires finished ones. Called by the
/// VST GUI thread between jobs — never from another thread. Serves both
/// generations: VST2 state machines get `effEditIdle`, VST3 shadow
/// editors get `service_run_loop` (same 30 ms cadence both expect).
pub fn pump_editors() {
    pump_vst3_editors();
    REG.with(|reg| {
        let mut eds = reg.borrow_mut();
        for e in eds.iter_mut() {
            if e.shared.stop.load(Ordering::SeqCst) {
                if !matches!(e.phase, Phase::Done) {
                    e.teardown(false);
                }
                continue;
            }
            e.step();
        }
        eds.retain(|e| !matches!(e.phase, Phase::Done));
    });
}

enum Phase {
    /// Waiting for the plugin to prove it painted — the per-frame form
    /// of what used to be `editor_main`'s verification loop.
    Verify {
        it: u32,
    },
    Live {
        last_size: (i32, i32),
        /// Container size last reported by the window manager (R1b).
        last_container: (u32, u32),
    },
    Done,
}

/// v16: window-system housekeeping (child tree, paint watchdog, plugin
/// rect) runs on a timer, not per pump step. At the old 30 ms tick the
/// per-step XQueryTree/XGetWindowAttributes/XGetImage storm was ~0.2-1 ms
/// per editor every step — with the 6 ms responsiveness tick it would
/// dominate, and healthy editors do not need 160 Hz existence checks.
const HOUSEKEEPING: Duration = Duration::from_millis(500);
/// v24: model-sync beat (VST3 shadow editors) — knob-freshness cadence,
/// see `Editor3::step`. 150 ms is imperceptible and cheap next to the
/// 60 fps editor pump it rides.
const MODEL_SYNC: Duration = Duration::from_millis(150);
/// ~4 s of housekeeping ticks without proof of life means the editor
/// died (same patience as the old 120 × 30 ms step counting).
const DEAD_TICKS_PATIENCE: u32 = 8;
/// Verify patience: real time for the plugin to show a window.
const VERIFY_PATIENCE: Duration = Duration::from_secs(3);

struct Editor {
    handle: Vst2Handle,
    /// v36: `Some(size)` while the WM frame is pinned to a fixed editor
    /// size (plugin refused `effEditCanSizeWindow`). User resizes that
    /// slip through snap back to this; a plugin-driven size change
    /// re-pins it. `None` = freely resizable plugin, hints untouched.
    fixed: Option<(i32, i32)>,
    /// v22: live readback plumbing — the plugin's own GUI writes
    /// `AEffect::params` directly; the host cell mirror never hears about
    /// it unless the pump reads the instance back (see `sync_cells`).
    cells: Arc<crate::vsthost::VstParams>,
    ncell: usize,
    /// v238: rotating cursor for the budgeted housekeeping pull (see
    /// [`super::PullBudget`]). Stays parked at 0 for any plugin with
    /// <= BUDGET params — only huge param dumps ever move it.
    pull: super::PullBudget,
    d: *mut Display,
    win: XWindow,
    title: String,
    wm_protocols: Atom,
    wm_delete: Atom,
    phase: Phase,
    shared: Shared,
    dbg: bool,
    created: Instant,
    house: Instant,
    dead_ticks: u32,
    cursor: CursorGuard,
}

/// Create the container, map it, and dispatch `effEditOpen` — all on the
/// GUI thread. `None` (with the failure flags already set) when X or the
/// plugin refuses outright.
unsafe fn make_editor(
    handle: Vst2Handle,
    title: &str,
    shared: Shared,
    cells: Arc<crate::vsthost::VstParams>,
    ncell: usize,
) -> Option<Editor> {
    // NO XInitThreads: hosts that host plugin UIs on a dedicated thread
    // (Carla, Y/Plugins) deliberately leave libX11 unthreaded — JUCE's
    // X initialization inside plugins breaks with it (verified here:
    // editors never map the window while XInitThreads has been called).
    // Our plugin-side Xlib use is strictly the GUI thread; the UI thread
    // only opens short-lived independent connections (WM-delete probes).
    install_x_error_handler();
    let d = XOpenDisplay(ptr::null());
    if d.is_null() {
        shared.open_failed.store(true, Ordering::SeqCst);
        shared.closed.store(true, Ordering::SeqCst);
        return None;
    }
    let root = root_window(d);
    // (bisect) fixed seed size
    let (w0, h0) = (640i32, 420i32);
    // Border width 0 and a SENTINEL background/border (see
    // CONTAINER_BG): the pixel probe must be able to tell "plugin
    // drew here" apart from "empty window furniture".
    // v24: the crash-guard probe creates its container UNMAPPED and
    // override-redirect — `effEditOpen` still runs the toolkit bootstrap
    // (JUCE's findDisplays: the ADLplug SIGSEGV) and its view child
    // maps, but a child of an unmapped parent can never reach the
    // screen. Off-screen positions are not an option: this Xwayland
    // recenters every window regardless (measured, v24).
    let win = XCreateSimpleWindow(d, root, 0, 0, w0, h0, 0, CONTAINER_BG, CONTAINER_BG);
    if probe_mode() {
        hide_from_wm(d, win);
    }
    // The container is mapped BARE — no window name, no WM protocols,
    // no event selection — and that is load-bearing: any of those
    // requests issued before `effEditOpen` change how the window manager
    // engages the window in time, and plugin editors (JUCE verified,
    // FLTK consistent) then create and size their child but never map
    // it, leaving the sentinel panel forever (the v10.2 solid-blue
    // report). Decoration lands after the editor proves itself live,
    // in `Editor::decorate`.
    shared.xid.store(win as usize, Ordering::SeqCst);
    let wm_delete = XInternAtom(d, c"WM_DELETE_WINDOW".as_ptr(), 0);
    let wm_protocols = XInternAtom(d, c"WM_PROTOCOLS".as_ptr(), 0);
    if !probe_mode() {
        XMapWindow(d, win);
    }
    XSync(d, 0);
    let dbg = std::env::var_os("SLOOPER_VSTEDIT_DEBUG").is_some();
    let opened = handle.dispatch(EFF_EDIT_OPEN, 0, 0, win as usize as *mut c_void, 0.0);
    if dbg {
        eprintln!("[vstedit] {title}: effEditOpen -> {opened} (win {win:#x}, gui thread)");
    }
    // The VST2 spec says 0 == success, but plenty of toolkits return a
    // "true" flag (1) for a SUCCESSFUL open — the verification below is
    // the real judge: if the plugin draws, it opened, whatever it said.
    EDITORS_ACTIVE.fetch_add(1, Ordering::Relaxed);
    Some(Editor {
        handle,
        fixed: None,
        cells,
        ncell,
        pull: super::PullBudget::new(),
        d,
        win,
        title: title.to_string(),
        wm_protocols,
        wm_delete,
        phase: Phase::Verify { it: 0 },
        shared,
        dbg,
        created: Instant::now(),
        house: Instant::now(),
        dead_ticks: 0,
        cursor: CursorGuard::new(),
    })
}

impl Editor {
    /// One pump iteration: X events, idle dispatch, state advance.
    fn step(&mut self) {
        unsafe {
            match self.phase {
                Phase::Done => {}
                Phase::Verify { it } => {
                    // The user can hit the close button while we are
                    // still verifying: honour it instead of holding a
                    // doomed window.
                    let mut _resized = None;
                    if drain_events(
                        self.d,
                        self.win,
                        self.wm_protocols,
                        self.wm_delete,
                        &mut _resized,
                    ) {
                        self.teardown(false);
                        return;
                    }
                    self.handle
                        .dispatch(EFF_EDIT_IDLE, 0, 0, ptr::null_mut(), 0.0);
                    // A child counts as a live editor only when MAPPED
                    // with real geometry: created-and-sized-but-unmapped
                    // children are what a mid-build crash leaves behind,
                    // and accepting one kept the sentinel-blue container
                    // on screen forever (v10.2 report). Direct-draw
                    // editors (VSTGUI et al.) paint ON the container and
                    // never create a child, so check real pixels too.
                    let child_live = first_sized_child(self.d, self.win)
                        .is_some_and(|(k, w, h)| w >= 8 && h >= 8 && is_viewable(self.d, k));
                    let px = container_painted(self.d, self.win);
                    if self.dbg && (it < 3 || it % 10 == 0) {
                        let (kid, w, h) = first_sized_child(self.d, self.win).unwrap_or((0, 0, 0));
                        eprintln!(
                            "[vstedit] verify {it}: child=({kid:x} {w}x{h}) px={px} live={child_live}"
                        );
                    }
                    if child_live || px {
                        self.shared.painted.store(true, Ordering::SeqCst);
                        self.decorate();
                        self.phase = Phase::Live {
                            last_size: (0, 0),
                            last_container: (0, 0),
                        };
                        return;
                    }
                    // v16: real-time patience (the pump tick changed with
                    // the responsiveness pass; step counting did not).
                    if self.created.elapsed() >= VERIFY_PATIENCE {
                        // No live editor appeared: close cleanly so NO
                        // blank panel is left behind; the UI falls back
                        // to the slider panel.
                        self.teardown(true);
                    } else {
                        self.phase = Phase::Verify { it: it + 1 };
                    }
                }
                Phase::Live {
                    ref mut last_size,
                    ref mut last_container,
                } => {
                    // Dispatch X events (close button / window
                    // destruction); bounded per step.
                    let mut resized = None;
                    if drain_events(
                        self.d,
                        self.win,
                        self.wm_protocols,
                        self.wm_delete,
                        &mut resized,
                    ) {
                        self.teardown(false);
                        return;
                    }
                    self.cursor.tick(self.d, self.win);
                    // v0.11 R1b: the user dragged the editor frame (or the
                    // WM auto-maximised it). Route that through the plugin:
                    // VST2.4 editors with effEditCanSizeWindow take it as
                    // effEditSize; stubborn child-window toolkits get the
                    // child resized plus a synthetic ConfigureNotify so
                    // their layout code runs. Without this the plugin kept
                    // painting its old size inside a new-size frame --
                    // clipped or sentinel-coloured strips (the "GUIs don't
                    // fully work" report).
                    if let Some((w, h)) = resized {
                        // v36: pinned (fixed-size) editor — any WM resize
                        // that still arrives (maximize, a WM that ignores
                        // hints) snaps straight back; never routed to the
                        // plugin, which cannot follow it.
                        if let Some((fw, fh)) = self.fixed {
                            if (w as i32, h as i32) != (fw, fh) {
                                XResizeWindow(self.d, self.win, fw, fh);
                                XFlush(self.d);
                            }
                        } else if (w, h) != *last_container
                            && w >= 8
                            && h >= 8
                            && (last_container.0 != 0 || (w, h) != (640, 420))
                        {
                            *last_container = (w, h);
                            let can = {
                                let _loader = crate::vsthost::vst_loader_lock();
                                self.handle.dispatch(
                                    EFF_EDIT_CAN_SIZE,
                                    0,
                                    0,
                                    ptr::null_mut(),
                                    0.0,
                                ) != 0
                                    // aeff.h (VST 2.4): 'value' = new width,
                                // 'opt' = new height; returns 1 if handled.
                                && self.handle.dispatch(
                                    EFF_EDIT_SIZE,
                                    0,
                                    w as isize,
                                    ptr::null_mut(),
                                    h as f32,
                                ) != 0
                            };
                            if !can {
                                if let Some((k, _, _)) = first_sized_child(self.d, self.win) {
                                    XResizeWindow(self.d, k, w as i32, h as i32);
                                    // Synthetic ConfigureNotify for the child.
                                    let mut cn = [0u64; 24];
                                    cn[0] = EVENT_CONFIGURE_NOTIFY as u64;
                                    cn[2] = 1; // send_event
                                    cn[3] = self.d as u64; // display
                                    cn[4] = k; // event window
                                    cn[5] = k; // window
                                    cn[8] = w as u64;
                                    cn[9] = h as u64;
                                    XSendEvent(self.d, k, 0, 0, cn.as_ptr());
                                    XFlush(self.d);
                                }
                            }
                        }
                    }
                    // The plugin's editor event loop runs here — this is
                    // what the fast tick buys: mouse/key/timer service at
                    // ~1/EDITOR_TICK_MS instead of the old 33 Hz.
                    self.handle
                        .dispatch(EFF_EDIT_IDLE, 0, 0, ptr::null_mut(), 0.0);
                    // v36: audioMasterSizeWindow — the plugin asked to
                    // resize its own window (FLTK editors and friends do
                    // this from idle). Grow the container to exactly what
                    // it asked for; a pinned editor re-pins at the new
                    // size, a resizable one stays free.
                    if let Some((w, h)) = vst2::host::take_size_request(self.handle.as_usize()) {
                        if w >= 8 && h >= 8 {
                            if self.fixed.is_some() {
                                self.fixed = Some((w, h));
                                lock_wm_size(self.d, self.win, Some((w, h)));
                            }
                            XResizeWindow(self.d, self.win, w, h);
                            self.shared.width.store(w, Ordering::SeqCst);
                            self.shared.height.store(h, Ordering::SeqCst);
                        }
                    }
                    // Window-system housekeeping on a timer (v16): child
                    // count for the UI, the dead-editor watchdog, and the
                    // plugin's preferred rect. Healthy editors do not
                    // need four X round-trips per pump step.
                    if self.house.elapsed() >= HOUSEKEEPING {
                        self.house = Instant::now();
                        // v22: pull the plugin's live parameter values into
                        // the cell mirror (inlined: a method call would
                        // fight the arm's `ref mut last_size` borrow).
                        // v238: the pull is BUDGETED — one capped window
                        // per beat behind a rotating cursor. Each
                        // `get_param` is a socket RPC on a yabridge-bridged
                        // VST2; the old full-range loop was ~1000 serial
                        // round-trips per beat on a pathological param dump
                        // (sweep finding #4). Plugins with <= BUDGET params
                        // still pull the full set every beat, and teardown
                        // `sync_cells` stays full, so persistence is exact.
                        self.pull.beat(self.ncell, |k| {
                            let v = self.handle.get_param(k as i32);
                            if v.is_finite() {
                                self.cells.set(k, v);
                            }
                        });
                        let kids = count_children_local(self.d, self.win);
                        self.shared.children.store(kids, Ordering::SeqCst);
                        // Dead-editor watchdog: nothing viewable for
                        // ~4 s straight means the editor crashed or tore
                        // itself down — close cleanly instead of keeping
                        // a dead sentinel panel around.
                        let alive = first_sized_child(self.d, self.win)
                            .is_some_and(|(k, w, h)| w >= 8 && h >= 8 && is_viewable(self.d, k))
                            || container_painted(self.d, self.win);
                        self.dead_ticks = if alive { 0 } else { self.dead_ticks + 1 };
                        if self.dead_ticks > DEAD_TICKS_PATIENCE {
                            self.teardown(true);
                            return;
                        }
                        // Rect + size handling; the plugin owns its size.
                        if let Some((w, h)) = edit_rect_locked(&self.handle) {
                            self.shared.width.store(w, Ordering::SeqCst);
                            self.shared.height.store(h, Ordering::SeqCst);
                            if (w, h) != *last_size && w > 0 && h > 0 {
                                *last_size = (w, h);
                                XResizeWindow(self.d, self.win, w, h);
                                // v36: a pinned editor whose PLUGIN
                                // changed the size (preset load, patch)
                                // re-pins to the new native size.
                                if self.fixed.is_some() {
                                    self.fixed = Some((w, h));
                                    lock_wm_size(self.d, self.win, Some((w, h)));
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    /// v22: read every parameter back out of the live `AEffect` into the
    /// host's cell mirror. A VST2 plugin's own GUI writes `AEffect::params`
    /// directly — the mirror only ever saw host-side writes, so sliders
    /// moved inside the plugin never reached the config/project snapshot
    /// (the "close the plugin window and settings revert to defaults"
    /// report). `VstParams::set` bumps the generation only on change, and
    /// the audio-side relay then re-sends the identical value (last-value
    /// filter), so the loop is stable and cheap.
    fn sync_cells(&self) {
        for k in 0..self.ncell {
            let v = self.handle.get_param(k as i32);
            if v.is_finite() {
                self.cells.set(k, v);
            }
        }
    }

    /// Name, WM close protocol, and destroy-notification — added only
    /// once the editor has proven itself (see the bare-container note in
    /// `make_editor`: issuing these before `effEditOpen` breaks plugin
    /// window mapping).
    unsafe fn decorate(&mut self) {
        // v0.11 R1b: StructureNotify for WM resizes, plus keyboard/focus
        // so `drain_events` can relay input to the plugin's child window.
        // Exposure is NOT selected: direct-draw plugins listen on their own
        // connection and synthetic Expose floods confuse them.
        XSelectInput(
            self.d,
            self.win,
            STRUCTURE_NOTIFY_MASK | KEY_PRESS_MASK | KEY_RELEASE_MASK | FOCUS_CHANGE_MASK,
        );
        // v85 (TS-007): the identity title. WM_NAME goes through Xlib's
        // Latin-1 conversion, which mangles the em dash in a taskbar;
        // modern WMs read _NET_WM_NAME (UTF-8_STRING) first — set BOTH,
        // same bytes: XStoreName for legacy WMs, the property for truth.
        let title_full = super::identity_title(&self.title);
        if let Ok(cname) = CString::new(title_full.as_str()) {
            XStoreName(self.d, self.win, cname.as_ptr());
        }
        let net_wm_name = XInternAtom(self.d, c"_NET_WM_NAME".as_ptr(), 0);
        let utf8_string = XInternAtom(self.d, c"UTF8_STRING".as_ptr(), 0);
        let tb = title_full.as_bytes();
        XChangeProperty(
            self.d,
            self.win,
            net_wm_name,
            utf8_string,
            8,
            0, // PropModeReplace
            tb.as_ptr(),
            tb.len() as c_int,
        );
        let mut protocols = [self.wm_delete];
        XSetWMProtocols(self.d, self.win, protocols.as_mut_ptr(), 1);
        // v85: surface the editor in front, like every slooper floating
        // window does on open. kwin's focus-steal prevention can otherwise
        // map the container BEHIND the main window and the user never sees
        // the "opened" window. Safe exactly here: decorate runs only AFTER
        // the editor proved itself — the bare-container-before-effEditOpen
        // rule (make_editor) is untouched.
        XRaiseWindow(self.d, self.win);
        // v36: does the plugin reflow when its window changes size?
        // `effEditCanSizeWindow` (VST2.4) is the vendor's word on it —
        // and if the answer is no, pin the frame to the editor rect so
        // dragging the border cannot expose the sentinel background (the
        // "blue background on resize" report). Old 2.3 plugins that
        // resize via raw ConfigureNotify keep the pre-v36 behavior only
        // when they also answer yes here.
        let (can, rect) = {
            let _loader = crate::vsthost::vst_loader_lock();
            let can = self
                .handle
                .dispatch(EFF_EDIT_CAN_SIZE, 0, 0, ptr::null_mut(), 0.0)
                != 0;
            (can, edit_rect(&self.handle))
        };
        self.fixed = if can {
            None
        } else {
            rect.filter(|(w, h)| *w >= 8 && *h >= 8)
        };
        if let Some(s) = self.fixed {
            lock_wm_size(self.d, self.win, Some(s));
        }
        XFlush(self.d);
    }

    /// `effEditClose`, destroy the container, release the display, mark
    /// retired. `refused` reports the death as an open failure so the UI
    /// drops to (or keeps) the slider panel.
    fn teardown(&mut self, refused: bool) {
        unsafe {
            // v22: final readback so the last gesture inside the plugin's
            // own GUI (within the last housekeeping tick) is persisted.
            // Skipped on refused teardowns — a watchdog-killed instance may
            // not survive parameter calls.
            if !refused {
                self.sync_cells();
            }
            if !self.d.is_null() {
                // v16: one pump tick faster for the whole app if this was
                // the last open editor (lets the idle tick take over).
                EDITORS_ACTIVE.fetch_sub(1, Ordering::Relaxed);
                {
                    let _loader = crate::vsthost::vst_loader_lock();
                    self.handle
                        .dispatch(EFF_EDIT_CLOSE, 0, 0, ptr::null_mut(), 0.0);
                }
                XDestroySubwindows(self.d, self.win);
                XDestroyWindow(self.d, self.win);
                XFlush(self.d);
                XCloseDisplay(self.d);
                self.d = ptr::null_mut();
            }
            self.shared.open_failed.store(refused, Ordering::SeqCst);
            self.shared.closed.store(true, Ordering::SeqCst);
            self.phase = Phase::Done;
        }
    }
}

impl Drop for Editor {
    fn drop(&mut self) {
        // Every retire path runs teardown() before removal from REG;
        // this is the belt for any path that forgets — never leak the
        // display, and never leave the container alive without an owner.
        if !matches!(self.phase, Phase::Done) {
            self.teardown(true);
        }
    }
}

// ------------------------------------------------------------ VST3 editors
//
// The sounding VST3 instance lives inside the `vst3-host` realtime
// runner, and the crate confines it to the processing thread — no editor
// API reaches it from the UI side. So the editor hosts a SHADOW instance:
// the same plugin loaded again on the GUI thread, never processing audio,
// primed with the live parameter cells' current values. Every gesture the
// plugin's own UI reports (IComponentHandler::performEdit, drained via
// `get_parameter_changes`) is written into the SAME `VstParams` cell the
// sliders and automation write — generation bump, RT pick-up, sound
// changes: the identical path a slider move takes. Reverse sync (RT
// automation moving the open GUI's knobs) is deliberately out of scope
// for v0.12; docs/PLUGINS.md says so.

struct Editor3 {
    /// The shadow instance, owned by the GUI thread. `Option` so
    /// teardown can retire it under the loader lock exactly once.
    plugin: Option<vst3_host::Plugin>,
    /// A refused seed permits parameter edits, but never a replacement chunk.
    state_untrusted: bool,
    /// v36: `Some(size)` while the WM frame is pinned (the view reported
    /// `canResize == false`, or a plugin-side request pinned it). Same
    /// contract as the VST2 editor's field.
    fixed: Option<(i32, i32)>,
    /// VST3 parameter ids in `VstParams`-cell order: cell index =
    /// position, value = id (`performEdit` reports ids).
    ids: Vec<u32>,
    /// v233 (OPT-R2 sweep #3): `id → cell` index of `ids`, built once
    /// here — `ids` never changes after construction. Vendor UIs dump
    /// their whole parameter model through `performEdit` (preset load,
    /// init broadcasts), and the old per-edit `position()` scan made
    /// such a batch O(N²) (N ≤ VST_MAX_PARAMS) on the shared pump
    /// thread, stalling every open editor.
    id_cells: std::collections::HashMap<u32, usize>,
    params: Arc<crate::vsthost::VstParams>,
    /// Load-time sample rate for the teardown state flush (see
    /// `teardown`): host-applied values only enter a plugin's
    /// serializable state once it has run audio with them.
    sr: u32,
    d: *mut Display,
    win: XWindow,
    title: String,
    wm_protocols: Atom,
    wm_delete: Atom,
    phase: Phase,
    shared: Shared,
    dbg: bool,
    created: Instant,
    house: Instant,
    dead_ticks: u32,
    cursor: CursorGuard,
    /// v20/v221: harvest gate — sticky "the user demonstrably edited
    /// through this shadow" verdict (performEdit reached us, the plugin
    /// raised restartComponent, a model-sync diff, host injection) gating
    /// the teardown harvest, PLUS the edge-triggered, quiescence-gated
    /// periodic save_state (v221: this was a bare sticky bool, so the
    /// first touch serialized the FULL state every 500 ms forever).
    /// See [`super::HarvestGate`].
    harvest: super::HarvestGate,
    /// Cell-order writability mirror of `ids` (from `descs`): only
    /// writable parameters take part in the v24 model-sync and its
    /// edited set — read-only readouts (meters, GR) must never be
    /// pushed back into the sound.
    writable: Vec<bool>,
    /// v24: last observed shadow-model value per cell (see `step`'s
    /// model-sync). Diffs against this are edits INSIDE the plugin.
    shadow_last: Vec<f32>,
    /// v24: the parameter ids this shadow has actually seen move
    /// (reported by the UI, injected, or model-diffed). The harvested
    /// patch carries ONLY these: whole-model patches replanted resting
    /// MIDI-CC/bender values on reopen and silenced the synth (the v23
    /// "no sound until swapped out and back" regression).
    edited: std::collections::HashSet<u32>,
    /// Model-sync beat (finer than [`HOUSEKEEPING`]: half a second of
    /// lag on every knob would read as "only updates when closed").
    sync: Instant,
}

/// Open a VST3 plugin's own editor window. Mirrors [`open_editor`] exactly
/// from the caller's side — same handle type, same verified-paint rule
/// (nothing appears within ~3 s means refused: container destroyed,
/// `open_failed` set, honest slider-less status), same WM-close behaviour,
/// same GUI-thread ownership. `initial` carries (id, normalized value)
/// pairs copied from the sounding instance's parameter cells; `ids` is the
/// cell-order id list used to route the plugin's edits back.
#[allow(clippy::too_many_arguments)] // (path, title, sr, seed, state) + (ids, writable, cells) — the editor's full identity, one per slot
pub fn open_vst3_editor(
    path: &str,
    title: &str,
    sample_rate: u32,
    initial: Vec<(u32, f64)>,
    state: Option<Vec<u8>>,
    ids: Vec<u32>,
    writable: Vec<bool>,
    params: Arc<crate::vsthost::VstParams>,
) -> Result<EditorWindow, String> {
    if !x11_available() {
        return Err("no X11 display (VST3 editors need X11/XWayland)".into());
    }
    let shared = Shared::new();
    let title = title.to_string();
    let identity = title.clone(); // v85: same reason as open_editor
    let path_h = path.to_string();
    let path_j = path.to_string();
    let s2 = shared.clone();
    // v270 (card t_36d000e8): queued, never awaited — see `open_editor`.
    // The shadow-instance creation (dlopen + initialize + the verify
    // state machine) used to block the caller for its whole duration;
    // the handle now returns immediately and the GUI thread's job carries
    // the verdict through the shared flags.
    crate::vsthost::post(move || {
        REG3.with(|reg| {
            // SAFETY: runs on the GUI thread, the sole owner of all
            // editor state (see module docs).
            if let Some(e) = unsafe {
                make_editor3(
                    path_j,
                    title,
                    sample_rate,
                    initial,
                    state,
                    ids,
                    writable,
                    params,
                    s2,
                )
            } {
                reg.borrow_mut().push(e);
            }
        });
    });
    Ok(EditorWindow {
        path: path_h,
        identity,
        stop: shared.stop.clone(),
        closed: shared.closed.clone(),
        open_failed: shared.open_failed.clone(),
        painted: shared.painted.clone(),
        children: shared.children.clone(),
        width: shared.width.clone(),
        height: shared.height.clone(),
        xid: shared.xid.clone(),
        state: shared.state.clone(),
        params: shared.params.clone(),
    })
}

thread_local! {
    static REG3: std::cell::RefCell<Vec<Editor3>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Test/automation hook: inject a parameter edit into the live VST3
/// shadow editor owning container `xid`, exactly what the plugin's own
/// UI produces when the user drags a knob: the shadow model updates
/// (harvest at teardown rides it) and the shared cell mirror moves with
/// a generation bump (the live sound follows, like a slider). The edit
/// is applied on the shared VST GUI thread (that is where the editor
/// registry lives), so observe the effect through the cells with a
/// short retry loop (the caller watches the cells).
pub fn inject_shadow_edit(xid: u64, cell: usize, v: f32) {
    crate::vsthost::post(move || {
        REG3.with(|reg| {
            for e in reg.borrow_mut().iter_mut() {
                if e.shared.xid.load(Ordering::SeqCst) as u64 == xid {
                    let _ = e.inject_edit(cell, v);
                }
            }
        });
    })
}

/// Test hook (v24): change the shadow MODEL for cell `cell` and write
/// NOTHING else — exactly what a vendor UI that never reports (Surge XT,
/// Overtonium) does to its own instance. The model-sync must notice and
/// carry the edit into the cells on its own; if a test passes with this
/// but not `inject_shadow_edit`, the sync is working.
pub fn mutate_shadow_model(xid: u64, cell: usize, v: f32) {
    crate::vsthost::post(move || {
        REG3.with(|reg| {
            for e in reg.borrow_mut().iter_mut() {
                if e.shared.xid.load(Ordering::SeqCst) as u64 == xid {
                    if let (Some(p), Some(&id)) = (e.plugin.as_mut(), e.ids.get(cell)) {
                        let _ = p.set_parameter(id, v as f64);
                    }
                }
            }
        });
    })
}

/// Advance every open VST3 editor one step; called by `pump_editors` on
/// the shared GUI-thread cadence — `service_run_loop` IS the VST3 editor's
/// idle pump (timers + X fds registered with the host frame).
fn pump_vst3_editors() {
    REG3.with(|reg| {
        let mut eds = reg.borrow_mut();
        for e in eds.iter_mut() {
            if e.shared.stop.load(Ordering::SeqCst) {
                if !matches!(e.phase, Phase::Done) {
                    e.teardown(false);
                }
                continue;
            }
            e.step();
        }
        eds.retain(|e| !matches!(e.phase, Phase::Done));
    });
}

/// Load the shadow instance, size and map a BARE container (the VST2 rule
/// applies to every plugin toolkit we have measured: WM property requests
/// before the attach break child-window mapping), attach the editor view,
/// and hand back the state machine. `None` retires with the failure flags
/// already set on `shared`.
#[allow(clippy::too_many_arguments)] // one bundle per editor: paths, state, param rings
unsafe fn make_editor3(
    path: String,
    title: String,
    sample_rate: u32,
    initial: Vec<(u32, f64)>,
    state: Option<Vec<u8>>,
    ids: Vec<u32>,
    writable: Vec<bool>,
    params: Arc<crate::vsthost::VstParams>,
    shared: Shared,
) -> Option<Editor3> {
    install_x_error_handler();
    let d = XOpenDisplay(ptr::null());
    if d.is_null() {
        shared.open_failed.store(true, Ordering::SeqCst);
        shared.closed.store(true, Ordering::SeqCst);
        return None;
    }
    let fail = |d: *mut Display, win: Option<XWindow>| -> Option<Editor3> {
        if let Some(w) = win {
            XDestroySubwindows(d, w);
            XDestroyWindow(d, w);
        }
        XCloseDisplay(d);
        shared.open_failed.store(true, Ordering::SeqCst);
        shared.closed.store(true, Ordering::SeqCst);
        None
    };
    // Shadow instantiation runs under the process-wide loader lock, on
    // the GUI thread — the same discipline as every other plugin load
    // (unsynchronized toolkit globals).
    let mut plugin = {
        let _loader = crate::vsthost::vst_loader_lock();
        match vst3_host::simple::load_plugin_with_settings(
            &path,
            sample_rate as f64,
            crate::vsthost::VST_BLOCK,
        ) {
            Ok(p) => p,
            Err(e) => {
                if std::env::var_os("SLOOPER_VSTEDIT_DEBUG").is_some() {
                    eprintln!("[vstedit3] {title}: shadow load failed: {e}");
                }
                return fail(d, None);
            }
        }
    };
    // Restore the sounding chunk first, then layer the live cells on top.
    let state_untrusted = super::restore_shadow_state(&mut plugin, state.as_deref(), &title);
    // Prime from the sounding instance BEFORE the view exists, so the
    // editor paints its real current state, and adopt the preferred size.
    for (id, v) in &initial {
        let _ = plugin.set_parameter(*id, *v);
    }
    let (w0, h0) = plugin.get_editor_size().unwrap_or((720, 480));
    let (w0, h0) = (w0.clamp(200, 3840), h0.clamp(150, 2160));
    // The container opens at exactly this size — publish it now; the
    // Live phase keeps it honest against the attached view.
    shared.width.store(w0, Ordering::SeqCst);
    shared.height.store(h0, Ordering::SeqCst);
    let root = root_window(d);
    // v24: the crash-guard probe NEVER shows a window. The container is
    // created unmapped and override-redirect: the plugin still creates
    // and attaches its view child (that is what runs findDisplays / the
    // toolkit bootstrap the guard exists to catch — ADLplug's SIGSEGV),
    // but a child of an unmapped parent can never reach the screen.
    // Position tricks are useless here: this Xwayland recenters every
    // window on-screen regardless of coordinates or redirect flag
    // (measured, v24). Normal opens map the container right after.
    let win = XCreateSimpleWindow(d, root, 0, 0, w0, h0, 0, CONTAINER_BG, CONTAINER_BG);
    if probe_mode() {
        hide_from_wm(d, win);
    }
    shared.xid.store(win as usize, Ordering::SeqCst);
    let wm_delete = XInternAtom(d, c"WM_DELETE_WINDOW".as_ptr(), 0);
    let wm_protocols = XInternAtom(d, c"WM_PROTOCOLS".as_ptr(), 0);
    if !probe_mode() {
        XMapWindow(d, win);
    }
    XSync(d, 0);
    {
        let _loader = crate::vsthost::vst_loader_lock();
        if let Err(e) = plugin.open_editor(vst3_host::WindowHandle::from_x11(win as u32)) {
            if std::env::var_os("SLOOPER_VSTEDIT_DEBUG").is_some() {
                eprintln!("[vstedit3] {title}: open_editor refused: {e}");
            }
            return fail(d, Some(win));
        }
    }
    let dbg = std::env::var_os("SLOOPER_VSTEDIT_DEBUG").is_some();
    if dbg {
        eprintln!("[vstedit3] {title}: view attached to {win:#x} ({w0}x{h0})");
    }
    EDITORS_ACTIVE.fetch_add(1, Ordering::Relaxed);
    let id_cells = id_cell_index(&ids);
    Some(Editor3 {
        plugin: Some(plugin),
        state_untrusted,
        fixed: None,
        ids,
        id_cells,
        params,
        sr: sample_rate,
        d,
        win,
        title,
        wm_protocols,
        wm_delete,
        phase: Phase::Verify { it: 0 },
        shared,
        dbg,
        created: Instant::now(),
        house: Instant::now(),
        dead_ticks: 0,
        cursor: CursorGuard::new(),
        harvest: super::HarvestGate::new(),
        writable,
        shadow_last: Vec::new(),
        edited: std::collections::HashSet::new(),
        sync: Instant::now(),
    })
}

impl Editor3 {
    /// One pump: X events, `service_run_loop`, editor→host parameter
    /// drain, size tracking.
    fn step(&mut self) {
        unsafe {
            let Some(plugin) = self.plugin.as_mut() else {
                self.teardown(true);
                return;
            };
            match self.phase {
                Phase::Done => {}
                Phase::Verify { it } => {
                    let mut _resized = None;
                    if drain_events(
                        self.d,
                        self.win,
                        self.wm_protocols,
                        self.wm_delete,
                        &mut _resized,
                    ) {
                        self.teardown(false);
                        return;
                    }
                    plugin.service_run_loop();
                    {
                        let edits = plugin.get_parameter_changes();
                        if !edits.is_empty() {
                            self.edited.extend(edits.iter().map(|(id, _)| *id));
                            route_param_edits3(edits, &self.id_cells, &self.params);
                            self.harvest.mark_edit();
                        }
                    }
                    // Steinberg's X11 view creates a real child window;
                    // the same live-child / painted-pixel verdict as VST2.
                    let child_live = first_sized_child(self.d, self.win)
                        .is_some_and(|(k, w, h)| w >= 8 && h >= 8 && is_viewable(self.d, k));
                    let px = container_painted(self.d, self.win);
                    if self.dbg && (it < 3 || it % 10 == 0) {
                        let (kid, w, h) = first_sized_child(self.d, self.win).unwrap_or((0, 0, 0));
                        eprintln!(
                            "[vstedit3] verify {it}: child=({kid:x} {w}x{h}) px={px} live={child_live}"
                        );
                    }
                    if child_live || px {
                        // Views sometimes only commit their real rect once
                        // mapped: take the attached size before the borrow
                        // of the plugin is dropped for decorate/resize.
                        let attached = match plugin.attached_editor_size() {
                            Ok(Some((w, h))) if w > 0 && h > 0 => Some((w, h)),
                            _ => None,
                        };
                        // v36: query the view's resize stance BEFORE the
                        // `self.decorate()` borrow (plugin is borrowed
                        // mutably until teardown).
                        let can_resize = plugin.attached_editor_can_resize();
                        self.shared.painted.store(true, Ordering::SeqCst);
                        self.decorate();
                        // v36: pin the frame when the view itself says it
                        // cannot resize (size-constraint query). `None` /
                        // unknown = conservative: leave the frame free,
                        // exactly the pre-v36 behavior.
                        self.fixed = match (can_resize, attached) {
                            (Some(false), Some((w, h))) => Some((w, h)),
                            _ => None,
                        };
                        if let Some(s) = self.fixed {
                            lock_wm_size(self.d, self.win, Some(s));
                        }
                        self.phase = match attached {
                            Some((w, h)) => {
                                self.shared.width.store(w, Ordering::SeqCst);
                                self.shared.height.store(h, Ordering::SeqCst);
                                XResizeWindow(self.d, self.win, w, h);
                                Phase::Live {
                                    last_size: (w, h),
                                    last_container: (0, 0),
                                }
                            }
                            None => Phase::Live {
                                last_size: (0, 0),
                                last_container: (0, 0),
                            },
                        };
                        return;
                    }
                    if self.created.elapsed() >= VERIFY_PATIENCE {
                        self.teardown(true);
                    } else {
                        self.phase = Phase::Verify { it: it + 1 };
                    }
                }
                Phase::Live {
                    ref mut last_size,
                    ref mut last_container,
                } => {
                    let mut resized = None;
                    if drain_events(
                        self.d,
                        self.win,
                        self.wm_protocols,
                        self.wm_delete,
                        &mut resized,
                    ) {
                        self.teardown(false);
                        return;
                    }
                    self.cursor.tick(self.d, self.win);
                    // The VST3 message pump: this IS the editor's idle
                    // service (timers + registered X fds), and the edit
                    // drain is the slider path back into the sound.
                    plugin.service_run_loop();
                    {
                        let edits = plugin.get_parameter_changes();
                        if !edits.is_empty() {
                            self.edited.extend(edits.iter().map(|(id, _)| *id));
                            route_param_edits3(edits, &self.id_cells, &self.params);
                            self.harvest.mark_edit();
                        }
                    }
                    // v24 model-sync: vendor UIs that mutate their own
                    // instance instead of reporting (Surge XT, Overtonium:
                    // their toolkits drive the controller/processor pair
                    // directly and never call performEdit) still change
                    // the SOUND live — diff the shadow's own model against
                    // its last beat and push what moved into the cells.
                    // The same diff feeds `edited`, so the harvested patch
                    // covers exactly what changed and nothing resting.
                    if self.sync.elapsed() >= MODEL_SYNC {
                        self.sync = Instant::now();
                        if let Ok(model) = plugin.get_parameters() {
                            let mut touched = false;
                            if self.shadow_last.len() != model.len() {
                                // first beat (or the plugin renumbered):
                                // baseline without pushing — the baseline
                                // IS the seeded state, pushing it would
                                // stomp cells with the plugin's defaults.
                                self.shadow_last = model.iter().map(|x| x.value as f32).collect();
                            } else {
                                for (k, pm) in model.iter().enumerate() {
                                    let v = pm.value as f32;
                                    if (self.shadow_last[k] - v).abs() <= 1.0 / 8192.0 {
                                        continue;
                                    }
                                    self.shadow_last[k] = v;
                                    if self.writable.get(k).copied().unwrap_or(false) {
                                        if let Some(&id) = self.ids.get(k) {
                                            self.edited.insert(id);
                                            self.params.set(k, v);
                                            touched = true;
                                        }
                                    }
                                }
                            }
                            if touched {
                                self.harvest.mark_edit();
                            }
                        }
                    }
                    // The plugin may request a size change (e.g. the
                    // view only commits its real rect once mapped).
                    if let Some((w, h)) = plugin.take_editor_resize_request() {
                        if w > 0 && h > 0 {
                            XResizeWindow(self.d, self.win, w, h);
                            // v36: a pinned view whose PLUGIN chose the
                            // new size re-pins to it.
                            if self.fixed.is_some() {
                                self.fixed = Some((w, h));
                                lock_wm_size(self.d, self.win, Some((w, h)));
                            }
                        }
                    }
                    // The window manager resized our frame: ask the view
                    // to relayout into it (R1b parity with VST2).
                    if let Some((w, h)) = resized {
                        // v36: pinned view — snap a slipped WM resize back
                        // instead of telling the view to relayout into a
                        // size it refused.
                        if let Some((fw, fh)) = self.fixed {
                            if (w as i32, h as i32) != (fw, fh) {
                                XResizeWindow(self.d, self.win, fw, fh);
                                XFlush(self.d);
                            }
                        } else if (w, h) != *last_container && w >= 8 && h >= 8 {
                            *last_container = (w, h);
                            let _ = plugin.resize_editor(w as i32, h as i32);
                        }
                    }
                    // Housekeeping on a timer (v16, VST2 parity): the
                    // watchdog and view-size tracking are not per-step
                    // operations.
                    if self.house.elapsed() >= HOUSEKEEPING {
                        self.house = Instant::now();
                        // v22: real-time persistence — a plugin that has
                        // been touched hands its chunk to the host on a
                        // housekeeping beat, not only at teardown, so
                        // closing/killing/crashing can no longer lose the
                        // settings the user just made.
                        //
                        // v221: the beat is edge-triggered + quiescence-
                        // gated (HarvestGate), NOT every beat: one save
                        // per change-quiet-period. The sticky pre-v221
                        // gate serialized the FULL state (MBs for
                        // sampler-class plugins, fresh Vec per beat) on
                        // the shared vst2-gui pump every 500 ms after a
                        // single touch — starving every editor. Crash
                        // loss is now <= QUIESCE + one beat; normal close
                        // is covered by the teardown harvest either way.
                        //
                        // CHUNK-ONLY here (no silent-block flush): the
                        // shadow has NO processing layout — a JUCE synth
                        // (v17 pin) asserts inside processBlock when the
                        // flush runs mid-life, and the flush only matters
                        // for host-set params, which (a) the teardown
                        // flush still covers in full and (b) the cell
                        // mirror persists separately anyway.
                        if !self.state_untrusted && self.harvest.due() {
                            if let Ok(bytes) = plugin.save_state() {
                                if let Ok(mut cell) = self.shared.state.lock() {
                                    *cell = Some(bytes);
                                }
                                self.harvest.commit();
                            }
                        }
                        // v20: a plugin that changes patch data WITHOUT
                        // broadcasting performEdits (preset reload) still
                        // announces itself through restartComponent.
                        if !plugin.take_restart_flags().is_empty() {
                            self.harvest.mark_edit();
                        }
                        let kids = count_children_local(self.d, self.win);
                        self.shared.children.store(kids, Ordering::SeqCst);
                        let alive = first_sized_child(self.d, self.win)
                            .is_some_and(|(k, w, h)| w >= 8 && h >= 8 && is_viewable(self.d, k))
                            || container_painted(self.d, self.win);
                        self.dead_ticks = if alive { 0 } else { self.dead_ticks + 1 };
                        if self.dead_ticks > DEAD_TICKS_PATIENCE {
                            self.teardown(true);
                            return;
                        }
                        // Track the view size; keep the container to it.
                        if let Ok(Some((w, h))) = plugin.attached_editor_size() {
                            if w > 0 && h > 0 {
                                self.shared.width.store(w, Ordering::SeqCst);
                                self.shared.height.store(h, Ordering::SeqCst);
                                if (w, h) != *last_size {
                                    *last_size = (w, h);
                                    XResizeWindow(self.d, self.win, w, h);
                                    // v36: re-pin a fixed view that
                                    // changed its own size (preset etc).
                                    if self.fixed.is_some() {
                                        self.fixed = Some((w, h));
                                        lock_wm_size(self.d, self.win, Some((w, h)));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    /// Name + WM close protocol + event selection — only after the view
    /// proved itself (see the bare-container rule in `make_editor3`).
    unsafe fn decorate(&mut self) {
        XSelectInput(
            self.d,
            self.win,
            STRUCTURE_NOTIFY_MASK | KEY_PRESS_MASK | KEY_RELEASE_MASK | FOCUS_CHANGE_MASK,
        );
        // v85: identity title — _NET_WM_NAME (UTF-8) + WM_NAME (legacy),
        // identical bytes (see the VST2 `decorate` note).
        let title_full = super::identity_title(&self.title);
        if let Ok(cname) = CString::new(title_full.as_str()) {
            XStoreName(self.d, self.win, cname.as_ptr());
        }
        let net_wm_name = XInternAtom(self.d, c"_NET_WM_NAME".as_ptr(), 0);
        let utf8_string = XInternAtom(self.d, c"UTF8_STRING".as_ptr(), 0);
        let tb = title_full.as_bytes();
        XChangeProperty(
            self.d,
            self.win,
            net_wm_name,
            utf8_string,
            8,
            0,
            tb.as_ptr(),
            tb.len() as c_int,
        );
        let mut protocols = [self.wm_delete];
        XSetWMProtocols(self.d, self.win, protocols.as_mut_ptr(), 1);
        // v85: front-on-open parity (see the VST2 `decorate` note).
        XRaiseWindow(self.d, self.win);
        XFlush(self.d);
    }

    /// Flush trusted state through silent audio before saving (v20): some
    /// plugins do not include host-set parameter values until processing.
    fn save_harvest_chunk(
        p: &mut vst3_host::Plugin,
        sr: u32,
        dbg: bool,
        title: &str,
    ) -> Option<Vec<u8>> {
        // v20 PROBE FACT (v20_chunkdiff example): host-set parameter values
        // are NOT part of a plugin's serializable state until the plugin
        // has actually RUN audio with them — wolf-shaper and 3BandEQ wrote
        // byte-identical chunks until one silent block ran (DPF's isLive
        // deferral; the same pattern the VST3 SDK teaches). The shadow
        // never processes during its life, so push a few silent blocks
        // through NOW, otherwise the chunk would lag every knob the user
        // moved and rebuilding from it could UNDO edits.
        if let Err(e) = p.start_processing() {
            if dbg {
                eprintln!("[vstedit3] {title}: state-flush start failed: {e}");
            }
        } else {
            let ch = p.output_channel_count().max(1);
            let mut bufs = vst3_host::audio::AudioBuffers::new(
                ch,
                ch,
                crate::vsthost::VST_BLOCK,
                sr.max(1) as f64,
            );
            for _ in 0..4 {
                if p.process_audio(&mut bufs).is_err() {
                    break;
                }
            }
            let _ = p.stop_processing();
        }
        match p.save_state() {
            Ok(bytes) => Some(bytes),
            Err(e) => {
                if dbg {
                    eprintln!("[vstedit3] {title}: save_state failed: {e}");
                }
                None
            }
        }
    }

    /// Harvest on close even if the live snapshot already ran (v221).
    /// A refused shadow can hand off edited parameters, never its chunk.
    fn harvest(&mut self) {
        if !self.harvest.is_changed() {
            return;
        }
        if let Some(p) = self.plugin.as_mut() {
            let bytes = if self.state_untrusted {
                None
            } else {
                Self::save_harvest_chunk(p, self.sr, self.dbg, &self.title)
            };
            if bytes.is_none() && !self.state_untrusted {
                return; // preserve the last live snapshot if a trusted save fails
            }
            let all = p.get_parameters().ok().map(|v| v.into_iter().map(|x| (x.id, x.value)));
            super::commit_harvest(&self.shared.state, &self.shared.params, bytes, all, &self.edited);
        }
    }

    /// Backing for [`inject_shadow_edit`]: set the shadow model parameter
    /// for cell `cell` and mirror it into the shared cells (the identical
    /// route a plugin-UI `performEdit` takes through the edit drain), and
    /// record the id as edited so it lands in the harvested patch.
    fn inject_edit(&mut self, cell: usize, v: f32) -> bool {
        let Some(id) = self.ids.get(cell).copied() else {
            return false;
        };
        let ok = match self.plugin.as_mut() {
            Some(p) => p.set_parameter(id, v as f64).is_ok(),
            None => false,
        };
        if ok {
            self.harvest.mark_edit();
            self.edited.insert(id);
            if let Some(slot) = self.shadow_last.get_mut(cell) {
                *slot = v;
            }
            self.params.set(cell, v);
        }
        ok
    }

    /// Detach the view, retire the shadow instance under the loader lock,
    /// destroy the container, mark the handle retired.
    fn teardown(&mut self, refused: bool) {
        unsafe {
            // v20: harvest BEFORE anything is torn down (see `harvest`).
            self.harvest();
            // View first, plugin second — close_editor must run before
            // the instance tears down.
            let plugin = self.plugin.take();
            if let Some(mut p) = plugin {
                {
                    let _loader = crate::vsthost::vst_loader_lock();
                    let _ = p.close_editor();
                }
                // Plugin drop tears the instance down; keep it on this
                // thread under the loader lock like every other teardown.
                drop(p);
            }
            if !self.d.is_null() {
                EDITORS_ACTIVE.fetch_sub(1, Ordering::Relaxed);
                XDestroySubwindows(self.d, self.win);
                XDestroyWindow(self.d, self.win);
                XFlush(self.d);
                XCloseDisplay(self.d);
                self.d = ptr::null_mut();
            }
            self.shared.open_failed.store(refused, Ordering::SeqCst);
            self.shared.closed.store(true, Ordering::SeqCst);
            self.phase = Phase::Done;
        }
    }
}

impl Drop for Editor3 {
    fn drop(&mut self) {
        if !matches!(self.phase, Phase::Done) {
            self.teardown(true);
        }
    }
}

// ---------------------------------------------------------------- CLAP editors
//
// v259 (card t_de9809a4, amends the v34 window-less doctrine): the CLAP
// backend's own editor window. STRUCTURALLY THE VST2 `Editor` — same
// container lifecycle (bare map → plugin reparents its child → verified
// paint → decorate → live pump), same dead-editor watchdog — on the
// SOUNDING instance through `claphost::GuiCtl` (the CLAP spec hosts the
// gui on the live instance; unlike VST3 there is no shadow). What CLAP
// has that VST2 lacks replaces `effEditIdle`:
//  * a housekeeping beat pulls `params.get_value` into the shared cells
//    (the plugin's model is truth for gestures made inside its GUI),
//  * the `clap_host_gui` requests (request_resize / request_show /
//    request_hide / closed) drain from the entry's HostSlot every step,
//  * plugin-side resize honors `can_resize`; a plugin that cannot reflow
//    gets the v36 WM-size pin (the blue-sentinel family).
// Every plugin call is ffiguarded + loader-locked at create/teardown.

struct EditorClap {
    gui: crate::claphost::GuiCtl,
    /// Per-entry plugin→host sink (v259 GuiSlot): drained every step.
    slot: std::sync::Arc<crate::claphost::HostSlot>,
    /// v36 pin family: `Some(size)` while the WM frame is pinned because
    /// the plugin answered `can_resize == false` (or pinned itself).
    fixed: Option<(i32, i32)>,
    cells: Arc<crate::vsthost::VstParams>,
    pull: super::PullBudget,
    ncell: usize,
    d: *mut Display,
    win: XWindow,
    title: String,
    wm_protocols: Atom,
    wm_delete: Atom,
    phase: Phase,
    shared: Shared,
    dbg: bool,
    created: Instant,
    house: Instant,
    dead_ticks: u32,
    cursor: CursorGuard,
}

/// Size a BARE container, then run the CLAP gui handshake ON the live
/// instance under the loader lock: `create(api, embedded)` → `get_size`
/// → `set_parent(container)` → `show()`. `None` retires with the failure
/// flags set (honest parameter-window fallback, doctrine unchanged).
unsafe fn make_editor_clap(req: ClapEditorReq, shared: Shared) -> Option<EditorClap> {
    install_x_error_handler();
    let d = XOpenDisplay(ptr::null());
    if d.is_null() {
        shared.open_failed.store(true, Ordering::SeqCst);
        shared.closed.store(true, Ordering::SeqCst);
        return None;
    }
    let fail = |d: *mut Display, win: Option<XWindow>| -> Option<EditorClap> {
        if let Some(w) = win {
            XDestroySubwindows(d, w);
            XDestroyWindow(d, w);
        }
        XCloseDisplay(d);
        shared.open_failed.store(true, Ordering::SeqCst);
        shared.closed.store(true, Ordering::SeqCst);
        None
    };
    let root = root_window(d);
    // Seed size + sentinel background: identical to the VST2/VST3 rule —
    // the pixel probe must tell "plugin drew here" from "empty furniture",
    // and the container is mapped BARE (decoration waits for `decorate`).
    let win = XCreateSimpleWindow(d, root, 0, 0, 640, 420, 0, CONTAINER_BG, CONTAINER_BG);
    if probe_mode() {
        hide_from_wm(d, win);
    }
    shared.xid.store(win as usize, Ordering::SeqCst);
    let wm_delete = XInternAtom(d, c"WM_DELETE_WINDOW".as_ptr(), 0);
    let wm_protocols = XInternAtom(d, c"WM_PROTOCOLS".as_ptr(), 0);
    if !probe_mode() || std::env::var_os("SLOOPER_VSTEDIT_KEEP").is_some() {
        XMapWindow(d, win);
    }
    XSync(d, 0);
    let dbg = std::env::var_os("SLOOPER_VSTEDIT_DEBUG").is_some();
    let title = req.title.clone();
    // v259 hard rule: the whole plugin-side gui handshake runs under
    // vst_loader_lock (toolkit GUI bootstrap touches process-global
    // state) and inside ffiguard per call (GuiCtl methods).
    eprintln!("[v259probe] win={win:x} pre-create");
    let opened = {
        let _loader = crate::vsthost::vst_loader_lock();
        req.gui.create()
    };
    eprintln!("[v259probe] post-create opened={opened}");
    if dbg {
        eprintln!("[vstedit-clap] {title}: gui.create -> {opened}");
    }
    if !opened {
        return fail(d, Some(win));
    }
    let (w0, h0) = {
        let _loader = crate::vsthost::vst_loader_lock();
        req.gui.get_size().unwrap_or((640, 420))
    };
    let (w0, h0) = (w0.max(8) as i32, h0.max(8) as i32);
    XResizeWindow(d, win, w0, h0);
    shared.width.store(w0, Ordering::SeqCst);
    shared.height.store(h0, Ordering::SeqCst);
    let mut e = EditorClap {
        gui: req.gui,
        slot: req.host_slot,
        fixed: None,
        cells: req.cells,
        pull: super::PullBudget::new(),
        ncell: req.ncell,
        d,
        win,
        title: title.clone(),
        wm_protocols,
        wm_delete,
        phase: Phase::Verify { it: 0 },
        shared,
        dbg,
        created: Instant::now(),
        house: Instant::now(),
        dead_ticks: 0,
        cursor: CursorGuard::new(),
    };
    let (parented, shown, can) = {
        let _loader = crate::vsthost::vst_loader_lock();
        let parented = e.gui.set_parent(win as usize);
        eprintln!("[v259probe] set_parent={parented}");
        let shown = parented && e.gui.show();
        let can = parented && e.gui.can_resize();
        (parented, shown, can)
    };
    if super::clap_embed_refused(parented, shown) {
        if dbg {
            eprintln!("[vstedit-clap] {title}: set_parent={parented} show={shown} — refused");
        }
        // Retire the half-built session cleanly: gui contract, window,
        // then Done flags BEFORE the EditorClap drop (a Drop teardown
        // would touch the closed display and underflow EDITORS_ACTIVE).
        {
            let _loader = crate::vsthost::vst_loader_lock();
            e.gui.hide();
            e.gui.destroy();
        }
        XDestroySubwindows(d, win);
        XDestroyWindow(d, win);
        XFlush(d);
        XCloseDisplay(d);
        e.shared.open_failed.store(true, Ordering::SeqCst);
        e.shared.closed.store(true, Ordering::SeqCst);
        e.phase = Phase::Done;
        e.d = ptr::null_mut();
        return None;
    }
    // v263 (card t_b71497b9): a lying show() after a LIVE embed is not a
    // refusal (see `clap_embed_refused`) — the Verify watchdog decides.
    if parented && !shown && dbg {
        eprintln!("[vstedit-clap] {title}: show()=false after set_parent=true — kept, verify decides");
    }
    // v36 blue-sentinel family: a plugin that cannot reflow gets the WM
    // frame pinned to its initial size so dragging cannot expose the
    // sentinel background.
    if !can {
        e.fixed = Some((w0, h0));
        lock_wm_size(d, win, Some((w0, h0)));
    }
    EDITORS_ACTIVE.fetch_add(1, Ordering::Relaxed);
    CLAP_EDITORS_ACTIVE.fetch_add(1, Ordering::Relaxed);
    Some(e)
}

impl EditorClap {
    fn step(&mut self) {
        unsafe {
            match self.phase {
                Phase::Done => {}
                Phase::Verify { it } => {
                    let mut _resized = None;
                    if drain_events(
                        self.d,
                        self.win,
                        self.wm_protocols,
                        self.wm_delete,
                        &mut _resized,
                    ) {
                        self.teardown(false);
                        return;
                    }
                    // Plugin asked to close / destroyed its gui already.
                    let c = self.slot.gui.closed.swap(0, Ordering::SeqCst);
                    if c != 0 {
                        self.teardown_with(false, c == 2);
                        return;
                    }
                    // Same verified-paint doctrine as VST2/VST3: a live
                    // mapped sized child OR real pixels over the sentinel.
                    let child_live = first_sized_child(self.d, self.win)
                        .is_some_and(|(k, w, h)| w >= 8 && h >= 8 && is_viewable(self.d, k));
                    if !child_live {
                        // v259: child there but unmapped = the plugin is
                        // waiting for the XEmbed handshake; re-send it
                        // (cheap + idempotent) until the child maps.
                        self.xembed_handshake();
                    }
                    let px = container_painted(self.d, self.win);
                    if self.dbg && (it < 3 || it % 10 == 0) {
                        let (kid, w, h) = first_sized_child(self.d, self.win).unwrap_or((0, 0, 0));
                        eprintln!(
                            "[vstedit-clap] verify {it}: child=({kid:x} {w}x{h}) px={px} live={child_live}"
                        );
                    }
                    if child_live || px {
                        self.shared.painted.store(true, Ordering::SeqCst);
                        self.decorate();
                        self.phase = Phase::Live {
                            last_size: (0, 0),
                            last_container: (0, 0),
                        };
                        return;
                    }
                    if self.created.elapsed() >= VERIFY_PATIENCE {
                        self.teardown(true);
                    } else {
                        self.phase = Phase::Verify { it: it + 1 };
                    }
                }
                Phase::Live {
                    ref mut last_size,
                    ref mut last_container,
                } => {
                    let mut resized = None;
                    if drain_events(
                        self.d,
                        self.win,
                        self.wm_protocols,
                        self.wm_delete,
                        &mut resized,
                    ) {
                        self.teardown(false);
                        return;
                    }
                    self.cursor.tick(self.d, self.win);
                    // clap_host_gui requests (thread-safe sink, drained
                    // here on the GUI thread — see claphost::GuiSlot).
                    let c = self.slot.gui.closed.swap(0, Ordering::SeqCst);
                    if c != 0 {
                        // closed(was_destroyed): code 2 means the plugin
                        // already destroyed the gui — the host must NOT
                        // destroy it again (double-destroy kills JUCE).
                        self.teardown_with(false, c == 2);
                        return;
                    }
                    if self.slot.gui.req_hide.swap(false, Ordering::SeqCst) {
                        // "hide" in slooper's model = retire the window
                        // (a re-open recreates it; VST2 close behaves the
                        // same — no hidden-but-alive editor states).
                        self.teardown(false);
                        return;
                    }
                    if self.slot.gui.req_show.swap(false, Ordering::SeqCst) {
                        // Pump-time plugin calls run WITHOUT the loader
                        // lock — the VST2 effEditIdle precedent: a long
                        // open elsewhere must never stall the UI frame.
                        self.gui.show();
                        XMapWindow(self.d, self.win);
                        XRaiseWindow(self.d, self.win);
                        XFlush(self.d);
                    }
                    if let Some(packed) =
                        { Some(self.slot.gui.req_resize.swap(0, Ordering::SeqCst)) }.filter(|p| *p != 0)
                    {
                        let w = (packed >> 32) as u32;
                        let h = (packed & 0xffff_ffff) as u32;
                        if w >= 8 && h >= 8 {
                            // Spec: the host accepted the request, so the
                            // PLUGIN resizes its own window; the host's
                            // job is matching the container.
                            if self.fixed.is_some() {
                                self.fixed = Some((w as i32, h as i32));
                                lock_wm_size(self.d, self.win, Some((w as i32, h as i32)));
                            }
                            XResizeWindow(self.d, self.win, w as c_int, h as c_int);
                            self.shared.width.store(w as i32, Ordering::SeqCst);
                            self.shared.height.store(h as i32, Ordering::SeqCst);
                        }
                    }
                    if self.slot.gui.hints_dirty.swap(false, Ordering::SeqCst) {
                        let can = self.gui.can_resize();
                        self.fixed = if can {
                            None
                        } else {
                            let (w, h) = (self.shared.width.load(Ordering::SeqCst), self.shared.height.load(Ordering::SeqCst));
                            if w >= 8 && h >= 8 {
                                Some((w, h))
                            } else {
                                None
                            }
                        };
                        lock_wm_size(self.d, self.win, self.fixed);
                    }
                    // The user dragged the frame: route through the
                    // plugin (CLAP's host-driven resize is set_size).
                    if let Some((w, h)) = resized {
                        if let Some((fw, fh)) = self.fixed {
                            if (w as i32, h as i32) != (fw, fh) {
                                XResizeWindow(self.d, self.win, fw, fh);
                                XFlush(self.d);
                            }
                        } else if (w, h) != *last_container && w >= 8 && h >= 8 {
                            *last_container = (w, h);
                            let ok = self.gui.set_size(w, h);
                            if ok {
                                self.shared.width.store(w as i32, Ordering::SeqCst);
                                self.shared.height.store(h as i32, Ordering::SeqCst);
                            }
                        }
                    }
                    if self.house.elapsed() >= HOUSEKEEPING {
                        self.house = Instant::now();
                        // Plugin-side param edits → cell mirror (budgeted,
                        // v238 PullBudget — a CLAP gui may hold hundreds of
                        // params; get_value per cell is a cheap in-process
                        // call here, still keep the cap for pathological
                        // vendor models).
                        self.pull.beat(self.ncell, |k| {
                            if let Some(v) = self.gui.poll_cell(k) {
                                self.cells.set(k, v);
                            }
                        });
                        let kids = count_children_local(self.d, self.win);
                        self.shared.children.store(kids, Ordering::SeqCst);
                        let alive = first_sized_child(self.d, self.win)
                            .is_some_and(|(k, w, h)| w >= 8 && h >= 8 && is_viewable(self.d, k))
                            || container_painted(self.d, self.win);
                        self.dead_ticks = if alive { 0 } else { self.dead_ticks + 1 };
                        if self.dead_ticks > DEAD_TICKS_PATIENCE {
                            self.teardown(true);
                            return;
                        }
                        // The plugin owns its size: re-pin the container to
                        // the plugin's current get_size when it moved on
                        // its own (preset load, internal layout change).
                        let cur = self.gui.get_size();
                        if let Some((w, h)) = cur.map(|(w, h)| (w as i32, h as i32)) {
                            if w >= 8 && h >= 8 {
                                self.shared.width.store(w, Ordering::SeqCst);
                                self.shared.height.store(h, Ordering::SeqCst);
                                if (w, h) != *last_size {
                                    *last_size = (w, h);
                                    XResizeWindow(self.d, self.win, w, h);
                                    if self.fixed.is_some() {
                                        self.fixed = Some((w, h));
                                        lock_wm_size(self.d, self.win, Some((w, h)));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    fn sync_cells(&self) {
        for k in 0..self.ncell {
            if let Some(v) = self.gui.poll_cell(k) {
                self.cells.set(k, v);
            }
        }
    }

    /// XEmbed handshake for the plugin's child window (freedesktop
    /// XEmbed spec, sections 3.2-3.3). The CLAP "x11" windowing api is
    /// XEmbed: JUCE-family toolkits park the reparented child UNMAPPED
    /// until `_XEMBED_INFO` + `XEMBED_EMBEDDED_NOTIFY` arrive from the
    /// host — observed live with CHOWTapeModel (child 720x620, forever
    /// unmapped, verify timed out). Idempotent: safe to re-send every
    /// verify tick until the child maps itself.
    unsafe fn xembed_handshake(&mut self) {
        let Some((k, _, _)) = first_sized_child(self.d, self.win) else {
            return;
        };
        let xembed = XInternAtom(self.d, c"_XEMBED".as_ptr(), 0);
        let xembed_info = XInternAtom(self.d, c"_XEMBED_INFO".as_ptr(), 0);
        // CARDINAL[2] { version=0, flags=XEMBED_MAPPED }
        let info: [u32; 2] = [0, 1];
        XChangeProperty(
            self.d,
            k,
            xembed_info,
            xembed_info,
            32,
            0,
            info.as_ptr() as *const u8,
            2,
        );
        let mut ev = [0u64; 24];
        ev[0] = EVENT_CLIENT_MESSAGE as u64;
        ev[2] = 1; // send_event
        ev[3] = self.d as u64; // display
        ev[4] = k; // event window
        ev[5] = xembed; // message type
        ev[6] = 32; // format
        ev[7] = 0; // data.l[0] = XEMBED_EMBEDDED_NOTIFY
        ev[8] = self.win; // data.l[1] = the embedder window
        ev[9] = 0; // data.l[2] = version
        ev[10] = 0; // data.l[3] = embedding_type = XEMBED_AUTO_SIZE
        XSendEvent(self.d, k, 0, 0, ev.as_ptr());
        XFlush(self.d);
    }

    /// Same decorate contract as the VST2/VST3 twins: identity title,
    /// WM protocols, raise — only after the editor proved itself.
    unsafe fn decorate(&mut self) {
        XSelectInput(
            self.d,
            self.win,
            STRUCTURE_NOTIFY_MASK | KEY_PRESS_MASK | KEY_RELEASE_MASK | FOCUS_CHANGE_MASK,
        );
        let title_full = super::identity_title(&self.title);
        if let Ok(cname) = CString::new(title_full.as_str()) {
            XStoreName(self.d, self.win, cname.as_ptr());
        }
        let net_wm_name = XInternAtom(self.d, c"_NET_WM_NAME".as_ptr(), 0);
        let utf8_string = XInternAtom(self.d, c"UTF8_STRING".as_ptr(), 0);
        let tb = title_full.as_bytes();
        XChangeProperty(
            self.d,
            self.win,
            net_wm_name,
            utf8_string,
            8,
            0,
            tb.as_ptr(),
            tb.len() as c_int,
        );
        let mut protocols = [self.wm_delete];
        XSetWMProtocols(self.d, self.win, protocols.as_mut_ptr(), 1);
        XRaiseWindow(self.d, self.win);
        XFlush(self.d);
    }

    fn teardown(&mut self, refused: bool) {
        self.teardown_with(refused, false);
    }

    /// `gui_gone` = the plugin already destroyed the gui itself
    /// (`clap_host_gui::closed(was_destroyed = true)`): calling
    /// hide()/destroy() again would be the double-destroy class.
    fn teardown_with(&mut self, refused: bool, gui_gone: bool) {
        unsafe {
            if !refused && !gui_gone {
                // Final readback: the last gesture inside the plugin GUI
                // (within the last housekeeping tick) reaches the cells.
                self.sync_cells();
            }
            if !self.d.is_null() {
                EDITORS_ACTIVE.fetch_sub(1, Ordering::Relaxed);
                CLAP_EDITORS_ACTIVE.fetch_sub(1, Ordering::Relaxed);
                if !gui_gone {
                    // CLAP gui contract: hide() then destroy() when done
                    // (spec step 14). The INSTANCE stays alive (leak
                    // policy) — only the gui session retires.
                    let _loader = crate::vsthost::vst_loader_lock();
                    self.gui.hide();
                    self.gui.destroy();
                }
                XDestroySubwindows(self.d, self.win);
                XDestroyWindow(self.d, self.win);
                XFlush(self.d);
                XCloseDisplay(self.d);
                self.d = ptr::null_mut();
            }
            self.shared.open_failed.store(refused, Ordering::SeqCst);
            self.shared.closed.store(true, Ordering::SeqCst);
            self.phase = Phase::Done;
        }
    }
}

impl Drop for EditorClap {
    fn drop(&mut self) {
        if !matches!(self.phase, Phase::Done) {
            self.teardown(true);
        }
    }
}

thread_local! {
    static REG4: std::cell::RefCell<Vec<EditorClap>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Pump the CLAP editor state machines. Called on the clap-gui OWNER thread
/// (claphost `clap_owner_tx` loop, v266) — these editors live and die there
/// (main-thread gui requirement, see [`open_clap_editor`]); probe children
/// and headless pins call it inline on their own thread. Free no-op when
/// none exist.
pub(crate) fn pump_clap_editors() {
    // v287 (card t_ac31c384): the host event-loop services (timer-support /
    // posix-fd / request_callback) run on the SAME thread as the editor
    // state machines — the plugin main thread — every pump tick.
    crate::claphost::pump_services();
    REG4.with(|reg| {
        let mut eds = reg.borrow_mut();
        for e in eds.iter_mut() {
            if e.shared.stop.load(Ordering::SeqCst) {
                if !matches!(e.phase, Phase::Done) {
                    e.teardown(false);
                }
                continue;
            }
            e.step();
        }
        eds.retain(|e| !matches!(e.phase, Phase::Done));
    });
}

/// Open a CLAP plugin's own editor window. Same handle contract for the
/// caller as [`open_editor`] / [`open_vst3_editor`]: verified-paint rule
/// (nothing drawn within ~3 s → refused, honest fallback), WM close,
/// shared handle type. v259 amends the v34 "CLAP has no window" doctrine
/// — see the claphost module doc.
///
/// **OWNER-THREAD OWNERSHIP (v266, gdb-proven — replaces v259's
/// main-thread law):** JUCE-family CLAP gui factories
/// (`ClapJuceWrapper::guiCreate` → `MessageManagerLock`) wait forever
/// unless the calling thread IS the plugin's JUCE message thread — and
/// that identity is bound at FIRST TOUCH, i.e. to the thread that
/// dlopened/instantiated the plugin (the v259 C harness measured "works
/// on main, hangs on a worker" only because its harness instantiated on
/// main too). The v176 per-open loader thread created the MM there and
/// died; the v259 UI-thread create then froze the whole frame loop
/// permanently (card t_f7c0d075: user sees "remove mid-open → freeze →
/// crash"). So like the VST2/VST3 twins, this editor is BUILT AND PUMPED
/// on one dedicated thread — the persistent `clap-gui` owner in
/// claphost (same thread that instantiates; see `clap_owner_tx`) — and
/// the caller (UI thread) only receives the shared handle and returns.
/// Probe children and headless pins run the create INLINE on their own
/// main thread (`clap_inline`), which preserves the v259 probe verdicts.
pub(crate) fn open_clap_editor(req: ClapEditorReq) -> Result<EditorWindow, String> {
    if !x11_available() {
        return Err("no X11 display (CLAP editors need X11/XWayland)".into());
    }
    let shared = Shared::new();
    let identity = req.title.clone(); // v85 naming rule
    let path_h = req.path.clone();
    let shared_b = shared.clone();
    // v266: the whole plugin-side handshake (create/get_size/set_parent/
    // show) runs as a job on the owner thread; failure lands in the
    // shared flags (open_failed) exactly as a synchronous `fail` did, so
    // the handle contract — Verify watchdog, honest fallback — is kept.
    crate::claphost::clap_post(move || {
        REG4.with(|reg| {
            // SAFETY: runs ON the clap-gui owner thread — the sole owner
            // of REG4 in the app — or INLINE on the calling main thread
            // in a probe child / headless pin (single-thread lane).
            // Either way caller == owner, so the borrow never races.
            if let Some(e) = unsafe { make_editor_clap(req, shared_b.clone()) } {
                reg.borrow_mut().push(e);
            }
        });
    });
    Ok(EditorWindow {
        path: path_h,
        identity,
        stop: shared.stop.clone(),
        closed: shared.closed.clone(),
        open_failed: shared.open_failed.clone(),
        painted: shared.painted.clone(),
        children: shared.children.clone(),
        width: shared.width.clone(),
        height: shared.height.clone(),
        xid: shared.xid.clone(),
        state: shared.state.clone(),
        params: shared.params.clone(),
    })
}

/// Whether an X display is configured for the session. Env-only by
/// design: opening a probe display here would drag the UI thread into
/// libX11 alongside the GUI thread's live connections.
pub fn x11_available() -> bool {
    std::env::var_os("DISPLAY").is_some()
}

// ---------------------------------------------------------------- v23 probe
//
// The child half of the editor crash guard (parent half and rationale:
// `vsthost::probe_editor`). This runs at the very start of `main` when
// `SLOOPER_EDITOR_PROBE` is set — before the backend, before JACK, before
// any window of ours: load the plugin, open its window exactly like the
// app would (for VST3 that means the SAME topology: one sounding instance
// plus the shadow editor instance), give it time to show the crash that
// paints after the first idles, close, exit. A vendor crash kills only
// this throwaway process, and the parent converts that into a ban instead
// of a lost session.

/// Exit-code protocol: 0 = survived (or nothing to test), 2 = plugin did
/// not load in the child (not an editor verdict). Crashes exit by signal.
/// v73 (S8): the probe child is disposable the moment its verdict is
/// decided — exit IMMEDIATELY, bypassing every vendor teardown path.
/// sfizz 1.2.3's LeakDetector `__builtin_trap()`s from a static
/// destructor at process exit (it leaks one `Layer` per synth): the
/// editor session ran perfectly, yet the parent read that SIGTRAP as
/// "its plugin window crashed the test process" and the crash guard
/// BANNED a healthy editor FOREVER (mtime-keyed cache). `_exit` runs no
/// atexit handlers and no static destructors — the same discipline as
/// `vsthost::probe_child_main` (W7 scan probe). A crash BEFORE a
/// milestone is reached still kills the child by signal/exception, and
/// the guard still bans real crash classes (the ADLplug idle-pump
/// SIGSEGV repros green under this scheme).
fn probe_exit(code: i32) -> ! {
    unsafe { libc::_exit(code) }
}

pub fn probe_child(spec: &str) -> i32 {
    eprintln!("[v259probe] entered spec={spec}");
    // v24: every window this process creates is throwaway — park it
    // off-screen and WM-invisible so the safety check is never seen
    // (the v23 "opens, closes, opens again" flash).
    enter_probe_mode();
    // Two env vars on purpose: env strings are NUL-terminated, and paths
    // may legally contain tabs — `SLOOPER_EDITOR_PROBE` carries only the
    // kind token, `SLOOPER_EDITOR_PROBE_PATH` the plugin path.
    let Ok(path) = std::env::var("SLOOPER_EDITOR_PROBE_PATH") else {
        probe_exit(0);
    };
    let kind = match spec {
        "V3" => crate::vsthost::VstKind::V3,
        // v259 (card t_de9809a4): CLAP boot-probe — the parent passes the
        // descriptor id through SLOOPER_EDITOR_PROBE_ID (multi-plugin files).
        "CLAP" => crate::vsthost::VstKind::Clap,
        _ => crate::vsthost::VstKind::V2,
    };
    if !x11_available() {
        probe_exit(0); // nothing testable; parent only probes with DISPLAY set
    }
    let path = std::path::Path::new(&path);
    let name = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let pid = std::env::var("SLOOPER_EDITOR_PROBE_ID")
        .ok()
        .filter(|s| !s.is_empty());
    let load = match crate::vsthost::open_pid(path, kind, pid.as_deref(), 48_000, None, None) {
        Ok(l) => {
            eprintln!("[v259probe] loaded ok");
            l
        }
        // Load failure is NOT an editor verdict (parent maps 2 → Safe).
        Err(e) => {
            eprintln!("[v259probe] load failed: {e}");
            probe_exit(2)
        }
    };
    let entry = load.entry;
    if !entry.has_editor() {
        probe_exit(0);
    }
    let mut win = if let Some(h) = entry.vst2_handle() {
        match open_editor(
            &h,
            &path.to_string_lossy(),
            &name,
            entry.params().clone(),
            entry.descs().len(),
        ) {
            Ok(w) => w,
            // Honest refusal: the app path reports it.
            Err(_) => probe_exit(0),
        }
    } else if kind == crate::vsthost::VstKind::Clap {
        // v259: the sounding instance is already live (CLAP hosts the gui
        // on it); the shared-envelope probe flow is otherwise identical.
        match entry.open_clap_editor(48_000, entry.name()) {
            Ok(w) => w,
            Err(_) => probe_exit(0),
        }
    } else {
        match entry.open_vst3_editor(48_000, entry.name()) {
            Ok(w) => w,
            Err(_) => probe_exit(0),
        }
    };
    // Verify window is 3 s; allow slack for the toolkit's own bootstrap.
    // v259/v266: CLAP editors are single-owner state machines — in a probe
    // child `clap_inline` makes THIS thread the owner, so its sleep loop must
    // pump them itself (no clap-gui thread, no egui loop here).
    for _ in 0..100 {
        std::thread::sleep(std::time::Duration::from_millis(50));
        pump_clap_editors();
        if win.painted() || win.open_failed() || win.is_closed() {
            break;
        }
    }
    // Stay alive briefly PAINTED: the ADLplug class of crash fires from the
    // idle pump right after the first frame (the user sees a solid-color
    // window for a heartbeat before the app dies).
    std::thread::sleep(std::time::Duration::from_millis(500));
    if std::env::var_os("SLOOPER_VSTEDIT_KEEP").is_some() {
        std::thread::sleep(std::time::Duration::from_secs(6)); // TEMP evidence
    }
    pump_clap_editors();
    win.close();
    for _ in 0..100 {
        std::thread::sleep(std::time::Duration::from_millis(50));
        pump_clap_editors();
        if win.is_closed() {
            break;
        }
    }
    // Verified session over: verdict Safe, leave NOW (see probe_exit).
    probe_exit(0);
}

/// Child count on the thread's own connection (XQueryTree needs no round
/// trip through a new connection here).
unsafe fn count_children_local(d: *mut Display, win: XWindow) -> usize {
    let mut root: XWindow = 0;
    let mut parent: XWindow = 0;
    let mut kids: *mut XWindow = ptr::null_mut();
    let mut n: c_int = 0;
    let ok = XQueryTree(d, win, &mut root, &mut parent, &mut kids, &mut n);
    let count = if ok != 0 { n.max(0) as usize } else { 0 };
    if !kids.is_null() {
        XFree(kids as *mut c_void);
    }
    count
}

/// First plugin child window with non-degenerate geometry (created AND
/// resized — an editor that created a window but crashed mid-build leaves
/// it 1x1, the tell-tale of the "blank editor window" bug).
unsafe fn first_sized_child(d: *mut Display, win: XWindow) -> Option<(XWindow, u32, u32)> {
    let mut root: XWindow = 0;
    let mut parent: XWindow = 0;
    let mut kids: *mut XWindow = ptr::null_mut();
    let mut n: c_int = 0;
    if XQueryTree(d, win, &mut root, &mut parent, &mut kids, &mut n) == 0 {
        return None;
    }
    let list = if kids.is_null() {
        Vec::new()
    } else {
        std::slice::from_raw_parts(kids, n.max(0) as usize).to_vec()
    };
    if !kids.is_null() {
        XFree(kids as *mut c_void);
    }
    for k in &list {
        let mut rr: XWindow = 0;
        let (mut x, mut y, mut w, mut h, mut b, mut depth) = (0, 0, 0u32, 0u32, 0u32, 0u32);
        if XGetGeometry(
            d, *k, &mut rr, &mut x, &mut y, &mut w, &mut h, &mut b, &mut depth,
        ) != 0
            && w > 0
            && h > 0
        {
            return Some((*k, w, h));
        }
    }
    list.first().copied().map(|k| (k, 0, 0))
}

// `XRootWindow`/`XDefaultScreen` are legacy-but-exported libX11 functions
// (verified against the system libX11 symbol table); `DefaultRootWindow`
// itself is an Xlib macro, so go through the functions instead.
extern "C" {
    fn XRootWindow(d: *mut Display, screen: c_int) -> XWindow;
    fn XDefaultScreen(d: *mut Display) -> c_int;
}
unsafe fn root_window(d: *mut Display) -> XWindow {
    XRootWindow(d, XDefaultScreen(d))
}

// ------------------------------------------------------ W8b embed (inert)
//
// The in-window editor embed is Windows-only machinery: plugin containers
// become child HWNDs under the winit main window and slooper syncs their
// geometry. On Linux the shipped editors are their own top-level windows
// and always will be — this twin keeps the seam surface even with honest
// inert answers (WINDOWS-PORT ground rule: Linux behavior frozen).

/// Linux never embeds: editors stay top-level windows.
pub fn embed_requested() -> bool {
    false
}

/// Inert on Linux (see [`embed_requested`]).
pub fn set_embed_parent(_handle: u64) {}

/// No embed machinery on X11 — always `false` (see [`embed_requested`]).
pub fn set_container_rect(_handle: u64, _x: i32, _y: i32, _w: i32, _h: i32) -> bool {
    false
}

/// v456: no embed machinery on X11 (editors are top-level windows the
/// WM sizes and the plugin scrolls itself) - always `false`.
pub fn set_container_scroll(_handle: u64, _ox: i32, _oy: i32) -> bool {
    false
}

/// The embed-parent lookup is Windows-only; `None` here, always.
pub fn main_thread_hwnd() -> Option<u64> {
    None
}

/// No embed machinery on X11 — always `false` (see [`embed_requested`]).
pub fn set_container_visible(_handle: u64, _show: bool) -> bool {
    false
}

/// Inert on Linux (see [`embed_requested`]); `(0, 0)` so the arithmetic
/// the Windows sync pass performs is a documented no-op here.
pub fn embed_parent_origin(_handle: u64) -> (i32, i32) {
    (0, 0)
}

// W8b p2-c: the detach/re-dock toggle is Win32 embed machinery. Linux
// editors are native top-level X windows that never live inside slooper's
// window, so there is nothing to detach, nothing to re-dock and no embed
// state to report — all three answer the honest inert, and the chrome pass
// that consults them never runs here anyway (its `embed_hwnd` gate can
// never become Some on X11).

/// Inert on Linux — see the detach/re-dock note above.
pub fn detach_to_toplevel(_handle: u64) -> bool {
    false
}

/// Inert on Linux — see the detach/re-dock note above.
pub fn redock_to_embed(_handle: u64) -> bool {
    false
}

/// Inert on Linux — see the detach/re-dock note above.
pub fn container_is_detached(_handle: u64) -> bool {
    false
}

// ---------------------------------------------------------------- tests
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "slow-tier: loads VST3 fixture and waits for X11 editor housekeeping"]
    fn v970_refused_shadow_cannot_replace_sounding_bank() {
        use crate::vsthost::{open_pid, RtStageEntry, VstKind, VstPatch};
        if !x11_available() {
            eprintln!("skip: v970 fixture needs X11 (use xvfb-run locally)");
            return;
        }
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests").join("fixtures").join("v970").join("refuse-vst3.so");
        // VST3 host envelope (v66) with one private i32 component field.
        let mut chunk = b"VST3HOST_STATE\0\0".to_vec();
        for word in [1, 4, u32::MAX, 42] {
            chunk.extend(word.to_le_bytes());
        }
        let seed = VstPatch { chunk, params: Vec::new(), program: None };
        let open = |patch: &VstPatch| {
            open_pid(&path, VstKind::V3, None, 48_000, None, Some(patch))
                .expect("v970 fixture loads").entry
        };
        let bank = |entry: &dyn crate::vsthost::StageEntry| {
            let snapshot = entry.as_any().downcast_ref::<RtStageEntry>().unwrap().save_state().unwrap();
            assert_eq!(&snapshot[..16], b"VST3HOST_STATE\0\0");
            assert_eq!(&snapshot[20..24], &4_u32.to_le_bytes());
            i32::from_le_bytes(snapshot[28..32].try_into().unwrap())
        };
        let wait_until = |timeout: Duration, ready: &dyn Fn() -> bool| {
            let start = Instant::now();
            while !ready() && start.elapsed() < timeout {
                std::thread::sleep(Duration::from_millis(10));
            }
            ready()
        };
        let sounding = open(&seed);
        assert_eq!(bank(sounding.as_ref()), 42, "original private bank loaded");
        let level = sounding.descs().iter().position(|d| d.id == 100).expect("level param");
        let mut editor = sounding.open_vst3_editor(48_000, "v970 refusal").expect("editor queued");
        assert!(wait_until(Duration::from_secs(4), &|| editor.painted() || editor.open_failed()));
        assert!(editor.painted(), "refusal must not prevent the editor opening");
        inject_shadow_edit(editor.xid(), level, 0.875);
        assert!(wait_until(Duration::from_secs(2), &|| sounding.params().get(level) == 0.875));
        let _ = wait_until(super::super::HarvestGate::QUIESCE + 2 * HOUSEKEEPING, &|| {
            editor.state_snapshot().is_some()
        });
        let published_live = editor.state_snapshot().is_some();
        editor.close();
        let patch = editor.take_patch().expect("edited parameter must still be harvested");
        assert_eq!(patch.params, vec![(100, 0.875)]);
        // Same reopen operation the UI performs for a chunk-bearing patch.
        let sounding_after = if patch.chunk.is_empty() { sounding } else { open(&patch) };
        assert_eq!(bank(sounding_after.as_ref()), 42, "shadow replaced bank 42 with its default (live snapshot: {published_live})");
        assert!(!published_live, "the live snapshot would overwrite the persisted bank");
        assert!(patch.chunk.is_empty(), "no refused shadow chunk at teardown");

        // Control: a different bank is accepted by both instances. Trusted
        // shadows must still publish at housekeeping and at close.
        let mut trusted_seed = seed.clone();
        trusted_seed.chunk[28..32].copy_from_slice(&7_u32.to_le_bytes());
        let trusted = open(&trusted_seed);
        let mut editor = trusted.open_vst3_editor(48_000, "v970 accepted").expect("editor queued");
        assert!(wait_until(Duration::from_secs(4), &|| editor.painted()));
        inject_shadow_edit(editor.xid(), level, 0.75);
        assert!(wait_until(Duration::from_secs(2), &|| trusted.params().get(level) == 0.75));
        assert!(wait_until(super::super::HarvestGate::QUIESCE + 2 * HOUSEKEEPING, &|| {
            editor.state_snapshot().is_some()
        }), "trusted shadow must still publish a live snapshot");
        assert!(editor.take_state().is_some()); // drain the live publication; require a fresh chunk at close
        editor.close();
        let trusted_patch = editor.take_patch().expect("trusted shadow hands off a patch");
        assert_eq!(trusted_patch.params, vec![(100, 0.75)]);
        assert!(!trusted_patch.chunk.is_empty());
        assert_eq!(bank(open(&trusted_patch).as_ref()), 7);
    }

    /// Real-plugin editor smoke: loads the first VST2 present,
    /// opens its editor in a live X11 window, pumps idle, and verifies the
    /// plugin actually parented a window into our container. Gated on
    /// `SLOOPER_VST_SMOKE=1` + an installed plugin + DISPLAY, so CI skips
    /// it. AC4.2 of REQUIREMENTS.md.
    #[test]
    fn vst2_editor_smoke_if_present() {
        if std::env::var("SLOOPER_VST_SMOKE").unwrap_or_default() != "1" {
            eprintln!("skip: set SLOOPER_VST_SMOKE=1 to run");
            return;
        }
        if !x11_available() {
            eprintln!("skip: no X11 display");
            return;
        }
        let cand = [
            dirs_home().join(".vst/wolf-shaper-vst.so"),
            dirs_home().join(".vst/DragonflyHallReverb-vst.so"),
        ];
        let Some(path) = cand.iter().find(|p| p.exists()).cloned() else {
            eprintln!("skip: no known VST2 plugin installed");
            return;
        };
        let load = crate::vsthost::open(&path, crate::vsthost::VstKind::V2, 48_000, None)
            .expect("plugin loads");
        let entry = &load.entry;
        assert!(
            entry.has_editor(),
            "{} advertises an editor",
            path.display()
        );
        let h = entry.vst2_handle().expect("vst2 handle");
        let mut win = match open_editor(
            &h,
            &path.to_string_lossy(),
            "smoke",
            crate::vsthost::VstParams::new(&[]),
            0,
        ) {
            Ok(w) => w,
            Err(e) => panic!("open_editor failed: {e}"),
        };
        // Give the editor thread time to embed (verify) + pump.
        std::thread::sleep(Duration::from_millis(4200));
        // The invariant slooper guarantees: the window shows a LIVE
        // plugin editor, or it is gone with an honest failure — never a
        // stuck blank panel (the historical "uncloseable blank window"
        // complaint from a plugin that opened but never painted).
        if win.open_failed() {
            eprintln!(
                "note: {} refused/did not paint an editor (thread closed cleanly) \u{2014} \
                 UI will fall back to sliders",
                path.display()
            );
            assert!(win.is_closed(), "failed editor must close its window");
            assert_eq!(win.child_count(), 0, "failed editor must destroy children");
        } else {
            assert!(!win.is_closed(), "editor thread died while painted");
            assert!(win.painted(), "editor window shows no live plugin UI");
            assert!(win.editor_size().0 > 0, "no editor size negotiated");
        }
        win.close();
        assert!(win.is_closed());
    }

    fn dirs_home() -> std::path::PathBuf {
        std::env::var("HOME")
            .map(std::path::PathBuf::from)
            .unwrap_or_default()
    }

    /// Shared gate for the live-X pins: explicit opt-in + X11 + a plugin.
    fn smoke_gate(plugin: &str) -> Option<std::path::PathBuf> {
        if std::env::var("SLOOPER_VST_SMOKE").unwrap_or_default() != "1" || !x11_available() {
            return None;
        }
        let p = dirs_home().join(plugin);
        p.exists().then_some(p)
    }

    /// v10.1 pin (originally the amsynth blank-panel report; that plugin
    /// has since been REMOVED from this host, so this pin now needs an
    /// explicit path): a plugin whose editor dies mid-build — child window
    /// stays 1x1 — must be REFUSED: container destroyed, thread exited,
    /// `open_failed` set so the UI falls back to sliders. The historical
    /// bug: the paint probe compared against black, and the container's
    /// own background counted as "painted", leaving a permanent blank,
    /// uncloseable window. Set `SLOOPER_BROKEN_EDITOR=/path/to/plugin.so`
    /// to run it against a known-broken editor; skipped otherwise.
    #[test]
    fn v101_vstedit_refuses_unpainted_editor() {
        let path = match std::env::var_os("SLOOPER_BROKEN_EDITOR").map(std::path::PathBuf::from) {
            Some(p) if p.is_file() => p,
            _ => {
                eprintln!("skip: SLOOPER_BROKEN_EDITOR=<broken .so> required");
                return;
            }
        };
        if std::env::var("SLOOPER_VST_SMOKE").unwrap_or_default() != "1" || !x11_available() {
            eprintln!("skip: SLOOPER_VST_SMOKE=1 + X11 display required");
            return;
        }
        let load = crate::vsthost::open(&path, crate::vsthost::VstKind::V2, 48_000, None)
            .expect("plugin loads");
        let entry = &load.entry;
        let h = entry.vst2_handle().expect("vst2 handle");
        let mut win = open_editor(
            &h,
            &path.to_string_lossy(),
            "pin-refuse",
            crate::vsthost::VstParams::new(&[]),
            0,
        )
        .expect("open_editor");
        // Verification is 100 x 30 ms (shared pump); slack ok.
        let mut waited = 0u32;
        while !win.open_failed() && !win.painted() && waited < 8000 {
            std::thread::sleep(Duration::from_millis(100));
            waited += 100;
        }
        if win.painted() {
            eprintln!(
                "note: {} paints a live editor on this build; pin passes trivially",
                path.display()
            );
            win.close();
            return;
        }
        assert!(
            win.open_failed(),
            "unpainted editor must report open_failed"
        );
        assert!(
            win.is_closed(),
            "refused editor must destroy its window and exit"
        );
        assert_eq!(win.child_count(), 0, "no children may survive the refuse");
        win.close();
    }

    /// v10.1 pin (uncloseable-window report): a `WM_DELETE_WINDOW` client
    /// message — exactly what the window manager sends for the title-bar
    /// X — must close a painted editor within seconds. The old pump tested
    /// `XNextEvent(...) == 0` as an error, but 0 IS success, so every
    /// event was popped and dropped and the close button did nothing.
    #[test]
    fn v101_vstedit_wm_delete_closes_editor() {
        let Some(path) = smoke_gate(".vst/wolf-shaper-vst.so") else {
            eprintln!("skip: SLOOPER_VST_SMOKE=1 + ~/.vst/wolf-shaper-vst.so required");
            return;
        };
        let load = crate::vsthost::open(&path, crate::vsthost::VstKind::V2, 48_000, None)
            .expect("plugin loads");
        let entry = &load.entry;
        let h = entry.vst2_handle().expect("vst2 handle");
        let mut win = open_editor(
            &h,
            &path.to_string_lossy(),
            "pin-close",
            crate::vsthost::VstParams::new(&[]),
            0,
        )
        .expect("open_editor");
        let mut waited = 0u32;
        while !win.painted() && !win.is_closed() && waited < 8000 {
            std::thread::sleep(Duration::from_millis(100));
            waited += 100;
        }
        if !win.painted() {
            eprintln!("skip: wolf-shaper editor did not paint in 8 s (no X session?)");
            win.close();
            return;
        }
        let xid = win.xid();
        assert_ne!(xid, 0, "container XID must be published");
        assert!(request_wm_delete(xid), "WM_DELETE injection failed");
        let mut waited = 0u32;
        while !win.is_closed() && waited < 4000 {
            std::thread::sleep(Duration::from_millis(100));
            waited += 100;
        }
        assert!(
            win.is_closed(),
            "editor must exit on WM_DELETE_WINDOW (close button)"
        );
        win.close();
    }

    /// v24 pin (issue 1's mechanism — the Surge XT / Overtonium class):
    /// vendor UIs that mutate their own shadow instance and report NOTHING
    /// (no `performEdit`, no report sink). `mutate_shadow_model` is exactly
    /// such a mutation — model-only, no cell write, no report — so the
    /// only way the cell can move is the v24 model-sync. The old
    /// `inject_shadow_edit` wrote the cell itself and could never catch
    /// this class of dead-live-path bug.
    #[test]
    fn v24_model_only_edit_reaches_cells_live() {
        if !x11_available() {
            eprintln!("skip: no X display");
            return;
        }
        let kr = dirs_home().join(".vst3/Ultramaster KR-106.vst3");
        if !kr.is_dir() {
            eprintln!("skip: no KR-106");
            return;
        }
        let load = crate::vsthost::open(&kr, crate::vsthost::VstKind::V3, 48_000, None)
            .expect("KR-106 loads");
        let entry = load.entry;
        let k = entry
            .descs()
            .iter()
            .position(|d| d.writable)
            .expect("writable param");
        let mut win = match entry.open_vst3_editor(48_000, entry.name()) {
            Ok(w) => w,
            Err(e) => {
                eprintln!("skip: shadow editor refused ({e})");
                return;
            }
        };
        let mut painted = false;
        for _ in 0..100 {
            if win.open_failed() {
                break;
            }
            if win.painted() && win.xid() != 0 {
                painted = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        if !painted {
            eprintln!("skip: KR-106 editor never painted here");
            win.close();
            return;
        }
        let xid = win.xid();
        // Let the model-sync capture its baseline (first Live beat)
        // BEFORE the mutation, so the diff sees a real change.
        std::thread::sleep(Duration::from_millis(300));
        mutate_shadow_model(xid, k, 0.83);
        let mut live = false;
        for _ in 0..80 {
            if (entry.params().get(k) - 0.83).abs() < 1e-3 {
                live = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        assert!(
            live,
            "issue 1: an edit that exists ONLY in the shadow model must \
             reach the live cells (model-sync) — this is the whole fix for \
             vendors that never report"
        );
        // Close like a user, then inspect the harvested patch: it must
        // carry EXACTLY the edited param — every resting CC / bender is
        // what silenced reopened synths in v23.
        assert!(request_wm_delete(xid), "WM_DELETE sent");
        for _ in 0..80 {
            if win.is_closed() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let patch = win
            .take_patch()
            .expect("an edited plugin must hand back a patch");
        assert_eq!(
            patch.params,
            vec![(entry.descs()[k].id, 0.83)],
            "issue 2: patch must carry exactly the edited param, nothing resting"
        );
    }

    /// v24 pin (issue 3): the crash guard must never SHOW a window. In
    /// probe mode the container is created but never mapped, so it is
    /// never viewable — while the very same plugin opens fully viewable
    /// (painted) in normal mode. The off-screen alternative was measured
    /// dead on this Xwayland (every window is recentered on screen), so
    /// "unmapped" is the contract; the probe-child e2e test pins that
    /// unmapped still reproduces vendor crashes (ADLplug SIGSEGV).
    #[test]
    fn v24_probe_windows_are_never_viewable() {
        if !x11_available() {
            eprintln!("skip: no X display");
            return;
        }
        let wolf = dirs_home().join(".vst3/wolf-shaper.vst3");
        if !wolf.is_dir() {
            eprintln!("skip: no wolf-shaper");
            return;
        }
        // Normal mode first: the plugin DOES open viewable (so the probe
        // assertion below cannot pass by mere brokenness).
        {
            let load = crate::vsthost::open(&wolf, crate::vsthost::VstKind::V3, 48_000, None)
                .expect("wolf loads");
            let entry = load.entry;
            let mut win = match entry.open_vst3_editor(48_000, entry.name()) {
                Ok(w) => w,
                Err(e) => {
                    eprintln!("skip: shadow editor refused ({e})");
                    return;
                }
            };
            let mut painted = false;
            for _ in 0..80 {
                if win.open_failed() {
                    break;
                }
                if win.painted() && win.xid() != 0 {
                    painted = true;
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            if !painted {
                eprintln!("skip: editor never painted here");
                win.close();
                return;
            }
            assert_eq!(
                container_is_viewable(win.xid()),
                Some(true),
                "normal container must be viewable once painted"
            );
            win.close();
        }
        // Probe mode: same plugin, same API — the container must NEVER
        // be viewable, yet must exist (a live, refused-to-map window is
        // the crash surface the probe exists to run).
        let prev = set_probe_mode(true);
        {
            let load = crate::vsthost::open(&wolf, crate::vsthost::VstKind::V3, 48_000, None)
                .expect("wolf loads in probe mode");
            let entry = load.entry;
            let mut win = match entry.open_vst3_editor(48_000, entry.name()) {
                Ok(w) => w,
                Err(e) => {
                    set_probe_mode(prev);
                    panic!("probe-mode open failed: {e}");
                }
            };
            // Give the editor time to build its view (the same window
            // the real open would show), then judge visibility.
            for _ in 0..20 {
                std::thread::sleep(Duration::from_millis(100));
            }
            let xid = win.xid();
            assert_ne!(xid, 0, "probe container must still be created");
            assert!(
                !win.painted(),
                "issue 3: a probe window must never reach painted/viewable"
            );
            assert_ne!(
                container_is_viewable(xid),
                Some(true),
                "issue 3: probe container {xid:x} must never be viewable"
            );
            win.close();
        }
        set_probe_mode(prev);
    }

    /// v10.2 pin: `is_viewable` must distinguish a MAPPED window from a
    /// merely-created one, and the opaque `XWindowAttributes` field
    /// offsets (width@8, map_state@92) must match the live libX11 struct.
    /// A created-but-unmapped window is exactly what the amsynth crash
    /// leaves behind, and the old geometry-only probe accepted it.
    #[test]
    fn v102_xattr_map_state_pin() {
        if std::env::var_os("DISPLAY").is_none() {
            eprintln!("skip: no X11 display");
            return;
        }
        unsafe {
            let d = XOpenDisplay(ptr::null());
            assert!(!d.is_null());
            XSetErrorHandler(Some(x_error_noop));
            let root = root_window(d);
            let mapped = XCreateSimpleWindow(d, root, 0, 0, 64, 48, 0, 0, 0);
            let unmapped = XCreateSimpleWindow(d, root, 0, 0, 64, 48, 0, 0, 0);
            XMapWindow(d, mapped);
            XSync(d, 0);
            // Map is asynchronous: poll briefly.
            let mut is_m = false;
            for _ in 0..50 {
                is_m = is_viewable(d, mapped);
                if is_m {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            assert!(is_m, "mapped window must read viewable (offsets pinned)");
            assert!(
                !is_viewable(d, unmapped),
                "unmapped window must NOT read viewable"
            );
            // Garbage XID must fail closed, not crash.
            assert!(!is_viewable(d, 0x0F00_0000_0000_0001));
            XDestroyWindow(d, mapped);
            XDestroyWindow(d, unmapped);
            XFlush(d);
            XCloseDisplay(d);
        }
    }

    /// v10.2 ACCEPTANCE pin (the "VST plugin GUIs don't work" report):
    /// every installed VST2 with an editor must reach PAINTED through the
    /// public API — proof that the shared GUI-thread model (load, open,
    /// idle all on one thread) actually shows plugin UI. This used to be
    /// impossible: editors opened on their own thread stayed unmapped
    /// forever because JUCE/FLTK had bound their event loops elsewhere.
    /// Fails (does not skip) when a present plugin never paints.
    #[test]
    fn v102_every_vst2_editor_paints() {
        if std::env::var("SLOOPER_VST_SMOKE").unwrap_or_default() != "1" {
            eprintln!("skip: SLOOPER_VST_SMOKE=1 required");
            return;
        }
        if !x11_available() {
            eprintln!("skip: no X11 display");
            return;
        }
        let dir = dirs_home().join(".vst");
        let Ok(rd) = std::fs::read_dir(&dir) else {
            eprintln!("skip: no ~/.vst");
            return;
        };
        let mut files: Vec<_> = rd
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "so"))
            .collect();
        files.sort();
        let mut opened = 0usize;
        let mut fails = Vec::new();
        for path in files {
            let Ok(load) = crate::vsthost::open(&path, crate::vsthost::VstKind::V2, 48_000, None)
            else {
                continue; // broken plugin: not this pin's problem
            };
            let entry = &load.entry;
            if !entry.has_editor() {
                continue;
            }
            let h = entry.vst2_handle().expect("vst2 handle");
            let mut win = open_editor(
                &h,
                &path.to_string_lossy(),
                "pin-paint",
                crate::vsthost::VstParams::new(&[]),
                0,
            )
            .expect("open_editor");
            let mut waited = 0u32;
            while !win.painted() && !win.is_closed() && waited < 10_000 {
                std::thread::sleep(Duration::from_millis(100));
                waited += 100;
            }
            if !win.painted() {
                fails.push(path.file_name().unwrap().to_string_lossy().into_owned());
            }
            win.close();
            opened += 1;
        }
        assert_eq!(fails, Vec::<String>::new(), "editors that never painted");
        assert!(
            opened >= 3,
            "expected the installed VST2 editors, got {opened}"
        );
        eprintln!("[v102] {opened} VST2 editors painted through the shared GUI thread");
    }

    // ===================== v0.12 acceptance pins =====================

    /// R4 (host half, always on): VST3 editor edits speak PARAMETER IDS;
    /// the shared cells are addressed by index. The route must map id →
    /// cell exactly and drop unknown ids — this is what makes moving a knob
    /// in a hosted VST3 window change the sound (the plugin-side half,
    /// `get_parameter_changes`, is fed by `IComponentHandler::performEdit`).
    #[test]
    fn v12_vst3_param_routing_maps_ids_to_cells() {
        use crate::vsthost::{VstParamDesc, VstParams};
        let descs = [
            VstParamDesc {
                id: 5,
                name: "a".into(),
                default: 0.0,
                writable: true,
                program_change: false,
                ..Default::default()
            },
            VstParamDesc {
                id: 9,
                name: "b".into(),
                default: 0.0,
                writable: true,
                program_change: false,
                ..Default::default()
            },
        ];
        let params = VstParams::new(&descs);
        let ids: Vec<u32> = descs.iter().map(|d| d.id).collect();
        let id_cells = id_cell_index(&ids);
        let g0 = params.generation();
        route_param_edits3(vec![(9, 0.42), (777, 0.5)], &id_cells, &params);
        assert_eq!(
            params.get(1).to_bits(),
            (0.42f32).to_bits(),
            "id 9 → cell 1"
        );
        assert_eq!(params.get(0).to_bits(), 0.0f32.to_bits(), "id 5 untouched");
        assert!(
            params.generation() > g0,
            "cell write must bump the generation (RT pick-up)"
        );
        // Unknown ids alone: no cell moves, no generation churn.
        let g1 = params.generation();
        route_param_edits3(vec![(12345, 0.9)], &id_cells, &params);
        assert_eq!(
            params.generation(),
            g1,
            "unknown id must not churn the cells"
        );
    }

    /// v233 (OPT-R2 sweep #3): a WHOLE-MODEL dump through the editor
    /// drain — the shape vendor UIs make on preset load / init broadcast
    /// (module docs say exactly this) — must route every edit to its
    /// exact cell and still drop the unknown id. The lookup is the
    /// once-per-editor `id_cell_index`; the old per-edit
    /// `ids.iter().position()` scan made this batch 8192×8192 cell
    /// comparisons on the shared pump thread. Asserted behaviourally
    /// (a flipped or half-built index breaks the per-cell asserts) —
    /// timing pins flake under suite load, so none here.
    #[test]
    fn v233_route_edits3_full_dump_batch() {
        use crate::vsthost::{VstParamDesc, VstParams};
        let n = crate::vsthost::VST_MAX_PARAMS; // 8192: the param cap
        let descs: Vec<VstParamDesc> = (0..n as u32)
            .map(|i| VstParamDesc {
                id: 1000 + i, // VST3 ids are arbitrary u32s, not cell indices
                name: format!("p{i}"),
                default: 0.0,
                writable: true,
                program_change: false,
                ..Default::default()
            })
            .collect();
        let params = VstParams::new(&descs);
        let ids: Vec<u32> = descs.iter().map(|d| d.id).collect();
        let id_cells = id_cell_index(&ids);
        let g0 = params.generation();
        let dump: Vec<(u32, f64)> = (0..n as u32)
            .map(|cell| (1000 + cell, cell as f64 / n as f64))
            .chain(std::iter::once((999_999, 0.75)))
            .collect();
        route_param_edits3(dump, &id_cells, &params);
        for cell in 0..n {
            assert_eq!(
                params.get(cell).to_bits(),
                ((cell as f64 / n as f64) as f32).to_bits(),
                "dump edit for cell {cell} lost or misplaced"
            );
        }
        assert!(params.generation() > g0, "dump must bump generation");
    }

    /// v233: the index must keep `Vec::position` semantics on duplicate
    /// ids — FIRST occurrence wins. VST3 ids are unique per spec, but a
    /// buggy plugin reporting a repeated id must never be re-targeted
    /// into a later duplicate's cell.
    #[test]
    fn v233_route_edits3_dup_id_first_cell() {
        use crate::vsthost::{VstParamDesc, VstParams};
        let mk = |id: u32| VstParamDesc {
            id,
            name: "x".into(),
            default: 0.0,
            writable: true,
            program_change: false,
            ..Default::default()
        };
        let descs = [mk(7), mk(7), mk(9)];
        let params = VstParams::new(&descs);
        let ids: Vec<u32> = descs.iter().map(|d| d.id).collect();
        route_param_edits3(vec![(7, 0.25)], &id_cell_index(&ids), &params);
        assert_eq!(params.get(0).to_bits(), 0.25f32.to_bits(), "first cell wins");
        assert_eq!(params.get(1).to_bits(), 0.0f32.to_bits(), "dup cell untouched");
    }

    /// Shared live gate for the VST3 editor pins.
    fn vst3_smoke_gate() -> Option<std::path::PathBuf> {
        if std::env::var("SLOOPER_VST_SMOKE").unwrap_or_default() != "1" || !x11_available() {
            return None;
        }
        let p = dirs_home().join(".vst3/wolf-shaper.vst3");
        p.exists().then_some(p)
    }

    /// R2: a hosted VST3 plugin's OWN window must reach PAINTED through
    /// the same verified-paint machinery as VST2 (shadow instance inside):
    /// editor child mapped with real geometry, no blank panel on refusal,
    /// clean teardown on close.
    #[test]
    fn v12_vst3_editor_paints() {
        let Some(path) = vst3_smoke_gate() else {
            eprintln!("skip: SLOOPER_VST_SMOKE=1 + ~/.vst3/wolf-shaper.vst3 required");
            return;
        };
        let load = crate::vsthost::open(&path, crate::vsthost::VstKind::V3, 48_000, None)
            .expect("wolf-shaper VST3 loads");
        let entry = &load.entry;
        assert!(entry.has_editor(), "wolf-shaper VST3 advertises an editor");
        let mut win = entry.open_vst3_editor(48_000, entry.name()).expect("shadow editor opens");
        let mut waited = 0u32;
        while !win.painted() && !win.is_closed() && waited < 8_000 {
            std::thread::sleep(Duration::from_millis(100));
            waited += 100;
        }
        assert!(win.painted(), "VST3 editor never painted ({} ms)", waited);
        assert!(win.editor_size().0 > 0, "no editor size negotiated");
        win.close();
        assert!(win.is_closed(), "closed editor must retire");
    }

    /// R3: the window manager's close button works on VST3 windows too
    /// (WM_DELETE lands in the container's pump → view detached, container
    /// destroyed, handle retired — the historical VST2 "uncloseable panel"
    /// bug must not be reimported with the new generation).
    #[test]
    fn v12_vst3_wm_delete_closes_editor() {
        let Some(path) = vst3_smoke_gate() else {
            eprintln!("skip: gated");
            return;
        };
        let load =
            crate::vsthost::open(&path, crate::vsthost::VstKind::V3, 48_000, None).expect("loads");
        let entry = &load.entry;
        let win = entry.open_vst3_editor(48_000, entry.name()).expect("opens");
        let mut waited = 0u32;
        while !win.painted() && !win.is_closed() && waited < 8_000 {
            std::thread::sleep(Duration::from_millis(100));
            waited += 100;
        }
        assert!(win.painted(), "paint first");
        let xid = win.xid();
        assert_ne!(xid, 0, "container XID published");
        assert!(request_wm_delete(xid), "WM_DELETE injected");
        let mut closed = 0u32;
        while !win.is_closed() && closed < 5_000 {
            std::thread::sleep(Duration::from_millis(50));
            closed += 50;
        }
        assert!(win.is_closed(), "WM close must retire a VST3 editor");
    }

    /// R3: the v0.11 crash report (close + reopen killed the program)
    /// must NOT be reimported along the VST3 path — the exact user cycle,
    /// three times, WM-close each round.
    #[test]
    fn v12_vst3_editor_reopen_cycles() {
        let Some(path) = vst3_smoke_gate() else {
            eprintln!("skip: gated");
            return;
        };
        let load =
            crate::vsthost::open(&path, crate::vsthost::VstKind::V3, 48_000, None).expect("loads");
        let entry = &load.entry;
        for cycle in 0..3 {
            let mut win = entry.open_vst3_editor(48_000, entry.name()).expect("open cycle");
            let mut waited = 0u32;
            while !win.painted() && !win.is_closed() && waited < 8_000 {
                std::thread::sleep(Duration::from_millis(100));
                waited += 100;
            }
            assert!(win.painted(), "cycle {cycle}: never painted");
            assert!(request_wm_delete(win.xid()), "cycle {cycle}: delete sent");
            let mut closed = 0u32;
            while !win.is_closed() && closed < 5_000 {
                std::thread::sleep(Duration::from_millis(50));
                closed += 50;
            }
            assert!(win.is_closed(), "cycle {cycle}: WM close ignored");
            // Explicit close AFTER the WM close retired it: must be a
            // no-op, never a double-free of view or container.
            win.close();
        }
    }

    // ================= v16 responsiveness pass pins ======================

    /// v16 helper: a real, PAINTED VST2 editor for the SMOKE pins, or
    /// `None` (skip) when this host can't provide one.
    fn v16_editor(tag: &str) -> Option<EditorWindow> {
        if std::env::var("SLOOPER_VST_SMOKE").unwrap_or_default() != "1"
            || std::env::var_os("DISPLAY").is_none()
        {
            eprintln!("skip: SLOOPER_VST_SMOKE=1 + DISPLAY required");
            return None;
        }
        let home = std::env::var("HOME").unwrap_or_default();
        let path = std::path::PathBuf::from(format!("{home}/.vst/DragonflyHallReverb-vst.so"));
        if !path.is_file() {
            eprintln!("skip: Dragonfly VST2 not installed");
            return None;
        }
        let load = crate::vsthost::open(&path, crate::vsthost::VstKind::V2, 48_000, None).ok()?;
        let h = load.entry.vst2_handle()?;
        let mut w = open_editor(
            &h,
            &path.to_string_lossy(),
            tag,
            crate::vsthost::VstParams::new(&[]),
            0,
        )
        .ok()?;
        let t0 = std::time::Instant::now();
        while !w.painted()
            && !w.open_failed()
            && !w.is_closed()
            && t0.elapsed() < std::time::Duration::from_secs(12)
        {
            std::thread::sleep(Duration::from_millis(50));
        }
        if !w.painted() {
            eprintln!("skip: editor never painted");
            w.close();
            return None;
        }
        // Keep the instance alive next to its editor for the pin's whole
        // lifetime (the plugin instance must outlive `open_editor`).
        std::mem::forget(load);
        Some(w)
    }

    /// AC2 pin (SMOKE): Live housekeeping (child count, editor rect,
    /// painted probe, WM-watchdog) now runs on a ~500 ms timer instead of
    /// every pump step — a healthy editor must survive several cycles.
    /// The v10 crash this guards was exactly "housekeeping churn killed a
    /// live editor"; with the 6 ms fast tick a per-step refresh would run
    /// ~5x harder AND `XGetGeometry` storms on some plugins mis-reported
    /// the child as gone.
    #[test]
    fn v16_vstedit_live_survives_housekeeping() {
        let Some(mut w) = v16_editor("v16-ac2") else {
            return;
        };
        let t0 = std::time::Instant::now();
        while t0.elapsed() < std::time::Duration::from_secs(4) {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(
            !w.is_closed(),
            "time-based housekeeping must not retire an editor that is alive"
        );
        assert!(w.painted(), "the editor must still be painting after 4 s");
        w.close();
    }

    /// AC3 pin (SMOKE): `close()` posts a wakeup job, so the hand-off
    /// lands on the next pump iteration instead of waiting out a full
    /// idle tick plus scheduling jitter — must settle well under 150 ms.
    #[test]
    fn v16_vstedit_close_settles_fast() {
        let Some(mut w) = v16_editor("v16-ac3") else {
            return;
        };
        let t0 = std::time::Instant::now();
        w.close();
        let dt = t0.elapsed();
        assert!(w.is_closed(), "close() must settle the editor");
        assert!(
            dt < std::time::Duration::from_millis(150),
            "close() settled in {} ms — the wakeup hand-off regressed",
            dt.as_millis()
        );
    }

    /// AC7 pin: the painted-probe `XGetImage` on an unmapped or garbage
    /// window used to hit `BadMatch` and the Xlib DEFAULT handler killed
    /// the process (core dump reproduced in the v16 probe). Now: the
    /// no-op error handler is installed before any editor display, and
    /// the probe is guarded by `is_viewable` — both must fail closed.
    #[test]
    fn v16_vstedit_survives_x_errors() {
        if std::env::var_os("DISPLAY").is_none() {
            eprintln!("skip: no X11 display");
            return;
        }
        unsafe {
            install_x_error_handler();
            let d = XOpenDisplay(ptr::null());
            assert!(!d.is_null());
            let root = root_window(d);
            let win = XCreateSimpleWindow(d, root, 0, 0, 64, 48, 0, 0, 0);
            XSync(d, 0);
            // Created-but-unmapped: exactly the BadMatch case from the
            // pump pin's core dump. Probe must answer false and LIVE.
            assert!(
                !container_painted(d, win),
                "unmapped window must fail closed"
            );
            // Garbage XID: BadWindow on the attribute fetch — also live.
            assert!(
                !container_painted(d, 0x0F00_0000_0000_0001),
                "bogus XID must fail closed"
            );
            // A WM_DELETE client message to a bogus window must be
            // swallowed the same way.
            assert!(request_wm_delete(0x0F00_0000_0000_0001), "send path ran");
            XDestroyWindow(d, win);
            XFlush(d);
            XCloseDisplay(d);
        }
    }

    /// WM_NORMAL_HINTS readback: (flags, min, max).
    type WmHints = (c_long, (i32, i32), (i32, i32));

    /// v36 R4: read WM_NORMAL_HINTS from a SECOND connection, the way a
    /// window manager does (same short-lived-probe pattern as
    /// `request_wm_delete`). `None` = no hints property on the window.
    unsafe fn wm_normal_hints(xid: u64) -> Option<WmHints> {
        let d = XOpenDisplay(ptr::null());
        if d.is_null() {
            return None;
        }
        XSetErrorHandler(Some(x_error_noop));
        let mut h: XSizeHints = std::mem::zeroed();
        let mut supplied: c_long = 0;
        let ok = XGetWMNormalHints(d, xid, &mut h, &mut supplied) != 0;
        XCloseDisplay(d);
        if ok {
            Some((
                h.flags,
                (h.min_width, h.min_height),
                (h.max_width, h.max_height),
            ))
        } else {
            None
        }
    }

    /// v36 R4: the WM size-pin mechanism, pinned WITHOUT any plugin:
    /// `lock_wm_size` must produce hints an external X client reads back
    /// with the exact flags and min==max rect (an XSizeHints field-order
    /// bug shows up right here), and the release path must leave the
    /// window unbounded.
    #[test]
    fn v36_wm_size_hints_roundtrip() {
        if std::env::var_os("DISPLAY").is_none() {
            eprintln!("skip: no X11 display");
            return;
        }
        unsafe {
            let d = XOpenDisplay(ptr::null());
            assert!(!d.is_null(), "display opens");
            XSetErrorHandler(Some(x_error_noop));
            let win = XCreateSimpleWindow(d, root_window(d), 10, 10, 300, 200, 0, 0, 0);
            XFlush(d);
            assert_eq!(
                wm_normal_hints(win).map(|h| h.0),
                None,
                "no hints before the pin"
            );
            lock_wm_size(d, win, Some((317, 211)));
            let (flags, min, max) = wm_normal_hints(win).expect("hints written");
            assert_ne!(flags & PMIN_SIZE, 0, "PMinSize must be set");
            assert_ne!(flags & PMAX_SIZE, 0, "PMaxSize must be set");
            assert_eq!(min, (317, 211), "min at the editor rect");
            assert_eq!(max, (317, 211), "max at the editor rect");
            lock_wm_size(d, win, None);
            let (_, min, max) = wm_normal_hints(win).expect("release still writes hints");
            assert_eq!(min, (1, 1));
            assert_eq!(max, (0, 0), "max 0/0 = unbounded");
            XDestroyWindow(d, win);
            XFlush(d);
            XCloseDisplay(d);
        }
    }

    /// v36 R4 (SMOKE): a REAL fixed-size VST2 editor must carry the pin:
    /// if WM_NORMAL_HINTS exist on the container they pin min == max ==
    /// exactly the plugin's own rect (the blue-sentinel-on-resize fix —
    /// the WM cannot resize the window, so the sentinel background can
    /// never be exposed). An editor that answers `effEditCanSizeWindow`
    /// yes writes no pin at all; either way the invariant holds.
    #[test]
    fn v36_fixed_editor_locks_wm_size() {
        let Some(mut w) = v16_editor("v36lock") else {
            return;
        };
        std::thread::sleep(Duration::from_millis(600));
        let size = w.editor_size();
        assert!(size.0 > 0 && size.1 > 0, "editor negotiated a rect");
        match unsafe { wm_normal_hints(w.xid()) } {
            Some((flags, min, max)) => {
                assert_ne!(flags & PMIN_SIZE, 0, "pinned editor sets PMinSize");
                assert_ne!(flags & PMAX_SIZE, 0, "pinned editor sets PMaxSize");
                assert_eq!(min, max, "fixed editor pins min == max");
                assert_eq!(min, size, "pin sits at the plugin's own rect {size:?}");
            }
            None => {
                eprintln!("[v36] editor answers effEditCanSizeWindow yes — unpinned by design");
            }
        }
        w.close();
    }

    /// v36 R4 (SMOKE): the same invariant for a VST3 shadow editor —
    /// pinned views (or none, when the view reports it can resize) but
    /// never a pin at the WRONG size, which would make a good editor
    /// look broken.
    #[test]
    fn v36_vst3_fixed_view_locks_wm_size() {
        let Some(path) = vst3_smoke_gate() else {
            eprintln!("skip: gated");
            return;
        };
        let load = crate::vsthost::open(&path, crate::vsthost::VstKind::V3, 48_000, None)
            .expect("wolf-shaper VST3 loads");
        let entry = &load.entry;
        let mut win = entry.open_vst3_editor(48_000, entry.name()).expect("shadow editor opens");
        let mut waited = 0u32;
        while !win.painted() && !win.is_closed() && waited < 8_000 {
            std::thread::sleep(Duration::from_millis(100));
            waited += 100;
        }
        if !win.painted() {
            eprintln!("skip: VST3 editor never painted");
            win.close();
            return;
        }
        std::thread::sleep(Duration::from_millis(600));
        let size = win.editor_size();
        if let Some((flags, min, max)) = unsafe { wm_normal_hints(win.xid()) } {
            assert_ne!(flags & PMIN_SIZE, 0, "pin sets PMinSize");
            assert_ne!(flags & PMAX_SIZE, 0, "pin sets PMaxSize");
            assert_eq!(min, max, "pinned view pins min == max");
            assert_eq!(min, size, "pin sits at the view's own rect {size:?}");
        } else {
            eprintln!("[v36] VST3 view can resize (or size unknown) — unpinned by design");
        }
        win.close();
    }

    // ================= v85 (TS-007): identity + WM-close pins ==========

    /// Read a window TEXT property from a SECOND connection, the way the
    /// window manager sees it — raw property bytes, no Xlib charset
    /// conversion. `None` = property absent (same short-lived-probe
    /// pattern as `wm_normal_hints`).
    unsafe fn prop_text(xid: u64, prop_name: &str, type_name: &str) -> Option<String> {
        #[link(name = "X11")]
        extern "C" {
            fn XGetWindowProperty(
                d: *mut Display,
                w: XWindow,
                property: Atom,
                long_offset: c_long,
                long_length: c_long,
                delete: c_int,
                req_type: Atom,
                actual_type: *mut Atom,
                actual_format: *mut c_int,
                nitems: *mut c_ulong,
                bytes_after: *mut c_ulong,
                prop: *mut *mut u8,
            ) -> c_int;
        }
        let d = XOpenDisplay(ptr::null());
        if d.is_null() {
            return None;
        }
        XSetErrorHandler(Some(x_error_noop));
        let pn = std::ffi::CString::new(prop_name).unwrap();
        let tn = std::ffi::CString::new(type_name).unwrap();
        let prop = XInternAtom(d, pn.as_ptr(), 0);
        let want = XInternAtom(d, tn.as_ptr(), 0);
        let mut at: Atom = 0;
        let mut fmt: c_int = 0;
        let mut n: c_ulong = 0;
        let mut after: c_ulong = 0;
        let mut data: *mut u8 = ptr::null_mut();
        let out = if XGetWindowProperty(
            d,
            xid,
            prop,
            0,
            512,
            0,
            want, // AnyPropertyType semantics for our probe
            &mut at,
            &mut fmt,
            &mut n,
            &mut after,
            &mut data,
        ) == 0
            // Success is 0 — and an ABSENT property also returns Success
            // with actual_type None + null data, so check all three.
            && at != 0
            && !data.is_null()
        {
            let bytes = std::slice::from_raw_parts(data, n as usize).to_vec();
            XFree(data as *mut c_void);
            Some(String::from_utf8_lossy(&bytes).into_owned())
        } else {
            None
        };
        XCloseDisplay(d);
        out
    }

    /// v1290 (card t_40590180): renaming a track renames an editor window
    /// that is already open, on the handle and where the WM reads it.
    #[test]
    fn v1290_retitle_renames_the_open_editor() {
        let Some(mut w) = v16_editor("v1290 \u{2014} track 1") else {
            return;
        };
        for _ in 0..200 {
            if w.painted() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(w.painted(), "editor never painted");
        let tag = "v1290 \u{2014} Bass";
        w.retitle(tag);
        assert_eq!(w.identity(), tag);
        let want = format!("slooper \u{2014} {tag}");
        let mut got = None;
        for _ in 0..40 {
            got = unsafe { prop_text(w.xid(), "_NET_WM_NAME", "UTF8_STRING") };
            if got.as_deref() == Some(want.as_str()) {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(got.as_deref(), Some(want.as_str()));
        w.close();
    }

    /// v85 (SMOKE, R1+R3): a real editor container must carry its
    /// identity WHERE THE WM READS IT — `_NET_WM_NAME` byte-exact UTF-8
    /// (em dash intact; WM_NAME alone went through Latin-1 and mangled
    /// it), WM_NAME still set for legacy WMs — and the WM close route
    /// (WM_DELETE_WINDOW, exactly the title-bar ✕) must retire it.
    /// Raise itself is WM policy (kwin re-centers whatever it likes);
    /// the REQUEST is pinned by `v85_decorate_raises_front_after_proof`.
    #[test]
    fn v85_editor_wm_title_is_identity_and_wm_delete_closes() {
        let tag = "v85-pin \u{2014} track 2 fx 1";
        let Some(mut w) = v16_editor(tag) else {
            return;
        };
        assert_eq!(w.identity(), tag, "handle carries the composed identity");
        // decorate lands at the Verify->Live transition; the property
        // read rides a SECOND connection, so poll a little.
        let mut got = None;
        for _ in 0..40 {
            if let Some(t) = unsafe { prop_text(w.xid(), "_NET_WM_NAME", "UTF8_STRING") } {
                got = Some(t);
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(
            got.as_deref(),
            Some(format!("slooper \u{2014} {tag}").as_str()),
            "_NET_WM_NAME must be the byte-exact identity title"
        );
        assert!(
            unsafe { prop_text(w.xid(), "WM_NAME", "STRING") }.is_some(),
            "WM_NAME stays set for legacy window managers"
        );
        // User-close route: WM_DELETE -> pump teardown -> retired.
        assert!(request_wm_delete(w.xid()), "delete message sent");
        let mut closed = 0u32;
        while !w.is_closed() && closed < 5_000 {
            std::thread::sleep(Duration::from_millis(50));
            closed += 50;
        }
        assert!(w.is_closed(), "WM close ignored after {closed} ms");
        w.close();
    }


    /// v259 desktop evidence (slow-tier): a REAL gui-bearing CLAP
    /// (CHOWTapeModel — a full JUCE toolkit) must go create -> parent ->
    /// show -> painted through the shared pump exactly like the VST3
    /// fleet. Acquisition: ~/.clap/CHOWTapeModel.clap (FOSS, see card
    /// t_de9809a4 comment). Not bundled — verification only.
    #[test]
    #[ignore = "slow-tier: dlopen+desktop"]
    fn v259_real_clap_editor_paints() {
        if !x11_available() {
            eprintln!("skip: no X display");
            return;
        }
        // Env-ONLY opt-in (v259): the slow-tier monolith must not dlopen
        // a JUCE plugin — loader contamination deadlocks a later VST2 pin
        // (measured locally + CI). Evidence runs set the env explicitly.
        let path = match std::env::var_os("SLOOPER_CLAP_REAL_TEST") {
            Some(p) => std::path::PathBuf::from(p),
            None => {
                eprintln!("skip: SLOOPER_CLAP_REAL_TEST unset (opt-in evidence pin)");
                return;
            }
        };
        if !path.is_file() {
            eprintln!("skip: no CLAP at {}", path.display());
            return;
        }
        let load = crate::vsthost::open(&path, crate::vsthost::VstKind::Clap, 48_000, None)
            .expect("clap loads");
        let entry = load.entry;
        if !entry.has_editor() {
            eprintln!("skip: plugin reports no embeddable gui");
            return;
        }
        let mut win = entry
            .open_clap_editor(48_000, entry.name())
            .expect("gui-bearing CLAP opens an editor");
        let mut painted = false;
        for _ in 0..240 {
            pump_clap_editors();
            if win.painted() || win.open_failed() {
                painted = win.painted();
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let (w, h) = (win.width(), win.height());
        let failed = win.open_failed();
        win.close();
        for _ in 0..40 {
            pump_clap_editors();
            if win.is_closed() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(
            painted,
            "real CLAP editor never painted (open_failed={failed})"
        );
        assert!(w >= 64 && h >= 48, "painted editor had no size: {w}x{h}");
    }

    /// v287 (card t_ac31c384): the LIVE-DESKTOP failure class — a JUCE
    /// CLAP editor whose child window MAPS but never DRAWS (blue sentinel
    /// / black band forever). The v259 pin above stayed green over exactly
    /// this state because `painted` is satisfied by a merely-mapped sized
    /// child (`child_live`); THIS pin censuses server-side pixels and
    /// demands real content. RED pre-fix (0 content px on this boot),
    /// green post-fix (the JUCE message loop is pumped).
    /// Acquisition: ~/.clap/CHOWTapeModel.clap, env-opt-in like v259.
    #[test]
    #[ignore = "slow-tier: dlopen+desktop"]
    fn v287_real_clap_editor_paints_content() {
        if !x11_available() {
            eprintln!("skip: no X display");
            return;
        }
        let path = match std::env::var_os("SLOOPER_CLAP_REAL_TEST") {
            Some(p) => std::path::PathBuf::from(p),
            None => {
                eprintln!("skip: SLOOPER_CLAP_REAL_TEST unset (opt-in evidence pin)");
                return;
            }
        };
        if !path.is_file() {
            eprintln!("skip: no CLAP at {}", path.display());
            return;
        }
        let load = crate::vsthost::open(&path, crate::vsthost::VstKind::Clap, 48_000, None)
            .expect("clap loads");
        let entry = load.entry;
        if !entry.has_editor() {
            eprintln!("skip: plugin reports no embeddable gui");
            return;
        }
        let mut win = entry
            .open_clap_editor(48_000, entry.name())
            .expect("gui-bearing CLAP opens an editor");
        let d = unsafe { XOpenDisplay(std::ptr::null()) };
        assert!(!d.is_null(), "no X display for the census");
        let (mut cw, mut ch) = (0u64, 0u64);
        for _ in 0..240 {
            pump_clap_editors();
            let (w, h) = (win.width() as u32, win.height() as u32);
            cw = unsafe { content_pixels(d, win.xid(), w, h) };
            // 24x24 corner = 16 grid samples max; >=8 non-bg/non-black is a
            // drawn corner. Backstop for editors taller than the screen
            // (YANES 1600x1050 under a clipped probe window: the full-size
            // XGetImage fails BadMatch and reads 0 while the plugin drew).
            ch = unsafe { content_pixels(d, win.xid(), 24, 24) };
            if cw > 500 || ch >= 8 {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let (w, h) = (win.width(), win.height());
        eprintln!(
            "[v287-pin] census content={cw} (corner24={ch}) painted={} failed={} size={w}x{h}",
            win.painted(),
            win.open_failed()
        );
        win.close();
        for _ in 0..40 {
            pump_clap_editors();
            if win.is_closed() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        unsafe { XCloseDisplay(d) };
        assert!(
            cw > 500 || ch >= 8,
            "CLAP editor mapped but never DREW content (blue-sentinel class): \
             content={cw} corner24={ch} painted_flag={} (the flag lies — \
             a mapped child satisfies it)",
            win.painted()
        );
    }
}
