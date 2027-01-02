//! Drag the command palette's real title bar out of the main window and give
//! the window it becomes its own pointer and keyboard input.
use super::tests::{headless_app, moved, test_time};
use super::*;
use egui::{Event, Key, Modifiers, Pos2, Rect, ViewportId, pos2, vec2};
use std::{cell::RefCell, rc::Rc};

const TITLE: &str = "commands \u{b7} Enter run \u{b7} Esc close";
const FLOAT: &str = "float all windows  \u{b7}  layout";
const DOCK: &str = "dock all windows  \u{b7}  layout";
const SETTINGS: &str = "open settings  \u{b7}  settings";

type Labels = Vec<(String, Pos2)>;

#[derive(Default)]
struct Child {
    events: Vec<Event>,
    close: bool,
    id: Option<ViewportId>,
    position: Option<Pos2>,
    /// eframe still has the window: it was in the last frame's output.
    alive: bool,
    labels: Labels,
}

struct Rig {
    app: App,
    ctx: egui::Context,
    child: Rc<RefCell<Child>>,
    size: egui::Vec2,
}

fn visible(mut out: egui::FullOutput) -> Labels {
    out.textures_delta.clear();
    out.shapes.iter().filter_map(|s| {
        let egui::Shape::Text(t) = &s.shape else { return None };
        let p = t.pos + t.galley.rect.center().to_vec2();
        s.clip_rect.contains(p).then(|| (t.galley.text().into(), p))
    }).collect()
}

fn button(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }
}

fn key(key: Key, modifiers: Modifiers) -> Vec<Event> {
    [true, false].map(|pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }).into()
}

fn count(v: &Labels, label: &str) -> usize {
    v.iter().filter(|(t, _)| t == label).count()
}

/// The one place `label` is painted.
fn only(v: &Labels, label: &str) -> Pos2 {
    assert_eq!(count(v, label), 1, "one {label:?} in {v:?}");
    v.iter().find(|(t, _)| t == label).unwrap().1
}

