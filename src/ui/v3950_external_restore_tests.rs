//! v3950: a window left outside comes back where it was. The desktop here is
//! simulated in physical pixels: displays with their own scale, and a window
//! manager that puts every new window in its own favourite spot first.
use super::native_panel::place::{Display, set_displays};
use super::tests::{headless_app, moved, test_time};
use super::*;
use egui::{Event, Pos2, Rect, Vec2, ViewportCommand, ViewportId, pos2, vec2};
use std::{cell::RefCell, rc::Rc};

const ROOT: Vec2 = vec2(1440.0, 853.0);
const ROOT_AT: Pos2 = pos2(100.0, 60.0);

fn display(name: &str, x: f32, y: f32, w: f32, h: f32, scale: f32) -> Display {
    Display { name: name.into(), area: Rect::from_min_size(pos2(x, y), vec2(w, h)), scale }
}

/// The second display is left of and above the main one, at 150 %.
fn two() -> Vec<Display> {
    vec![display("main", 0.0, 0.0, 1920.0, 1080.0, 1.0), display("left", -2560.0, -300.0, 2560.0, 1440.0, 1.5)]
}

#[derive(Default)]
struct Desktop {
    displays: Vec<Display>,
    /// The one native window: corner in pixels, size in points.
    window: Option<(Pos2, Vec2)>,
    /// The builder only speaks up when its size changes, like eframe's.
    asked: Option<Vec2>,
    /// Tells no positions.
    wayland: bool,
    /// The GUI scale (1 when unset).
    zoom: f32,
}

impl Desktop {
    fn scale(&self, at: Pos2) -> f32 {
        self.displays.iter().find(|d| d.area.contains(at)).map_or(1.0, |d| d.scale)
    }

    /// Pixels per point.
    fn ppp(&self, at: Pos2) -> f32 {
        self.scale(at) * self.zoom
    }
}

struct Rig {
    app: App,
    ctx: egui::Context,
    desktop: Rc<RefCell<Desktop>>,
}

impl Rig {
    fn new(app: App, displays: Vec<Display>) -> Self {
        let ctx = egui::Context::default();
        ctx.set_embed_viewports(false);
        ctx.global_style_mut(|s| s.animation_time = 0.0);
        let desktop = Rc::new(RefCell::new(Desktop { displays, zoom: 1.0, ..Default::default() }));
        let d2 = desktop.clone();
        egui::Context::set_immediate_viewport_renderer(move |ctx, mut vp| {
            let mut d = d2.borrow_mut();
            let asked = vp.builder.inner_size.unwrap();
            let (at, mut size) = d.window.unwrap_or((pos2(40.0, 40.0), asked));
            if d.asked.replace(asked) != Some(asked) {
                size = asked;
            }
            d.window = Some((at, size));
            let (scale, ppp) = (d.scale(at), d.ppp(at));
            let id = vp.ids.this;
            let mut input = egui::RawInput {
                viewport_id: id, time: Some(test_time()),
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)), ..Default::default()
            };
            let info = input.viewports.entry(id).or_default();
            info.parent = Some(vp.ids.parent);
            info.native_pixels_per_point = Some(scale);
            info.outer_rect = (!d.wayland).then(|| Rect::from_min_size(at / ppp, size));
            info.inner_rect = info.outer_rect;
            drop(d);
            let mut out = ctx.run_ui(input, |ui| (vp.viewport_ui_cb)(ui));
            out.textures_delta.clear();
        });
        Self { app, ctx, desktop }
    }

    fn frame(&mut self, events: Vec<Event>) {
        let (displays, zoom) = { let d = self.desktop.borrow(); (d.displays.clone(), d.zoom) };
        self.ctx.set_zoom_factor(zoom);
        let mut input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, ROOT)), time: Some(test_time()),
            events, ..Default::default()
        };
        let info = input.viewports.entry(ViewportId::ROOT).or_default();
        info.native_pixels_per_point = Some(1.0);
        info.inner_rect = Some(Rect::from_min_size(ROOT_AT / zoom, ROOT));
        info.outer_rect = info.inner_rect;
        let mut out = self.ctx.run_ui(input, |ui| {
            set_displays(ui.ctx(), &mut self.app, displays.clone());
            self.app.handle_shortcuts(ui.ctx());
            self.app.ui_root(ui);
        });
        out.textures_delta.clear();
        let mut d = self.desktop.borrow_mut();
        let child = out.viewport_output.iter().find(|(id, _)| **id != ViewportId::ROOT);
        let Some((_, child)) = child else {
            (d.window, d.asked) = (None, None);
            return;
        };
        for cmd in &child.commands {
            if let (ViewportCommand::OuterPosition(p), Some((at, size))) = (cmd, d.window) {
                let ppp = d.ppp(at);
                d.window = Some((*p * ppp, size));
            }
        }
    }

    /// Long enough to arrive, rest and be saved.
    fn settle(&mut self) {
        for _ in 0..90 { self.frame(vec![]); }
    }

    fn window(&self) -> (Pos2, Vec2) {
        self.desktop.borrow().window.expect("a native window")
    }

    fn near(&self, want: Pos2, size: Vec2) {
        let (at, got) = self.window();
        assert!((at - want).abs().max_elem() <= 2.0, "corner {at:?}, want {want:?}");
        assert!((got - size).abs().max_elem() <= 1.0, "size {got:?}, want {size:?}");
    }

    /// The window is on one display, title bar and all.
    fn reachable(&self, name: &str) {
        let (at, size) = self.window();
        let d = self.desktop.borrow();
        let on = d.displays.iter().find(|d| d.name == name).unwrap();
        let r = Rect::from_min_size(at, size * on.scale * d.zoom);
        assert!(on.area.contains_rect(r), "{r:?} on {name} {:?}", on.area);
    }

    fn restart(self) -> Self {
        let displays = self.desktop.borrow().displays.clone();
        drop(self.app);
        let mut app = App::new(Backend::start());
        app.drain_events();
        Self::new(app, displays)
    }
}

