//! SLOOPER PATCH: the data device of a seat, for the clipboard.
//!
//! Mutter (GNOME) serves only the data device a program made last. The
//! clipboard (`vendor/smithay-clipboard`) runs in its own thread and used to
//! make a second one, so the window got no dragged files. It uses ours now.

use std::sync::Mutex;

use sctk::data_device_manager::data_device::{DataDevice, DataDeviceData};
use sctk::reexports::client::protocol::wl_data_device::WlDataDevice;
use sctk::reexports::client::protocol::wl_data_offer::WlDataOffer;
use sctk::reexports::client::protocol::wl_data_source::WlDataSource;
use sctk::reexports::client::Proxy;

/// The seats that had the keyboard focus. Winit makes one event loop per
/// program, so there is only one display they can belong to.
static SEATS: Mutex<Vec<SeatClipboard>> = Mutex::new(Vec::new());

/// Copies and pastes through the data device winit made for a seat.
#[derive(Debug, Clone)]
pub struct SeatClipboard {
    seat_name: Option<String>,
    device: WlDataDevice,
}

impl SeatClipboard {
    /// The seat the compositor calls `name`, once it had the keyboard focus in
    /// one of our windows. Two bindings of a seat share nothing but its name.
    pub fn of_seat(name: Option<&str>) -> Option<Self> {
        let seats = SEATS.lock().unwrap();
        seats.iter().find(|s| s.seat_name.as_deref() == name && s.device.is_alive()).cloned()
    }

    pub(super) fn share(seat_name: Option<String>, device: &DataDevice) {
        let mut seats = SEATS.lock().unwrap();
        seats.retain(|s| s.seat_name != seat_name && s.device.is_alive());
        seats.push(Self { seat_name, device: device.inner().clone() });
    }

    /// Make `source` the content of the clipboard.
    pub fn copy(&self, source: &WlDataSource, serial: u32) {
        self.device.set_selection(Some(source), serial);
    }

    /// The content of the clipboard and its mime types, as of the last event
    /// the event loop handled.
    pub fn content(&self) -> Option<(WlDataOffer, Vec<String>)> {
        let offer = self.device.data::<DataDeviceData>()?.selection_offer()?;
        Some((offer.inner().clone(), offer.with_mime_types(<[String]>::to_vec)))
    }
}