impl Rig {
    fn new(tag: &str, size: egui::Vec2) -> Self {
        let ctx = egui::Context::default();
        ctx.set_embed_viewports(false);
        ctx.global_style_mut(|s| s.animation_time = 0.0);
        let child = Rc::new(RefCell::new(Child::default()));
        let display = child.clone();
        egui::Context::set_immediate_viewport_renderer(move |ctx, mut vp| {
            let mut c = display.borrow_mut();
            assert_eq!(vp.ids.parent, ViewportId::ROOT);
            assert_ne!(vp.ids.this, ViewportId::ROOT);
            assert_eq!(*c.id.get_or_insert(vp.ids.this), vp.ids.this, "always the same window");
            assert_eq!(vp.builder.title.as_deref(), Some(TITLE));
            assert_eq!(vp.builder.active, Some(true), "it opens with the keyboard");
            assert!(c.labels.is_empty(), "painted once per frame");
            c.position = vp.builder.position;
            let mut input = egui::RawInput {
                viewport_id: vp.ids.this,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vp.builder.inner_size.unwrap())),
                events: std::mem::take(&mut c.events),
                time: Some(test_time()),
                ..Default::default()
            };
            let info = input.viewports.entry(vp.ids.this).or_default();
            info.parent = Some(vp.ids.parent);
            if std::mem::take(&mut c.close) { info.events.push(egui::ViewportEvent::Close); }
            c.labels = visible(ctx.run_ui(input, |ui| (vp.viewport_ui_cb)(ui)));
        });
        let mut rig = Rig { app: headless_app(tag), ctx, child, size };
        rig.idle();
        rig
    }

    /// Run one frame. Returns the main window's labels and whether it was
    /// asked to take the focus.
    fn frame(&mut self, events: Vec<Event>, child: Vec<Event>) -> (Labels, bool) {
        {
            let mut c = self.child.borrow_mut();
            c.labels.clear();
            c.events = child;
        }
        let mut input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
            events, time: Some(test_time()), ..Default::default()
        };
        input.viewports.entry(ViewportId::ROOT).or_default().inner_rect =
            Some(Rect::from_min_size(pos2(180.0, 60.0), self.size));
        let alive = self.child.borrow().alive;
        if let Some(id) = self.child.borrow().id.filter(|_| alive) {
            input.viewports.entry(id).or_default();
        }
        let app = &mut self.app;
        let out = self.ctx.run_ui(input, |ui| { app.handle_shortcuts(ui.ctx()); app.ui_root(ui); });
        let focus = out.viewport_output[&ViewportId::ROOT].commands.contains(&egui::ViewportCommand::Focus);
        let listed = self.child.borrow().id.is_some_and(|id| out.viewport_output.contains_key(&id));
        self.child.borrow_mut().alive = listed;
        let labels = visible(out);
        // v4110: KWin can drop the focus with a window that is still there.
        assert!(!focus || !alive, "asked for only once the palette's window is gone");
        (labels, focus)
    }

    fn idle(&mut self) -> (Labels, bool) {
        for _ in 0..3 { self.frame(vec![], vec![]); }
        self.frame(vec![], vec![])
    }

    fn outside(&self) -> Labels {
        self.child.borrow().labels.clone()
    }

    fn rect(&self) -> Rect {
        self.ctx.memory(|m| m.area_rect(egui::Id::new("slooper_palette"))).unwrap()
    }

    /// Height of the list of commands.
    fn list_h(&self) -> f32 {
        self.ctx.data(|d| d.get_temp::<(egui::Vec2, egui::Vec2)>(egui::Id::new(PALETTE_SCROLL_EXTENT))).unwrap().1.y
    }

    /// Ctrl+K: one palette, in the main window, at its usual spot.
    fn open(&mut self) {
        self.frame(key(Key::K, Modifiers::COMMAND), vec![]);
        let root = self.idle().0;
        assert_eq!((count(&root, TITLE), count(&root, DOCK)), (1, 1), "one palette in the main window");
        assert!(self.outside().is_empty(), "no second copy outside");
        assert_eq!(self.app.palette, Some((String::new(), 0)), "with an empty search");
        let home = pos2((self.size.x - 470.0) * 0.5, 80.0);
        assert!(self.rect().min.distance(home) < 2.0, "at its usual spot, not at the last drop: {:?}", self.rect());
    }

    fn drag_title(&mut self, to: Pos2) {
        let from = only(&self.idle().0, TITLE);
        self.frame(vec![moved(from), button(from, true)], vec![]);
        self.frame(vec![moved(to)], vec![]);
        self.frame(vec![button(to, false)], vec![]);
    }

    fn drag_out(&mut self) {
        self.drag_title(pos2(self.size.x + 620.0, 250.0));
        assert_eq!(self.app.status, "command palette: moved to a separate window");
        let root = self.idle().0;
        assert_eq!(count(&root, TITLE) + count(&root, DOCK), 0, "the in-app copy is gone");
        assert_eq!(count(&self.outside(), DOCK), 1, "one palette outside");
        let x = self.child.borrow().position.unwrap().x;
        assert!(x > 180.0 + self.size.x, "past the main window's right edge: {x}");
    }

    fn press_outside(&mut self, k: Key, modifiers: Modifiers) -> bool {
        self.frame(vec![], key(k, modifiers)).1
    }

    fn type_outside(&mut self, text: &str) {
        self.frame(vec![], vec![Event::Text(text.into())]);
        self.idle();
    }

    /// The palette is gone and the main window took the focus once. `focus`
    /// is from the frame that closed it.
    fn assert_closed(&mut self, focus: bool, how: &str) {
        let asked = (0..3).filter(|_| self.frame(vec![], vec![]).1).count() + focus as usize;
        assert_eq!(asked, 1, "{how}: focus returns to the main window");
        assert!(self.app.palette.is_none(), "{how}: closed");
        let (root, again) = self.idle();
        assert!(self.outside().is_empty(), "{how}: window gone");
        assert_eq!(count(&root, TITLE), 0, "{how}: not back in the main window");
        assert!(!again, "{how}: focus is asked for once");
    }
}

