//! Hosting plugin custom editor windows — Win32 twin of the X11 container
//! path (WINDOWS-PORT W8a).
//!
//! # Why this is a twin and not a refactor
//!
//! The Linux path (`x11.rs`) ships and works; the port ground rule is that
//! Linux behavior stays byte-identical, so nothing here is shared source.
//! What IS shared is the *architecture*, ported concept for concept:
//!
//! * **Container per editor.** The host creates its own top-level window
//!   (own `WNDCLASS`, sentinel background brush); the plugin paints into it
//!   as `effEditOpen`'s `ptr` (VST2) or `IPlugView::attached` parent
//!   (VST3, `kPlatformTypeHWND`). On Win32 the plugin toolkits (JUCE,
//!   VSTGUI, FLTK) create child HWNDs exactly like their X11 side creates
//!   child windows, so the same "live sized child OR real pixels over the
//!   sentinel" verification transfers 1:1. There is no window-manager
//!   handshake to time around, so the bare-container dance the X11 path
//!   needs is not replicated (styles/title are final at creation; a hidden
//!   probe container is "unmapped" by simply never calling `ShowWindow`).
//! * **One pump.** All containers share the thread's Win32 message queue:
//!   `pump_editors` drains it (`PeekMessageW`/`TranslateMessage`/
//!   `DispatchMessageW`, bounded per tick) on the shared vst2-gui thread —
//!   never the UI thread, for the same toolkit-affinity reason the X11
//!   module docs give. The plugin's child window procedures are dispatched
//!   from the same pump, so plugin editors are the only other thing this
//!   queue holds work for.
//! * **Close protocol.** `WM_CLOSE` on the container is the twin of
//!   `WM_DELETE_WINDOW`: the window procedure records the request and
//!   refuses to destroy anything itself — teardown order (`effEditClose`
//!   / `close_editor` first, `DestroyWindow` second) is host-owned, exactly
//!   like the X11 path.
//! * **Fixed-size pin (v36 parity).** A plugin that refuses
//!   `effEditCanSizeWindow` gets its frame locked via `WM_GETMINMAXINFO`
//!   (min==max track size), the Win32 equivalent of the WM size hints.
//! * **Verified paint, not trusted.** Same sentinel discipline: distinct
//!   background color, `GetPixel` corner probe over it, and the watchdog
//!   retirement for editors that die mid-life. `container_painted` reading
//!   child-covered regions is unreliable on Win32 (child HWNDs own their
//!   pixels), which is fine: the child-live branch covers toolkits and the
//!   pixel branch covers direct drawing on the container itself.
//!
//! Known W8a deviations from the X11 path (documented on purpose, none
//! silent): no `audioMasterSizeWindow` synthetic Configure routing (children
//! get real `WM_SIZE`s), no key/focus relay (Win32 focus is standard), no
//! per-editor display connection. v710: VST3 shadow editors are offered
//! the container's DPI as an `IPlugViewContentScaleSupport` factor at
//! attach and again on every `WM_DPICHANGED` (a view that declines is the
//! normal answer); VST2 bitmap editors are still not re-scaled.

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::core::PCWSTR;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, ClientToScreen, CreateSolidBrush, EndPaint, GetDC, GetPixel, ReleaseDC, PAINTSTRUCT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AdjustWindowRect, AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
    DestroyWindow, DispatchMessageW, EnumChildWindows, EnumThreadWindows, GetClientRect,
    GetCursorPos, GetParent, GetWindow, GetWindowLongW, GetWindowRect, GetWindowTextLengthW,
    IsChild, IsWindow, IsWindowVisible, LoadCursorW, PeekMessageW, PostMessageW, RegisterClassExW,
    SetForegroundWindow, SetParent, SetWindowLongW, SetWindowPos, SetWindowTextW, ShowWindow,
    TrackPopupMenu, TranslateMessage, CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, GWL_EXSTYLE,
    GWL_STYLE, GW_OWNER, HTCAPTION, IDC_ARROW, MF_SEPARATOR, MF_STRING, MINMAXINFO, MSG, PM_REMOVE,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SW_SHOWNA,
    TPM_RETURNCMD,
    TPM_RIGHTBUTTON, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE, WM_DESTROY, WM_DPICHANGED,
    WM_GETMINMAXINFO, WM_NCRBUTTONUP, WM_PAINT, WM_SIZE, WNDCLASSEXW, WNDCLASS_STYLES, WS_CHILD,
    WS_CLIPCHILDREN, WS_EX_TOOLWINDOW, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};

use crate::vsthost::Vst2Handle;

/// v2380: slooper's edit keys, taken from the plugin (see the module docs).
#[path = "win32_keys.rs"]
mod keys;
use keys::KeyHook;

/// v2270: the mouse as the undo history's gesture finder needs it.
unsafe fn mouse(editor: HWND) -> super::knobs::Mouse {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON};
    use windows::Win32::UI::WindowsAndMessaging::WindowFromPoint;
    let down = [VK_LBUTTON, VK_MBUTTON, VK_RBUTTON].iter().any(|b| GetAsyncKeyState(b.0 as i32) < 0);
    let mut at = Default::default();
    let over = GetCursorPos(&mut at).is_ok() && {
        let w = WindowFromPoint(at);
        w == editor || IsChild(editor, w).as_bool()
    };
    super::knobs::Mouse { down, over }
}

// ---------------------------------------------------------------- constants
//
// Timing values are deliberately identical to the X11 twin (VERIFY
// patience, housekeeping beat, dead-editor patience): the same plugin
// toolkits are being waited on.

/// VST2 editor opcodes (aeff.h / vestige.h, cross-checked against the
/// vendored vst2 crate's OpCode enum).
const EFF_EDIT_OPEN: i32 = 14;
const EFF_EDIT_CLOSE: i32 = 15;
const EFF_EDIT_IDLE: i32 = 19;

// VST2.4 editor resize negotiation (aeff.h).
const EFF_EDIT_CAN_SIZE: i32 = 79;
const EFF_EDIT_SIZE: i32 = 80;

/// Distinctive container background (COLORREF 0x00BBGGRR of RGB(42,22,180)
/// — the X twin's `0x2A16B4`). The "did the plugin paint?" probe compares
/// pixels against THIS, never against black (the X twin documents why at
/// length; the reasoning is pixel-protocol-independent).
const CONTAINER_BG: u32 = 0x00B4_162A;
/// `GetPixel` failure / fully clipped answer.
const CLR_INVALID: u32 = 0xFFFF_FFFF;

/// Window-system housekeeping beat — see the X twin's v16 note: healthy
/// editors do not need existence checks every pump step.
const HOUSEKEEPING: Duration = Duration::from_millis(500);
/// Model-sync beat (VST3 shadow editors) — knob-freshness cadence.
const MODEL_SYNC: Duration = Duration::from_millis(150);
/// ~4 s of housekeeping ticks without proof of life means the editor died.
const DEAD_TICKS_PATIENCE: u32 = 8;
/// Verify patience: real time for the plugin to show a window.
const VERIFY_PATIENCE: Duration = Duration::from_secs(3);

/// Live editor windows across both generations (the pump thread reads this
/// through `vsthost::gui_tx` to pick its tick).
static EDITORS_ACTIVE: AtomicUsize = AtomicUsize::new(0);

/// How many plugin editor windows the GUI thread is serving right now.
pub fn editors_active() -> usize {
    EDITORS_ACTIVE.load(Ordering::Relaxed)
}

// --------------------------------------------------------------- probe mode
//
// Same crash-guard contract as the X twin: in the probe child every
// container is created WITHOUT `WS_VISIBLE` (never shown), so a safety
// check can never paint a window the user sees, while `effEditOpen` still
// runs the toolkit bootstrap the guard exists to catch.

static PROBE_MODE: AtomicBool = AtomicBool::new(false);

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

// ------------------------------------------------------------- embed (W8b)
//
// In-window editor dock: slooper's main window (the winit HWND) acts as
// the PARENT — the container is created as a plain `WS_CHILD` under it
// with no frame of its own, slooper draws the chrome (an egui window),
// and geometry is synced with [`set_container_rect`]. The seam used to
// be a process-global read inside `create_container`, ordered by the
// caller's BLOCKING `on_gui_thread` wait. v270 (card t_36d000e8) queued
// the creation jobs — the global now serves only the W8b tests and the
// probe children; the production open paths CAPTURE the parent on the
// GUI lane at open time (the `set_embed_parent` wrap is still strictly
// ordered around the call) and carry it into the job
// ([`create_container_at`]). The frozen `x11.rs` twin keeps its exact
// signatures. Probe children never set a parent; embed mode is opt-in
// via the Settings switch `win_editor_embed` (W8b p2, shipped) or the
// `SLOOPER_WIN_EMBED` force-override.

static EMBED_PARENT: AtomicUsize = AtomicUsize::new(0);

/// Enable / disable embedding for the next container creation (0 = off:
/// containers are W8a top-levels, the default). Only slooper's UI thread
/// calls this, wrapped around an editor open (see `ui.rs`
/// `plugin_window_open`). v270: the production open paths capture the
/// value on the UI thread at call time (the wrap is strictly ordered
/// around the call) — the global itself is only read by the W8b tests
/// and probe children, which run single-threaded.
pub fn set_embed_parent(handle: u64) {
    EMBED_PARENT.store(handle as usize, Ordering::SeqCst);
}

/// Is the `SLOOPER_WIN_EMBED` force-override set? Live env read (the suite's
/// env-swap discipline, same rule as `SLOOPER_SCAN_INLINE`), default OFF; the
/// UI ORs it with the Settings switch (`ui.rs` `embed_wanted`).
pub fn embed_requested() -> bool {
    std::env::var_os("SLOOPER_WIN_EMBED").is_some_and(|v| !v.is_empty())
}

fn embed_parent() -> Option<HWND> {
    let h = EMBED_PARENT.load(Ordering::SeqCst);
    (h != 0).then_some(HWND(h as *mut c_void))
}

/// The main window's HWND as seen from the UI thread (W8b's embed parent
/// candidate). Only slooper's UI thread (the caller: `App::logic`) owns
/// the winit main window; plugin containers live on the vst2-gui thread
/// and egui windows are GL-drawn, so this thread's top-level list holds
/// nothing else — the largest visible, titled, unowned window is THE
/// main window. `None` headless (no window station content to find).
pub fn main_thread_hwnd() -> Option<u64> {
    unsafe {
        let tid = windows::Win32::System::Threading::GetCurrentThreadId();
        let mut best: (i64, u64) = (0, 0);
        unsafe extern "system" fn collect(win: HWND, lp: LPARAM) -> windows::core::BOOL {
            unsafe {
                let best = &mut *(lp.0 as *mut (i64, u64));
                if !IsWindowVisible(win).as_bool() || GetWindowTextLengthW(win) <= 0 {
                    return windows::core::BOOL(1);
                }
                let style = WINDOW_STYLE(GetWindowLongW(win, GWL_STYLE) as u32);
                let ex = WINDOW_EX_STYLE(GetWindowLongW(win, GWL_EXSTYLE) as u32);
                if style.0 & WS_CHILD.0 != 0 || ex.0 & WS_EX_TOOLWINDOW.0 != 0 {
                    return windows::core::BOOL(1);
                }
                if GetWindow(win, GW_OWNER).is_ok() {
                    return windows::core::BOOL(1); // dialogs belong to someone
                }
                let mut rc = RECT::default();
                if GetClientRect(win, &mut rc).is_ok() {
                    let area = rc.right.max(0) as i64 * rc.bottom.max(0) as i64;
                    if area > best.0 {
                        *best = (area, win.0 as u64);
                    }
                }
                windows::core::BOOL(1)
            }
        }
        let _ = EnumThreadWindows(tid, Some(collect), LPARAM(&mut best as *mut _ as isize));
        (best.1 != 0).then_some(best.1)
    }
}

// The UI diffs slots before posting. A detach may already be ahead of
// this job in the queue. Recheck on execution, for *all* slot operations.
fn embedded_child(win: HWND) -> bool {
    unsafe { GetWindowLongW(win, GWL_STYLE) as u32 & WS_CHILD.0 != 0 }
}

/// W8b: move (and optionally resize) a container inside its embed parent's
/// client area (`w`/`h` <= 0 = move only). SYNCHRONOUS: containers are
/// owned by the vst2-gui thread, so callers elsewhere MUST route through
/// `vsthost::post` (the UI-thread site in `ui.rs` does — a direct
/// `SetWindowPos` could block the caller behind a GUI thread stuck in
/// plugin code). `false` when the window is gone or detached.
pub fn set_container_rect(handle: u64, x: i32, y: i32, w: i32, h: i32) -> bool {
    if handle == 0 {
        return false;
    }
    let win = hwnd_of(handle);
    unsafe {
        if !embedded_child(win) {
            return false;
        }
        let mut flags = SWP_NOZORDER | SWP_NOACTIVATE;
        if w <= 0 || h <= 0 {
            flags |= SWP_NOSIZE;
        }
        SetWindowPos(win, None, x, y, w.max(0), h.max(0), flags).is_ok()
    }
}

/// v456: scroll an embedded editor whose plugin area exceeds the slot.
/// The container stays pinned (origin law); the plugin's first sized
/// child window is moved to `(-ox, -oy)` inside it and the container's
/// client area clips the rest. `ox`/`oy` are non-negative physical px.
/// vst2-gui thread only (route through `vsthost::post`).
pub fn set_container_scroll(handle: u64, ox: i32, oy: i32) -> bool {
    if handle == 0 {
        return false;
    }
    let win = hwnd_of(handle);
    unsafe {
        if !embedded_child(win) {
            return false;
        }
        match first_sized_child(win) {
            Some((k, _, _, _)) => SetWindowPos(
                k,
                None,
                -ox.max(0),
                -oy.max(0),
                0,
                0,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOSIZE,
            )
            .is_ok(),
            None => false,
        }
    }
}

/// W8b p2-b: show/hide an embed container WITHOUT touching geometry or
/// activation (`SW_HIDE` / `SW_SHOWNA`). The chrome's hide policy needs
/// this because a native child window paints OVER egui's GL surface: while
/// an egui menu/popup is open (or a window is being carried across the
/// dock), the container must disappear or it would swallow the popup.
/// `false` when the window is gone or detached.
pub fn set_container_visible(handle: u64, show: bool) -> bool {
    if handle == 0 {
        return false;
    }
    let win = hwnd_of(handle);
    unsafe {
        if !embedded_child(win) {
            return false;
        }
        // The BOOL return is the PREVIOUS visibility state.
        let _ = ShowWindow(win, if show { SW_SHOWNA } else { SW_HIDE });
        true
    }
}

// ------------------------------------------------------- detach / re-dock (W8b p2-c)
//
// The SetParent toggle between the egui embed chrome and a native top-level
// window. There is deliberately NO host-side state machine for it: the LIVE
// WINDOW STYLE is the state (`container_is_detached` = "no `WS_CHILD`"), so
// the egui side reads the truth every frame and the re-dock coming from the
// native title-bar menu needs no channel back — both directions are style
// flips, and the chrome pass follows on the next frame. The window
// procedures and every `SetWindowPos`/`SetParent` here belong to the
// vst2-gui thread: UI-thread callers (`ui.rs`) MUST route through
// `vsthost::post`; `container_is_detached` is the exception — a style
// query dispatches nothing and is safe cross-thread.

/// Make an embedded container its own top-level window on the desktop,
/// keeping its current on-screen position (window rects are screen space
/// for children too). The embed parent is remembered for the re-dock.
/// `true` when the container IS a top-level afterwards — already-detached
/// is success (idempotent), which also covers containers born top-level:
/// W8a-style editors are "detached" by definition and the chrome pass
/// keeps its hands off them.
pub fn detach_to_toplevel(handle: u64) -> bool {
    detach_container(handle, None)
}

/// Drag drop, in physical pixels relative to the main client. Translate
/// while we still know the parent, not from the last (possibly clipped) slot.
pub(crate) fn detach_at(handle: u64, origin: (i32, i32)) -> bool {
    detach_container(handle, Some(origin))
}

