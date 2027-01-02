//! v3960: on Wayland a window can hand the keyboard to another one of ours.
//!
//! Closing a picker outside the main window asks for the focus there. winit
//! ignored that on Wayland, and no window had the keyboard until a click.

use super::*;

/// The main window (0) and a second one (1), as eframe has them.
struct Two {
    windows: Vec<Window>,
    /// Ask for the focus on the main window, this many times.
    todo: Arc<Mutex<usize>>,
}

impl ApplicationHandler for Two {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        self.windows =
            (0..2).map(|_| el.create_window(Window::default_attributes()).unwrap()).collect();
    }

    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent) {}

    fn about_to_wait(&mut self, _: &ActiveEventLoop) {
        for _ in 0..std::mem::take(&mut *self.todo.lock().unwrap()) {
            self.windows[0].focus_window();
        }
    }
}

#[test]
fn v3960_wayland_focus_request_names_the_last_input() {
    if !in_child("SLOOPER_V3960_CHILD") {
        return;
    }
    let script = Script::new();
    let todo = Arc::new(Mutex::new(0));
    let app = Two { windows: Vec::new(), todo: todo.clone() };
    play(app, script, move |s| {
        s.wait("two windows", |d| d.windows.len() == 2 && d.configured);
        s.wait("seat", |d| d.seats.len() == 1);
        s.desk.seats[0].capabilities(wl_seat::Capability::Keyboard | wl_seat::Capability::Pointer);
        s.wait("keyboard and pointer", |d| d.keyboards.len() == 1 && d.pointer.is_some());
        let keyboard = s.desk.keyboards[0].clone();
        let pointer = s.desk.pointer.clone().unwrap();
        let second = s.desk.windows[1].clone();
        let asked = |s: &mut Script, serial: u32| {
            // Once the window has read the events sent before this.
            s.display.flush_clients().unwrap();
            std::thread::sleep(Duration::from_millis(100));
            s.desk.log.lock().unwrap().clear();
            *todo.lock().unwrap() = 1;
            s.wait_line("< activate 0 with a token");
            let want = [&format!("< serial {serial}"), "< from 1", "< activate 0 with a token"];
            assert_eq!(s.log(), want);
        };
        // The second window has the keyboard: its close button names no click.
        keyboard.enter(21, &second, Vec::new());
        asked(s, 21);
        // A click in it, such as the one that picks a value.
        pointer.enter(22, &second, 5.0, 5.0);
        pointer.frame();
        pointer.button(23, 1, 0x110, wl_pointer::ButtonState::Pressed);
        pointer.frame();
        pointer.button(24, 2, 0x110, wl_pointer::ButtonState::Released);
        pointer.frame();
        asked(s, 24);
    });
}
