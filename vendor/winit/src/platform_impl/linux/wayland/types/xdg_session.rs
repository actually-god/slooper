//! SLOOPER PATCH (v3950): windows go back to where they were.
//!
//! A Wayland program can't read or set the position of a window. It can name
//! the window, and the compositor puts it back where the one of that name last
//! was (`xdg-session-management`).

use std::cell::RefCell;
use std::sync::{Arc, Mutex};

use sctk::globals::GlobalData;
use sctk::reexports::client::globals::{BindError, GlobalList};
use sctk::reexports::client::{delegate_dispatch, Connection, Dispatch, Proxy, QueueHandle};
use sctk::shell::xdg::window::Window;
use wayland_protocols::xdg::shell::client::xdg_toplevel::XdgToplevel;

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
    /// Session id (may be empty) and name for the next window of this thread.
    static NEXT: RefCell<Option<(String, String)>> = const { RefCell::new(None) };
    /// The id the compositor gave our session.
    static ID: RefCell<Option<String>> = const { RefCell::new(None) };
}

pub fn name_next_window(window: Option<(String, String)>) {
    NEXT.with(|next| *next.borrow_mut() = window);
}

pub fn session_id() -> Option<String> {
    ID.with(|id| id.borrow().clone())
}

#[derive(Debug)]
pub struct WindowSessions {
    manager: XdgSessionManagerV1,
    session: Option<XdgSessionV1>,
    /// Another running copy of the program took the session over.
    replaced: bool,
    /// Names of the open windows. Using one twice is a protocol error.
    open: Arc<Mutex<Vec<String>>>,
}

impl WindowSessions {
    pub fn new(
        globals: &GlobalList,
        queue_handle: &QueueHandle<WinitState>,
    ) -> Result<Self, BindError> {
        let manager = globals.bind(queue_handle, 1..=1, GlobalData)?;
        Ok(Self { manager, session: None, replaced: false, open: Default::default() })
    }

    /// Call before the first commit of `window`.
    pub fn restore(
        &mut self,
        window: &Window,
        monitors: Arc<Mutex<Vec<MonitorHandle>>>,
        queue_handle: &QueueHandle<WinitState>,
    ) -> Option<RestoredWindow> {
        let (id, name) = NEXT.with(|next| next.borrow_mut().take())?;
        if self.replaced || self.open.lock().unwrap().contains(&name) {
            return None;
        }
        let session = self.session.get_or_insert_with(|| {
            let id = Some(id).filter(|id| !id.is_empty());
            self.manager.get_session(Reason::Launch, id, queue_handle, GlobalData)
        });
        let displays = layout(&monitors);
        let toplevel = window.xdg_toplevel().clone();
        let full = format!("{name}@{displays}");
        let handle = session.restore_toplevel(&toplevel, full, queue_handle, GlobalData);
        self.open.lock().unwrap().push(name.clone());
        Some(RestoredWindow {
            handle,
            session: session.clone(),
            toplevel,
            queue_handle: queue_handle.clone(),
            name,
            open: self.open.clone(),
            monitors,
            displays,
        })
    }
}

impl Drop for WindowSessions {
    fn drop(&mut self) {
        if let Some(session) = &self.session {
            session.destroy();
        }
        self.manager.destroy();
    }
}

/// Keeps the compositor remembering a window. Drop it after the window: the
/// compositor notes the position when the window goes away.
#[derive(Debug)]
pub struct RestoredWindow {
    handle: XdgToplevelSessionV1,
    session: XdgSessionV1,
    toplevel: XdgToplevel,
    queue_handle: QueueHandle<WinitState>,
    name: String,
    open: Arc<Mutex<Vec<String>>>,
    monitors: Arc<Mutex<Vec<MonitorHandle>>>,
    /// The layout when the window opened.
    displays: String,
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
    /// Call before the window goes away. If the layout changed since it opened,
    /// its position belongs to the new one.
    pub fn closing(&mut self) {
        let now = layout(&self.monitors);
        if now != self.displays {
            self.handle.destroy();
            let name = format!("{}@{now}", self.name);
            self.handle =
                self.session.add_toplevel(&self.toplevel, name, &self.queue_handle, GlobalData);
        }
    }
}

impl Drop for RestoredWindow {
    fn drop(&mut self) {
        self.handle.destroy();
        self.open.lock().unwrap().retain(|name| *name != self.name);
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

impl Dispatch<XdgToplevelSessionV1, GlobalData, WinitState> for WindowSessions {
    fn event(
        _: &mut WinitState,
        _: &XdgToplevelSessionV1,
        _: <XdgToplevelSessionV1 as Proxy>::Event,
        _: &GlobalData,
        _: &Connection,
        _: &QueueHandle<WinitState>,
    ) {
    }
}

delegate_dispatch!(WinitState: [XdgSessionManagerV1: GlobalData] => WindowSessions);
delegate_dispatch!(WinitState: [XdgSessionV1: GlobalData] => WindowSessions);
delegate_dispatch!(WinitState: [XdgToplevelSessionV1: GlobalData] => WindowSessions);