fn detach_container(handle: u64, origin: Option<(i32, i32)>) -> bool {
    if handle == 0 {
        return false;
    }
    let win = hwnd_of(handle);
    unsafe {
        if !IsWindow(Some(win)).as_bool() {
            return false;
        }
        if WINDOW_STYLE(GetWindowLongW(win, GWL_STYLE) as u32).0 & WS_CHILD.0 == 0 {
            return true;
        }
        // Belt for containers whose parent was never recorded at creation
        // (there are none today; the toggle must still be able to undo).
        if let Ok(p) = GetParent(win) {
            if !p.is_invalid() {
                note_parent(win, p);
            }
        }
        let mut rc = RECT::default();
        let _ = GetWindowRect(win, &mut rc);
        // Still parked (its chrome never drew a slot): as a top-level it
        // would open beside the main window, possibly off the screen.
        // Start at the main window's corner instead.
        if let Some(p) = parent_of(win) {
            let mut o = POINT { x: 0, y: 0 };
            if ClientToScreen(p, &mut o).as_bool() && rc.right <= o.x && rc.bottom <= o.y {
                let (w, h) = (rc.right - rc.left, rc.bottom - rc.top);
                rc = RECT { left: o.x, top: o.y, right: o.x + w, bottom: o.y + h };
            }
        }
        let mut at = POINT { x: rc.left, y: rc.top };
        if let Some((x, y)) = origin {
            let Some(parent) = parent_of(win) else { return false };
            at = POINT { x, y };
            if !ClientToScreen(parent, &mut at).as_bool() {
                return false;
            }
        }
        let old = SetWindowLongW(win, GWL_STYLE, container_style(false, probe_mode()).0 as i32);
        if SetParent(win, None).is_err() {
            SetWindowLongW(win, GWL_STYLE, old);
            return false;
        }
        let (mut w, mut h) = ((rc.right - rc.left).max(8), (rc.bottom - rc.top).max(8));
        // v3410: all of the plugin, also when its slot showed only a part.
        if let Some((k, kw, kh, _)) = first_sized_child(win) {
            let _ = SetWindowPos(k, None, 0, 0, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
            let mut r = RECT { left: 0, top: 0, right: w.max(kw as i32), bottom: h.max(kh as i32) };
            if AdjustWindowRect(&mut r, frame_style(), false).is_ok() {
                (w, h) = (r.right - r.left, r.bottom - r.top);
            }
        }
        let flags = SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED;
        let _ = SetWindowPos(win, None, at.x, at.y, w, h, flags);
        // The carry/menu hid the child. Changing WS_VISIBLE alone is not
        // a show or a raise, and the chrome no longer manages this window.
        if !probe_mode() {
            let _ = ShowWindow(win, SW_SHOWNA);
            bring_to_front(win);
        }
        note_dpi(win, window_dpi(win));
        true
    }
}

/// The reverse toggle: pull a detached editor back under its remembered
/// embed parent (frame off, `WS_CHILD` on). The chrome pass notices the
/// style flip next frame and resumes chrome, geometry and hide policy.
/// `false` when the window is gone, was never embedded (no remembered
/// parent), or the main window it lived in has since been destroyed.
pub fn redock_to_embed(handle: u64) -> bool {
    if handle == 0 {
        return false;
    }
    let win = hwnd_of(handle);
    let Some(parent) = parent_of(win) else {
        return false;
    };
    unsafe {
        if !IsWindow(Some(win)).as_bool() {
            return false;
        }
        if WINDOW_STYLE(GetWindowLongW(win, GWL_STYLE) as u32).0 & WS_CHILD.0 != 0 {
            return IsChild(parent, win).as_bool(); // already back
        }
        let old = SetWindowLongW(win, GWL_STYLE, container_style(true, probe_mode()).0 as i32);
        let _ = SetParent(win, Some(parent));
        // SetParent returns the *previous* parent (null for a top-level).
        if !IsChild(parent, win).as_bool() {
            SetWindowLongW(win, GWL_STYLE, old);
            return false;
        }
        // Park keeping the size: the chrome sync pass lands the slot rect
        // on the next UI frame.
        let mut rc = RECT::default();
        let _ = GetWindowRect(win, &mut rc);
        let (x, y) = parked(rc.right - rc.left, rc.bottom - rc.top);
        let _ = SetWindowPos(
            win,
            None,
            x,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
        // A reparent doesn't guarantee WM_DPICHANGED. Supersede any
        // pending monitor scale before the view's next Live step.
        note_dpi(win, window_dpi(parent));
        true
    }
}

/// Is this live container currently NOT a `WS_CHILD` — i.e. outside the
/// embed chrome (user-detached, or born native W8a-style)? Reads the live
/// window style, the single source of truth for the toggle; `false` for a
/// null or gone handle (an honest "nothing to manage").
pub fn container_is_detached(handle: u64) -> bool {
    if handle == 0 {
        return false;
    }
    let win = hwnd_of(handle);
    unsafe {
        IsWindow(Some(win)).as_bool()
            && WINDOW_STYLE(GetWindowLongW(win, GWL_STYLE) as u32).0 & WS_CHILD.0 == 0
    }
}

// ------------------------------------------------------------------ tables
//
// Window-scoped state the window procedure needs but must NOT call into
// the plugin for (a plugin/UI thread could be inside `SendMessage` when
// Windows calls back): close requests, destroy notices, the v36 fixed
// pin, and pending container resizes. Every message lands in the queue of
// the owning (vst2-gui) thread, so the map is written and read there — the
// mutex is for the `PostMessage`-from-UI-thread edge, never for contention.

struct Tables {
    /// Containers whose `WM_CLOSE` (or `WM_DESTROY`) was seen — the
    /// `WM_DELETE_WINDOW` twin. Teardown consumes.
    closed: HashSet<isize>,
    /// v36: fixed client sizes (plugin refused `effEditCanSizeWindow`).
    pinned: HashMap<isize, (i32, i32)>,
    /// Newest container client-size report per window (`WM_SIZE`),
    /// consumed by the Live phase — the ConfigureNotify twin.
    resizes: HashMap<isize, (u32, u32)>,
    /// W8b p2-c: the remembered embed parent of every container born (or
    /// living) embedded — the re-dock target when the editor got its own
    /// top-level frame and the user asks for it back from the native
    /// title-bar menu.
    parent: HashMap<isize, isize>,
    /// v710: newest DPI a container's `WM_DPICHANGED` reported, consumed
    /// by the VST3 Live phase to re-offer the content scale (the window
    /// procedure must never call into the plugin).
    dpi: HashMap<isize, u32>,
}

fn tables() -> &'static Mutex<Tables> {
    static T: OnceLock<Mutex<Tables>> = OnceLock::new();
    T.get_or_init(|| {
        Mutex::new(Tables {
            closed: HashSet::new(),
            pinned: HashMap::new(),
            resizes: HashMap::new(),
            parent: HashMap::new(),
            dpi: HashMap::new(),
        })
    })
}

fn note_closed(win: HWND) {
    if let Ok(mut t) = tables().lock() {
        t.closed.insert(win.0 as isize);
    }
}

fn take_close_request(win: HWND) -> bool {
    tables()
        .lock()
        .map(|mut t| t.closed.remove(&(win.0 as isize)))
        .unwrap_or(false)
}

fn pinned_of(win: HWND) -> Option<(i32, i32)> {
    tables()
        .lock()
        .ok()
        .and_then(|t| t.pinned.get(&(win.0 as isize)).copied())
}

/// The size the user dragged the window to, for the plugin to follow.
///
/// Never for a docked container (v3410): it only ever takes the slot the
/// chrome drew, and the plugin owns its size. Passed on, a slot drawn before
/// the plugin's size was known shrank the plugin to it, for good.
fn take_resize(win: HWND) -> Option<(u32, u32)> {
    let size = tables().lock().ok()?.resizes.remove(&(win.0 as isize));
    size.filter(|_| container_is_detached(win.0 as u64))
}

fn forget_window(win: HWND) {
    if let Ok(mut t) = tables().lock() {
        let k = win.0 as isize;
        t.closed.remove(&k);
        t.pinned.remove(&k);
        t.resizes.remove(&k);
        t.parent.remove(&k);
        t.dpi.remove(&k);
    }
    super::edit_keys::forget(win.0 as u64);
}

fn window_dpi(win: HWND) -> u32 {
    unsafe { GetDpiForWindow(win) }
}

/// v710: record the DPI a `WM_DPICHANGED` announced for `win`.
fn note_dpi(win: HWND, dpi: u32) {
    if dpi == 0 {
        return;
    }
    if let Ok(mut t) = tables().lock() {
        t.dpi.insert(win.0 as isize, dpi);
    }
}

/// v710: take the pending DPI change for `win` (the Live phase re-offers
/// the content scale to the VST3 view).
fn take_dpi_change(win: HWND) -> Option<u32> {
    tables()
        .lock()
        .ok()
        .and_then(|mut t| t.dpi.remove(&(win.0 as isize)))
}

fn note_parent(win: HWND, parent: HWND) {
    if let Ok(mut t) = tables().lock() {
        t.parent.insert(win.0 as isize, parent.0 as isize);
    }
}

/// The remembered embed parent — `Some` only while it names a LIVE window
/// (a closed main window means re-dock is impossible, honestly).
fn parent_of(win: HWND) -> Option<HWND> {
    let v = tables()
        .lock()
        .ok()?
        .parent
        .get(&(win.0 as isize))
        .copied()?;
    let h = HWND(v as *mut c_void);
    unsafe { IsWindow(Some(h)).as_bool().then_some(h) }
}

/// Frame style every TOP-LEVEL container is created with (the pin math and
/// `WM_GETMINMAXINFO` must agree with this single constant).
fn frame_style() -> WINDOW_STYLE {
    WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN
}

/// The style a container is created with (pure — see
/// [`create_container`]). Split out because the GH runner window station
/// does NOT persist `WS_VISIBLE` into the live style (native CI first
/// contact: windows created with it report it absent), so the testable
/// contract is what we REQUEST plus the OS-retained bits (`WS_CHILD`,
/// frame absence) — never "the OS kept WS_VISIBLE".
fn container_style(embedded: bool, probe: bool) -> WINDOW_STYLE {
    let mut style = if embedded {
        WINDOW_STYLE(WS_CHILD.0 | WS_CLIPCHILDREN.0)
    } else {
        frame_style()
    };
    if !probe {
        style |= WS_VISIBLE;
    }
    style
}

/// Where an embedded container waits for its first chrome slot: just past
/// the top left of the parent's client area, where Windows clips all of it.
/// At (0, 0) the editor flashed over the main window's corner until the slot
/// landed (v3160). Hiding it instead would fail the live-child check, which
/// needs the plugin's window to be visible.
fn parked(w: i32, h: i32) -> (i32, i32) {
    (-w.max(8), -h.max(8))
}

/// Same, but the embed parent is EXPLICIT. v270 (card t_36d000e8): the
/// production open paths capture `embed_parent()` ON the GUI lane at
/// open time — the caller's `set_embed_parent` wrap is strictly ordered
/// around the call — and carry the parent into the QUEUED creation job.
/// The blocking `on_gui_thread` wait that used to guarantee the global's
/// ordering is gone, so a job-time global read would race the
/// `set_embed_parent(0)` clear. The W8b tests + probe children keep the
/// global-read wrapper above (probe children never embed).
unsafe fn create_container_at(
    title: &str,
    size: (i32, i32),
    embedded: Option<HWND>,
) -> Result<HWND, String> {
    let hinst = ensure_class()?;
    let tname = utf16(&format!("slooper \u{2014} {title}"));
    let style = container_style(embedded.is_some(), probe_mode());
    let (w, h) = (size.0.max(8), size.1.max(8));
    let (x, y) = match embedded {
        Some(_) => parked(w, h),
        None => (CW_USEDEFAULT, CW_USEDEFAULT),
    };
    unsafe {
        let win = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class_name(),
            PCWSTR(tname.as_ptr()),
            style,
            x,
            y,
            w,
            h,
            embedded,
            None,
            Some(hinst),
            None,
        )
        .map_err(|e| format!("CreateWindowExW refused: {e}"))?;
        // W8b p2-c: remember WHO the embed parent is — the detach/re-dock
        // toggle re-embeds into this very window even if the process-global
        // `EMBED_PARENT` seam has long been cleared again.
        if let Some(p) = embedded {
            note_parent(win, p);
        }
        Ok(win)
    }
}

/// Put an editor that has proven itself in front of slooper's main window.
/// `SetWindowPos` alone does not: the main window belongs to another thread
/// and has the foreground, and Windows kept the editor below it. With the main
/// window maximized the editor then opened out of sight (v3390). While the
/// user works in another program Windows refuses the foreground and flashes
/// the taskbar button instead.
///
/// The main window is not made the editor's owner, which would also keep it
/// on top: that ties the input of both threads together, so a plugin that
/// hangs would freeze slooper's window too.
unsafe fn bring_to_front(win: HWND) {
    // A probe's window stays unseen and leaves the focus where it is.
    if probe_mode() {
        return;
    }
    // `None` = HWND_TOP; the plugin's own rect stays as it is.
    let _ = SetWindowPos(win, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
    // A docked editor is part of the main window.
    if container_is_detached(win.0 as u64) {
        let _ = SetForegroundWindow(win);
    }
}

/// The container window procedure. It records control-plane work into the
/// tables and defers every plugin interaction to the pump — the same
/// discipline the crate's own editor windows use.
unsafe extern "system" fn container_proc(
    win: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        // Close asks never destroy here: teardown owns the order
        // (effEditClose / close_editor before DestroyWindow).
        WM_CLOSE => {
            note_closed(win);
            LRESULT(0)
        }
        WM_DESTROY => {
            // Something destroyed the container out from under us (the
            // DestroyNotify twin) — retire, and never double-destroy.
            note_closed(win);
            LRESULT(0)
        }
        WM_SIZE => {
            let w = (lparam.0 as u32) & 0xFFFF;
            let h = ((lparam.0 >> 16) as u32) & 0xFFFF;
            if w > 0 && h > 0 {
                if let Ok(mut t) = tables().lock() {
                    t.resizes.insert(win.0 as isize, (w, h));
                }
            }
            DefWindowProcW(win, msg, wparam, lparam)
        }
        WM_GETMINMAXINFO => {
            // v36 pin: a fixed-size plugin editor is unresizable —
            // min == max track size, so dragging the frame cannot expose
            // the sentinel background.
            if let Some((pw, ph)) = pinned_of(win) {
                let mmi = lparam.0 as *mut MINMAXINFO;
                let mut r = RECT {
                    left: 0,
                    top: 0,
                    right: pw.max(1),
                    bottom: ph.max(1),
                };
                if AdjustWindowRect(&mut r, frame_style(), false).is_ok() {
                    if let Some(mmi) = mmi.as_mut() {
                        let track = POINT {
                            x: r.right - r.left,
                            y: r.bottom - r.top,
                        };
                        mmi.ptMinTrackSize = track;
                        mmi.ptMaxTrackSize = track;
                    }
                    return LRESULT(0);
                }
            }
            DefWindowProcW(win, msg, wparam, lparam)
        }
        WM_DPICHANGED => {
            // v710: remember the new DPI for the VST3 content-scale
            // re-offer (consumed on the editor's own pump, never here).
            note_dpi(win, super::dpi_from_wparam(wparam.0));
            // Apply the DPI verdict synchronously (SetWindowPos may
            // re-enter messages, so do it before any table lock).
            if lparam.0 != 0 {
                let r = *(lparam.0 as *const RECT);
                let (x, y, w, h) = dpi_target(pinned_of(win), r, frame_style());
                let _ = SetWindowPos(win, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
            }
            LRESULT(0)
        }
        WM_NCRBUTTONUP => {
            // W8b p2-c: a right-click on the TITLE BAR of a detached
            // editor. The WNDCLASS is ours, so the re-dock menu lives here
            // without egui being one bit involved — and it is structurally
            // top-level-only (a `WS_CHILD` has no non-client area and can
            // never receive this message). TrackPopupMenu runs its own
            // modal message loop on this (the vst2-gui) thread: plugin
            // child windows keep getting their messages dispatched while
            // the menu is open; `effEditIdle` pauses until it closes — a
            // user-bounded stall, the same trade-off every Windows context
            // menu makes. Probe containers are never shown, and probe
            // mode refuses the menu outright as a pin.
            if wparam.0 as u32 == HTCAPTION && !probe_mode() {
                if let Some(cmd) = unsafe { editor_title_menu(win) } {
                    match cmd {
                        IDM_REDOCK => {
                            // Honest no-op when the main window is gone:
                            // the editor simply stays native.
                            let _ = redock_to_embed(win.0 as u64);
                        }
                        IDM_CLOSE => note_closed(win), // the WM_CLOSE twin
                        _ => {}
                    }
                }
                LRESULT(0)
            } else {
                DefWindowProcW(win, msg, wparam, lparam)
            }
        }
        WM_PAINT => {
            // Validate the region; the class brush paints the sentinel.
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(win, &mut ps);
            let _ = EndPaint(win, &ps);
            let _ = dc;
            LRESULT(0)
        }
        _ => DefWindowProcW(win, msg, wparam, lparam),
    }
}

/// `TrackPopupMenu` return values for the detached title-bar menu.
const IDM_REDOCK: usize = 0x5101;
const IDM_CLOSE: usize = 0x5102;

/// Build and track the detached editor's title-bar right-click menu at the
/// cursor. `TPM_RETURNCMD`: returns the picked command synchronously, `None`
/// on cancel. The re-dock row only exists while a live embed parent is
/// remembered — exactly the state `redock_to_embed` would act on.
unsafe fn editor_title_menu(win: HWND) -> Option<usize> {
    let menu = CreatePopupMenu().ok()?;
    let s_redock = utf16("Dock back into slooper");
    let s_close = utf16("Close editor");
    if parent_of(win).is_some() {
        let _ = AppendMenuW(menu, MF_STRING, IDM_REDOCK, PCWSTR(s_redock.as_ptr()));
    }
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    let _ = AppendMenuW(menu, MF_STRING, IDM_CLOSE, PCWSTR(s_close.as_ptr()));
    let mut pt = POINT::default();
    if GetCursorPos(&mut pt).is_err() {
        pt = POINT { x: 8, y: 8 };
    }
    // The classic pairing: foreground the window first, otherwise a click
    // outside the menu never dismisses it.
    let _ = SetForegroundWindow(win);
    let cmd = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_RIGHTBUTTON,
        pt.x,
        pt.y,
        None,
        win,
        None,
    );
    let _ = DestroyMenu(menu);
    (cmd.0 > 0).then_some(cmd.0 as usize)
}

/// Where a `WM_DPICHANGED` moves the container (the pure verdict the W8b
/// p2-c DPI check drives): a resizable plugin follows the OS-suggested
/// (DPI-scaled) rect, but a FIXED-size plugin (refused `effEditCanSize`)
/// has not rescaled its `effEditRect` — growing the frame would only
/// expose the sentinel background around content that never asked to grow.
/// So a pinned container takes the suggested POSITION and keeps the pinned
/// client size (frame-adjusted); per-monitor rescaling of plugin content
/// itself stays a W12 battery item.
fn dpi_target(pinned: Option<(i32, i32)>, r: RECT, frame: WINDOW_STYLE) -> (i32, i32, i32, i32) {
    let (x, y) = (r.left, r.top);
    let Some((pw, ph)) = pinned else {
        return (x, y, (r.right - r.left).max(8), (r.bottom - r.top).max(8));
    };
    let mut fr = RECT {
        left: 0,
        top: 0,
        right: pw.max(8),
        bottom: ph.max(8),
    };
    unsafe {
        if AdjustWindowRect(&mut fr, frame, false).is_ok() {
            (
                x,
                y,
                (fr.right - fr.left).max(8),
                (fr.bottom - fr.top).max(8),
            )
        } else {
            (x, y, pw.max(8), ph.max(8))
        }
    }
}

