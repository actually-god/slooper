//! v2690: files dragged from a file manager reach a native Wayland window.
//!
//! A small Wayland server in this process plays the desktop. It drags files
//! over a real window of the vendored winit and records what both sides say.

use std::io::Write;
use std::os::fd::{IntoRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use wayland_protocols::xdg::activation::v1::server::{xdg_activation_token_v1, xdg_activation_v1};
use wayland_protocols::xdg::shell::server::{xdg_surface, xdg_toplevel, xdg_wm_base};
use wayland_server::protocol::{
    wl_buffer, wl_callback, wl_compositor, wl_data_device, wl_data_device_manager, wl_data_offer,
    wl_data_source, wl_keyboard, wl_pointer, wl_region, wl_seat, wl_shm, wl_shm_pool, wl_surface,
    wl_touch,
};
use wayland_server::{
    backend::{ClientData, GlobalId}, Client, DataInit, Dispatch, Display, DisplayHandle, GlobalDispatch, New,
    Resource,
};
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::platform::pump_events::EventLoopExtPumpEvents;
use winit::platform::wayland::EventLoopBuilderExtWayland;
use winit::window::{Window, WindowId};

#[path = "v2810_wayland_clipboard_tests.rs"]
mod v2810_wayland_clipboard_tests;

#[path = "v3960_wayland_focus_tests.rs"]
mod v3960_wayland_focus_tests;

#[path = "v3970_wayland_device_gone_tests.rs"]
mod v3970_wayland_device_gone_tests;

type Log = Arc<Mutex<Vec<String>>>;

/// Which display an output is.
static OUTPUTS: Mutex<Vec<(wayland_server::backend::ObjectId, i32)>> = Mutex::new(Vec::new());

#[derive(Default)]
struct Desktop {
    surface: Option<wl_surface::WlSurface>,
    xdg: Option<(xdg_surface::XdgSurface, xdg_toplevel::XdgToplevel)>,
    configured: bool,
    /// The surface of each window, oldest first.
    windows: Vec<wl_surface::WlSurface>,
    seats: Vec<wl_seat::WlSeat>,
    keyboards: Vec<wl_keyboard::WlKeyboard>,
    pointers: Vec<wl_pointer::WlPointer>,
    touches: Vec<wl_touch::WlTouch>,
    /// The device made last. Like mutter, this desktop serves no other.
    device: Option<wl_data_device::WlDataDevice>,
    /// What the program copied, with the serial it gave.
    copied: Option<(wl_data_source::WlDataSource, u32)>,
    /// The pipe the window waits on for the file list.
    pipe: Option<OwnedFd>,
    log: Log,
}

impl Desktop {
    fn window_no(&self, surface: &wl_surface::WlSurface) -> usize {
        self.windows.iter().position(|w| w == surface).expect("surface of a window")
    }
}

struct NoData;
impl ClientData for NoData {}

macro_rules! globals {
    ($($ty:ty),*) => {$(
        impl GlobalDispatch<$ty, ()> for Desktop {
            fn bind(
                _: &mut Self,
                _: &DisplayHandle,
                _: &Client,
                id: New<$ty>,
                _: &(),
                init: &mut DataInit<'_, Self>,
            ) {
                init.init(id, ());
            }
        }
    )*};
}
globals!(
    wl_compositor::WlCompositor,
    wl_shm::WlShm,
    xdg_wm_base::XdgWmBase,
    wl_data_device_manager::WlDataDeviceManager,
    xdg_activation_v1::XdgActivationV1
);

impl GlobalDispatch<wl_seat::WlSeat, ()> for Desktop {
    fn bind(
        me: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        id: New<wl_seat::WlSeat>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        me.seats.push(init.init(id, ()));
    }
}

macro_rules! requests {
    ($ty:ty, |$me:ident, $from:ident, $req:ident, $init:ident| $body:expr) => {
        impl Dispatch<$ty, ()> for Desktop {
            fn request(
                $me: &mut Self,
                _: &Client,
                $from: &$ty,
                $req: <$ty as Resource>::Request,
                _: &(),
                _: &DisplayHandle,
                $init: &mut DataInit<'_, Self>,
            ) {
                $body
            }
        }
    };
}
requests!(wl_region::WlRegion, |_me, _from, _req, _init| ());
requests!(wl_buffer::WlBuffer, |_me, _from, _req, _init| ());
requests!(wl_callback::WlCallback, |_me, _from, _req, _init| ());
requests!(wl_keyboard::WlKeyboard, |_me, _from, _req, _init| ());
requests!(wl_pointer::WlPointer, |_me, _from, _req, _init| ());
requests!(wl_touch::WlTouch, |_me, _from, _req, _init| ());
requests!(wl_data_source::WlDataSource, |_me, _from, _req, _init| ());
requests!(xdg_toplevel::XdgToplevel, |me, _from, req, _init| {
    let line = match req {
        xdg_toplevel::Request::Destroy => "< window gone".into(),
        xdg_toplevel::Request::SetFullscreen { output: Some(o) } => {
            let all = OUTPUTS.lock().unwrap();
            format!("< fullscreen on out{}", all.iter().find(|(id, _)| *id == o.id()).unwrap().1)
        }
        xdg_toplevel::Request::UnsetFullscreen => "< fullscreen off".into(),
        _ => return,
    };
    me.log.lock().unwrap().push(line);
});
requests!(wl_seat::WlSeat, |me, _from, req, init| match req {
    wl_seat::Request::GetKeyboard { id } => me.keyboards.push(init.init(id, ())),
    wl_seat::Request::GetPointer { id } => me.pointers.push(init.init(id, ())),
    wl_seat::Request::GetTouch { id } => me.touches.push(init.init(id, ())),
    _ => {}
});
requests!(xdg_activation_v1::XdgActivationV1, |me, _from, req, init| match req {
    xdg_activation_v1::Request::GetActivationToken { id } => drop(init.init(id, ())),
    xdg_activation_v1::Request::Activate { token, surface } => {
        let line = format!("< activate {} with {token}", me.window_no(&surface));
        me.log.lock().unwrap().push(line);
    }
    _ => {}
});
requests!(xdg_activation_token_v1::XdgActivationTokenV1, |me, from, req, _init| {
    use xdg_activation_token_v1::Request;
    let line = match req {
        Request::SetSerial { serial, .. } => format!("< serial {serial}"),
        Request::SetSurface { surface } => format!("< from {}", me.window_no(&surface)),
        Request::Commit => {
            from.done("a token".into());
            return;
        }
        _ => return,
    };
    me.log.lock().unwrap().push(line);
});
requests!(wl_data_device::WlDataDevice, |me, from, req, _init| {
    if let wl_data_device::Request::SetSelection { source: Some(source), serial } = req {
        if me.device.as_ref() == Some(from) {
            me.copied = Some((source, serial));
        }
    }
});
requests!(wl_compositor::WlCompositor, |me, _from, req, init| match req {
    wl_compositor::Request::CreateSurface { id } => me.surface = Some(init.init(id, ())),
    wl_compositor::Request::CreateRegion { id } => drop(init.init(id, ())),
    _ => {}
});
requests!(wl_surface::WlSurface, |me, _from, req, init| match req {
    wl_surface::Request::Frame { callback } => drop(init.init(callback, ())),
    wl_surface::Request::Commit => {
        if let (Some((xdg, top)), false) = (&me.xdg, me.configured) {
            top.configure(0, 0, Vec::new());
            xdg.configure(1);
            me.configured = true;
        }
    }
    _ => {}
});
requests!(wl_shm::WlShm, |_me, _from, req, init| {
    if let wl_shm::Request::CreatePool { id, .. } = req {
        init.init(id, ());
    }
});
requests!(wl_shm_pool::WlShmPool, |_me, _from, req, init| {
    if let wl_shm_pool::Request::CreateBuffer { id, .. } = req {
        init.init(id, ());
    }
});
requests!(xdg_wm_base::XdgWmBase, |me, _from, req, init| {
    if let xdg_wm_base::Request::GetXdgSurface { id, surface } = req {
        init.init(id, ());
        me.windows.push(surface);
        me.configured = false;
    }
});
requests!(xdg_surface::XdgSurface, |me, from, req, init| {
    if let xdg_surface::Request::GetToplevel { id } = req {
        me.xdg = Some((from.clone(), init.init(id, ())));
        me.configured = false;
    }
});
requests!(wl_data_device_manager::WlDataDeviceManager, |me, _from, req, init| match req {
    wl_data_device_manager::Request::GetDataDevice { id, .. } => {
        me.device = Some(init.init(id, ()));
    }
    wl_data_device_manager::Request::CreateDataSource { id } => drop(init.init(id, ())),
    _ => {}
});
requests!(wl_data_offer::WlDataOffer, |me, _from, req, _init| {
    use wl_data_offer::Request;
    let line = match req {
        Request::Accept { mime_type, .. } => format!("< accept {mime_type:?}"),
        Request::SetActions { dnd_actions, preferred_action } => {
            format!("< actions {} {}", u32::from(dnd_actions), u32::from(preferred_action))
        }
        Request::Receive { fd, .. } => {
            me.pipe = Some(fd);
            return;
        }
        Request::Finish => "< finish".into(),
        Request::Destroy => "< destroy".into(),
        _ => return,
    };
    me.log.lock().unwrap().push(line);
});

/// Uses the macros above.
#[path = "v3950_wayland_restore_tests.rs"]
mod v3950_wayland_restore_tests;

/// The desktop side of the test: one step at a time, each waiting for the
/// window to have seen the one before.
struct Script {
    display: Display<Desktop>,
    /// The seat on offer.
    seat: GlobalId,
    desk: Desktop,
}

impl Script {
    /// A desktop whose only client is this process, which connects next.
    fn new() -> Self {
        let display = Display::<Desktop>::new().unwrap();
        let mut dh = display.handle();
        dh.create_global::<Desktop, wl_compositor::WlCompositor, ()>(4, ());
        dh.create_global::<Desktop, wl_shm::WlShm, ()>(1, ());
        let seat = dh.create_global::<Desktop, wl_seat::WlSeat, ()>(5, ());
        dh.create_global::<Desktop, xdg_wm_base::XdgWmBase, ()>(1, ());
        dh.create_global::<Desktop, wl_data_device_manager::WlDataDeviceManager, ()>(3, ());
        dh.create_global::<Desktop, xdg_activation_v1::XdgActivationV1, ()>(1, ());
        let (ours, theirs) = UnixStream::pair().unwrap();
        dh.insert_client(ours, Arc::new(NoData)).unwrap();
        // winit takes this connection and unsets the variable.
        std::env::set_var("WAYLAND_SOCKET", theirs.into_raw_fd().to_string());
        Self { display, seat, desk: Desktop::default() }
    }

    fn wait(&mut self, what: &str, done: impl Fn(&Desktop) -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            self.display.flush_clients().unwrap();
            self.display.dispatch_clients(&mut self.desk).unwrap();
            if done(&self.desk) {
                return;
            }
            let log = self.log();
            assert!(Instant::now() < end, "no {what}; so far {log:#?}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn wait_line(&mut self, line: &str) {
        self.wait(line, |d| d.log.lock().unwrap().iter().any(|l| l == line));
    }

    /// Tell the program about something another one offers as `mime`.
    fn offer(&mut self, mime: &str) -> wl_data_offer::WlDataOffer {
        let device = self.desk.device.clone().unwrap();
        let client = device.client().unwrap();
        let offer = client
            .create_resource::<wl_data_offer::WlDataOffer, _, Desktop>(
                &self.display.handle(),
                device.version(),
                (),
            )
            .unwrap();
        device.data_offer(&offer);
        offer.offer(mime.into());
        offer
    }

    /// Start a drag at (`x`, 20) that offers `mime`.
    fn enter(&mut self, mime: &str, x: f64) -> wl_data_offer::WlDataOffer {
        self.desk.log.lock().unwrap().clear();
        let offer = self.offer(mime);
        let device = self.desk.device.clone().unwrap();
        let surface = self.desk.surface.clone().unwrap();
        device.enter(7, &surface, x, 20.0, Some(&offer));
        offer
    }

    /// The file manager writes its list.
    fn answer(&mut self, list: &str) {
        self.wait("request for the file list", |d| d.pipe.is_some());
        let mut pipe = std::fs::File::from(self.desk.pipe.take().unwrap());
        pipe.write_all(list.as_bytes()).unwrap();
    }

    fn log(&self) -> Vec<String> {
        self.desk.log.lock().unwrap().clone()
    }

    /// What the window saw, without what it told the desktop.
    fn window_log(&self) -> Vec<String> {
        self.log().into_iter().filter(|l| !l.starts_with('<')).collect()
    }

    fn told(&self, line: &str) -> bool {
        self.log().iter().any(|l| l == line)
    }
}

struct App {
    window: Option<Window>,
    log: Log,
}

impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        self.window = Some(el.create_window(Window::default_attributes()).unwrap());
    }

    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let name = |p: PathBuf| p.file_name().unwrap().to_string_lossy().into_owned();
        let line = match event {
            WindowEvent::CursorMoved { position, .. } => {
                format!("moved {} {}", position.x, position.y)
            }
            WindowEvent::CursorLeft { .. } => "left".into(),
            WindowEvent::MouseInput { state, button, .. } => format!("{button:?} {state:?}"),
            WindowEvent::Touch(t) => {
                format!("touch {:?} {} {}", t.phase, t.location.x, t.location.y)
            }
            WindowEvent::Focused(on) => format!("focused {on}"),
            WindowEvent::HoveredFile(p) => format!("hovered {}", name(p)),
            WindowEvent::HoveredFileCancelled => "cancelled".into(),
            WindowEvent::DroppedFile(p) => format!("dropped {}", name(p)),
            _ => return,
        };
        self.log.lock().unwrap().push(line);
    }
}

