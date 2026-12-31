//! v2810: dragged files, copying and pasting share one data device.
//!
//! Mutter (GNOME) serves only the data device a program made last. egui's
//! clipboard used to make a second one, and the window got no dragged files.

use std::io::Read;
use std::time::{Duration, Instant};

use smithay_clipboard::Clipboard;
use winit::raw_window_handle::{HasDisplayHandle, RawDisplayHandle};

use super::*;

const TEXT: &str = "text/plain;charset=utf-8";
const CHILD: &str = "SLOOPER_V2810_CHILD";

/// The window of v2690 with the clipboard egui uses.
struct ClipApp {
    app: App,
    clipboard: Option<Clipboard>,
    /// What to do next: `copy <text>`, or `paste` until there is something.
    todo: Log,
}

impl ApplicationHandler for ClipApp {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        self.app.resumed(el);
        let RawDisplayHandle::Wayland(display) = el.display_handle().unwrap().as_raw() else {
            panic!("not on Wayland");
        };
        self.clipboard = Some(unsafe { Clipboard::new(display.display.as_ptr()) });
    }

    fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        self.app.window_event(el, id, event);
    }

    fn about_to_wait(&mut self, _: &ActiveEventLoop) {
        let Some(clipboard) = &self.clipboard else { return };
        let Some(next) = self.todo.lock().unwrap().first().cloned() else { return };
        if let Some(text) = next.strip_prefix("copy ") {
            clipboard.store(text);
        } else if let Ok(text) = clipboard.load() {
            self.app.log.lock().unwrap().push(format!("pasted {text}"));
        } else {
            return;
        }
        self.todo.lock().unwrap().remove(0);
    }
}

fn drag_and_drop(s: &mut Script, list: &str, x: f64) {
    s.enter("text/uri-list", x);
    s.answer(list);
    s.wait_line("hovered snare.wav");
    let device = s.desk.device.clone().unwrap();
    device.drop();
    device.leave();
    s.wait_line("dropped snare.wav");
}

fn paste(s: &mut Script, todo: &Log, text: &str) {
    let offer = s.offer(TEXT);
    s.desk.device.clone().unwrap().selection(Some(&offer));
    todo.lock().unwrap().push("paste".into());
    s.answer(text);
    s.wait_line(&format!("pasted {text}"));
}

fn clipboard_script(s: &mut Script, list: &str, todo: Log) {
    // The window and the clipboard each know the seat.
    s.wait("window", |d| d.configured && d.surface.is_some());
    s.wait("seat of the clipboard", |d| d.seats.len() == 2);
    for seat in &s.desk.seats {
        seat.name("seat0".into());
        seat.capabilities(wl_seat::Capability::Keyboard);
    }
    s.wait("keyboard of each", |d| d.keyboards.len() == 2);
    let surface = s.desk.surface.clone().unwrap();
    for keyboard in &s.desk.keyboards {
        keyboard.enter(1, &surface, Vec::new());
        keyboard.modifiers(42, 0, 0, 0, 0);
    }

    paste(s, &todo, "from another program");
    drag_and_drop(s, list, 10.0);

    todo.lock().unwrap().push("copy from the window".into());
    s.wait("copied text", |d| d.copied.is_some());
    let (source, serial) = s.desk.copied.take().unwrap();
    assert_eq!(serial, 42, "the desktop refuses a stale serial");
    let (mut read, write) = UnixStream::pair().unwrap();
    source.send(TEXT.into(), std::os::fd::AsFd::as_fd(&write));
    s.display.flush_clients().unwrap();
    drop(write);
    read.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let mut got = String::new();
    read.read_to_string(&mut got).unwrap();
    assert_eq!(got, "from the window");

    // Neither got in the way of the other.
    drag_and_drop(s, list, 11.0);
    paste(s, &todo, "once more");
}

/// The patch reaches egui only while egui asks for the vendored version.
#[test]
fn v2810_egui_uses_the_vendored_clipboard() {
    let lock = include_str!("../Cargo.lock").replace("\r\n", "\n");
    let name = "name = \"smithay-clipboard\"\n";
    let found: Vec<_> = lock.split("[[package]]\n").filter(|p| p.starts_with(name)).collect();
    assert_eq!(found.len(), 1, "see vendor/smithay-clipboard/VENDOR-NOTES.md");
    assert!(!found[0].contains("source ="), "{}", found[0]);
}

/// The work is in a child process: winit allows a single event loop in each,
/// and v2690 has the one here.
#[test]
fn v2810_wayland_clipboard_leaves_dragged_files_to_the_window() {
    if std::env::var_os(CHILD).is_none() {
        let name = std::thread::current().name().unwrap().to_owned();
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &name, "--nocapture", "--test-threads=1"])
            .env(CHILD, "1")
            .spawn()
            .unwrap();
        let end = Instant::now() + Duration::from_secs(90);
        while child.try_wait().unwrap().is_none() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = child.kill();
        assert!(child.wait().unwrap().success(), "see the output above");
        return;
    }

    let file = std::env::temp_dir().join("sp-v2810-wayland-clipboard").join("snare.wav");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, b"x").unwrap();
    let list = format!("file://{}\r\n", file.display());
    let script = Script::new();
    let todo = Log::default();
    let app = App { window: None, log: script.desk.log.clone() };
    let app = ClipApp { app, clipboard: None, todo: todo.clone() };
    play(app, script, move |s| clipboard_script(s, &list, todo));
    let _ = std::fs::remove_dir_all(file.parent().unwrap());
}