// ------------------------------------------------------------ window class

fn utf16(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn class_name() -> PCWSTR {
    static CL: OnceLock<Vec<u16>> = OnceLock::new();
    PCWSTR(
        CL.get_or_init(|| utf16("SlooperVstEditorContainer"))
            .as_ptr(),
    )
}

/// Register the container class once per process. The background brush is
/// the sentinel color and is intentionally leaked: a class brush lives as
/// long as the class, which lives as long as the process.
fn ensure_class() -> Result<HINSTANCE, String> {
    // Raw handle VALUE in the OnceLock: the windows-rs handle newtypes are
    // not Send, and a `static` must be.
    static INST: OnceLock<Result<isize, String>> = OnceLock::new();
    let h = INST
        .get_or_init(|| {
            let h =
                unsafe { windows::Win32::System::LibraryLoader::GetModuleHandleW(PCWSTR::null()) }
                    .map_err(|e| e.to_string())?;
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: WNDCLASS_STYLES(CS_HREDRAW.0 | CS_VREDRAW.0),
                lpfnWndProc: Some(container_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: HINSTANCE(h.0),
                hIcon: windows::Win32::UI::WindowsAndMessaging::HICON(ptr::null_mut()),
                hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.map_err(|e| e.to_string())?,
                hbrBackground: unsafe {
                    CreateSolidBrush(windows::Win32::Foundation::COLORREF(CONTAINER_BG))
                },
                lpszMenuName: PCWSTR::null(),
                lpszClassName: class_name(),
                hIconSm: windows::Win32::UI::WindowsAndMessaging::HICON(ptr::null_mut()),
            };
            if unsafe { RegisterClassExW(&wc) } == 0 {
                return Err(format!(
                    "RegisterClassExW: {}",
                    std::io::Error::last_os_error()
                ));
            }
            Ok(h.0 as isize)
        })
        .clone()
        .map_err(|e| e.clone())?;
    Ok(HINSTANCE(h as *mut c_void))
}

// ------------------------------------------------------------ win32 helpers

/// Drain and dispatch every pending message for this thread's windows,
/// bounded per call like the X twin's event pump. The plugin's child
/// window procedures run inside `DispatchMessageW` — a plugin that throws
/// a C++ exception through here is caught upstream (the caller wraps
/// `pump_editors` in the `ffiguard` firewall).
fn pump_messages() {
    unsafe {
        let mut msg = MSG::default();
        let mut drained = 0;
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
            drained += 1;
            if drained >= 512 {
                break;
            }
        }
    }
}

fn hwnd_of(handle: u64) -> HWND {
    HWND(handle as *mut c_void)
}

/// Test hook (v24 contract, both twins): is container `hwnd` currently
/// visible? Probe containers NEVER report `true` (never shown); a normal
/// host container reports `true` as soon as it is mapped. `None` if the
/// window is gone.
pub fn container_is_viewable(handle: u64) -> Option<bool> {
    let win = hwnd_of(handle);
    unsafe {
        if IsWindow(Some(win)).as_bool() {
            Some(IsWindowVisible(win).as_bool())
        } else {
            None
        }
    }
}

/// The close-button twin of the X11 path's `WM_DELETE_WINDOW` client
/// message: post `WM_CLOSE` to an arbitrary container. Our window
/// procedure records it; the pump tears down in the host's order.
pub fn request_wm_delete(handle: u64) -> bool {
    // Real Win32 accepts PostMessageW(NULL) as a thread-message post and
    // returns TRUE; the X11 twin's honest refusal on an invalid window is
    // the contract shared call sites rely on (and the w8 pin asserts).
    if handle == 0 {
        return false;
    }
    unsafe { PostMessageW(Some(hwnd_of(handle)), WM_CLOSE, WPARAM(0), LPARAM(0)).is_ok() }
}

unsafe fn child_windows(win: HWND) -> Vec<(HWND, u32, u32, bool)> {
    unsafe {
        let mut out: Vec<(HWND, u32, u32, bool)> = Vec::new();
        unsafe extern "system" fn collect(h: HWND, lp: LPARAM) -> windows::core::BOOL {
            let v = &mut *(lp.0 as *mut Vec<(HWND, u32, u32, bool)>);
            let mut rc = RECT::default();
            let (w, hh) = if GetClientRect(h, &mut rc).is_ok() {
                ((rc.right.max(0)) as u32, (rc.bottom.max(0)) as u32)
            } else {
                (0, 0)
            };
            v.push((h, w, hh, IsWindowVisible(h).as_bool()));
            windows::core::BOOL(1)
        }
        let _ = EnumChildWindows(
            Some(win),
            Some(collect),
            LPARAM(&mut out as *mut _ as isize),
        );
        out
    }
}

/// First plugin child window with non-degenerate geometry (created AND
/// sized — the 1x1 child is the tell-tale of a mid-build crash, same rule
/// as the X twin).
unsafe fn first_sized_child(win: HWND) -> Option<(HWND, u32, u32, bool)> {
    child_windows(win)
        .into_iter()
        .find(|(_, w, h, _)| *w > 0 && *h > 0)
}

/// Once proven, a live editor must survive a long carry. A hidden host
/// child clips every pixel and makes IsWindowVisible false for its entire
/// subtree. Resume the ordinary watchdog as soon as the slot is shown.
unsafe fn editor_alive(win: HWND) -> bool {
    (embedded_child(win) && !IsWindowVisible(win).as_bool())
        || first_sized_child(win).is_some_and(|(_, w, h, vis)| w >= 8 && h >= 8 && vis)
        || container_painted(win)
}

/// Child count for the UI (the XQueryTree twin).
unsafe fn count_children(win: HWND) -> usize {
    child_windows(win).len()
}

/// True when a corner probe of the container holds any pixel that is
/// neither the sentinel nor the all-zero "nothing painted yet" state —
/// proof of direct drawing on the container (see the module docs for why
/// the child-live branch carries most Windows plugins).
unsafe fn container_painted(win: HWND) -> bool {
    unsafe {
        if !IsWindow(Some(win)).as_bool() {
            return false;
        }
        let mut rc = RECT::default();
        if GetClientRect(win, &mut rc).is_err() {
            return false;
        }
        let (cw, ch) = (rc.right.min(24), rc.bottom.min(24));
        if cw <= 0 || ch <= 0 {
            return false;
        }
        let dc = GetDC(Some(win));
        if dc.is_invalid() {
            return false;
        }
        let mut hit = false;
        'probe: for y in 0..ch {
            for x in 0..cw {
                let p = GetPixel(dc, x, y).0;
                if p != CONTAINER_BG && p != 0 && p != CLR_INVALID {
                    hit = true;
                    break 'probe;
                }
            }
        }
        ReleaseDC(Some(win), dc);
        hit
    }
}

/// Resize a top-level so its CLIENT area is exactly `(w, h)` (plugin rects
/// are client rects, Win32 window sizes are frame rects) without moving it.
///
/// An embedded child is left alone: the chrome owns its rect. The plugin's
/// size reaches the chrome through `Shared`, and `embed_sync_pass` only
/// re-lands a slot that CHANGED, so a container moved or grown from here
/// would stay outside its slot.
unsafe fn set_client_size(win: HWND, w: i32, h: i32) {
    unsafe {
        if GetWindowLongW(win, GWL_STYLE) as u32 & WS_CHILD.0 != 0 {
            return;
        }
        let mut r = RECT {
            left: 0,
            top: 0,
            right: w.max(8),
            bottom: h.max(8),
        };
        if AdjustWindowRect(&mut r, frame_style(), false).is_ok() {
            let _ = SetWindowPos(
                win,
                None,
                0,
                0,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
}

/// v36: pin / release the fixed client size (the WM_NORMAL_HINTS twin).
fn lock_wm_size(win: HWND, size: Option<(i32, i32)>) {
    if let Ok(mut t) = tables().lock() {
        match size {
            Some(s) => {
                t.pinned.insert(win.0 as isize, s);
            }
            None => {
                t.pinned.remove(&(win.0 as isize));
            }
        }
    }
    if let Some((w, h)) = size {
        unsafe { set_client_size(win, w, h) };
    }
}

// ----------------------------------------------------------------- VST2 core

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
    hwnd: Arc<AtomicUsize>,
    /// v20 (VST3 editors): the shadow's serialized component state,
    /// captured at teardown when the user changed something.
    state: Arc<Mutex<Option<Vec<u8>>>>,
    /// v23: alongside the chunk, the shadow's own (parameter id,
    /// normalized value) list at harvest time.
    params: SharedPatch,
}

use super::SharedPatch;
use super::edit_rect_locked;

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
            hwnd: Arc::new(AtomicUsize::new(0)),
        }
    }
}

/// A hosted plugin editor. Every editor operation (open, idle pump,
/// resize, close) runs on the ONE shared VST GUI thread (see
/// `vsthost::open`) — the same thread that instantiated the plugin.
pub struct EditorWindow {
    path: String,
    /// v1570: which plugin of a multi-plugin file (see [`Self::bind_plugin`]).
    plugin_id: Option<String>,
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
    /// The host container's HWND (0 until the GUI thread creates it).
    hwnd: Arc<AtomicUsize>,
    /// v20: VST3 shadow-editor state hand-off (see `Shared::state`).
    state: Arc<Mutex<Option<Vec<u8>>>>,
    /// v23: shadow parameter hand-off (see `Shared::params`).
    params: SharedPatch,
}

impl EditorWindow {
    /// v20: take the VST3 shadow's state chunk if the user changed the
    /// plugin through its own GUI.
    pub fn take_state(&mut self) -> Option<Vec<u8>> {
        self.state.lock().ok().and_then(|mut c| c.take())
    }

    /// v23: take the FULL harvest — state chunk plus the shadow's own
    /// parameter values at teardown.
    pub fn take_patch(&mut self) -> Option<crate::vsthost::VstPatch> {
        super::assemble_patch(&self.state, &self.params)
    }

    /// v22: non-destructive peek at the harvested chunk (see `take_state`).
    pub fn state_snapshot(&self) -> Option<Vec<u8>> {
        self.state.lock().ok().and_then(|c| c.clone())
    }

    /// v1590: harvest this window's VST3 instance NOW, for a save. A change
    /// made inside the plugin that it never reports (a Cardinal cable) arms
    /// no periodic harvest, so the snapshot is older than the sound. `true`
    /// = [`Self::state_snapshot`] is current; a closed window or another
    /// format has nothing to add and answers `true`.
    pub(crate) fn request_snapshot(&self) -> std::sync::mpsc::Receiver<bool> {
        let (tx, rx) = std::sync::mpsc::channel();
        let closed = self.closed.clone();
        crate::vsthost::post(move || {
            REG3.with(|reg| {
                let mut reg = reg.borrow_mut();
                let editor = reg.iter_mut().find(|e| Arc::ptr_eq(&e.shared.closed, &closed));
                let _ = tx.send(editor.is_none_or(|e| e.harvest()));
            });
        });
        rx
    }

    /// Plugin path this editor was opened for (stale-editor detection).
    pub fn path(&self) -> &str {
        &self.path
    }
    /// v1570: remember which plugin of its file this window belongs to.
    pub fn bind_plugin(&mut self, plugin_id: Option<&str>) {
        self.plugin_id = plugin_id.map(str::to_string);
    }
    /// v1570: the id given to [`Self::bind_plugin`].
    pub fn plugin_id(&self) -> Option<&str> {
        self.plugin_id.as_deref()
    }
    /// v85: identity the window carries (plugin name + track/slot) — the
    /// honest subject for status echoes; empty only for handles created
    /// before this field existed (there are none).
    pub fn identity(&self) -> &str {
        &self.identity
    }
    /// v1290: rename the open window (a track rename), on the GUI thread
    /// that owns it.
    pub fn retitle(&mut self, title: &str) {
        self.identity = title.to_string();
        let (hwnd, closed) = (self.hwnd.clone(), self.closed.clone());
        let t = utf16(&super::identity_title(title));
        crate::vsthost::post(move || {
            let win = hwnd.load(Ordering::SeqCst);
            if win != 0 && !closed.load(Ordering::SeqCst) {
                unsafe {
                    let _ = SetWindowTextW(HWND(win as *mut _), PCWSTR(t.as_ptr()));
                }
            }
        });
    }
    /// True once the editor has retired.
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }
    /// The plugin accepted the open but its editor failed afterwards.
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
    /// True once the plugin's own editor window has been seen visible with
    /// real geometry (the container is showing live plugin UI).
    pub fn painted(&self) -> bool {
        self.painted.load(Ordering::SeqCst)
    }
    /// Windows the plugin has parented into our container.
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
    /// The host container window's HWND, or 0 before the GUI thread has
    /// created it (integration tests / close-button injection).
    pub fn xid(&self) -> u64 {
        self.hwnd.load(Ordering::SeqCst) as u64
    }
    /// Retire the editor: ask the GUI thread to close it and wait (with a
    /// bound) for the `effEditClose` + window teardown to finish.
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

