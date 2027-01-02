//! v3970: an input device that goes away does not end the program.
//!
//! The compositor can take a device back while its events are still queued here,
//! such as when a mouse is unplugged. Those events come after the release, and
//! wayland-client no longer finds the data of the device then.

use wl_seat::Capability;

use super::*;

/// Play `steps` with a window whose seat has the devices `caps`.
fn with_devices(mark: &str, caps: Capability, steps: fn(&mut Script)) {
    if !in_child(mark) {
        return;
    }
    let script = Script::new();
    let app = App { window: None, log: script.desk.log.clone() };
    play(app, script, move |s| {
        s.wait("window", |d| d.configured && d.surface.is_some());
        s.wait("seat", |d| d.seats.len() == 1);
        s.desk.seats[0].capabilities(caps);
        steps(s);
    });
}

/// Take the devices `caps` away and bring them back at once.
fn replug(s: &Script, caps: Capability) {
    s.desk.seats[0].capabilities(Capability::empty());
    s.desk.seats[0].capabilities(caps);
}

#[test]
fn v3970_wayland_pointer_goes_and_comes_back() {
    with_devices("SLOOPER_V3970_POINTER", Capability::Pointer, |s| {
        s.wait("pointer", |d| d.pointers.len() == 1);
        let surface = s.desk.windows[0].clone();
        for at_once in [true, false] {
            let old = s.desk.pointers.last().unwrap().clone();
            let count = s.desk.pointers.len();
            old.enter(1, &surface, 5.0, 6.0);
            old.frame();
            s.wait_line("moved 5 6");
            s.desk.log.lock().unwrap().clear();

            // One batch, as KWin sent it.
            if at_once {
                replug(s, Capability::Pointer);
            } else {
                s.desk.seats[0].capabilities(Capability::empty());
            }
            old.motion(2, 7.0, 8.0);
            old.button(3, 2, 0x110, wl_pointer::ButtonState::Pressed);
            old.frame();
            s.wait("release of the pointer", |_| !old.is_alive());
            if !at_once {
                s.desk.seats[0].capabilities(Capability::Pointer);
            }

            s.wait("new pointer", |d| d.pointers.len() == count + 1);
            let new = s.desk.pointers.last().unwrap().clone();
            new.enter(4, &surface, 9.0, 10.0);
            new.frame();
            new.button(5, 3, 0x110, wl_pointer::ButtonState::Pressed);
            new.button(6, 4, 0x110, wl_pointer::ButtonState::Released);
            new.frame();
            new.leave(7, &surface);
            new.frame();
            s.wait_line("left");
            assert_eq!(s.log(), ["moved 9 10", "Left Pressed", "Left Released", "left"]);
            s.desk.log.lock().unwrap().clear();
        }
    });
}

#[test]
fn v3970_wayland_touch_goes_and_comes_back() {
    with_devices("SLOOPER_V3970_TOUCH", Capability::Touch, |s| {
        s.wait("touch", |d| d.touches.len() == 1);
        let surface = s.desk.windows[0].clone();
        let old = s.desk.touches[0].clone();
        replug(s, Capability::Touch);
        old.down(1, 1, &surface, 0, 5.0, 6.0);
        old.motion(2, 0, 7.0, 8.0);
        old.up(2, 3, 0);
        old.frame();
        old.cancel();

        s.wait("new touch", |d| d.touches.len() == 2);
        let new = s.desk.touches[1].clone();
        new.down(3, 4, &surface, 0, 9.0, 10.0);
        new.up(4, 5, 0);
        new.frame();
        s.wait_line("touch Ended 9 10");
        assert_eq!(s.log(), ["touch Started 9 10", "touch Ended 9 10"]);
    });
}

/// The data of a keyboard is found, but the new one has no keymap yet.
#[test]
fn v3970_wayland_keyboard_goes_and_comes_back() {
    with_devices("SLOOPER_V3970_KEYBOARD", Capability::Keyboard, |s| {
        s.wait("keyboard", |d| d.keyboards.len() == 1);
        let surface = s.desk.windows[0].clone();
        let old = s.desk.keyboards[0].clone();
        old.enter(1, &surface, Vec::new());
        s.wait_line("focused true");
        replug(s, Capability::Keyboard);
        old.key(2, 1, 30, wl_keyboard::KeyState::Pressed);
        old.leave(3, &surface);

        s.wait("new keyboard", |d| d.keyboards.len() == 2);
        s.desk.keyboards[1].enter(4, &surface, Vec::new());
        s.wait("focus", |d| d.log.lock().unwrap().len() == 3);
        assert_eq!(s.log(), ["focused true", "focused false", "focused true"]);
    });
}

#[test]
fn v3970_wayland_seat_goes_and_comes_back() {
    with_devices("SLOOPER_V3970_SEAT", Capability::empty(), |s| {
        s.wait("data device", |d| d.device.is_some());
        let dh = s.display.handle();
        dh.remove_global::<Desktop>(s.seat.clone());
        s.enter("text/uri-list", 5.0);
        let old = s.desk.device.take().unwrap();
        old.motion(2, 7.0, 8.0);
        old.drop();
        old.leave();
        s.seat = dh.create_global::<Desktop, wl_seat::WlSeat, ()>(5, ());

        s.wait("new data device", |d| d.device.is_some());
        s.enter("text/uri-list", 9.0);
        s.wait_line("moved 9 20");
        assert_eq!(s.window_log(), ["moved 9 20"]);
    });
}
