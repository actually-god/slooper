//! v3950: a Wayland desktop puts a named window back where it was. The desktop
//! here writes down what it is asked; a real one does the rest.

use wayland_protocols_plasma::plasma_shell::server::{org_kde_plasma_shell, org_kde_plasma_surface};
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

/// Names this desktop has a spot for.
static KNOWN: Mutex<Vec<String>> = Mutex::new(Vec::new());

globals!(xdg_session_manager_v1::XdgSessionManagerV1, org_kde_plasma_shell::OrgKdePlasmaShell);
requests!(org_kde_plasma_shell::OrgKdePlasmaShell, |_me, _from, req, init| {
    if let org_kde_plasma_shell::Request::GetSurface { id, .. } = req {
        init.init(id, ());
    }
});
requests!(org_kde_plasma_surface::OrgKdePlasmaSurface, |me, _from, req, _init| {
    if let org_kde_plasma_surface::Request::SetPosition { x, y } = req {
        me.log.lock().unwrap().push(format!("< put at {x},{y}"));
    }
});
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
            let handle = init.init(id, ());
            let mut known = KNOWN.lock().unwrap();
            if known.contains(&name) {
                handle.restored();
            } else {
                known.push(name.clone());
            }
            // After the first configure it is a protocol error.
            format!("< restore {name}{}", if me.configured { " too late" } else { "" })
        }
        xdg_session_v1::Request::AddToplevel { id, name, .. } => {
            init.init(id, ());
            let mut known = KNOWN.lock().unwrap();
            let used = if known.contains(&name) { " in use" } else { "" };
            known.push(name.clone());
            format!("< add {name}{used}")
        }
        xdg_session_v1::Request::RemoveToplevel { name } => {
            KNOWN.lock().unwrap().retain(|n| *n != name);
            format!("< remove {name}")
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
        OUTPUTS.lock().unwrap().push((out.id(), *n));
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
        use winit::platform::wayland::{name_next_window, set_window_home, window_session_id};
        let Some(next) = self.todo.lock().unwrap().first().cloned() else { return };
        if let Some((name, display)) = next.strip_prefix("take ").and_then(|n| n.split_once(" to ")) {
            set_window_home(name, display);
            self.todo.lock().unwrap().remove(0);
            return;
        }
        self.app.window = None;
        if let Some(name) = next.strip_prefix("open ") {
            let (name, display) = name.split_once(" on ").unwrap_or((name, ""));
            let named = (!name.is_empty()).then(|| ("old id".into(), name.into(), display.into()));
            name_next_window(named);
            let size = winit::dpi::LogicalSize::new(400, 200);
            let look = Window::default_attributes().with_inner_size(size);
            self.app.window = Some(el.create_window(look).unwrap());
            name_next_window(None);
            let plain = std::env::var(CHILD).as_deref() == Ok("plain");
            assert_eq!(window_session_id().as_deref(), (!plain).then_some("new id"));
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
    let both = "< restore rack@@out0:0,0,1600x1200+out1:1600,0,1600x1200";
    step(s, "open rack", &["< session Some(\"old id\")", both]);
    // The desktop notes the position when the window goes, so that is first.
    step(s, "close", &["< window gone", "< handle gone"]);
    // The name is free again, and there is still the one session.
    step(s, "open rack", &[both]);

    step(s, "close", &["< window gone", "< handle gone"]);

    // No spot for this layout: the middle of the display it was on.
    let new = both.replace("rack@", "roll@out1");
    step(s, "open roll on out1", &[&new, "< put at 2200,500"]);
    step(s, "close", &["< window gone", "< handle gone"]);
    step(s, "open roll on out1", &[&new]);
    step(s, "close", &["< window gone", "< handle gone"]);
    // Taken to the other display: the spot on this one doesn't win later.
    step(s, "open roll on out1", &[&new]);
    step(s, "take roll to out0", &[]);
    let old = new.replace("< restore ", "").replace("roll@out1", "roll@out0");
    let (remove, add) = (format!("< remove {old}"), format!("< add {old}"));
    step(s, "close", &["< handle gone", &remove, &add, "< window gone", "< handle gone"]);
    step(s, "open roll on out0", &[&format!("< restore {old}")]);
    step(s, "close", &["< window gone", "< handle gone"]);
    // That display isn't there: the desktop chooses.
    step(s, "open drums on out7", &[&both.replace("rack@", "drums@out7")]);
    step(s, "close", &["< window gone", "< handle gone"]);
    step(s, "open rack", &[both]);

    // Unplugged while open: the spot with both displays stays as it was.
    s.display.handle().disable_global::<Desktop>(second);
    s.display.flush_clients().unwrap();
    std::thread::sleep(Duration::from_millis(200));
    let one = "rack@@out0:0,0,1600x1200";
    let (add, restore) = (format!("< add {one}"), format!("< restore {one}"));
    let remove = format!("< remove {one}");
    step(s, "close", &["< handle gone", &remove, &add, "< window gone", "< handle gone"]);
    step(s, "open rack", &[&restore]);
    step(s, "close", &["< window gone", "< handle gone"]);
    // A window without a name is left alone.
    step(s, "open ", &[]);
}

/// A desktop that can't name windows, like Sway.
fn plain_script(s: &mut Script, todo: Log) {
    let step = |s: &mut Script, what: &str, want: &[&str]| {
        s.desk.log.lock().unwrap().clear();
        todo.lock().unwrap().push(what.into());
        s.wait(what, |_| todo.lock().unwrap().is_empty());
        if let Some(last) = want.last() {
            s.wait_line(last);
        }
        assert_eq!(s.log(), want, "{what}");
    };
    step(s, "open rack on out1", &["< fullscreen on out1", "< fullscreen off"]);
    step(s, "close", &["< window gone"]);
    step(s, "open rack on out0", &["< fullscreen on out0", "< fullscreen off"]);
    step(s, "close", &["< window gone"]);
    // Never on a known display, or that one is unplugged: the desktop chooses.
    step(s, "open rack", &[]);
    step(s, "close", &["< window gone"]);
    step(s, "open rack on out7", &[]);
}

#[test]
fn v3950_wayland_display_without_window_names() {
    if in_child("plain") {
        let script = Script::new();
        let dh = script.display.handle();
        dh.create_global::<Desktop, wl_output::WlOutput, i32>(4, 0);
        dh.create_global::<Desktop, wl_output::WlOutput, i32>(4, 1);
        let todo = Log::default();
        let app = App { window: None, log: script.desk.log.clone() };
        play(Windows { app, todo: todo.clone() }, script, move |s| plain_script(s, todo));
    }
}

/// The work is in a child process, like v2810.
fn in_child(kind: &str) -> bool {
    if std::env::var_os(CHILD).is_none() {
        let name = std::thread::current().name().unwrap().to_owned();
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &name, "--nocapture", "--test-threads=1"])
            .env(CHILD, kind)
            .spawn()
            .unwrap();
        let end = Instant::now() + Duration::from_secs(90);
        while child.try_wait().unwrap().is_none() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = child.kill();
        assert!(child.wait().unwrap().success(), "see the output above");
        return false;
    }
    true
}

#[test]
fn v3950_wayland_names_the_window_for_the_desktop() {
    if !in_child("names") {
        return;
    }
    let script = Script::new();
    let dh = script.display.handle();
    dh.create_global::<Desktop, xdg_session_manager_v1::XdgSessionManagerV1, ()>(1, ());
    dh.create_global::<Desktop, org_kde_plasma_shell::OrgKdePlasmaShell, ()>(1, ());
    dh.create_global::<Desktop, wl_output::WlOutput, i32>(4, 0);
    let second = dh.create_global::<Desktop, wl_output::WlOutput, i32>(4, 1);
    let todo = Log::default();
    let app = App { window: None, log: script.desk.log.clone() };
    play(Windows { app, todo: todo.clone() }, script, move |s| restore_script(s, todo, second));
}