/// Open a VST2 plugin's editor in a new top-level Win32 container.
/// `ae` is the raw `AEffect` dispatcher handle from `vsthost`; the GUI
/// thread keeps using it, so the plugin instance must outlive the returned
/// handle (slooper closes editors before unloading, see `ui.rs`).
pub fn open_editor(
    handle: &Vst2Handle,
    path: &str,
    title: &str,
    cells: Arc<crate::vsthost::VstParams>,
    ncell: usize,
) -> Result<EditorWindow, String> {
    if !x11_available() {
        return Err("no Win32 window station (VST2 editors need a desktop session)".into());
    }
    let shared = Shared::new();
    let ae = *handle;
    let title = title.to_string();
    // v85: the handle keeps its own copy — the GUI thread closure moves
    // `title`, and status echoes need the identity after the open returns.
    let identity = title.clone();
    let s2 = shared.clone();
    // v270 (card t_36d000e8): the embed parent is read ON the GUI lane
    // at open time — the caller's `set_embed_parent` wrap is strictly
    // ordered around this call — and CAPTURED into the job as a raw
    // handle value (HWND is not Send; the job rebuilds it on the GUI
    // thread). With the blocking wait gone, that wait WAS the W8b
    // happens-before edge. Creation (container window + effEditOpen) is
    // queued on the GUI thread and never awaited; the shared flags carry
    // the verdict (same shape as the CLAP async twin).
    let parent = embed_parent().map(|h| h.0 as usize);
    crate::vsthost::post(move || {
        REG.with(|reg| {
            // SAFETY: runs on the GUI thread, the sole owner of all
            // editor state (see module docs).
            if let Some(e) = unsafe { make_editor(ae, &title, s2, cells, ncell, parent) } {
                reg.borrow_mut().push(e);
            }
        });
    });
    Ok(EditorWindow {
        path: path.to_string(),
        identity,
        plugin_id: None,
        stop: shared.stop.clone(),
        closed: shared.closed.clone(),
        open_failed: shared.open_failed.clone(),
        painted: shared.painted.clone(),
        children: shared.children.clone(),
        width: shared.width.clone(),
        height: shared.height.clone(),
        hwnd: shared.hwnd.clone(),
        state: shared.state.clone(),
        params: shared.params.clone(),
    })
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
/// VST GUI thread between jobs — never from another thread. Win32's single
/// per-thread queue is drained ONCE per tick; both generations then step.
pub fn pump_editors() {
    pump_messages();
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
    /// Waiting for the plugin to prove it painted.
    Verify {
        it: u32,
    },
    Live {
        last_size: (i32, i32),
        /// Container client size last routed to the plugin.
        last_container: (u32, u32),
    },
    Done,
}

struct Editor {
    handle: Vst2Handle,
    /// v36: `Some(size)` while the frame is pinned to a fixed editor size
    /// (plugin refused `effEditCanSizeWindow`). Same contract as the X11
    /// twin.
    fixed: Option<(i32, i32)>,
    /// v3410: the plugin cannot resize itself, so its window was resized for
    /// it. Undone when the editor docks.
    stretched: bool,
    /// v22: live readback plumbing (see the X twin's `sync_cells` note).
    cells: Arc<crate::vsthost::VstParams>,
    ncell: usize,
    /// v238: rotating cursor for the budgeted housekeeping pull
    /// (see [`super::PullBudget`]); parked at 0 for normal plugins.
    pull: super::PullBudget,
    /// v2270: finds the user's edits for the undo history.
    watch: super::knobs::KnobWatch,
    win: HWND,
    title: String,
    phase: Phase,
    shared: Shared,
    dbg: bool,
    created: Instant,
    house: Instant,
    dead_ticks: u32,
    _keys: KeyHook,
}

/// Create the container and dispatch `effEditOpen` — all on the GUI
/// thread. `None` (with the failure flags already set) when the window
/// cannot be created.
unsafe fn make_editor(
    handle: Vst2Handle,
    title: &str,
    shared: Shared,
    cells: Arc<crate::vsthost::VstParams>,
    ncell: usize,
    parent: Option<usize>,
) -> Option<Editor> {
    // v270: the embed parent crosses the thread boundary as a raw
    // handle value (HWND is not Send — the EMBED_PARENT global and
    // `shared.hwnd` use the same usize representation) and is rebuilt
    // here, on the GUI thread, inside the job.
    let parent = parent.map(|h| HWND(h as *mut c_void));
    let dbg = std::env::var_os("SLOOPER_VSTEDIT_DEBUG").is_some();
    // (bisect) fixed seed size, same constant as the X twin.
    let (w0, h0) = (640i32, 420i32);
    // Container creation (top-level or W8b embed child) is shared with
    // VST3 — see [`create_container_at`]; the parent is the one captured
    // at open time (v270), never a job-time global read. Probe containers
    // are created UNSEEN (no `WS_VISIBLE`) — the initially-unmapped
    // container twin (v24).
    let win = match unsafe { create_container_at(title, (w0, h0), parent) } {
        Ok(w) => w,
        Err(e) => {
            if dbg {
                eprintln!("[vstedit] {title}: {e}");
            }
            shared.open_failed.store(true, Ordering::SeqCst);
            shared.closed.store(true, Ordering::SeqCst);
            return None;
        }
    };
    shared.hwnd.store(win.0 as usize, Ordering::SeqCst);
    let opened = handle.dispatch(EFF_EDIT_OPEN, 0, 0, win.0, 0.0);
    if dbg {
        eprintln!(
            "[vstedit] {title}: effEditOpen -> {opened} (hwnd {:?}, gui thread)",
            win.0
        );
    }
    // The VST2 spec says 0 == success, but plenty of toolkits return a
    // "true" flag (1) for a SUCCESSFUL open — the verification below is
    // the real judge: if the plugin draws, it opened, whatever it said.
    EDITORS_ACTIVE.fetch_add(1, Ordering::Relaxed);
    Some(Editor {
        handle,
        fixed: None,
        stretched: false,
        watch: super::knobs::KnobWatch::new(cells.clone(), true),
        cells,
        ncell,
        pull: super::PullBudget::new(),
        win,
        title: title.to_string(),
        phase: Phase::Verify { it: 0 },
        shared,
        dbg,
        created: Instant::now(),
        house: Instant::now(),
        dead_ticks: 0,
        _keys: KeyHook::new(),
    })
}

/// The size of the plugin in `win`. A docked plugin that tells none has the
/// size of its window: the chrome waits for one (v3410).
unsafe fn plugin_size(handle: &Vst2Handle, win: HWND) -> Option<(i32, i32)> {
    edit_rect_locked(handle).or_else(|| {
        if container_is_detached(win.0 as u64) {
            return None;
        }
        let (_, w, h, _) = unsafe { first_sized_child(win) }?;
        Some((w as i32, h as i32))
    })
}

impl Editor {
    /// One pump iteration: message queue already drained by
    /// `pump_editors`; here: close verdict, idle dispatch, state advance.
    fn step(&mut self) {
        unsafe {
            match self.phase {
                Phase::Done => {}
                Phase::Verify { it } => {
                    // The user can hit the close button while we are
                    // still verifying: honour it instead of holding a
                    // doomed window.
                    if take_close_request(self.win) {
                        self.teardown(false);
                        return;
                    }
                    self.handle
                        .dispatch(EFF_EDIT_IDLE, 0, 0, ptr::null_mut(), 0.0);
                    // v3410: docked, the chrome gives no slot before it knows
                    // the size, and an editor that paints on the container
                    // itself cannot prove itself without one.
                    if self.shared.width.load(Ordering::SeqCst) == 0 && !container_is_detached(self.win.0 as u64) {
                        if let Some((w, h)) = plugin_size(&self.handle, self.win) {
                            self.shared.height.store(h, Ordering::SeqCst);
                            self.shared.width.store(w, Ordering::SeqCst);
                        }
                    }
                    // A child counts as a live editor only when VISIBLE
                    // with real geometry (the mapped+geometry rule of the
                    // X twin translated to `WS_VISIBLE` + client rect —
                    // Win32's `IsWindowVisible` reports "should be
                    // visible", so a probe container's hidden-but-shown
                    // child still proves the toolkit bootstrap ran).
                    // Direct-draw editors paint ON the container and never
                    // create a child, so check real pixels too.
                    let child_live = first_sized_child(self.win)
                        .is_some_and(|(_, w, h, vis)| w >= 8 && h >= 8 && vis);
                    let px = container_painted(self.win);
                    if self.dbg && (it < 3 || it % 10 == 0) {
                        eprintln!("[vstedit] verify {it}: live-child={child_live} px={px}");
                    }
                    if child_live || px {
                        self.shared.painted.store(true, Ordering::SeqCst);
                        // v3440: fit the frame before Live passes its size
                        // on. The start size waits there like a drag, and a
                        // plugin that tells the size of its window kept it.
                        if let Some((w, h)) = edit_rect_locked(&self.handle) {
                            set_client_size(self.win, w, h);
                        }
                        self.decorate();
                        self.phase = Phase::Live {
                            last_size: (0, 0),
                            last_container: (0, 0),
                        };
                        return;
                    }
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
                    if take_close_request(self.win) {
                        self.teardown(false);
                        return;
                    }
                    // The plugin's editor event loop runs here (FLTK and
                    // friends service input from effEditIdle; JUCE/VSTGUI
                    // service themselves through the pump above).
                    self.handle
                        .dispatch(EFF_EDIT_IDLE, 0, 0, ptr::null_mut(), 0.0);
                    // v2270: find the user's edits, show host writes, and
                    // read the parameters back.
                    // v238: the pull is BUDGETED (see the X twin's note); the
                    // teardown readback stays full, so persistence is exact.
                    let now = Instant::now();
                    self.watch.step(
                        now,
                        || self.cells.reports().pop_vst2(self.ncell, |k| self.handle.get_param(k as i32)),
                        || mouse(self.win),
                        |k| Some(self.handle.get_param(k as i32)),
                    );
                    self.watch.deliver(now, |k, v| {
                        self.handle.set_param(k as i32, v);
                        true
                    });
                    if self.watch.pull_due(now) {
                        let n = self.pull.beat(self.ncell, |k| {
                            self.watch.saw(now, k, self.handle.get_param(k as i32));
                        });
                        self.watch.pulled(n);
                    }
                    self.watch.send_keys(self.win.0 as u64);
                    // v36: audioMasterSizeWindow — the plugin asked to
                    // resize its own window. Grow the container to exactly
                    // what it asked for.
                    if let Some((w, h)) = vst2::host::take_size_request(self.handle.as_usize()) {
                        if w >= 8 && h >= 8 {
                            if self.fixed.is_some() {
                                self.fixed = Some((w, h));
                                lock_wm_size(self.win, Some((w, h)));
                            }
                            set_client_size(self.win, w, h);
                            self.shared.width.store(w, Ordering::SeqCst);
                            self.shared.height.store(h, Ordering::SeqCst);
                        }
                    }
                    // The user dragged the frame (R1b parity with the X
                    // twin): route it through the plugin.
                    if let Some((w, h)) = take_resize(self.win) {
                        if let Some((fw, fh)) = self.fixed {
                            // v36: pinned editor — any slipped resize
                            // snaps straight back; never routed.
                            set_client_size(self.win, fw, fh);
                            let _ = (w, h);
                        } else if (w, h) != *last_container && w >= 8 && h >= 8 {
                            *last_container = (w, h);
                            let can = {
                                let _loader = crate::vsthost::vst_loader_lock();
                                self.handle.dispatch(EFF_EDIT_CAN_SIZE, 0, 0, ptr::null_mut(), 0.0)
                                    != 0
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
                                // Stubborn child-window toolkits: resize
                                // the child; Windows itself sends it the
                                // WM_SIZE its layout code listens for.
                                if let Some((k, _, _, _)) = first_sized_child(self.win) {
                                    self.stretched = true;
                                    let _ = SetWindowPos(
                                        k,
                                        None,
                                        0,
                                        0,
                                        w as i32,
                                        h as i32,
                                        SWP_NOZORDER | SWP_NOACTIVATE,
                                    );
                                }
                            }
                        }
                    }
                    if self.stretched && !container_is_detached(self.win.0 as u64) {
                        self.stretched = false;
                        if let (Some((w, h)), Some((k, ..))) = (plugin_size(&self.handle, self.win), first_sized_child(self.win)) {
                            let _ = SetWindowPos(k, None, 0, 0, w, h, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
                        }
                    }
                    // Window-system housekeeping on a timer (v16 parity).
                    if self.house.elapsed() >= HOUSEKEEPING {
                        self.house = Instant::now();
                        let kids = count_children(self.win);
                        self.shared.children.store(kids, Ordering::SeqCst);
                        // Dead-editor watchdog.
                        let alive = editor_alive(self.win);
                        self.dead_ticks = if alive { 0 } else { self.dead_ticks + 1 };
                        if self.dead_ticks > DEAD_TICKS_PATIENCE {
                            self.teardown(true);
                            return;
                        }
                        // Rect + size handling; the plugin owns its size.
                        if let Some((w, h)) = plugin_size(&self.handle, self.win) {
                            self.shared.width.store(w, Ordering::SeqCst);
                            self.shared.height.store(h, Ordering::SeqCst);
                            if (w, h) != *last_size && w > 0 && h > 0 {
                                *last_size = (w, h);
                                set_client_size(self.win, w, h);
                                // v36: re-pin a pinned editor whose PLUGIN
                                // changed the size (preset load, patch).
                                if self.fixed.is_some() {
                                    self.fixed = Some((w, h));
                                    lock_wm_size(self.win, Some((w, h)));
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    /// Name — re-asserted once the editor has proven itself, mirroring the
    /// X twin's decorate beat (there is no WM handshake to wait for on
    /// Win32, so this is purely cosmetic symmetry).
    unsafe fn decorate(&mut self) {
        let t = utf16(&super::identity_title(&self.title));
        let _ = SetWindowTextW(self.win, PCWSTR(t.as_ptr()));
        // v85: front-on-open parity with the X twin's XRaiseWindow (see
        // its decorate note).
        bring_to_front(self.win);
    }

    /// `effEditClose`, destroy the container, mark retired. `refused`
    /// reports the death as an open failure so the UI drops to (or keeps)
    /// the slider panel.
    fn teardown(&mut self, refused: bool) {
        unsafe {
            // v22: final readback so the last gesture inside the plugin's
            // own GUI (within the last housekeeping tick) is persisted.
            // Skipped on refused teardowns — a watchdog-killed instance may
            // not survive parameter calls.
            if !refused {
                let now = Instant::now();
                let read = |k: usize| Some(self.handle.get_param(k as i32));
                self.watch.step(now, || self.cells.reports().pop_vst2(self.ncell, |k| self.handle.get_param(k as i32)), || mouse(self.win), read);
                for k in 0..self.ncell {
                    self.watch.saw(now, k, self.handle.get_param(k as i32));
                }
            }
            if self.shared.hwnd.load(Ordering::SeqCst) != 0 {
                EDITORS_ACTIVE.fetch_sub(1, Ordering::Relaxed);
                {
                    let _loader = crate::vsthost::vst_loader_lock();
                    self.handle
                        .dispatch(EFF_EDIT_CLOSE, 0, 0, ptr::null_mut(), 0.0);
                }
                if IsWindow(Some(self.win)).as_bool() {
                    let _ = DestroyWindow(self.win);
                }
                forget_window(self.win);
            }
            self.shared.open_failed.store(refused, Ordering::SeqCst);
            self.shared.closed.store(true, Ordering::SeqCst);
            self.phase = Phase::Done;
        }
    }
}

impl Drop for Editor {
    fn drop(&mut self) {
        // Every retire path runs teardown() before removal from REG; this
        // is the belt for any path that forgets.
        if !matches!(self.phase, Phase::Done) {
            self.teardown(true);
        }
    }
}

// ------------------------------------------------------------ VST3 editors
//
// Same shadow-instance architecture as the X twin (see its module notes):
// the sounding instance belongs to the realtime runner; the editor embeds
// a SHADOW instance primed from the shared parameter cells, and every edit
// the view reports is routed back through the same cells the sliders use.
// All plugin-side logic below is OS-independent and mirrors the X twin
// verbatim; only the container calls differ.

struct Editor3 {
    /// The SOUNDING instance's editor handle (v1530): no second plugin is
    /// loaded. `Option` so teardown can hand it back exactly once.
    plugin: Option<vst3_host::LiveEditor>,
    /// Keeps the sounding instance alive while its window is open.
    entry: Arc<crate::vsthost::RtStageEntry>,
    /// v36: `Some(size)` while the frame is pinned.
    fixed: Option<(i32, i32)>,
    /// Parameter sync between the window and the live cells.
    live: super::LiveSync,
    win: HWND,
    title: String,
    phase: Phase,
    shared: Shared,
    dbg: bool,
    created: Instant,
    house: Instant,
    dead_ticks: u32,
    _keys: KeyHook,
    /// v20/v221: harvest gate — sticky "the user demonstrably edited
    /// through this window" verdict (plugin-UI edit, restartComponent,
    /// model-sync diff, host injection) gating the teardown harvest,
    /// PLUS the edge-triggered, quiescence-gated periodic save_state
    /// (v221; see the X twin + [`super::HarvestGate`]).
    harvest: super::HarvestGate,
    /// Model-sync beat.
    sync: Instant,
}

/// Open the SOUNDING VST3 instance's own editor window. Mirrors
/// [`open_editor`] from the caller's side — same handle type, same
/// verified-paint rule, same close-button behaviour, same GUI-thread
/// ownership.
pub fn open_vst3_editor(
    path: &str,
    title: &str,
    entry: Arc<crate::vsthost::RtStageEntry>,
    ids: Vec<u32>,
    writable: Vec<bool>,
    params: Arc<crate::vsthost::VstParams>,
) -> Result<EditorWindow, String> {
    if !x11_available() {
        return Err("no Win32 window station (VST3 editors need a desktop session)".into());
    }
    let shared = Shared::new();
    let title = title.to_string();
    let identity = title.clone(); // v85: same reason as open_editor
    let path_h = path.to_string();
    let s2 = shared.clone();
    // v270 (card t_36d000e8): embed parent captured at open time as a
    // raw handle value (see `open_editor`); creation is queued, never
    // awaited.
    let parent = embed_parent().map(|h| h.0 as usize);
    crate::vsthost::post(move || {
        REG3.with(|reg| {
            // SAFETY: runs on the GUI thread, the sole owner of all
            // editor state (see module docs).
            if let Some(e) =
                unsafe { make_editor3(title, entry, ids, writable, params, s2, parent) }
            {
                reg.borrow_mut().push(e);
            }
        });
    });

    Ok(EditorWindow {
        path: path_h,
        identity,
        plugin_id: None,
        stop: shared.stop.clone(),
        closed: shared.closed.clone(),
        open_failed: shared.open_failed.clone(),
        painted: shared.painted.clone(),
        children: shared.children.clone(),
        width: shared.width.clone(),
        height: shared.height.clone(),
        hwnd: shared.hwnd.clone(),
        state: shared.state.clone(),
        params: shared.params.clone(),
    })
}

thread_local! {
    static REG3: std::cell::RefCell<Vec<Editor3>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Test/automation hook: inject a parameter edit into the live VST3
/// shadow editor owning container `hwnd`. Same route as the plugin's own
/// UI. Applied on the shared VST GUI thread.
pub fn inject_shadow_edit(hwnd: u64, cell: usize, v: f32) {
    crate::vsthost::post(move || {
        REG3.with(|reg| {
            for e in reg.borrow_mut().iter_mut() {
                if e.shared.hwnd.load(Ordering::SeqCst) as u64 == hwnd {
                    let _ = e.inject_edit(cell, v);
                }
            }
        });
    })
}

/// Test hook (v24): change the editor MODEL for cell `cell` and write
/// NOTHING else — see the X twin.
pub fn mutate_shadow_model(hwnd: u64, cell: usize, v: f32) {
    crate::vsthost::post(move || {
        REG3.with(|reg| {
            for e in reg.borrow_mut().iter_mut() {
                if e.shared.hwnd.load(Ordering::SeqCst) as u64 == hwnd {
                    if let Some(p) = e.plugin.as_mut() {
                        e.live.mutate_model(p, cell, v);
                    }
                }
            }
        });
    })
}

/// Advance every open VST3 editor one step; called by `pump_editors` on
/// the shared GUI-thread cadence.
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

/// v710: offer `win`'s DPI as the VST3 content scale (`GetDpiForWindow` /
/// 96 via [`super::dpi_scale_factor`]). Failure and decline are both
/// silent-by-design (logged under `SLOOPER_VSTEDIT_DEBUG`).
fn offer_content_scale(plugin: &mut vst3_host::LiveEditor, win: HWND, dbg: bool, title: &str) {
    let dpi = window_dpi(win);
    offer_content_scale_dpi(plugin, dpi, dbg, title);
}

fn offer_content_scale_dpi(plugin: &mut vst3_host::LiveEditor, dpi: u32, dbg: bool, title: &str) {
    let factor = super::dpi_scale_factor(dpi);
    match plugin.set_scale_factor(factor) {
        Ok(accepted) => {
            if dbg {
                eprintln!("[vstedit3] {title}: content scale {factor} ({dpi} dpi) accepted={accepted}");
            }
        }
        Err(e) => {
            if dbg {
                eprintln!("[vstedit3] {title}: content scale {factor} refused: {e}");
            }
        }
    }
}

/// Create the container, attach the sounding instance's editor view to the
/// HWND (`kPlatformTypeHWND`), and hand back the state machine. `None`
/// retires with the failure flags already set on `shared`.
unsafe fn make_editor3(
    title: String,
    entry: Arc<crate::vsthost::RtStageEntry>,
    ids: Vec<u32>,
    writable: Vec<bool>,
    params: Arc<crate::vsthost::VstParams>,
    shared: Shared,
    parent: Option<usize>,
) -> Option<Editor3> {
    // v270: usize-carried embed parent, rebuilt on the GUI thread (see
    // `make_editor` — HWND is not Send).
    let parent = parent.map(|h| HWND(h as *mut c_void));
    let dbg = std::env::var_os("SLOOPER_VSTEDIT_DEBUG").is_some();
    let Some(mut plugin) = entry.take_live_editor() else {
        shared.open_failed.store(true, Ordering::SeqCst);
        shared.closed.store(true, Ordering::SeqCst);
        return None;
    };
    // Show the live cells BEFORE the view exists, so the editor paints its
    // real current state.
    let live = super::LiveSync::new(&mut plugin, ids, writable, params);
    let (w0, h0) = plugin.editor_size().unwrap_or((720, 480));
    let (w0, h0) = (w0.clamp(200, 3840), h0.clamp(150, 2160));
    shared.width.store(w0, Ordering::SeqCst);
    shared.height.store(h0, Ordering::SeqCst);
    // Same shared container path as VST2 (top-level or W8b embed child;
    // the parent was captured at open time — v270).
    let win = match unsafe { create_container_at(&title, (w0, h0), parent) } {
        Ok(w) => w,
        Err(_) => {
            entry.return_live_editor(plugin);
            shared.open_failed.store(true, Ordering::SeqCst);
            shared.closed.store(true, Ordering::SeqCst);
            return None;
        }
    };
    shared.hwnd.store(win.0 as usize, Ordering::SeqCst);
    // The view's real rect becomes the client size (the X twin maps the
    // container at (w0, h0) first; the Win32 window was created with outer
    // ~(w0, h0) — normalise the client now).
    set_client_size(win, w0, h0);
    // v710: offer the container's DPI scale to the view. Set BEFORE the
    // attach: vst3-host stores the factor and re-offers it to the freshly
    // created view inside `open_editor` (before `attached`), so the first
    // paint is already at the right scale. A declining view (`Ok(false)`)
    // or a refused call is the normal answer, never a failed open.
    offer_content_scale(&mut plugin, win, dbg, &title);
    {
        let _loader = crate::vsthost::vst_loader_lock();
        // SAFETY: `win` is a live HWND that outlives the attach —
        // teardown detaches (close_editor) before destroying it.
        if let Err(e) = plugin.open_editor(unsafe { vst3_host::WindowHandle::from_hwnd(win.0) }) {
            if std::env::var_os("SLOOPER_VSTEDIT_DEBUG").is_some() {
                eprintln!("[vstedit3] {title}: open_editor refused: {e}");
            }
            entry.return_live_editor(plugin);
            let _ = DestroyWindow(win);
            forget_window(win);
            shared.open_failed.store(true, Ordering::SeqCst);
            shared.closed.store(true, Ordering::SeqCst);
            return None;
        }
    }
    if dbg {
        eprintln!(
            "[vstedit3] {title}: view attached to {:?} ({w0}x{h0})",
            win.0
        );
    }
    EDITORS_ACTIVE.fetch_add(1, Ordering::Relaxed);
    Some(Editor3 {
        plugin: Some(plugin),
        entry,
        fixed: None,
        live,
        win,
        title,
        phase: Phase::Verify { it: 0 },
        shared,
        dbg,
        created: Instant::now(),
        house: Instant::now(),
        dead_ticks: 0,
        _keys: KeyHook::new(),
        harvest: super::HarvestGate::new(),
        sync: Instant::now(),
    })
}

impl Editor3 {
    /// One pump: `service_run_loop`, editor→host parameter drain, size
    /// tracking. (Close requests were consumed into the tables by the
    /// shared message pump.)
    fn step(&mut self) {
        unsafe {
            // The host dropped the instance under the window (rebind, row
            // removed): nothing here sounds any more, so retire quietly.
            if Arc::strong_count(&self.entry) == 1 {
                if let Ok(mut c) = self.shared.state.lock() {
                    *c = None;
                }
                self.teardown(false);
                return;
            }
            let Some(plugin) = self.plugin.as_mut() else {
                self.teardown(true);
                return;
            };
            match self.phase {
                Phase::Done => {}
                Phase::Verify { it } => {
                    if take_close_request(self.win) {
                        self.teardown(false);
                        return;
                    }
                    plugin.service_run_loop();
                    if self.live.drain_edits(plugin) {
                        self.harvest.mark_edit();
                    }
                    // The VST3 view creates a real child window; same
                    // live-child / painted-pixel verdict as VST2.
                    let child_live = first_sized_child(self.win)
                        .is_some_and(|(_, w, h, vis)| w >= 8 && h >= 8 && vis);
                    let px = container_painted(self.win);
                    if self.dbg && (it < 3 || it % 10 == 0) {
                        eprintln!("[vstedit3] verify {it}: live-child={child_live} px={px}");
                    }
                    if child_live || px {
                        // Views sometimes only commit their real rect once
                        // mapped: take the attached size before the borrow
                        // of the plugin is dropped for decorate/resize.
                        let attached = plugin.attached_size().filter(|&(w, h)| w > 0 && h > 0);
                        // v36: query the view's resize stance BEFORE the
                        // `self.decorate()` borrow.
                        let can_resize = plugin.can_resize();
                        self.shared.painted.store(true, Ordering::SeqCst);
                        self.decorate();
                        // v36: pin the frame when the view itself says it
                        // cannot resize. `None`/unknown = conservative.
                        self.fixed = match (can_resize, attached) {
                            (Some(false), Some((w, h))) => Some((w, h)),
                            _ => None,
                        };
                        if let Some(s) = self.fixed {
                            lock_wm_size(self.win, Some(s));
                        }
                        self.phase = match attached {
                            Some((w, h)) => {
                                self.shared.width.store(w, Ordering::SeqCst);
                                self.shared.height.store(h, Ordering::SeqCst);
                                set_client_size(self.win, w, h);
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
                    if take_close_request(self.win) {
                        self.teardown(false);
                        return;
                    }
                    // v710: a monitor/DPI change re-offers the content scale.
                    if let Some(dpi) = take_dpi_change(self.win) {
                        offer_content_scale_dpi(plugin, dpi, self.dbg, &self.title);
                    }
                    plugin.service_run_loop();
                    let named = self.live.watch_edits(plugin, || mouse(self.win));
                    if self.live.drain_edits(plugin) || named {
                        self.harvest.mark_edit();
                    }
                    self.live.push_host(plugin);
                    // v24 model-sync (see the X twin for the full why):
                    // unreported plugin-side changes still reach the cells.
                    if self.sync.elapsed() >= MODEL_SYNC {
                        self.sync = Instant::now();
                        if self.live.pull_model(plugin) {
                            self.harvest.mark_edit();
                        }
                    }
                    self.live.send_keys(self.win.0 as u64);
                    // The plugin may request a size change.
                    if let Some((w, h)) = plugin.take_resize_request() {
                        if w > 0 && h > 0 {
                            set_client_size(self.win, w, h);
                            // v36: a pinned view whose PLUGIN chose the
                            // new size re-pins to it.
                            if self.fixed.is_some() {
                                self.fixed = Some((w, h));
                                lock_wm_size(self.win, Some((w, h)));
                            }
                        }
                    }
                    // The user resized our frame: ask the view to relayout
                    // into it (R1b parity).
                    if let Some((w, h)) = take_resize(self.win) {
                        if let Some((fw, fh)) = self.fixed {
                            // v36: pinned view — snap a slipped resize back.
                            let _ = (w, h);
                            set_client_size(self.win, fw, fh);
                        } else if (w, h) != *last_container && w >= 8 && h >= 8 {
                            *last_container = (w, h);
                            let _ = plugin.resize(w as i32, h as i32);
                        }
                    }
                    // Housekeeping on a timer (v16, VST2 parity).
                    if self.house.elapsed() >= HOUSEKEEPING {
                        self.house = Instant::now();
                        // v22: real-time persistence — chunk-only while
                        // open (the full why is on the X twin). v221:
                        // edge-triggered + quiescence-gated (HarvestGate)
                        // — one save per change-quiet-period, NOT every
                        // beat (the sticky gate serialized MB-sized
                        // states forever after one touch; the X twin
                        // carries the full comment).
                        if self.harvest.due() {
                            if let Ok(bytes) = plugin.save_state() {
                                self.entry.set_chunk(Some(bytes.clone()));
                                if let Ok(mut cell) = self.shared.state.lock() {
                                    *cell = Some(bytes);
                                }
                                self.harvest.commit();
                            }
                        }
                        // v20: restartComponent announcements mark changes
                        // without performEdit broadcasts.
                        if plugin.take_restart_requested() {
                            self.harvest.mark_edit();
                        }
                        let kids = count_children(self.win);
                        self.shared.children.store(kids, Ordering::SeqCst);
                        let alive = editor_alive(self.win);
                        self.dead_ticks = if alive { 0 } else { self.dead_ticks + 1 };
                        if self.dead_ticks > DEAD_TICKS_PATIENCE {
                            self.teardown(true);
                            return;
                        }
                        // Track the view size; keep the container to it.
                        if let Some((w, h)) = plugin.attached_size() {
                            if w > 0 && h > 0 {
                                self.shared.width.store(w, Ordering::SeqCst);
                                self.shared.height.store(h, Ordering::SeqCst);
                                if (w, h) != *last_size {
                                    *last_size = (w, h);
                                    set_client_size(self.win, w, h);
                                    // v36: re-pin a fixed view that
                                    // changed its own size (preset etc).
                                    if self.fixed.is_some() {
                                        self.fixed = Some((w, h));
                                        lock_wm_size(self.win, Some((w, h)));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    /// Name — only after the view proved itself (mirrors the X twin's
    /// decorate beat; no Win32 handshake depends on it).
    unsafe fn decorate(&mut self) {
        let t = utf16(&super::identity_title(&self.title));
        let _ = SetWindowTextW(self.win, PCWSTR(t.as_ptr()));
        // v85: front-on-open parity (see the VST2 `decorate` note).
        bring_to_front(self.win);
    }

    /// Harvest on close and on save (v1590) even if the live snapshot
    /// already ran (v221). The sounding instance keeps its state; this only
    /// persists it. False when the plugin refused to supply its state.
    fn harvest(&mut self) -> bool {
        if Arc::strong_count(&self.entry) == 1 {
            return true; // the instance is gone from the project
        }
        if let Some(p) = self.plugin.as_mut() {
            // Gestures made since the last pump.
            let named = self.live.watch_edits(p, || unsafe { mouse(self.win) });
            let edited = self.live.drain_edits(p) || named;
            if self.live.pull_model(p) || edited {
                self.harvest.mark_edit();
            }
        }
        // A window the user could see is harvested even without a reported
        // edit: a file or preset loaded inside the plugin often reports none.
        if !(self.harvest.is_changed() || self.shared.painted.load(Ordering::SeqCst)) {
            return true;
        }
        if let Some(p) = self.plugin.as_mut() {
            let bytes = match p.save_state() {
                Ok(bytes) => Some(bytes),
                Err(e) => {
                    if self.dbg {
                        eprintln!("[vstedit3] {}: save_state failed: {e}", self.title);
                    }
                    return false; // keep any previous chunk, report even a first-save refusal
                }
            };
            self.entry.set_chunk(bytes.clone());
            let all = self.live.edited_values(p);
            super::commit_harvest(
                &self.shared.state,
                &self.shared.params,
                bytes,
                Some(all.into_iter()),
                &self.live.edited,
            );
        }
        true
    }

    /// Backing for [`inject_shadow_edit`]: move cell `cell` the way the
    /// plugin UI's `performEdit` does, and record the id as edited so it
    /// lands in the harvested patch.
    fn inject_edit(&mut self, cell: usize, v: f32) -> bool {
        let ok = match self.plugin.as_mut() {
            Some(p) => self.live.inject(p, cell, v),
            None => false,
        };
        if ok {
            self.harvest.mark_edit();
        }
        ok
    }

    /// Detach the view, hand the handle back to the sounding instance,
    /// destroy the container, mark the handle retired.
    fn teardown(&mut self, refused: bool) {
        unsafe {
            // v20: harvest BEFORE anything is torn down.
            self.harvest();
            // The view detaches before the instance can tear down.
            if let Some(mut p) = self.plugin.take() {
                let _loader = crate::vsthost::vst_loader_lock();
                let _ = p.close_editor();
                self.entry.return_live_editor(p);
            }
            if self.shared.hwnd.load(Ordering::SeqCst) != 0 {
                EDITORS_ACTIVE.fetch_sub(1, Ordering::Relaxed);
                if IsWindow(Some(self.win)).as_bool() {
                    let _ = DestroyWindow(self.win);
                }
                forget_window(self.win);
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

/// Whether the session can host editor windows at all. The Win32 twin is
/// env-only by design (matching the X twin's rule: never open a probe
/// display / touch a window station from a gate call site). On Windows
/// with a desktop session — which every slooper user has, headless
/// sessions included as far as user32 goes — this is simply true; the
/// name stays so the SHARED call sites (ui.rs / vsthost.rs editor gates,
/// the W8 seam pins) need no OS branch.
pub fn x11_available() -> bool {
    true
}

// ---------------------------------------------------------------- v23 probe
//
// The child half of the editor crash guard (parent half and rationale:
// `vsthost::probe_editor`). Identical flow to the X twin; the Win32
// containers it creates are never shown (probe mode), so the guard is
// invisible exactly like on Linux.

/// Exit-code protocol: 0 = survived (or nothing to test), 2 = plugin did
/// not load in the child (not an editor verdict). Crashes exit as
/// exceptions (the W7 NTSTATUS labelling converts those in the parent).
/// v73 (S8) twin of the x11 `probe_exit`: every verdict is announced by
/// IMMEDIATE process termination. `TerminateProcess` skips CRT atexit
/// handlers and DLL detach notifications, so a vendor teardown trap
/// (sfizz's LeakDetector class) can never speak after a healthy session
/// was verified; crashes before a milestone still surface to the parent
/// as exception exit codes.
fn probe_exit(code: u32) -> ! {
    unsafe {
        let _ = windows::Win32::System::Threading::TerminateProcess(
            windows::Win32::System::Threading::GetCurrentProcess(),
            code,
        );
    }
    // TerminateProcess only "fails" if the handle is invalid — ours is
    // the current process. Never fall through to a normal CRT exit:
    // that reopens the teardown window this helper exists to close.
    std::process::abort()
}

// ------------------------------------------------------------- CLAP editors
//
// Verbatim architecture twin of the X11 `EditorClap` (read that first —
// the phases, the drain protocol, the PullBudget beat, the v36 blue-
// sentinel pin and the closed(was_destroyed) double-destroy law are
// identical; only the windowing verbs differ). OWNER-THREAD OWNERSHIP
// likewise (v266): the CLAP gui calls run on the clap-gui owner thread (a
// probe child / headless pin runs them inline on its own thread) — the JUCE
// MessageManagerLock deadlock class is OS-independent, and `clap_window_api = "win32"`
// means the plugin creates its OWN child HWND inside our container
// (plain Win32 reparenting semantics — no XEmbed step).

static CLAP_EDITORS_ACTIVE: AtomicUsize = AtomicUsize::new(0);

/// How many CLAP editor sessions are alive (UI: only pump when non-zero).
pub(crate) fn clap_editors_active() -> usize {
    CLAP_EDITORS_ACTIVE.load(Ordering::Relaxed)
}

struct EditorClap {
    gui: crate::claphost::GuiCtl,
    slot: std::sync::Arc<crate::claphost::HostSlot>,
    fixed: Option<(i32, i32)>,
    cells: Arc<crate::vsthost::VstParams>,
    pull: super::PullBudget,
    /// v2270: finds the user's edits for the undo history.
    watch: super::knobs::KnobWatch,
    ncell: usize,
    win: HWND,
    title: String,
    phase: Phase,
    shared: Shared,
    dbg: bool,
    created: Instant,
    house: Instant,
    dead_ticks: u32,
    _keys: KeyHook,
}

unsafe fn make_editor_clap(
    req: crate::vstedit::ClapEditorReq,
    shared: Shared,
    parent: Option<usize>,
) -> Option<EditorClap> {
    // v270: usize-carried embed parent, rebuilt on the owner thread (see
    // `make_editor` — HWND is not Send).
    let parent = parent.map(|h| HWND(h as *mut c_void));
    let dbg = std::env::var_os("SLOOPER_VSTEDIT_DEBUG").is_some();
    let title = req.title.clone();
    // v270: the parent was captured at open time (same race class as the
    // VST twins — the v266 job used to read the global at job-run time).
    let win = match unsafe { create_container_at(&title, (640, 420), parent) } {
        Ok(w) => w,
        Err(_) => {
            shared.open_failed.store(true, Ordering::SeqCst);
            shared.closed.store(true, Ordering::SeqCst);
            return None;
        }
    };
    shared.hwnd.store(win.0 as usize, Ordering::SeqCst);
    let opened = {
        let _loader = crate::vsthost::vst_loader_lock();
        req.gui.create()
    };
    if dbg {
        eprintln!("[vstedit-clap] {title}: gui.create -> {opened}");
    }
    if !opened {
        let _ = DestroyWindow(win);
        forget_window(win);
        shared.open_failed.store(true, Ordering::SeqCst);
        shared.closed.store(true, Ordering::SeqCst);
        return None;
    }
    let (w0, h0) = {
        let _loader = crate::vsthost::vst_loader_lock();
        req.gui.get_size().unwrap_or((640, 420))
    };
    let (w0, h0) = (w0.max(8) as i32, h0.max(8) as i32);
    set_client_size(win, w0, h0);
    shared.width.store(w0, Ordering::SeqCst);
    shared.height.store(h0, Ordering::SeqCst);
    let mut e = EditorClap {
        gui: req.gui,
        slot: req.host_slot,
        fixed: None,
        watch: super::knobs::KnobWatch::new(req.cells.clone(), true),
        cells: req.cells,
        pull: super::PullBudget::new(),
        ncell: req.ncell,
        win,
        title: title.clone(),
        phase: Phase::Verify { it: 0 },
        shared,
        dbg,
        created: Instant::now(),
        house: Instant::now(),
        dead_ticks: 0,
        _keys: KeyHook::new(),
    };
    let (parented, shown, can) = {
        let _loader = crate::vsthost::vst_loader_lock();
        let parented = e.gui.set_parent(win.0 as usize);
        let shown = parented && e.gui.show();
        let can = parented && e.gui.can_resize();
        (parented, shown, can)
    };
    if super::clap_embed_refused(parented, shown) {
        if dbg {
            eprintln!("[vstedit-clap] {title}: set_parent={parented} show={shown} - refused");
        }
        // Retire the half-built session cleanly (gui contract FIRST,
        // before the container vanishes from under the toolkit).
        {
            let _loader = crate::vsthost::vst_loader_lock();
            e.gui.hide();
            e.gui.destroy();
        }
        let _ = DestroyWindow(win);
        forget_window(win);
        e.shared.open_failed.store(true, Ordering::SeqCst);
        e.shared.closed.store(true, Ordering::SeqCst);
        e.phase = Phase::Done;
        return None;
    }
    // v263 (card t_b71497b9): a lying show() after a LIVE embed is not a
    // refusal (see `clap_embed_refused`) — the Verify watchdog decides.
    if parented && !shown && dbg {
        eprintln!("[vstedit-clap] {title}: show()=false after set_parent=true - kept, verify decides");
    }
    if !can {
        e.fixed = Some((w0, h0));
        lock_wm_size(win, Some((w0, h0)));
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
                    if take_close_request(self.win) {
                        self.teardown(false);
                        return;
                    }
                    let c = self.slot.gui.closed.swap(0, Ordering::SeqCst);
                    if c != 0 {
                        self.teardown_with(false, c == 2);
                        return;
                    }
                    let child_live = first_sized_child(self.win)
                        .is_some_and(|(_, w, h, vis)| w >= 8 && h >= 8 && vis);
                    let px = container_painted(self.win);
                    if self.dbg && (it < 3 || it % 10 == 0) {
                        eprintln!("[vstedit-clap] verify {it}: live-child={child_live} px={px}");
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
                    if take_close_request(self.win) {
                        self.teardown(false);
                        return;
                    }
                    let c = self.slot.gui.closed.swap(0, Ordering::SeqCst);
                    if c != 0 {
                        self.teardown_with(false, c == 2);
                        return;
                    }
                    if self.slot.gui.req_hide.swap(false, Ordering::SeqCst) {
                        self.teardown(false);
                        return;
                    }
                    if self.slot.gui.req_show.swap(false, Ordering::SeqCst) {
                        self.gui.show();
                        bring_to_front(self.win);
                    }
                    if let Some(packed) =
                        { Some(self.slot.gui.req_resize.swap(0, Ordering::SeqCst)) }.filter(|p| *p != 0)
                    {
                        let w = (packed >> 32) as u32;
                        let h = (packed & 0xffff_ffff) as u32;
                        if w >= 8 && h >= 8 {
                            if self.fixed.is_some() {
                                self.fixed = Some((w as i32, h as i32));
                                lock_wm_size(self.win, Some((w as i32, h as i32)));
                            }
                            set_client_size(self.win, w as i32, h as i32);
                            self.shared.width.store(w as i32, Ordering::SeqCst);
                            self.shared.height.store(h as i32, Ordering::SeqCst);
                        }
                    }
                    if self.slot.gui.hints_dirty.swap(false, Ordering::SeqCst) {
                        let can = self.gui.can_resize();
                        self.fixed = if can {
                            None
                        } else {
                            let (w, h) = (
                                self.shared.width.load(Ordering::SeqCst),
                                self.shared.height.load(Ordering::SeqCst),
                            );
                            if w >= 8 && h >= 8 {
                                Some((w, h))
                            } else {
                                None
                            }
                        };
                        lock_wm_size(self.win, self.fixed);
                    }
                    if let Some((w, h)) = take_resize(self.win) {
                        if let Some((fw, fh)) = self.fixed {
                            if (w as i32, h as i32) != (fw, fh) {
                                set_client_size(self.win, fw, fh);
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
                    // v2270: find the user's edits, show host writes, and
                    // read the parameters back.
                    let now = Instant::now();
                    self.watch.step(
                        now,
                        || self.gui.next_report(self.cells.reports()),
                        || mouse(self.win),
                        |k| self.gui.poll_cell(k),
                    );
                    self.watch.deliver(now, |k, v| self.gui.send_cell(&self.slot, k, v));
                    if self.watch.pull_due(now) {
                        let n = self.pull.beat(self.ncell, |k| {
                            if let Some(v) = self.gui.poll_cell(k) {
                                self.watch.saw(now, k, v);
                            }
                        });
                        self.watch.pulled(n);
                    }
                    self.watch.send_keys(self.win.0 as u64);
                    if self.house.elapsed() >= HOUSEKEEPING {
                        self.house = Instant::now();
                        let kids = count_children(self.win);
                        self.shared.children.store(kids, Ordering::SeqCst);
                        let alive = editor_alive(self.win);
                        self.dead_ticks = if alive { 0 } else { self.dead_ticks + 1 };
                        if self.dead_ticks > DEAD_TICKS_PATIENCE {
                            self.teardown(true);
                            return;
                        }
                        let cur = self.gui.get_size();
                        if let Some((w, h)) = cur.map(|(w, h)| (w as i32, h as i32)) {
                            if w >= 8 && h >= 8 {
                                self.shared.width.store(w, Ordering::SeqCst);
                                self.shared.height.store(h, Ordering::SeqCst);
                                if (w, h) != *last_size {
                                    *last_size = (w, h);
                                    set_client_size(self.win, w, h);
                                    if self.fixed.is_some() {
                                        self.fixed = Some((w, h));
                                        lock_wm_size(self.win, Some((w, h)));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    fn sync_cells(&mut self) {
        let now = Instant::now();
        let next = || self.gui.next_report(self.cells.reports());
        self.watch.step(now, next, || unsafe { mouse(self.win) }, |k| self.gui.poll_cell(k));
        for k in 0..self.ncell {
            if let Some(v) = self.gui.poll_cell(k) {
                self.watch.saw(now, k, v);
            }
        }
    }

    unsafe fn decorate(&mut self) {
        let t = utf16(&super::identity_title(&self.title));
        let _ = SetWindowTextW(self.win, PCWSTR(t.as_ptr()));
        bring_to_front(self.win);
    }

    fn teardown(&mut self, refused: bool) {
        self.teardown_with(refused, false);
    }

    /// `gui_gone` = the plugin already destroyed the gui itself
    /// (`clap_host_gui::closed(was_destroyed = true)`): a second
    /// hide()/destroy() would be the double-destroy class.
    fn teardown_with(&mut self, refused: bool, gui_gone: bool) {
        unsafe {
            if !refused && !gui_gone {
                self.sync_cells();
            }
            if self.shared.hwnd.load(Ordering::SeqCst) != 0 {
                EDITORS_ACTIVE.fetch_sub(1, Ordering::Relaxed);
                CLAP_EDITORS_ACTIVE.fetch_sub(1, Ordering::Relaxed);
                if !gui_gone {
                    let _loader = crate::vsthost::vst_loader_lock();
                    self.gui.hide();
                    self.gui.destroy();
                }
                if IsWindow(Some(self.win)).as_bool() {
                    let _ = DestroyWindow(self.win);
                }
                forget_window(self.win);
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

/// Drive every live CLAP editor once (see the X twin for the full
/// contract). OWNER THREAD ONLY (clap-gui, or the inline caller) — REG4 is
/// owner-thread owned there too.
pub(crate) fn pump_clap_editors() {
    // v287 (card t_ac31c384): the host event-loop services (timer-support /
    // posix-fd / request_callback) run on the SAME thread as the editor
    // state machines — the plugin main thread — every pump tick.
    crate::claphost::pump_services();
    // Win32 queues are thread-local. The VST thread cannot deliver input,
    // paint or title-bar messages to a container created on clap-gui.
    if let Err(e) = crate::ffiguard::guarded(pump_messages) {
        eprintln!("[slooper] CLAP editor message pump threw: {e}");
    }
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

/// Open a CLAP plugin's own editor window (Win32 twin of the X11
/// `open_clap_editor` — read that doc first). Same handle contract;
/// `clap_window_api = "win32"`: the plugin parents its own child into
/// our container. OWNER-thread ownership is the SAME law as the X twin
/// (v266: the persistent clap-gui thread instantiates AND creates AND
/// pumps — JUCE MessageManagerLock is bound to the first-touch thread on
/// Windows too).
pub(crate) fn open_clap_editor(req: crate::vstedit::ClapEditorReq) -> Result<EditorWindow, String> {
    let shared = Shared::new();
    let identity = req.title.clone(); // v85 naming rule
    let path_h = req.path.clone();
    let shared_b = shared.clone();
    // v270 (card t_36d000e8): the embed parent is captured HERE, on the
    // GUI lane inside the caller's wrap — as a raw handle value (HWND is
    // not Send). The v266 job used to read the global at job-run time,
    // which races the `set_embed_parent(0)` clear now that the wait
    // is gone.
    let parent = embed_parent().map(|h| h.0 as usize);
    // v266 twin: the plugin-side handshake runs as a job on the clap-gui
    // owner thread; failures land in the shared flags, handle unchanged.
    crate::claphost::clap_post(move || {
        REG4.with(|reg| {
            // SAFETY: runs ON the clap-gui owner thread — the sole owner
            // of REG4 on Windows too — or INLINE on the calling main
            // thread in a probe child / headless pin (single-thread
            // lane). Either way caller == owner, no borrow race.
            if let Some(e) = unsafe { make_editor_clap(req, shared_b.clone(), parent) } {
                reg.borrow_mut().push(e);
            }
        });
    });
    Ok(EditorWindow {
        path: path_h,
        identity,
        plugin_id: None,
        stop: shared.stop.clone(),
        closed: shared.closed.clone(),
        open_failed: shared.open_failed.clone(),
        painted: shared.painted.clone(),
        children: shared.children.clone(),
        width: shared.width.clone(),
        height: shared.height.clone(),
        hwnd: shared.hwnd.clone(),
        state: shared.state.clone(),
        params: shared.params.clone(),
    })
}

pub fn probe_child(spec: &str) -> i32 {
    enter_probe_mode();
    // Two env vars on purpose: env strings are NUL-terminated, and paths
    // may legally contain tabs — `SLOOPER_EDITOR_PROBE` carries only the
    // kind token, `SLOOPER_EDITOR_PROBE_PATH` the plugin path.
    let Ok(path) = std::env::var("SLOOPER_EDITOR_PROBE_PATH") else {
        probe_exit(0);
    };
    let kind = match spec {
        "V3" => crate::vsthost::VstKind::V3,
        // v259 (card t_de9809a4): CLAP boot-probe twin (X twin first).
        "CLAP" => crate::vsthost::VstKind::Clap,
        _ => crate::vsthost::VstKind::V2,
    };
    if !x11_available() {
        probe_exit(0); // unreachable on Windows; kept for twin symmetry
    }
    let path = std::path::Path::new(&path);
    let name = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    // v259 twin: multi-entry bundles probe the EXACT descriptor the
    // parent keyed the verdict to (X twin parity).
    let pid = std::env::var("SLOOPER_EDITOR_PROBE_ID")
        .ok()
        .filter(|s| !s.is_empty());
    let load = match crate::vsthost::open_pid(path, kind, pid.as_deref(), 48_000, None, None) {
        Ok(l) => l,
        Err(_) => probe_exit(2),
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
            Err(_) => probe_exit(0), // honest refusal: the app path reports it
        }
    } else if kind == crate::vsthost::VstKind::Clap {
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
    // Stay alive briefly PAINTED: crash classes that fire from the idle
    // pump right after the first frame need the pump running.
    std::thread::sleep(std::time::Duration::from_millis(500));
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

// ------------------------------------------------------------ W8b embed tests
//
// Functional pins for the embed machinery on a REAL Win32 window station —
// these execute in the windows-native CI job (a desktop session exists
// there; the parent stand-in is positioned off-screen so nothing ever
// appears). They drive the shipped `create_container` / `set_container_rect`
// / close-protocol code directly; only the plugin side is stand-in.
#[cfg(test)]
pub(crate) use embed_tests::embedded_pair;

#[cfg(all(test, windows))]
mod embed_tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowRect, IsChild, SendMessageW, WM_DPICHANGED,
    };

    /// Create a container window with the GLOBAL embed parent (both
    /// generations, W8a/W8b) — the W8b tests pin the global-read
    /// mechanics themselves; probe children never embed. v270: the
    /// production open paths call [`super::create_container_at`] with
    /// the parent captured at open time, so this wrapper lives test-only
    /// (kept OUT of the top level: a stray `#[cfg(test)]` marker there
    /// would trip the seam pins' `code_lines` cut — the seam scans cut
    /// at the first `\n#[cfg(test)]`).
    unsafe fn create_container(title: &str, size: (i32, i32)) -> Result<HWND, String> {
        create_container_at(title, size, embed_parent())
    }

    /// RAII destroy for the stand-in parent window.
    struct Parent(HWND);
    impl Drop for Parent {
        fn drop(&mut self) {
            unsafe {
                if IsWindow(Some(self.0)).as_bool() {
                    let _ = DestroyWindow(self.0);
                }
            }
        }
    }

    /// RAII destroy + tables cleanup for a container under test (the pump
    /// that normally owns teardown is not running here).
    struct Ctx(HWND);
    impl Drop for Ctx {
        fn drop(&mut self) {
            unsafe {
                if IsWindow(Some(self.0)).as_bool() {
                    let _ = DestroyWindow(self.0);
                }
            }
            forget_window(self.0);
        }
    }

    /// Hidden top-level in OUR class, parked far off-screen — the stand-in
    /// winit main window. (No pump runs in these tests: creation and
    /// message posting do not need one.)
    fn make_parent() -> Parent {
        let h = ensure_class().expect("class registration");
        let name = utf16("SlooperW8bParent");
        let win = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class_name(),
                PCWSTR(name.as_ptr()),
                frame_style(),
                20000,
                20000,
                640,
                480,
                None,
                None,
                Some(h),
                None,
            )
            .expect("parent window")
        };
        Parent(win)
    }

    fn styles(win: HWND) -> u32 {
        unsafe { GetWindowLongW(win, GWL_STYLE) as u32 }
    }

    /// Parent client-area origin in screen coordinates.
    fn client_origin(win: HWND) -> (i32, i32) {
        let mut pt = POINT { x: 0, y: 0 };
        assert!(
            unsafe { ClientToScreen(win, &mut pt) }.as_bool(),
            "client origin"
        );
        (pt.x, pt.y)
    }

    #[test]
    fn w8b_container_style_matrix() {
        // The requested style is the contract (see [`container_style`]):
        // the runner station drops WS_VISIBLE at creation, so presence
        // checks on the LIVE style are reserved for bits the OS retains.
        let tl = container_style(false, false);
        assert_ne!(tl.0 & WS_OVERLAPPEDWINDOW.0, 0, "top-level keeps its frame");
        assert_ne!(tl.0 & WS_VISIBLE.0, 0, "top-level is shown");
        assert_eq!(tl.0 & WS_CHILD.0, 0);
        assert_eq!(
            container_style(false, true).0 & WS_VISIBLE.0,
            0,
            "probe never shown"
        );
        let ch = container_style(true, false);
        assert_ne!(ch.0 & WS_CHILD.0, 0, "embed is a child");
        assert_eq!(ch.0 & WS_OVERLAPPEDWINDOW.0, 0, "embed is frameless");
        assert_ne!(ch.0 & WS_VISIBLE.0, 0, "embed is shown");
        assert_eq!(
            container_style(true, true).0 & WS_VISIBLE.0,
            0,
            "probe child never shown"
        );
    }

    #[test]
    fn w8b_top_level_default_is_not_a_child() {
        set_embed_parent(0);
        let win = unsafe { create_container("W8b", (320, 200)) }.expect("top-level container");
        let _c = Ctx(win);
        let st = styles(win);
        assert_eq!(st & WS_CHILD.0, 0, "default container is not WS_CHILD");
        assert_ne!(
            st & WS_OVERLAPPEDWINDOW.0,
            0,
            "default container keeps its frame"
        );
    }

    #[test]
    fn w8b_embed_creates_child_under_parent() {
        let p = make_parent();
        set_embed_parent(p.0 .0 as u64);
        let win = unsafe { create_container("W8b", (320, 200)) }.expect("embedded container");
        set_embed_parent(0);
        let _c = Ctx(win);
        let st = styles(win);
        assert_ne!(st & WS_CHILD.0, 0, "embed container is WS_CHILD");
        assert_eq!(
            st & WS_OVERLAPPEDWINDOW.0,
            0,
            "embed container is frameless"
        );
        assert!(
            unsafe { IsChild(p.0, win) }.as_bool(),
            "container is a child of the parent"
        );
        let (ox, oy) = client_origin(p.0);
        let mut r = RECT::default();
        unsafe { GetWindowRect(win, &mut r) }.expect("child rect");
        assert_eq!(
            (r.right, r.bottom),
            (ox, oy),
            "born parked, just outside the parent's client area"
        );
    }

    #[test]
    fn w8b_embed_probe_mode_stays_unseen() {
        let p = make_parent();
        set_embed_parent(p.0 .0 as u64);
        let prev = set_probe_mode(true);
        let win = unsafe { create_container("W8b", (320, 200)) }.expect("probe child");
        set_probe_mode(prev);
        set_embed_parent(0);
        let _c = Ctx(win);
        assert_eq!(
            styles(win) & WS_VISIBLE.0,
            0,
            "probe container is never WS_VISIBLE"
        );
        assert!(
            unsafe { IsChild(p.0, win) }.as_bool(),
            "still a child under the parent"
        );
    }

    #[test]
    fn w8b_embed_rect_sync() {
        let p = make_parent();
        set_embed_parent(p.0 .0 as u64);
        let win = unsafe { create_container("W8b", (320, 200)) }.expect("embedded container");
        set_embed_parent(0);
        let _c = Ctx(win);
        let (ox, oy) = client_origin(p.0);

        assert!(set_container_rect(win.0 as u64, 40, 30, 333, 222));
        let mut r = RECT::default();
        unsafe { GetWindowRect(win, &mut r) }.expect("child rect");
        // A child has no non-client area: window rect == client rect.
        assert_eq!(
            (r.left, r.top),
            (ox + 40, oy + 30),
            "moved to the requested pos"
        );
        assert_eq!(
            (r.right - r.left, r.bottom - r.top),
            (333, 222),
            "resized exactly"
        );

        // Move-only call keeps the size (W8b p1 chrome uses move-only when
        // the plugin owns the size).
        assert!(set_container_rect(win.0 as u64, 11, 12, 0, 0));
        unsafe { GetWindowRect(win, &mut r) }.expect("child rect 2");
        assert_eq!((r.left, r.top), (ox + 11, oy + 12), "move-only moved");
        assert_eq!(
            (r.right - r.left, r.bottom - r.top),
            (333, 222),
            "move-only kept size"
        );

        // Honest refusals.
        assert!(!set_container_rect(0, 1, 2, 3, 4), "null handle refuses");
    }

    #[test]
    fn w8b_set_container_visible_round_trip() {
        let p = make_parent();
        set_embed_parent(p.0 .0 as u64);
        let win = unsafe { create_container("W8b", (320, 200)) }.expect("embedded container");
        set_embed_parent(0);
        let _c = Ctx(win);
        // Hide (the policy's busy frames): the window survives, only the
        // visible flag flips — geometry and parentage must not move.
        assert!(set_container_visible(win.0 as u64, false), "hide accepted");
        assert!(
            !unsafe { IsWindowVisible(win) }.as_bool(),
            "hidden container is not visible"
        );
        let mut before = RECT::default();
        unsafe { GetWindowRect(win, &mut before) }.expect("hidden rect");
        // Show again (SW_SHOWNA — no activation, no teardown).
        assert!(set_container_visible(win.0 as u64, true), "show accepted");
        assert!(
            unsafe { IsWindow(Some(win)) }.as_bool(),
            "show keeps the window alive"
        );
        assert!(
            unsafe { IsChild(p.0, win) }.as_bool(),
            "re-show stays under the parent"
        );
        let mut after = RECT::default();
        unsafe { GetWindowRect(win, &mut after) }.expect("shown rect");
        assert_eq!(
            (after.left, after.top, after.right, after.bottom),
            (before.left, before.top, before.right, before.bottom),
            "visibility flips never move geometry"
        );
        // Honest refusals (mirrors set_container_rect's contract).
        assert!(!set_container_visible(0, true), "null handle refuses");
        assert!(!set_container_visible(0, false), "null handle refuses hide");
    }

    /// Window rect as (screen x, screen y, width, height).
    fn placed(win: HWND) -> (i32, i32, i32, i32) {
        let mut r = RECT::default();
        unsafe { GetWindowRect(win, &mut r) }.expect("window rect");
        (r.left, r.top, r.right - r.left, r.bottom - r.top)
    }

    /// The chrome owns an embedded container's rect. The plugin's own size
    /// changes (attach, resize request, fixed-size snapback) must neither
    /// move it to the main window's corner nor grow it past its slot.
    #[test]
    fn v3070_embedded_container_stays_in_its_chrome_slot() {
        let p = make_parent();
        set_embed_parent(p.0 .0 as u64);
        let win = unsafe { create_container("V3070", (480, 256)) }.expect("embedded container");
        set_embed_parent(0);
        let _c = Ctx(win);
        let (ox, oy) = client_origin(p.0);
        assert_ne!((ox, oy), (0, 0), "the parent must not sit at the screen origin");

        // The slot is window-relative: on screen it starts at the client
        // origin PLUS the slot, never at the slot itself.
        let (x, y, w, h) = crate::vstedit::embed_container_px([120.0, 57.0, 480.0, 256.0], 1.0);
        assert!(set_container_rect(win.0 as u64, x, y, w, h));
        let slot = (ox + 120, oy + 57, 480, 256);
        assert_eq!(placed(win), slot, "lands on the slot the chrome drew");

        unsafe { set_client_size(win, 480, 256) };
        assert_eq!(placed(win), slot, "attach at the same size");
        unsafe { set_client_size(win, 920, 345) };
        assert_eq!(placed(win), slot, "the plugin grew");
        lock_wm_size(win, Some((920, 345)));
        assert_eq!(placed(win), slot, "fixed-size snapback");
        assert!(set_container_rect(win.0 as u64, 200, 90, 300, 160));
        assert_eq!(
            placed(win),
            (ox + 200, oy + 90, 300, 160),
            "a fixed-size editor still follows its slot"
        );
    }

    /// A VST2 plugin with a 480x256 window that cannot resize itself. `rect`
    /// is the size it tells: 0 = none, 1 = always 480x256, 2 = the size its
    /// window has now.
    fn stand_in_plugin(rect: i32) -> vst2::api::AEffect {
        use vst2::api::AEffect;
        extern "C" fn dispatch(fx: *mut AEffect, op: i32, _: i32, _: isize, p: *mut c_void, _: f32) -> isize {
            static RECTS: Mutex<[[i16; 4]; 3]> = Mutex::new([[0; 4], [0, 0, 256, 480], [0; 4]]); // top, left, bottom, right
            match op {
                EFF_EDIT_OPEN => unsafe {
                    let (class, name) = (utf16("STATIC"), utf16("v3410"));
                    let style = WS_CHILD | WS_VISIBLE;
                    let (c, n) = (PCWSTR(class.as_ptr()), PCWSTR(name.as_ptr()));
                    let win = CreateWindowExW(WINDOW_EX_STYLE(0), c, n, style, 0, 0, 480, 256, Some(HWND(p)), None, None, None)
                        .expect("plugin window");
                    (*fx).object = win.0;
                    1
                },
                13 => unsafe {
                    let mut rects = RECTS.lock().unwrap();
                    if (*fx).version == 2 {
                        let mut r = RECT::default();
                        let _ = GetClientRect(HWND((*fx).object), &mut r);
                        rects[2] = [0, 0, r.bottom as i16, r.right as i16];
                    }
                    *(p as *mut *const i16) = rects[(*fx).version as usize].as_ptr();
                    1
                },
                _ => 0,
            }
        }
        extern "C" fn process(_: *mut AEffect, _: *const *const f32, _: *mut *mut f32, _: i32) {}
        extern "C" fn process64(_: *mut AEffect, _: *const *const f64, _: *mut *mut f64, _: i32) {}
        extern "C" fn set(_: *mut AEffect, _: i32, _: f32) {}
        extern "C" fn get(_: *mut AEffect, _: i32) -> f32 {
            0.0
        }
        AEffect {
            magic: 0,
            dispatcher: dispatch,
            _process: process,
            setParameter: set,
            getParameter: get,
            numPrograms: 0,
            numParams: 0,
            numInputs: 0,
            numOutputs: 0,
            flags: 1,
            reserved1: 0,
            reserved2: 0,
            initialDelay: 0,
            _realQualities: 0,
            _offQualities: 0,
            _ioRatio: 0.0,
            object: ptr::null_mut(),
            user: ptr::null_mut(),
            uniqueId: 0,
            version: rect,
            processReplacing: process,
            processReplacingF64: process64,
            future: [0; 56],
        }
    }

    /// A VST2 plugin 480x256 large whose window fills its container, run by
    /// the real editor. Docked, it keeps its size whatever slot the chrome
    /// draws, and tells it before it has proven itself. In its own window it
    /// follows the frame the user drags.
    #[test]
    fn v3410_docked_plugin_keeps_its_size() {
        for tells_its_size in [1, 0] {
            let mut fx = stand_in_plugin(tells_its_size);
            let handle = Vst2Handle::from_addr(&mut fx as *mut vst2::api::AEffect as usize);
            let p = make_parent();
            let _ = unsafe { ShowWindow(p.0, SW_SHOWNA) };
            let shared = Shared::new();
            let cells = crate::vsthost::VstParams::new(&[]);
            let parent = Some(p.0 .0 as usize);
            let mut e = unsafe { make_editor(handle, "V3410", shared.clone(), cells, 0, parent) }.expect("editor");
            let told = || (shared.width.load(Ordering::SeqCst), shared.height.load(Ordering::SeqCst));
            let plugin = |e: &Editor| unsafe { first_sized_child(e.win) }.map(|(_, w, h, _)| (w, h)).expect("its window");
            let pump = |e: &mut Editor| {
                for _ in 0..2 {
                    e.house = Instant::now().checked_sub(HOUSEKEEPING).expect("uptime");
                    pump_messages();
                    e.step();
                }
            };
            assert_eq!(told(), (0, 0));
            e.step();
            assert_eq!(told(), (480, 256), "told on the first step");
            pump(&mut e);
            assert!(matches!(e.phase, Phase::Live { .. }), "proven");

            let id = e.win.0 as u64;
            for (w, h) in [(72, 64), (300, 160), (700, 500)] {
                assert!(set_container_rect(id, 20, 30, w, h));
                pump(&mut e);
                assert_eq!((plugin(&e), told()), ((480, 256), (480, 256)), "slot {w}x{h}");
            }
            // Scrolled in a slot that shows a part of it, then given its own
            // window: that one shows all of it.
            assert!(set_container_rect(id, 20, 30, 300, 160) && set_container_scroll(id, 100, 50));
            assert!(detach_to_toplevel(id));
            pump(&mut e);
            let mut client = RECT::default();
            unsafe { GetClientRect(e.win, &mut client) }.expect("client rect");
            assert_eq!((client.right, client.bottom), (480, 256), "detached");
            assert_eq!(plugin(&e), (480, 256), "detached");
            let (k, ..) = unsafe { first_sized_child(e.win) }.expect("its window");
            assert_eq!((placed(k).0, placed(k).1), client_origin(e.win), "detached: from its first row");
            unsafe { set_client_size(e.win, 600, 400) };
            pump(&mut e);
            assert_eq!(plugin(&e), (600, 400), "its own window: follows the frame");
            // Docked again: the plugin and what it tells the chrome agree.
            assert!(redock_to_embed(id));
            pump(&mut e);
            let size = if tells_its_size == 1 { (480, 256) } else { (600, 400) };
            assert_eq!((plugin(&e), told()), ((size.0 as u32, size.1 as u32), size), "docked again");
            e.teardown(false);
        }
    }

    /// In its own window a VST2 editor opens at the plugin's size, the first
    /// time and again. Slooper's start size once reached the plugin as if the
    /// user had dragged the frame, and a plugin that tells the size of its
    /// window then kept it. A real drag still reaches the plugin.
    #[test]
    fn v3440_vst2_editor_opens_at_its_own_size() {
        use windows::Win32::UI::HiDpi::{SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
        // As in the app: on a scaled screen the frame is thicker.
        let before = unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        for (rect, tells) in [(2, "the size of its window"), (1, "a fixed size")] {
            let mut fx = stand_in_plugin(rect);
            let handle = Vst2Handle::from_addr(&mut fx as *mut vst2::api::AEffect as usize);
            for open in ["first open", "reopen"] {
                let shared = Shared::new();
                let cells = crate::vsthost::VstParams::new(&[]);
                let mut e = unsafe { make_editor(handle, "V3440", shared.clone(), cells, 0, None) }.expect("editor");
                eprintln!("v3440: {open}, tells {tells}, {} dpi", unsafe { GetDpiForWindow(e.win) });
                let sizes = |e: &Editor| {
                    let (_, w, h, _) = unsafe { first_sized_child(e.win) }.expect("its window");
                    let mut r = RECT::default();
                    unsafe { GetClientRect(e.win, &mut r) }.expect("client rect");
                    ((w as i32, h as i32), (r.right, r.bottom))
                };
                let pump = |e: &mut Editor| {
                    for _ in 0..3 {
                        e.house = Instant::now().checked_sub(HOUSEKEEPING).expect("uptime");
                        pump_messages();
                        e.step();
                    }
                };
                pump(&mut e);
                assert!(matches!(e.phase, Phase::Live { .. }), "proven");
                let own = (480, 256);
                assert_eq!(sizes(&e), (own, own), "{open}, tells {tells}: (plugin, frame)");
                let told = (shared.width.load(Ordering::SeqCst), shared.height.load(Ordering::SeqCst));
                assert_eq!(told, own, "{open}, tells {tells}: reported");
                for drag in [(600, 400), (360, 200), own] {
                    unsafe { set_client_size(e.win, drag.0, drag.1) };
                    pump(&mut e);
                    assert_eq!(sizes(&e), (drag, drag), "{open}, tells {tells}: dragged to {drag:?}");
                }
                e.teardown(false);
            }
        }
        unsafe { SetThreadDpiAwarenessContext(before) };
    }

    /// Until the chrome lands a slot, no pixel of an embedded container may
    /// fall inside the main window, while Windows still calls it visible
    /// (the live-child check needs that). Same after a re-dock.
    #[test]
    fn v3160_embedded_container_waits_out_of_sight() {
        let p = make_parent();
        set_embed_parent(p.0 .0 as u64);
        let win = unsafe { create_container("V3160", (480, 256)) }.expect("embedded container");
        set_embed_parent(0);
        let _c = Ctx(win);
        let (ox, oy) = client_origin(p.0);
        let unseen = |what: &str| {
            let (x, y, w, h) = placed(win);
            assert_eq!((w, h), (480, 256), "{what}: keeps the plugin's size");
            assert!(x + w <= ox && y + h <= oy, "{what}: at {x},{y}, client origin {ox},{oy}");
        };
        assert_ne!(container_style(true, false).0 & WS_VISIBLE.0, 0, "not hidden");
        unseen("created");
        unsafe { set_client_size(win, 920, 345) };
        unseen("resized by the plugin");

        // Detached before any slot landed: it must come up on the main
        // window, not beside it.
        assert!(detach_to_toplevel(win.0 as u64), "detach accepted");
        assert_eq!((placed(win).0, placed(win).1), (ox, oy), "detached in view");
        assert!(redock_to_embed(win.0 as u64), "redock accepted");
        unseen("re-docked");

        assert!(set_container_rect(win.0 as u64, 120, 57, 480, 256));
        assert_eq!(placed(win), (ox + 120, oy + 57, 480, 256), "the slot brings it in");
    }

    /// A top-level editor (detached by the user, or never embedded) follows
    /// the plugin's size and stays where it is on screen.
    #[test]
    fn v3070_top_level_resize_keeps_its_position() {
        let p = make_parent();
        set_embed_parent(p.0 .0 as u64);
        let win = unsafe { create_container("V3070", (320, 200)) }.expect("embedded container");
        set_embed_parent(0);
        let _c = Ctx(win);
        assert!(set_container_rect(win.0 as u64, 40, 30, 320, 200));
        assert!(detach_to_toplevel(win.0 as u64), "detach accepted");
        let (x, y, ..) = placed(win);
        assert_ne!((x, y), (0, 0), "detached away from the screen origin");
        let client = || {
            let mut r = RECT::default();
            unsafe { GetClientRect(win, &mut r) }.expect("client rect");
            (r.right, r.bottom)
        };

        unsafe { set_client_size(win, 500, 300) };
        assert_eq!(client(), (500, 300), "follows the plugin's size");
        assert_eq!((placed(win).0, placed(win).1), (x, y), "resize does not move it");
        lock_wm_size(win, Some((420, 260)));
        assert_eq!(client(), (420, 260), "the fixed size applies");
        assert_eq!((placed(win).0, placed(win).1), (x, y), "the pin does not move it");
    }

    /// An editor opened from the main window is the window the user sees and
    /// clicks, also when the main window fills the screen. Hidden probe
    /// windows and docked editors leave the main window in front.
    #[test]
    fn v3390_editor_opens_in_front_of_the_main_window() {
        use std::sync::mpsc::channel;
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_KEYUP, MOUSEEVENTF_LEFTDOWN,
            MOUSEEVENTF_LEFTUP, MOUSEINPUT, VK_MENU,
        };
        use windows::Win32::UI::WindowsAndMessaging::{
            GetAncestor, GetForegroundWindow, GetSystemMetrics, SetCursorPos, WindowFromPoint, GA_ROOT, SM_CXSCREEN,
            SM_CYSCREEN,
        };
        /// What is on screen in the middle of `win`.
        fn seen(win: HWND) -> HWND {
            let (x, y, w, h) = placed(win);
            unsafe { GetAncestor(WindowFromPoint(POINT { x: x + w / 2, y: y + h / 2 }), GA_ROOT) }
        }
        fn settle(done: impl Fn() -> bool) -> bool {
            for _ in 0..200 {
                pump_messages();
                if done() {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            false
        }
        // The stand-in main window lives on its own thread, as in the app.
        let (tx, rx) = channel();
        let (stop, stopped) = channel::<()>();
        let busy = Arc::new(AtomicBool::new(false));
        let busy2 = busy.clone();
        let ui = std::thread::spawn(move || unsafe {
            let (class, name) = (ensure_class().expect("class"), utf16("SlooperV3390Main"));
            let (w, h) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
            let style = frame_style() | WS_VISIBLE;
            let title = PCWSTR(name.as_ptr());
            let ex = WINDOW_EX_STYLE(0);
            let win = CreateWindowExW(ex, class_name(), title, style, 0, 0, w, h, None, None, Some(class), None)
                .expect("main window");
            // A key press makes this process the one in use, which is what
            // lets it take the foreground.
            for flags in [Default::default(), KEYEVENTF_KEYUP] {
                let ki = KEYBDINPUT { wVk: VK_MENU, dwFlags: flags, ..Default::default() };
                let input = INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } };
                SendInput(&[input], std::mem::size_of::<INPUT>() as i32);
            }
            let _ = SetForegroundWindow(win);
            tx.send(win.0 as usize).unwrap();
            while stopped.try_recv().is_err() {
                if !busy2.load(Ordering::SeqCst) {
                    pump_messages();
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            let _ = DestroyWindow(win);
            forget_window(win);
        });
        let main = HWND(rx.recv().expect("main window") as *mut c_void);
        let front = || unsafe { GetForegroundWindow() };
        if !settle(|| front() == main) {
            let _ = stop.send(());
            let _ = ui.join();
            eprintln!("skip: the foreground was refused");
            return;
        }
        let open = |parent| Ctx(unsafe { create_container_at("V3390", (320, 200), parent) }.expect("container"));
        let was = set_probe_mode(true);
        let probe = open(None);
        eprintln!("v3390: probe window {:?}, active before its raise {:?}", probe.0, front());
        unsafe { bring_to_front(probe.0) };
        settle(|| front() != main);
        let (probe_front, probe_shown) = (front(), unsafe { IsWindowVisible(probe.0) }.as_bool());
        set_probe_mode(was);
        drop(probe);

        // Windows sometimes lets a window of this thread come up by itself,
        // and a lost foreground call would then go unseen. It did not once one
        // window had been in front and the user had clicked the main window
        // again, which is also how an editor gets opened.
        let first = open(None);
        let _ = unsafe { SetWindowPos(first.0, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE) };
        settle(|| front() == first.0);
        drop(first);
        settle(|| front() == main);

        let docked = open(Some(main));
        unsafe { bring_to_front(docked.0) };
        settle(|| front() != main);
        let docked_front = front();
        drop(docked);

        // The click on Edit.
        unsafe {
            let (x, y, w, h) = placed(main);
            let _ = SetCursorPos(x + w - 60, y + h / 2);
            for flags in [MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP] {
                let mi = MOUSEINPUT { dwFlags: flags, ..Default::default() };
                let input = INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi } };
                SendInput(&[input], std::mem::size_of::<INPUT>() as i32);
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        assert!(settle(|| front() == main), "the click leaves the main window active");
        let editor = open(None);
        settle(|| seen(editor.0) == editor.0);
        eprintln!("v3390: seen before the raise: {}", seen(editor.0) == editor.0);
        // The main window answers no messages meanwhile, as when its thread
        // waits for the plugin thread: the raise must not wait for it.
        busy.store(true, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(20));
        let t = Instant::now();
        unsafe { bring_to_front(editor.0) };
        let took = t.elapsed();
        let shown = settle(|| seen(editor.0) == editor.0 && front() == editor.0);
        let (at, active) = (seen(editor.0), front());
        busy.store(false, Ordering::SeqCst);
        let _ = stop.send(());
        let _ = ui.join();
        eprintln!("v3390: main {main:?}, active after the probe {probe_front:?}, after the docked editor {docked_front:?}");
        assert!(!probe_shown, "a probe window stays unseen");
        assert_eq!(probe_front, main, "a probe window leaves the main window active");
        assert_eq!(docked_front, main, "a docked editor leaves the main window active");
        assert!(shown, "editor {:?} is covered by {at:?}, active {active:?}, main {main:?}", editor.0);
        assert!(took < Duration::from_secs(2), "the raise waited for the main window: {took:?}");
        eprintln!("v3390: editor in front checked, raise took {took:?}");
    }

    #[test]
    fn w8b_embed_close_protocol_is_wm_close() {
        let p = make_parent();
        set_embed_parent(p.0 .0 as u64);
        let win = unsafe { create_container("W8b", (320, 200)) }.expect("embedded container");
        set_embed_parent(0);
        let _c = Ctx(win);
        // Same close protocol as the top-level twin: post WM_CLOSE, the
        // window procedure records it, teardown (not the proc) destroys.
        assert!(
            request_wm_delete(win.0 as u64),
            "WM_CLOSE posted to the child"
        );
        pump_messages();
        assert!(
            take_close_request(win),
            "close request recorded from the child"
        );
        assert!(
            unsafe { IsWindow(Some(win)) }.as_bool(),
            "the proc refused to destroy anything"
        );
        assert!(!take_close_request(win), "requests are consumed once");
    }

    #[test]
    fn w8b_main_thread_hwnd_finds_largest_unowned_visible() {
        let p = make_parent();
        // The stand-in is not shown yet — `ShowWindow` is the only WS_VISIBLE
        // gate these tests skip; show it so the finder can see it, then
        // hide it again (the run may interleave with other window tests).
        unsafe {
            use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_SHOW};
            let _ = ShowWindow(p.0, SW_SHOW);
        }
        let found = main_thread_hwnd();
        unsafe {
            use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_HIDE};
            let _ = ShowWindow(p.0, SW_HIDE);
        }
        // On a CI session desktop the main window may not exist; the
        // contract checked here is: if ANYTHING is found, it is a real,
        // visible-capable top-level of THIS thread — and OUR parent is a
        // legal answer (it is the largest by construction: other candidates
        // are runner chrome with owners or no title).
        if let Some(h) = found {
            let win = HWND(h as *mut c_void);
            assert!(
                unsafe { IsWindow(Some(win)) }.as_bool(),
                "found handle is a window"
            );
            assert_eq!(styles(win) & WS_CHILD.0, 0, "found window is top-level");
        }
    }

    // ------------------------------------------------------- W8b p2-c pins
    //
    // The detach/re-dock toggle drives the REAL seams (the same functions
    // ui.rs posts to the vst2-gui thread) against the off-screen stand-in
    // parent, plus the WM_DPICHANGED verdict via a direct SendMessage of
    // the message the window station would deliver.

    /// Create and retire both test windows on the actual editor thread. The
    /// returned guard outlives the UI calls and flushes all pending posts.
    pub(crate) fn embedded_pair() -> (u64, u64, impl Drop) {
        use crate::vsthost::on_gui_thread;
        struct Pair(u64, u64);
        impl Drop for Pair {
            fn drop(&mut self) {
                let (p, c) = (self.0, self.1);
                let _ = on_gui_thread(move || {
                    drop(Ctx(hwnd_of(c)));
                    drop(Parent(hwnd_of(p)));
                });
            }
        }
        let (p, c) = on_gui_thread(|| {
            let p = make_parent();
            let win = unsafe { create_container_at("V3910", (480, 256), Some(p.0)) }.unwrap();
            let parent = p.0 .0 as u64;
            std::mem::forget(p); // Pair owns both handles now
            (parent, win.0 as u64)
        }).unwrap();
        (p, c, Pair(p, c))
    }

    #[test]
    fn v3910_slow_carry_does_not_retire_the_editor() {
        let p = make_parent();
        let _ = unsafe { ShowWindow(p.0, SW_SHOWNA) };
        let mut fx = stand_in_plugin(1);
        let handle = Vst2Handle::from_addr(&mut fx as *mut _ as usize);
        let cells = crate::vsthost::VstParams::new(&[]);
        let mut e = unsafe { make_editor(handle, "V3910", Shared::new(), cells, 0, Some(p.0 .0 as usize)) }.unwrap();
        e.step();
        assert!(matches!(e.phase, Phase::Live { .. }));
        assert!(set_container_visible(e.win.0 as u64, false));
        for _ in 0..=DEAD_TICKS_PATIENCE {
            e.house = Instant::now().checked_sub(HOUSEKEEPING).unwrap();
            e.step();
        }
        assert!(matches!(e.phase, Phase::Live { .. }), "the host hid it, not the plugin");
        let id = e.win.0 as u64;
        let child = HWND(fx.object);
        let (x, y) = client_origin(p.0);
        assert!(detach_at(id, (-750, 87)));
        pump_messages();
        e.step();
        assert_eq!((placed(e.win).0, placed(e.win).1), (x - 750, y + 87));
        assert!(container_is_detached(id));
        assert!(!set_container_scroll(id, 80, 40));
        assert_eq!((placed(child).0, placed(child).1), client_origin(e.win));
        assert!(unsafe { IsWindowVisible(child) }.as_bool());
        assert!(redock_to_embed(id));
        assert!(set_container_rect(id, 30, 47, 480, 256));
        e.step();
        assert_eq!(placed(child), (x + 30, y + 47, 480, 256));
        assert_eq!(unsafe { GetParent(child) }.unwrap(), e.win);
        assert_eq!(fx.object, child.0, "the original view survived");
        e.teardown(false);
    }

    #[test]
    fn v3910_clap_owner_dispatches_native_editor_messages() {
        let win = unsafe { create_container_at("V3910", (320, 200), None) }.unwrap();
        let _c = Ctx(win);
        assert!(request_wm_delete(win.0 as u64));
        pump_clap_editors();
        assert!(take_close_request(win), "the VST pump cannot service the CLAP thread's windows");
    }

    #[test]
    fn v3910_late_slot_jobs_leave_the_detached_window_alone() {
        let p = make_parent();
        let win = unsafe { create_container_at("V3910", (320, 200), Some(p.0)) }.unwrap();
        let _c = Ctx(win);
        let id = win.0 as u64;
        assert!(set_container_visible(id, false));
        assert!(detach_to_toplevel(id));
        let native = placed(win);
        set_container_rect(id, 120, 60, 160, 80);
        set_container_visible(id, false);
        assert_eq!(placed(win), native, "slot coordinates are not desktop coordinates");
        assert_eq!(container_is_viewable(id), Some(true));
        // A pending scale from the other monitor must not reach the view.
        note_dpi(win, 288);
        assert!(redock_to_embed(id));
        assert_eq!(take_dpi_change(win), Some(unsafe { GetDpiForWindow(p.0) }));
        assert!(unsafe { IsChild(p.0, win) }.as_bool());
    }

    #[test]
    fn w8c_detach_to_toplevel_round_trip() {
        let p = make_parent();
        set_embed_parent(p.0 .0 as u64);
        let win = unsafe { create_container("W8c", (320, 200)) }.expect("embedded container");
        set_embed_parent(0);
        let _c = Ctx(win);
        assert!(!container_is_detached(win.0 as u64), "born embedded");
        // In its slot, as the user sees it (v3160 covers detach before one).
        assert!(set_container_rect(win.0 as u64, 40, 30, 320, 200));

        // Detach: leaves the parent, gets the W8a frame back, and keeps
        // its screen position (window rects are screen space for children).
        let mut before = RECT::default();
        unsafe { GetWindowRect(win, &mut before) }.expect("child rect");
        assert!(detach_to_toplevel(win.0 as u64), "detach accepted");
        assert!(
            container_is_detached(win.0 as u64),
            "style flipped to top-level"
        );
        assert!(
            !unsafe { IsChild(p.0, win) }.as_bool(),
            "left the embed parent"
        );
        let st = styles(win);
        assert_eq!(st & WS_CHILD.0, 0, "no longer a child");
        assert_ne!(st & WS_OVERLAPPEDWINDOW.0, 0, "W8a frame restored");
        let mut after = RECT::default();
        unsafe { GetWindowRect(win, &mut after) }.expect("top-level rect");
        assert_eq!(
            (after.left, after.top),
            (before.left, before.top),
            "detach keeps the on-screen position"
        );
        // Idempotent, and the window is alive throughout.
        assert!(detach_to_toplevel(win.0 as u64), "detach is idempotent");
        assert!(
            unsafe { IsWindow(Some(win)) }.as_bool(),
            "detach destroys nothing"
        );

        // Re-dock: back under the REMEMBERED parent (the EMBED_PARENT seam
        // is long cleared — only the table still knows it), frame off.
        assert!(redock_to_embed(win.0 as u64), "redock accepted");
        assert!(!container_is_detached(win.0 as u64), "embedded again");
        assert!(
            unsafe { IsChild(p.0, win) }.as_bool(),
            "back under the parent"
        );
        let st = styles(win);
        assert_ne!(st & WS_CHILD.0, 0, "child style restored");
        assert_eq!(st & WS_OVERLAPPEDWINDOW.0, 0, "frame removed again");
        assert!(redock_to_embed(win.0 as u64), "redock is idempotent");

        // Honest refusals: null handle, and a container that was never
        // embedded has no remembered parent to come back to.
        assert!(!detach_to_toplevel(0), "null handle refuses detach");
        assert!(!redock_to_embed(0), "null handle refuses redock");
        assert!(!container_is_detached(0), "null handle is not detached");
        set_embed_parent(0);
        let born = unsafe { create_container("W8c", (320, 200)) }.expect("top-level container");
        let _b = Ctx(born);
        assert!(
            container_is_detached(born.0 as u64),
            "born native reads detached"
        );
        assert!(
            !redock_to_embed(born.0 as u64),
            "never embedded: nowhere to redock"
        );
        assert!(
            detach_to_toplevel(born.0 as u64),
            "already top-level: success"
        );
    }

    #[test]
    fn w8c_dpichanged_keeps_a_pinned_editor_size() {
        // A fixed-size plugin refused effEditCanSize: its effEditRect did
        // NOT rescale with the monitor, so the frame must follow the
        // suggested position only — never the DPI-scaled SIZE (that would
        // just expose the sentinel around unscaled content).
        set_embed_parent(0);
        let win = unsafe { create_container("W8c", (320, 200)) }.expect("top-level container");
        let _c = Ctx(win);
        lock_wm_size(win, Some((320, 200)));
        let mut sugg = RECT {
            left: 12345,
            top: 12300,
            right: 12345 + 640,
            bottom: 12300 + 400,
        };
        let dpi = ((144i32) << 16 | 96i32) as usize;
        unsafe {
            SendMessageW(
                win,
                WM_DPICHANGED,
                Some(WPARAM(dpi)),
                Some(LPARAM(&mut sugg as *mut RECT as isize)),
            );
        }
        let mut r = RECT::default();
        unsafe { GetWindowRect(win, &mut r) }.expect("dpi rect");
        assert_eq!(
            (r.left, r.top),
            (12345, 12300),
            "follows the suggested position"
        );
        let mut want = RECT {
            left: 0,
            top: 0,
            right: 320,
            bottom: 200,
        };
        unsafe { AdjustWindowRect(&mut want, frame_style(), false) }.expect("adjust");
        assert_eq!(
            (r.right - r.left, r.bottom - r.top),
            (want.right - want.left, want.bottom - want.top),
            "pinned editor keeps its effEditRect size through a DPI change"
        );
    }

    #[test]
    fn w8c_dpichanged_resizes_an_unpinned_editor() {
        set_embed_parent(0);
        let win = unsafe { create_container("W8c", (320, 200)) }.expect("top-level container");
        let _c = Ctx(win);
        let mut sugg = RECT {
            left: 12345,
            top: 12300,
            right: 12345 + 800,
            bottom: 12300 + 500,
        };
        let dpi = ((144i32) << 16 | 96i32) as usize;
        unsafe {
            SendMessageW(
                win,
                WM_DPICHANGED,
                Some(WPARAM(dpi)),
                Some(LPARAM(&mut sugg as *mut RECT as isize)),
            );
        }
        let mut r = RECT::default();
        unsafe { GetWindowRect(win, &mut r) }.expect("dpi rect 2");
        assert_eq!(
            (r.left, r.top, r.right - r.left, r.bottom - r.top),
            (12345, 12300, 800, 500),
            "a resizable container follows the whole suggested rect"
        );
    }

    #[test]
    fn v710_dpichanged_records_the_new_dpi_for_the_vst3_pump() {
        set_embed_parent(0);
        let win = unsafe { create_container("V710", (320, 200)) }.expect("top-level container");
        let _c = Ctx(win);
        assert_eq!(take_dpi_change(win), None, "nothing pending before a change");
        let mut sugg = RECT {
            left: 12345,
            top: 12300,
            right: 12345 + 480,
            bottom: 12300 + 300,
        };
        let dpi = ((144i32) << 16 | 144i32) as usize;
        unsafe {
            SendMessageW(
                win,
                WM_DPICHANGED,
                Some(WPARAM(dpi)),
                Some(LPARAM(&mut sugg as *mut RECT as isize)),
            );
        }
        assert_eq!(take_dpi_change(win), Some(144), "recorded for the pump");
        assert_eq!(take_dpi_change(win), None, "consumed exactly once");
        assert!(unsafe { GetDpiForWindow(win) } >= 96, "container reports a real DPI");
    }
}

#[cfg(test)]
impl EditorWindow {
    /// v2500: a window for tests without a display. It counts as painted and
    /// closes at once; the flag turns true when it does. `width` tells one
    /// stand-in from another.
    pub(crate) fn stand_in(path: &str, title: &str, width: i32) -> (Self, Arc<AtomicBool>) {
        let shared = Shared::new();
        shared.painted.store(true, Ordering::SeqCst);
        shared.width.store(width, Ordering::SeqCst);
        let closed = shared.closed;
        let window = Self {
            path: path.to_string(),
            plugin_id: None,
            identity: title.to_string(),
            stop: closed.clone(),
            closed: closed.clone(),
            open_failed: shared.open_failed,
            painted: shared.painted,
            children: shared.children,
            width: shared.width,
            height: shared.height,
            hwnd: shared.hwnd,
            state: shared.state,
            params: shared.params,
        };
        (window, closed)
    }
    /// v3410: what the plugin's thread reports: the container's handle and
    /// the plugin's size.
    pub(crate) fn stand_in_reports(&self, handle: u64, (w, h): (i32, i32)) {
        self.hwnd.store(handle as usize, Ordering::SeqCst);
        self.width.store(w, Ordering::SeqCst);
        self.height.store(h, Ordering::SeqCst);
    }
}