fn desktop_script(s: &mut Script, list: &str) {
    use wl_data_device_manager::DndAction;
    s.wait("window", |d| d.configured && d.surface.is_some());
    // This desktop announces no seat capabilities: the device has to come with
    // the seat itself, ahead of the clipboard's (`with_data_device`).
    s.wait("data device: the window takes no drags", |d| d.device.is_some());
    let device = s.desk.device.clone().unwrap();
    let hovered = ["hovered kick #1 \u{e9}.wav", "hovered snare.wav"];
    let dropped = ["dropped kick #1 \u{e9}.wav", "dropped snare.wav"];

    // Over the window and away again.
    s.enter("text/uri-list", 10.0);
    s.answer(list);
    s.wait_line(hovered[1]);
    device.motion(1, 30.0, 40.0);
    s.wait_line("moved 30 40");
    device.leave();
    s.wait_line("left");
    assert_eq!(
        s.window_log(),
        ["moved 10 20", hovered[0], hovered[1], "moved 30 40", "cancelled", "left"]
    );
    assert!(s.told("< accept Some(\"text/uri-list\")"), "{:#?}", s.log());
    assert!(s.told("< actions 1 1"), "asks for a copy only: {:#?}", s.log());

    // Dropped: the position comes right before the files.
    let offer = s.enter("text/uri-list", 11.0);
    s.answer(list);
    s.wait_line(hovered[1]);
    offer.action(DndAction::Copy);
    device.motion(2, 50.0, 60.0);
    device.drop();
    device.leave();
    s.wait_line("< destroy");
    s.wait_line(dropped[1]);
    let end = ["moved 50 60", "moved 50 60", dropped[0], dropped[1]];
    assert_eq!(s.window_log()[3..], end);
    assert!(s.told("< finish"), "the file manager is told: {:#?}", s.log());

    // Dropped before the file list arrived, and no action was chosen: the
    // files still come, and no `finish`, which would be a protocol error.
    s.enter("text/uri-list", 12.0);
    s.wait("request for the file list", |d| d.pipe.is_some());
    device.drop();
    device.leave();
    s.answer(list);
    s.wait_line("< destroy");
    s.wait_line(dropped[1]);
    assert_eq!(s.window_log(), ["moved 12 20", "moved 12 20", dropped[0], dropped[1]]);
    assert!(!s.told("< finish"), "{:#?}", s.log());

    // KWin chooses the action again when Shift or Ctrl changes. The window
    // asks for the copy again each time, and only once.
    let offer = s.enter("text/uri-list", 15.0);
    s.answer(list);
    s.wait_line(hovered[1]);
    for x in [16.0, 17.0] {
        s.desk.log.lock().unwrap().clear();
        offer.action(DndAction::Copy);
        s.wait_line("< actions 1 1");
        device.motion(3, x, 20.0);
        s.wait_line(&format!("moved {x} 20"));
        let told: Vec<_> = s.log().into_iter().filter(|l| l.starts_with('<')).collect();
        assert_eq!(told, ["< actions 1 0", "< actions 1 1"]);
    }
    device.leave();
    s.wait_line("left");

    // Something that is not a file is refused and moves nothing.
    s.enter("text/plain", 13.0);
    s.wait_line("< accept None");
    device.motion(4, 70.0, 80.0);
    device.drop();
    device.leave();
    // `enter` clears the log before the events above are even sent, so anything
    // the text drag moved or dropped would show up ahead of the next drag.
    s.enter("text/uri-list", 14.0);
    s.wait_line("moved 14 20");
    assert_eq!(s.window_log(), ["moved 14 20"]);
}