fn rack_only(tag: &str) -> Rig {
    let mut app = headless_app(tag);
    app.show_rack = true;
    (app.show_mixer, app.show_master, app.show_binds, app.show_midi) = (false, false, false, false);
    app.side_wins.dock[0] = [0, 0, 0];
    app.side_wins.rack = [360.0, 200.0, 500.0, 450.0];
    Rig::new(app, two())
}

/// Carried out by its title, then moved to the second display by the OS.
fn parked(tag: &str) -> Rig {
    let mut r = rack_only(tag);
    r.settle();
    let [x, y, w, _] = r.app.side_wins.rack;
    let from = pos2(x + w * 0.4, y + WIN_HEAD_H * 0.5);
    let to = pos2(1500.0, 300.0);
    let press = |pos, pressed| Event::PointerButton {
        pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default(),
    };
    r.frame(vec![moved(from), press(from, true)]);
    r.frame(vec![moved(to)]);
    r.frame(vec![press(to, false)]);
    r.settle();
    // Where it was dropped, not where the window manager put it.
    let drop = ROOT_AT + (to - from) + vec2(x, y);
    let (at, _) = r.window();
    assert!((at - drop).abs().max_elem() < 12.0, "dropped at {at:?}, want {drop:?}");
    r.desktop.borrow_mut().window = Some((SPOT, SIZE));
    r.settle();
    r.near(SPOT, SIZE);
    r
}

const SPOT: Pos2 = pos2(-2200.0, -150.0);
const SIZE: Vec2 = vec2(620.0, 540.0);

#[test]
fn v3950_restart_returns_to_its_display_with_negative_origin() {
    let mut r = parked("v3950home");
    r.app.window_session = "from the desktop".into();
    r.app.save_config();
    let mut r = r.restart();
    assert_eq!(r.app.window_session, "from the desktop");
    r.settle();
    r.near(SPOT, SIZE);
    assert!(!is_docked(&r.app, 0));
}

#[test]
fn v3950_another_gui_scale_keeps_the_corner() {
    let mut r = parked("v3950zoom").restart();
    r.desktop.borrow_mut().zoom = 1.25;
    r.settle();
    r.near(SPOT, SIZE);
}

#[test]
fn v3950_dynamic_window_returns_too() {
    let mut r = rack_only("v3950dyn");
    r.app.show_master = true;
    r.settle();
    let idx = win_slot(&r.app, &DynKind::Master.key()).unwrap();
    r.app.detach_next = Some(idx);
    r.settle();
    r.desktop.borrow_mut().window = Some((SPOT, SIZE));
    r.settle();
    let mut r = r.restart();
    r.app.show_master = true;
    r.settle();
    r.near(SPOT, SIZE);
}

