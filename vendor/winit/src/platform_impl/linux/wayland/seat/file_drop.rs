//! SLOOPER PATCH: files dragged onto a window from another program.
//!
//! Upstream has no `wl_data_device` code, so a native Wayland window got no
//! file drops. This sends the same events as the X11 backend.

use std::ffi::OsStr;
use std::fs::File;
use std::io::{ErrorKind, Read};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use percent_encoding::percent_decode;
use sctk::data_device_manager::data_device::{DataDeviceData, DataDeviceHandler};
use sctk::data_device_manager::data_offer::{DataOfferData, DataOfferHandler, DragOffer};
use sctk::data_device_manager::DataDeviceManagerState;
use sctk::globals::GlobalData;
use sctk::reexports::calloop::{PostAction, RegistrationToken};
use sctk::reexports::client::backend::ObjectId;
use sctk::reexports::client::protocol::wl_callback::{self, WlCallback};
use sctk::reexports::client::protocol::wl_data_device::WlDataDevice;
use sctk::reexports::client::protocol::wl_data_device_manager::{DndAction, WlDataDeviceManager};
use sctk::reexports::client::protocol::wl_data_offer::WlDataOffer;
use sctk::reexports::client::protocol::wl_surface::WlSurface;
use sctk::reexports::client::{delegate_dispatch, Connection, Dispatch, Proxy, QueueHandle};
use tracing::warn;

use crate::dpi::{LogicalPosition, PhysicalPosition};
use crate::event::WindowEvent;
use crate::platform_impl::wayland::state::WinitState;
use crate::platform_impl::wayland::{self, DeviceId, WindowId};

const URI_LIST: &str = "text/uri-list";

/// A file drag over one of our windows.
#[derive(Debug)]
pub struct FileDrag {
    offer: DragOffer,
    window_id: WindowId,
    position: PhysicalPosition<f64>,
    /// The file list is still being read.
    reading: Option<RegistrationToken>,
    files: Vec<PathBuf>,
    /// The button was released before the file list arrived.
    dropped: bool,
    /// Asked for `Copy` again, and the answers are not all in yet.
    asking: bool,
}

/// Comes after the compositor's answers to a repeated request for `Copy`.
#[derive(Debug)]
pub struct Asked(ObjectId);

impl WinitState {
    fn file_drag(&mut self, seat: &ObjectId) -> Option<&mut FileDrag> {
        self.seats.get_mut(seat)?.file_drag.as_mut()
    }

    /// Forget the drag of `seat` and stop reading its file list.
    fn take_file_drag(&mut self, seat: &ObjectId) -> Option<FileDrag> {
        let mut drag = self.seats.get_mut(seat)?.file_drag.take()?;
        if let Some(token) = drag.reading.take() {
            self.loop_handle.remove(token);
        }
        Some(drag)
    }

    fn push_drag_event(&mut self, window_id: WindowId, event: WindowEvent) {
        // The window may have been closed during the drag.
        if self.windows.get_mut().contains_key(&window_id) {
            self.events_sink.push_window_event(event, window_id);
            self.dispatched_events = true;
        }
    }

    /// During a drag the compositor sends no `wl_pointer` motion. Report where
    /// the pointer is, or the drop lands at a stale place.
    fn push_drag_position(&mut self, window_id: WindowId, position: PhysicalPosition<f64>) {
        let device_id = crate::event::DeviceId(crate::platform_impl::DeviceId::Wayland(DeviceId));
        self.push_drag_event(window_id, WindowEvent::CursorMoved { device_id, position });
    }

    fn drag_position(&mut self, window_id: WindowId, x: f64, y: f64) -> PhysicalPosition<f64> {
        let window = self.windows.get_mut().get(&window_id);
        let scale_factor = window.map_or(1., |window| window.lock().unwrap().scale_factor());
        LogicalPosition::new(x, y).to_physical(scale_factor)
    }