/// Run `app` on the desktop of `script` until `steps` are through.
fn play(
    app: impl ApplicationHandler,
    mut script: Script,
    steps: impl FnOnce(&mut Script) + Send + 'static,
) {
    let desktop = std::thread::spawn(move || {
        steps(&mut script);
        script
    });
    let mut el = EventLoop::builder().with_wayland().with_any_thread(true).build().unwrap();
    assert!(std::env::var_os("WAYLAND_SOCKET").is_none());
    // Goes before the event loop: a clipboard uses its connection.
    let mut app = app;
    while !desktop.is_finished() {
        el.pump_app_events(Some(Duration::from_millis(5)), &mut app);
    }
    if let Err(panic) = desktop.join() {
        std::panic::resume_unwind(panic);
    }
}

/// `true` in the child process that does the work of the running test: winit
/// allows a single event loop in each, and v2690 has the one here. `false` in
/// the parent, once the child has passed.
fn in_child(mark: &str) -> bool {
    if std::env::var_os(mark).is_some() {
        return true;
    }
    let name = std::thread::current().name().unwrap().to_owned();
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &name, "--nocapture", "--test-threads=1"])
        .env(mark, "1")
        .spawn()
        .unwrap();
    let end = Instant::now() + Duration::from_secs(90);
    while child.try_wait().unwrap().is_none() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = child.kill();
    assert!(child.wait().unwrap().success(), "see the output above");
    false
}

/// One test: winit allows a single event loop per process.
#[test]
fn v2690_wayland_file_drag_hovers_leaves_and_drops() {
    let dir = std::env::temp_dir().join("sp-v2690-wayland-drop");
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["kick #1 \u{e9}.wav", "snare.wav"] {
        std::fs::write(dir.join(name), b"x").unwrap();
    }
    let at = dir.display();
    // A comment, a web address and a missing file are skipped.
    let list = format!(
        "# files\r\nfile://{at}/kick%20%231%20%C3%A9.wav\r\nhttps://example.com/a.wav\r\n\
         file://{at}/missing.wav\r\nfile://localhost{at}/snare.wav\r\n"
    );

    let script = Script::new();
    let app = App { window: None, log: script.desk.log.clone() };
    play(app, script, move |s| desktop_script(s, &list));
    let _ = std::fs::remove_dir_all(&dir);
}