#[test]
fn v3950_unplugged_display_recovers_and_replugged_goes_home() {
    let r = parked("v3950gone");
    r.desktop.borrow_mut().displays.pop();
    let mut r = r.restart();
    r.settle();
    r.reachable("main");
    // A second start without it must not forget the way home.
    let mut r = r.restart();
    r.settle();
    r.reachable("main");
    r.desktop.borrow_mut().displays = two();
    r.settle();
    r.near(SPOT, SIZE);
    // Unplugged while running.
    r.desktop.borrow_mut().displays.pop();
    r.settle();
    r.reachable("main");
    // Moved by hand there: that is the new spot, whatever is plugged in.
    r.desktop.borrow_mut().window = Some((pos2(700.0, 210.0), SIZE));
    r.settle();
    r.desktop.borrow_mut().displays = two();
    let mut r = r.restart();
    r.settle();
    r.near(pos2(700.0, 210.0), SIZE);
}

#[test]
fn v3950_changed_scale_or_arrangement_keeps_it_on_its_display() {
    let r = parked("v3950dpi");
    // Same display on the other side: same spot on it.
    r.desktop.borrow_mut().displays[1] = display("left", 1920.0, 200.0, 2560.0, 1440.0, 1.5);
    let mut r = r.restart();
    r.settle();
    r.near(pos2(1920.0 + 360.0, 200.0 + 150.0), SIZE);
    // Now at 250 %: fewer points, so it must shrink or shift to fit.
    r.desktop.borrow_mut().displays[1] = display("left", -2560.0, -300.0, 2560.0, 1440.0, 2.5);
    let mut r = r.restart();
    r.settle();
    r.reachable("left");
    // A bigger GUI takes more room on it.
    let mut r = r.restart();
    r.desktop.borrow_mut().zoom = 1.5;
    r.settle();
    r.reachable("left");
}

#[test]
fn v3950_hide_and_menu_return_outside_but_dock_stays_inside() {
    let mut r = parked("v3950hide");
    r.app.show_rack = false;
    r.settle();
    assert!(r.desktop.borrow().window.is_none());
    r.app.show_rack = true;
    r.settle();
    r.near(SPOT, SIZE);
    dock_last(&mut r.app, 0);
    r.settle();
    assert!(r.desktop.borrow().window.is_none());
    let mut r = r.restart();
    r.settle();
    assert!(r.desktop.borrow().window.is_none() && is_docked(&r.app, 0), "docked stays docked");
    // Floating inside the main window is not "outside" either.
    float_out(&mut r.app, 0);
    r.settle();
    let mut r = r.restart();
    r.settle();
    assert!(r.desktop.borrow().window.is_none() && !is_docked(&r.app, 0), "floats inside");
    r.app.detach_next = Some(0);
    r.settle();
    r.near(SPOT, SIZE);
}

#[test]
fn v3950_bad_entries_never_cost_the_config() {
    let mut cfg = serde_json::to_value(Config::default()).unwrap();
    cfg["n_tracks"] = 7.into();
    cfg["external_wins"] = serde_json::json!({
        "rack": { "open": true, "display": "left", "pos": [5.0, 1e30], "area": [1.0, 1.0], "size": [300.0, 300.0] },
        "mixer": { "pos": "here" },
        "binds": 3,
        "drums": { "open": true, "size": [0.0, 1e30] },
    });
    let cfg: Config = serde_json::from_value(cfg).unwrap();
    assert_eq!(cfg.n_tracks, 7);
    assert_eq!(cfg.external_wins.keys().collect::<Vec<_>>(), ["drums"]);
    assert_eq!(cfg.external_wins["drums"].size, [80.0, crate::config::DOCK_HIST_MAX_PX]);
}

/// Wayland tells only the display. What the user chose is saved; where the
/// desktop put the window while that display was away is not.
#[test]
fn v3950_wayland_remembers_the_display_the_user_chose() {
    use super::native_panel::place::TEST_DISPLAY;
    let on = |d: Option<&str>| TEST_DISPLAY.with(|t| *t.borrow_mut() = d.map(String::from));
    let saved = |r: &Rig| r.app.external_wins["rack"].wayland_display.clone();
    on(Some("main"));
    let mut r = parked("v3950wl");
    r.desktop.borrow_mut().wayland = true;
    let win = r.app.external_wins.get_mut("rack").unwrap();
    (win.display, win.wayland_display) = Default::default();
    r.settle();
    assert_eq!(saved(&r), "main");
    on(Some("left"));
    r.settle();
    assert_eq!(saved(&r), "left", "the user moved it");

    r.desktop.borrow_mut().displays.truncate(1);
    on(Some("main"));
    r.settle();
    assert_eq!(saved(&r), "left", "unplugged");
    r.app.save_config();
    let mut r = r.restart();
    r.settle();
    assert_eq!(saved(&r), "left", "restarted without it");
    on(None);
}
