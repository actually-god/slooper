//! SLOOPER PATCH (v3950): windows go back to where they were.
//!
//! A Wayland program can't read or set the position of a window. It can name
//! the window, and the compositor puts it back where the one of that name last
//! was (`xdg-session-management`). KWin knows no spot after the displays were
//! rearranged or rescaled. Then `org_kde_plasma_shell` at least puts the window
//! on the display it was on. A compositor that can't name windows (Sway) only
//! takes a display together with fullscreen, so ask for that and take it back
//! right after the first image, before the compositor shows anything.

use std::cell::RefCell;
use std::collections::HashMap;
use std::num::NonZeroU32;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sctk::globals::GlobalData;
use sctk::reexports::client::globals::GlobalList;
use sctk::compositor::SurfaceData;
use sctk::reexports::client::protocol::wl_surface::WlSurface;
use sctk::reexports::client::{delegate_dispatch, Connection, Dispatch, Proxy, QueueHandle};
use sctk::reexports::csd_frame::WindowState;
use sctk::shell::xdg::window::{Window, WindowConfigure};
use sctk::shell::WaylandSurface;
use wayland_protocols::xdg::shell::client::xdg_toplevel::XdgToplevel;
use wayland_protocols_plasma::plasma_shell::client::org_kde_plasma_shell::OrgKdePlasmaShell;
use wayland_protocols_plasma::plasma_shell::client::org_kde_plasma_surface::OrgKdePlasmaSurface;

use crate::dpi::LogicalSize;

use crate::platform_impl::wayland::output::MonitorHandle;
use crate::platform_impl::wayland::state::WinitState;

use protocol::xdg_session_manager_v1::{Reason, XdgSessionManagerV1};
use protocol::xdg_session_v1::{Event, XdgSessionV1};
use protocol::xdg_toplevel_session_v1::XdgToplevelSessionV1;

#[allow(dead_code, unused_imports, missing_docs, clippy::all)]
mod protocol {
    use wayland_client::{self, protocol::*};
    use wayland_protocols::xdg::shell::client::*;

    pub mod __interfaces {
        use wayland_client::backend as wayland_backend;
        use wayland_client::protocol::__interfaces::*;
        use wayland_protocols::xdg::shell::client::__interfaces::*;
        wayland_scanner::generate_interfaces!("protocols/xdg-session-management-v1.xml");
    }
    use self::__interfaces::*;
    wayland_scanner::generate_client_code!("protocols/xdg-session-management-v1.xml");
}

thread_local! {
    /// Session id (may be empty), name, and display (may be empty) for the next
    /// window of this thread.
    static NEXT: RefCell<Option<(String, String, String)>> = const { RefCell::new(None) };
    /// The display each named window is on.
    static ON: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
    /// The display each named window belongs to.
    static HOME: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
    /// Windows that are fullscreen only to get onto their display.
    static VISITING: RefCell<Vec<XdgToplevel>> = const { RefCell::new(Vec::new()) };
    /// The id the compositor gave our session.
    static ID: RefCell<Option<String>> = const { RefCell::new(None) };
}

pub fn name_next_window(window: Option<(String, String, String)>) {
    NEXT.with(|next| *next.borrow_mut() = window);
    // Their first image is out by now. Tell the compositor at once.
    for toplevel in VISITING.take() {
        toplevel.unset_fullscreen();
        if let Some(backend) = toplevel.backend().upgrade() {
            let _ = backend.flush();
        }
    }
}

pub fn session_id() -> Option<String> {
    ID.with(|id| id.borrow().clone())
}

pub fn display_of(name: &str) -> Option<String> {
    ON.with(|on| on.borrow().get(name).cloned())
}

pub fn set_home(name: &str, display: &str) {
    HOME.with(|home| home.borrow_mut().insert(name.into(), display.into()));
}

/// Each display a window belonged to has its own spot. Otherwise the spot from
/// before the user took it elsewhere would win.
fn full_name(name: &str, display: &str, layout: &str) -> String {
    format!("{name}@{display}@{layout}")
}

#[derive(Debug)]
pub struct WindowSessions {
    manager: Option<XdgSessionManagerV1>,
    plasma: Option<OrgKdePlasmaShell>,
    session: Option<XdgSessionV1>,
    /// Another running copy of the program took the session over.
    replaced: bool,
    /// Names of the open windows. Using one twice is a protocol error.
    open: Arc<Mutex<Vec<String>>>,
}

impl WindowSessions {
    pub fn new(globals: &GlobalList, queue_handle: &QueueHandle<WinitState>) -> Self {
        let manager = globals.bind(queue_handle, 1..=1, GlobalData).ok();
        let plasma = globals.bind(queue_handle, 1..=1, GlobalData).ok();
        Self { manager, plasma, session: None, replaced: false, open: Default::default() }
    }