    pub(super) fn cancel_file_drag(&mut self, seat: &ObjectId) {
        // After a drop the compositor also sends a leave. Keep a drop that
        // still waits for its file list.
        if self.file_drag(seat).map_or(true, |drag| drag.dropped) {
            return;
        }
        if let Some(FileDrag { window_id, .. }) = self.take_file_drag(seat) {
            let device_id =
                crate::event::DeviceId(crate::platform_impl::DeviceId::Wayland(DeviceId));
            self.push_drag_event(window_id, WindowEvent::HoveredFileCancelled);
            self.push_drag_event(window_id, WindowEvent::CursorLeft { device_id });
        }
    }

    fn file_list_read(&mut self, seat: &ObjectId, files: Vec<PathBuf>) {
        let Some(drag) = self.file_drag(seat) else { return };
        drag.reading = None;
        drag.files.clone_from(&files);
        let window_id = drag.window_id;
        if drag.dropped {
            self.finish_file_drop(seat);
        } else if files.is_empty() {
            // Nothing we can open: show the "no drop" cursor.
            drag.offer.accept_mime_type(drag.offer.serial, None);
            drag.offer.set_actions(DndAction::empty(), DndAction::empty());
        } else {
            for file in files {
                self.push_drag_event(window_id, WindowEvent::HoveredFile(file));
            }
        }
    }

    fn finish_file_drop(&mut self, seat: &ObjectId) {
        let Some(drag) = self.take_file_drag(seat) else { return };
        self.push_drag_position(drag.window_id, drag.position);
        let took_files = !drag.files.is_empty();
        for file in drag.files {
            self.push_drag_event(drag.window_id, WindowEvent::DroppedFile(file));
        }

        // `finish` without an accepted type and a chosen action is a protocol
        // error, which would end the program. The stored offer predates the
        // choice, so ask again.
        let device = self.seats.get(seat).and_then(|seat| seat.data_device.as_ref());
        let offer = device.and_then(|device| device.data().drag_offer());
        let chosen =
            offer.is_some_and(|offer| offer == drag.offer && !offer.selected_action.is_empty());
        if took_files && chosen {
            drag.offer.finish();
        }
        drag.offer.destroy();
    }
}

/// `None` for events that were queued when the seat went away.
fn seat_of(device: &WlDataDevice) -> Option<ObjectId> {
    device.data::<DataDeviceData>().map(|data| data.seat().id())
}

impl DataDeviceHandler for WinitState {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        device: &WlDataDevice,
        x: f64,
        y: f64,
        surface: &WlSurface,
    ) {
        let Some(seat) = seat_of(device) else { return };
        let _ = self.take_file_drag(&seat);

        let Some(offer) = device.data::<DataDeviceData>().and_then(|data| data.drag_offer()) else {
            return;
        };

        let window_id = wayland::make_wid(surface);
        let has_files = offer.with_mime_types(|types| types.iter().any(|ty| ty == URI_LIST));
        if !has_files || !self.windows.get_mut().contains_key(&window_id) {
            offer.accept_mime_type(offer.serial, None);
            return;
        }

        // Only `Copy`: after a `Move` the file manager may delete the file.
        offer.accept_mime_type(offer.serial, Some(URI_LIST.into()));
        offer.set_actions(DndAction::Copy, DndAction::Copy);

        let pipe = match offer.receive(URI_LIST.into()) {
            Ok(pipe) => pipe,
            Err(error) => {
                warn!("Failed to ask for the dragged files: {error}");
                return;
            },
        };

        // The other program writes the list when it gets to it, so read it from
        // the event loop. One read per wake-up never blocks.
        let mut list = Vec::new();
        let reader_seat = seat.clone();
        let reading = self.loop_handle.insert_source(pipe, move |_, pipe, state| {
            let mut buffer = [0; 4096];
            let mut pipe: &File = pipe;
            match pipe.read(&mut buffer) {
                Ok(0) => state.file_list_read(&reader_seat, parse_uri_list(&list)),
                Ok(len) => {
                    list.extend_from_slice(&buffer[..len]);
                    return PostAction::Continue;
                },
                Err(error) if error.kind() == ErrorKind::Interrupted => {
                    return PostAction::Continue;
                },
                Err(error) => {
                    warn!("Failed to read the dragged files: {error}");
                    state.file_list_read(&reader_seat, Vec::new());
                },
            }
            PostAction::Remove
        });
        let reading = match reading {
            Ok(token) => Some(token),
            Err(error) => {
                warn!("Failed to watch the dragged files: {error}");
                return;
            },
        };

        let position = self.drag_position(window_id, x, y);
        if let Some(seat_state) = self.seats.get_mut(&seat) {
            seat_state.file_drag = Some(FileDrag {
                offer,
                window_id,
                position,
                reading,
                files: Vec::new(),
                dropped: false,
                asking: false,
            });
            self.push_drag_position(window_id, position);
        }
    }

    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, device: &WlDataDevice) {
        if let Some(seat) = seat_of(device) {
            self.cancel_file_drag(&seat);
        }
    }

    fn motion(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        device: &WlDataDevice,
        x: f64,
        y: f64,
    ) {
        let Some(seat) = seat_of(device) else { return };
        let Some(window_id) = self.file_drag(&seat).map(|drag| drag.window_id) else { return };
        let position = self.drag_position(window_id, x, y);
        if let Some(drag) = self.file_drag(&seat) {
            drag.position = position;
        }
        self.push_drag_position(window_id, position);
    }

    fn selection(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {}

    fn drop_performed(&mut self, _: &Connection, _: &QueueHandle<Self>, device: &WlDataDevice) {
        let Some(seat) = seat_of(device) else { return };
        let Some(drag) = self.file_drag(&seat) else { return };
        drag.dropped = true;
        if drag.reading.is_none() {
            self.finish_file_drop(&seat);
        }
    }
}

