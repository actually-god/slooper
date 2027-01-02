//! v3950: a Wayland desktop puts a named window back where it was. The desktop
//! here writes down what it is asked; a real one does the rest.

use wayland_server::protocol::wl_output;

use super::*;
use protocol::{xdg_session_manager_v1, xdg_session_v1, xdg_toplevel_session_v1};

#[allow(dead_code, unused_imports, clippy::all)]
mod protocol {
    use wayland_protocols::xdg::shell::server::*;
    use wayland_server::{self, protocol::*};

    pub mod __interfaces {
        use wayland_protocols::xdg::shell::server::__interfaces::*;
        use wayland_server::backend as wayland_backend;
        use wayland_server::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("vendor/winit/protocols/xdg-session-management-v1.xml");
    }
    use self::__interfaces::*;
    wayland_scanner::generate_server_code!("vendor/winit/protocols/xdg-session-management-v1.xml");
}

const CHILD: &str = "SLOOPER_V3950_CHILD";

globals!(xdg_session_manager_v1::XdgSessionManagerV1);
requests!(wl_output::WlOutput, |_me, _from, _req, _init| ());
requests!(xdg_toplevel_session_v1::XdgToplevelSessionV1, |me, _from, req, _init| {
    if let xdg_toplevel_session_v1::Request::Destroy = req {
        me.log.lock().unwrap().push("< handle gone".into());
    }
});
requests!(xdg_session_manager_v1::XdgSessionManagerV1, |me, _from, req, init| {
    if let xdg_session_manager_v1::Request::GetSession { id, session_id, .. } = req {
        init.init(id, ()).created("new id".into());
        me.log.lock().unwrap().push(format!("< session {session_id:?}"));
    }
});
requests!(xdg_session_v1::XdgSessionV1, |me, _from, req, init| {
    let line = match req {
        xdg_session_v1::Request::RestoreToplevel { id, name, .. } => {
            init.init(id, ());
            // After the first configure it is a protocol error.
            format!("< restore {name}{}", if me.configured { " too late" } else { "" })
        }
        xdg_session_v1::Request::AddToplevel { id, name, .. } => {
            init.init(id, ());
            format!("< add {name}")
        }
        _ => return,
    };
    me.log.lock().unwrap().push(line);
});

/// Display `n`, 1600 wide, right of the one before.
impl GlobalDispatch<wl_output::WlOutput, i32> for Desktop {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        id: New<wl_output::WlOutput>,
        n: &i32,
        init: &mut DataInit<'_, Self>,
    ) {
        let out = init.init(id, ());
        let (sub, turn) = (wl_output::Subpixel::Unknown, wl_output::Transform::Normal);
        out.geometry(n * 1600, 0, 0, 0, sub, "make".into(), "model".into(), turn);
        out.mode(wl_output::Mode::Current, 1600, 1200, 60_000);
        out.name(format!("out{n}"));
        out.done();
    }
}

/// Opens and closes its window as told.
struct Windows {
    app: App,
    todo: Log,
}

impl ApplicationHandler for Windows {
    fn resumed(&mut self, _: &ActiveEventLoop) {}

    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent) {}

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        use winit::platform::wayland::{name_next_window, window_session_id};
        let Some(next) = self.todo.lock().unwrap().first().cloned() else { return };
        self.app.window = None;
        if let Some(name) = next.strip_prefix("open ") {
            let named = (!name.is_empty()).then(|| ("old id".to_string(), name.to_string()));
            name_next_window(named);
            self.app.window = Some(el.create_window(Window::default_attributes()).unwrap());
            assert_eq!(window_session_id().as_deref(), Some("new id"));
        }
        self.todo.lock().unwrap().remove(0);
    }
}

fn restore_script(s: &mut Script, todo: Log, second: wayland_server::backend::GlobalId) {
    let step = |s: &mut Script, what: &str, want: &[&str]| {
        s.desk.log.lock().unwrap().clear();
        todo.lock().unwrap().push(what.into());
        if let Some(last) = want.last() {
            s.wait_line(last);
        }
        s.wait(what, |_| todo.lock().unwrap().is_empty());
        assert_eq!(s.log(), want, "{what}");
    };
    let both = "< restore rack@out0:0,0,1600x1200+out1:1600,0,1600x1200";
    step(s, "open rack", &["< session Some(\"old id\")", both]);
    // The desktop notes the position when the window goes, so that is first.
    step(s, "close", &["< window gone", "< handle gone"]);
    // The name is free again, and there is still the one session.
    step(s, "open rack", &[both]);

    // Unplugged while open: the spot with both displays stays as it was.
    s.display.handle().disable_global::<Desktop>(second);
    s.display.flush_clients().unwrap();
    std::thread::sleep(Duration::from_millis(200));
    let one = "rack@out0:0,0,1600x1200";
    let (add, restore) = (format!("< add {one}"), format!("< restore {one}"));
    step(s, "close", &["< handle gone", &add, "< window gone", "< handle gone"]);
    step(s, "open rack", &[&restore]);
    step(s, "close", &["< window gone", "< handle gone"]);
    // A window without a name is left alone.
    step(s, "open ", &[]);
}

/// The work is in a child process, like v2810.
#[test]
fn v3950_wayland_names_the_window_for_the_desktop() {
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
    let script = Script::new();
    let dh = script.display.handle();
    dh.create_global::<Desktop, xdg_session_manager_v1::XdgSessionManagerV1, ()>(1, ());
    dh.create_global::<Desktop, wl_output::WlOutput, i32>(4, 0);
    let second = dh.create_global::<Desktop, wl_output::WlOutput, i32>(4, 1);
    let todo = Log::default();
    let app = App { window: None, log: script.desk.log.clone() };
    play(Windows { app, todo: todo.clone() }, script, move |s| restore_script(s, todo, second));
}