    /// Call before the first commit of `window`.
    pub fn restore(
        &mut self,
        window: &Window,
        monitors: Arc<Mutex<Vec<MonitorHandle>>>,
        queue_handle: &QueueHandle<WinitState>,
    ) -> Option<RestoredWindow> {
        let (id, name, display) = NEXT.with(|next| next.borrow_mut().take())?;
        if self.replaced || self.open.lock().unwrap().contains(&name) {
            return None;
        }
        if let (Some(manager), None) = (&self.manager, &self.session) {
            let id = Some(id).filter(|id| !id.is_empty());
            self.session = Some(manager.get_session(Reason::Launch, id, queue_handle, GlobalData));
        }
        let displays = layout(&monitors);
        let toplevel = window.xdg_toplevel().clone();
        let full = full_name(&name, &display, &displays);
        let known = Arc::new(AtomicBool::new(false));
        let handle = self
            .session
            .as_ref()
            .map(|s| s.restore_toplevel(&toplevel, full, queue_handle, known.clone()));
        let mut visiting = None;
        if handle.is_none() {
            let monitors = monitors.lock().unwrap();
            let own = monitors.iter().find(|m| m.name().as_deref() == Some(display.as_str()));
            if let Some(own) = own.filter(|_| monitors.len() > 1) {
                window.set_fullscreen(Some(&own.proxy));
                VISITING.with(|v| v.borrow_mut().push(toplevel.clone()));
                visiting = Some(Instant::now() + Duration::from_secs(1));
            }
        }
        let plasma = self.plasma.as_ref().filter(|_| !display.is_empty());
        let plasma =
            plasma.map(|p| p.get_surface(window.wl_surface(), queue_handle, GlobalData));
        self.open.lock().unwrap().push(name.clone());
        Some(RestoredWindow {
            handle,
            session: self.session.clone(),
            toplevel,
            surface: window.wl_surface().clone(),
            queue_handle: queue_handle.clone(),
            name,
            open: self.open.clone(),
            monitors,
            displays,
            display,
            known,
            plasma,
            placed: false,
            visiting,
            full_size: (None, None),
        })
    }
}

impl Drop for WindowSessions {
    fn drop(&mut self) {
        if let Some(session) = &self.session {
            session.destroy();
        }
        if let Some(manager) = &self.manager {
            manager.destroy();
        }
    }
}

/// Keeps the compositor remembering a window. Drop it after the window: the
/// compositor notes the position when the window goes away.
#[derive(Debug)]
pub struct RestoredWindow {
    handle: Option<XdgToplevelSessionV1>,
    session: Option<XdgSessionV1>,
    toplevel: XdgToplevel,
    surface: WlSurface,
    queue_handle: QueueHandle<WinitState>,
    name: String,
    open: Arc<Mutex<Vec<String>>>,
    monitors: Arc<Mutex<Vec<MonitorHandle>>>,
    /// The layout when the window opened.
    displays: String,
    /// The display it was on last time.
    display: String,
    /// The compositor knew a spot for this layout.
    known: Arc<AtomicBool>,
    plasma: Option<OrgKdePlasmaSurface>,
    placed: bool,
    /// Until when a fullscreen size is our own doing, see `VISITING`.
    visiting: Option<Instant>,
    full_size: (Option<NonZeroU32>, Option<NonZeroU32>),
}

/// The displays and where they are. A spot is only good for one layout, so each
/// has its own name. Otherwise a run with a display unplugged would overwrite
/// the spot on it.
fn layout(monitors: &Mutex<Vec<MonitorHandle>>) -> String {
    let mut displays: Vec<_> = monitors.lock().unwrap().iter().map(MonitorHandle::place).collect();
    displays.sort_unstable();
    displays.join("+")
}

impl RestoredWindow {
    /// Call after the first configure: by then the compositor has said whether
    /// it knew a spot. If not, the middle of the window's display.
    pub fn place(&mut self, size: LogicalSize<u32>) {
        if std::mem::replace(&mut self.placed, true) || self.known.load(Ordering::Relaxed) {
            return;
        }
        let Some(plasma) = &self.plasma else { return };
        let monitors = self.monitors.lock().unwrap();
        let own = monitors.iter().find(|m| m.name().as_deref() == Some(self.display.as_str()));
        if let Some(((x, y), (w, h))) = own.map(MonitorHandle::logical_area) {
            let room = |display: i32, window: u32| (display - window as i32).max(0) / 2;
            plasma.set_position(x + room(w, size.width), y + room(h, size.height));
        }
    }