// NOTE: sctk holds the lock of the offer during these calls.
impl DataOfferHandler for WinitState {
    fn source_actions(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &mut DragOffer,
        _: DndAction,
    ) {
    }

    // KWin chooses the action again when Shift or Ctrl changes, once for each
    // data device of the program, and the last choice counts. A device of
    // another library asks for nothing, so the drop would be cancelled. Ask
    // again.
    fn selected_action(
        &mut self,
        connection: &Connection,
        queue_handle: &QueueHandle<Self>,
        offer: &mut DragOffer,
        _: DndAction,
    ) {
        let drag = self.seats.iter_mut().find_map(|(seat, state)| {
            let drag = state.file_drag.as_mut().filter(|drag| drag.offer == *offer)?;
            Some((seat.clone(), drag))
        });
        let Some((seat, drag)) = drag else { return };
        let refused = drag.reading.is_none() && drag.files.is_empty();
        if drag.asking || drag.dropped || refused {
            return;
        }

        // Only a request that changes something is looked at.
        offer.set_actions(DndAction::Copy, DndAction::empty());
        offer.set_actions(DndAction::Copy, DndAction::Copy);
        drag.asking = true;
        connection.display().sync(queue_handle, Asked(seat));
    }
}

impl Dispatch<WlCallback, Asked> for WinitState {
    fn event(
        state: &mut Self,
        _: &WlCallback,
        _: wl_callback::Event,
        Asked(seat): &Asked,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let Some(drag) = state.file_drag(seat) {
            drag.asking = false;
        }
    }
}

/// The local files of a `text/uri-list`. Entries we cannot open are skipped.
fn parse_uri_list(list: &[u8]) -> Vec<PathBuf> {
    list.split(|&byte| byte == b'\n' || byte == b'\r')
        .filter_map(|uri| {
            let path = uri.strip_prefix(b"file:")?;
            let path = match path.strip_prefix(b"//") {
                Some(rest) => rest.strip_prefix(b"localhost").unwrap_or(rest),
                None => path,
            };
            if !path.starts_with(b"/") {
                return None;
            }
            let path: Vec<u8> = percent_decode(path).collect();
            // Resolved like in the X11 backend.
            Path::new(OsStr::from_bytes(&path)).canonicalize().ok()
        })
        .collect()
}

delegate_dispatch!(WinitState: [WlDataDeviceManager: GlobalData] => DataDeviceManagerState);
delegate_dispatch!(WinitState: [WlDataDevice: DataDeviceData] => DataDeviceManagerState);
delegate_dispatch!(WinitState: [WlDataOffer: DataOfferData] => DataDeviceManagerState);