#[test]
fn v4020_palette_dragged_outside_searches_and_runs_from_the_keyboard() {
    let mut rig = Rig::new("v4020keys", vec2(1440.0, 853.0));
    rig.open();
    rig.drag_out();
    // No click first: the search box has the keyboard.
    rig.type_outside("windows lay");
    let rows = rig.outside();
    assert_eq!((count(&rows, DOCK), count(&rows, FLOAT), count(&rows, SETTINGS)), (1, 1, 0), "{rows:?}");
    // The second row. Running it floats every window.
    dock_all_windows(&mut rig.app);
    rig.idle();
    assert!(is_docked(&rig.app, 0));
    rig.press_outside(Key::ArrowDown, Modifiers::NONE);
    assert_eq!(rig.app.palette, Some(("windows lay".into(), 1)));
    let focus = rig.press_outside(Key::Enter, Modifiers::NONE);
    rig.assert_closed(focus, "Enter");
    assert!(!is_docked(&rig.app, 0), "the selected command ran");
    // A click on a row runs that one.
    rig.open();
    rig.drag_out();
    rig.type_outside("open settings");
    let p = only(&rig.outside(), SETTINGS);
    rig.frame(vec![], vec![moved(p), button(p, true)]);
    let focus = rig.frame(vec![], vec![button(p, false)]).1;
    rig.assert_closed(focus, "click");
    assert!(rig.app.show_settings, "the clicked command ran");
    rig.open();
}

#[test]
fn v4020_every_way_to_close_the_outside_palette_leaves_one_copy() {
    let mut rig = Rig::new("v4020close", vec2(1440.0, 853.0));
    let p = pos2(60.0, 800.0);
    for how in [
        "window close", "window close during a click on a command", "Escape outside", "Escape in the main window",
        "its own key outside", "its own key in the main window", "click in the main window",
    ] {
        rig.open();
        rig.drag_out();
        rig.type_outside("open settings");
        let focus = match how {
            "window close" => { rig.child.borrow_mut().close = true; rig.frame(vec![], vec![]).1 }
            "Escape outside" => rig.press_outside(Key::Escape, Modifiers::NONE),
            "Escape in the main window" => rig.frame(key(Key::Escape, Modifiers::NONE), vec![]).1,
            "its own key outside" => rig.press_outside(Key::K, Modifiers::COMMAND),
            "its own key in the main window" => rig.frame(key(Key::K, Modifiers::COMMAND), vec![]).1,
            "click in the main window" => {
                rig.frame(vec![moved(p), button(p, true)], vec![]);
                rig.frame(vec![button(p, false)], vec![]).1
            }
            _ => {
                let p = only(&rig.outside(), SETTINGS);
                rig.frame(vec![], vec![moved(p), button(p, true)]);
                rig.child.borrow_mut().close = true;
                rig.frame(vec![], vec![button(p, false)]).1
            }
        };
        rig.assert_closed(focus, how);
        assert!(!rig.app.show_settings, "{how}: nothing ran");
    }
    rig.open();
}

/// The list used to be measured from where the title bar is.
#[test]
fn v4020_moving_the_palette_keeps_the_height_of_its_list() {
    let mut rig = Rig::new("v4020list", vec2(1440.0, 853.0));
    rig.open();
    assert_eq!(rig.list_h(), 320.0);
    // Dropped inside, it stays where it was put, with the same list.
    let to = pos2(500.0, 430.0);
    rig.drag_title(to);
    assert!(only(&rig.idle().0, TITLE).distance(to) < 2.0);
    assert!(rig.outside().is_empty());
    assert_eq!(rig.list_h(), 320.0);
    rig.frame(key(Key::Escape, Modifiers::NONE), vec![]);
    assert!(rig.app.palette.is_none() && !rig.idle().1, "closed in the main window, which has the focus already");
    // A small main window cuts the list short. Outside there is room.
    rig.size = vec2(780.0, 400.0);
    rig.open();
    assert!(rig.list_h() < 300.0, "{}", rig.list_h());
    rig.drag_out();
    assert!((320.0..380.0).contains(&rig.list_h()), "{}", rig.list_h());
}