    /// Keep the window's own size while it is fullscreen for its display's sake.
    pub fn keep_size(&mut self, configure: &mut WindowConfigure) {
        if self.visiting.is_none_or(|until| Instant::now() > until) {
            return;
        }
        // Sway says the same size once more when fullscreen ends.
        if configure.is_fullscreen() {
            self.full_size = configure.new_size;
        }
        if configure.is_fullscreen() || configure.new_size == self.full_size {
            configure.state.remove(WindowState::FULLSCREEN);
            configure.new_size = (None, None);
        }
    }

    /// The window entered or left a display. While it is on two, the one it was
    /// on first counts.
    pub fn moved(&self) {
        let data = self.surface.data::<SurfaceData>();
        let on = data.and_then(|d| d.outputs().next()).and_then(|o| MonitorHandle::new(o).name());
        if let Some(on) = on {
            ON.with(|map| map.borrow_mut().insert(self.name.clone(), on));
        }
    }

    /// Call before the window goes away. If the layout or its display changed
    /// since it opened, its position belongs to the new one.
    pub fn closing(&mut self) {
        let now = layout(&self.monitors);
        let home = HOME.with(|home| home.borrow_mut().remove(&self.name));
        let home = home.unwrap_or_else(|| self.display.clone());
        let session = self.session.as_ref().filter(|_| now != self.displays || home != self.display);
        if let (Some(session), Some(handle)) = (session, &self.handle) {
            handle.destroy();
            let name = full_name(&self.name, &home, &now);
            // Adding a name that is still known is a protocol error.
            session.remove_toplevel(name.clone());
            let known = self.known.clone();
            self.handle =
                Some(session.add_toplevel(&self.toplevel, name, &self.queue_handle, known));
        }
        if let Some(plasma) = self.plasma.take() {
            plasma.destroy();
        }
    }
}

impl Drop for RestoredWindow {
    fn drop(&mut self) {
        if let Some(handle) = &self.handle {
            handle.destroy();
        }
        self.open.lock().unwrap().retain(|name| *name != self.name);
        ON.with(|on| on.borrow_mut().remove(&self.name));
    }
}

impl Dispatch<XdgSessionV1, GlobalData, WinitState> for WindowSessions {
    fn event(
        state: &mut WinitState,
        _: &XdgSessionV1,
        event: <XdgSessionV1 as Proxy>::Event,
        _: &GlobalData,
        _: &Connection,
        _: &QueueHandle<WinitState>,
    ) {
        match event {
            Event::Created { session_id } => ID.with(|id| *id.borrow_mut() = Some(session_id)),
            Event::Replaced => {
                if let Some(sessions) = &mut state.window_sessions {
                    sessions.replaced = true;
                }
            },
            _ => (),
        }
    }
}

impl Dispatch<XdgSessionManagerV1, GlobalData, WinitState> for WindowSessions {
    fn event(
        _: &mut WinitState,
        _: &XdgSessionManagerV1,
        _: <XdgSessionManagerV1 as Proxy>::Event,
        _: &GlobalData,
        _: &Connection,
        _: &QueueHandle<WinitState>,
    ) {
    }
}

impl Dispatch<XdgToplevelSessionV1, Arc<AtomicBool>, WinitState> for WindowSessions {
    fn event(
        _: &mut WinitState,
        _: &XdgToplevelSessionV1,
        _: <XdgToplevelSessionV1 as Proxy>::Event,
        known: &Arc<AtomicBool>,
        _: &Connection,
        _: &QueueHandle<WinitState>,
    ) {
        // The only event there is: `restored`.
        known.store(true, Ordering::Relaxed);
    }
}

impl Dispatch<OrgKdePlasmaShell, GlobalData, WinitState> for WindowSessions {
    fn event(
        _: &mut WinitState,
        _: &OrgKdePlasmaShell,
        _: <OrgKdePlasmaShell as Proxy>::Event,
        _: &GlobalData,
        _: &Connection,
        _: &QueueHandle<WinitState>,
    ) {
    }
}

impl Dispatch<OrgKdePlasmaSurface, GlobalData, WinitState> for WindowSessions {
    fn event(
        _: &mut WinitState,
        _: &OrgKdePlasmaSurface,
        _: <OrgKdePlasmaSurface as Proxy>::Event,
        _: &GlobalData,
        _: &Connection,
        _: &QueueHandle<WinitState>,
    ) {
    }
}

delegate_dispatch!(WinitState: [XdgSessionManagerV1: GlobalData] => WindowSessions);
delegate_dispatch!(WinitState: [XdgSessionV1: GlobalData] => WindowSessions);
delegate_dispatch!(WinitState: [XdgToplevelSessionV1: Arc<AtomicBool>] => WindowSessions);
delegate_dispatch!(WinitState: [OrgKdePlasmaShell: GlobalData] => WindowSessions);
delegate_dispatch!(WinitState: [OrgKdePlasmaSurface: GlobalData] => WindowSessions);
