//! Drag the right-click window menu's real title bar out of the main window
//! and give the window it becomes its own pointer and keyboard input.
use super::tests::{headless_app, moved, test_time};
use super::*;
use egui::{Event, Key, PointerButton, Pos2, Rect, ViewportId, pos2, vec2};
use std::{cell::RefCell, rc::Rc};

const TITLE: &str = "window menu";
const CLOSE: &str = "close this window";
const SIZE: egui::Vec2 = vec2(1440.0, 853.0);

/// The menu's own window. The rack can have one too; only its title is kept.
#[derive(Default)]
struct Child {
    events: Vec<Event>,
    close: bool,
    id: Option<ViewportId>,
    position: Option<Pos2>,
    /// eframe still has the window: it was in the last frame's output.
    alive: bool,
    labels: Vec<(String, Pos2)>,
    /// What its rows need, and the height it has for them.
    rows: (f32, f32),
    others: Vec<String>,
}

struct Rig {
    app: App,
    ctx: egui::Context,
    child: Rc<RefCell<Child>>,
}

fn visible(mut out: egui::FullOutput) -> Vec<(String, Pos2)> {
    out.textures_delta.clear();
    out.shapes.iter().filter_map(|s| {
        let egui::Shape::Text(t) = &s.shape else { return None };
        let p = t.pos + t.galley.rect.center().to_vec2();
        s.clip_rect.contains(p).then(|| (t.galley.text().into(), p))
    }).collect()
}

fn button(pos: Pos2, button: PointerButton, pressed: bool) -> Event {
    Event::PointerButton { pos, button, pressed, modifiers: Default::default() }
}

fn count(v: &[(String, Pos2)], label: &str) -> usize {
    v.iter().filter(|(t, _)| t == label).count()
}

/// The one place `label` is painted.
fn only(v: &[(String, Pos2)], label: &str) -> Pos2 {
    assert_eq!(count(v, label), 1, "one {label:?} in {v:?}");
    v.iter().find(|(t, _)| t == label).unwrap().1
}

impl Rig {
    /// The rack and the mixer float side by side.
    fn new(tag: &str) -> Self {
        let ctx = egui::Context::default();
        ctx.set_embed_viewports(false);
        ctx.global_style_mut(|s| s.animation_time = 0.0);
        let child = Rc::new(RefCell::new(Child::default()));
        let display = child.clone();
        egui::Context::set_immediate_viewport_renderer(move |ctx, mut vp| {
            let mut c = display.borrow_mut();
            assert_eq!(vp.ids.parent, ViewportId::ROOT);
            assert_ne!(vp.ids.this, ViewportId::ROOT);
            let title = vp.builder.title.clone().unwrap();
            let menu = title == TITLE;
            let mut input = egui::RawInput {
                viewport_id: vp.ids.this,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vp.builder.inner_size.unwrap())),
                time: Some(test_time()),
                ..Default::default()
            };
            let info = input.viewports.entry(vp.ids.this).or_default();
            info.parent = Some(vp.ids.parent);
            if menu {
                assert_eq!(*c.id.get_or_insert(vp.ids.this), vp.ids.this, "always the same window");
                assert!(c.labels.is_empty(), "painted once per frame");
                c.position = vp.builder.position;
                if std::mem::take(&mut c.close) { info.events.push(egui::ViewportEvent::Close); }
                input.events = std::mem::take(&mut c.events);
            }
            let labels = visible(ctx.run_ui(input, |ui| (vp.viewport_ui_cb)(ui)));
            if menu {
                c.labels = labels;
                c.rows = ctx.data(|d| d.get_temp::<(egui::Vec2, egui::Vec2)>(egui::Id::new(WIN_MENU_SCROLL_EXTENT)))
                    .map(|(content, view)| (content.y, view.y)).unwrap();
            } else {
                c.others.push(title);
            }
        });
        let mut rig = Rig { app: headless_app(tag), ctx, child };
        rig.app.show_rack = true;
        rig.app.show_mixer = true;
        rig.float();
        rig
    }

    fn float(&mut self) {
        for (idx, rect) in [(0, [120.0, 120.0, 420.0, 420.0]), (3, [640.0, 120.0, 560.0, 320.0])] {
            set_visible(&mut self.app, idx, true);
            self.app.side_wins.dock[idx][0] = 0;
            *win_rect_mut(&mut self.app, idx) = rect;
            self.app.request_float_rect(idx, rect);
        }
        self.idle();
    }

    /// Run one frame. Returns the main window's labels and whether it was
    /// asked to take the focus.
    fn frame(&mut self, events: Vec<Event>, child: Vec<Event>) -> (Vec<(String, Pos2)>, bool) {
        {
            let mut c = self.child.borrow_mut();
            c.labels.clear();
            c.others.clear();
            c.events = child;
        }
        let mut input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, SIZE)),
            events, time: Some(test_time()), ..Default::default()
        };
        input.viewports.entry(ViewportId::ROOT).or_default().inner_rect =
            Some(Rect::from_min_size(pos2(180.0, 60.0), SIZE));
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
        assert!(!focus || !alive, "asked for only once the menu is gone");
        (labels, focus)
    }

    fn idle(&mut self) -> (Vec<(String, Pos2)>, bool) {
        for _ in 0..3 { self.frame(vec![], vec![]); }
        self.frame(vec![], vec![])
    }

    fn click(&mut self, p: Pos2, b: PointerButton) -> bool {
        self.frame(vec![moved(p), button(p, b, true)], vec![]);
        self.frame(vec![button(p, b, false)], vec![]).1
    }

    fn menu_rect(&self) -> Rect {
        self.ctx.memory(|m| m.area_rect(egui::Id::new("slooper_win_slot_menu"))).unwrap()
    }

    /// Right-click the title of floating window `idx`: one menu for it, at
    /// the pointer.
    fn open(&mut self, idx: usize) {
        let r = win_rect(&self.app, idx);
        let p = pos2(r[0] + 180.0, r[1] + WIN_HEAD_H * 0.5);
        self.click(p, PointerButton::Secondary);
        let root = self.idle().0;
        assert_eq!((count(&root, TITLE), count(&root, CLOSE)), (1, 1), "one menu in the main window");
        assert!(self.child.borrow().labels.is_empty(), "no second copy outside");
        assert_eq!(self.app.win_menu.unwrap().0, idx);
        let r = self.menu_rect();
        assert!(r.min.distance(p) < 2.0, "opens at the pointer {p:?}, not at the last drop: {r:?}");
        let top = self.ctx.layer_id_at(r.center()).unwrap();
        assert_eq!(top.id, egui::Id::new("slooper_win_slot_menu"), "above the window it is for");
    }

    fn drag_title(&mut self, to: Pos2) {
        let from = only(&self.idle().0, TITLE);
        self.frame(vec![moved(from), button(from, PointerButton::Primary, true)], vec![]);
        self.frame(vec![moved(to)], vec![]);
        self.frame(vec![button(to, PointerButton::Primary, false)], vec![]);
    }

    fn drag_out(&mut self) {
        let before = [0, 3].map(|i| win_rect(&self.app, i));
        self.drag_title(pos2(2060.0, 250.0));
        assert!(self.app.status.contains("moved to a separate window"), "{}", self.app.status);
        let root = self.idle().0;
        assert_eq!(count(&root, TITLE) + count(&root, CLOSE), 0, "the in-app copy is gone");
        assert_eq!([0, 3].map(|i| win_rect(&self.app, i)), before, "the windows stay where they are");
        let c = self.child.borrow();
        assert_eq!(count(&c.labels, CLOSE), 1, "one menu outside");
        assert!(c.position.unwrap().x > 1620.0, "past the main window's right edge");
        assert!(c.rows.0 <= c.rows.1, "every row shows without a scroll bar: {:?}", c.rows);
    }

    fn click_child(&mut self, label: &str) -> bool {
        let p = only(&self.child.borrow().labels, label);
        self.frame(vec![], vec![moved(p), button(p, PointerButton::Primary, true)]);
        self.frame(vec![], vec![button(p, PointerButton::Primary, false)]).1
    }

    /// The menu is gone and the main window took the focus once. `focus` is
    /// from the frame that closed it.
    fn assert_closed(&mut self, focus: bool, how: &str) {
        let asked = (0..3).filter(|_| self.frame(vec![], vec![]).1).count() + focus as usize;
        assert_eq!(asked, 1, "{how}: focus returns to the main window");
        self.assert_gone(how);
    }

    fn assert_gone(&mut self, how: &str) {
        assert!(self.app.win_menu.is_none(), "{how}: closed");
        let (root, again) = self.idle();
        assert!(self.child.borrow().labels.is_empty(), "{how}: window gone");
        assert_eq!(count(&root, TITLE), 0, "{how}: not back in the main window");
        assert!(!again, "{how}: focus is asked for once");
    }
}

#[test]
fn v4010_window_menu_dragged_outside_acts_on_its_window() {
    let mut rig = Rig::new("v4010pick");
    rig.open(3);
    // Dropped inside, it stays an in-app menu, where it was put.
    let to = pos2(700.0, 600.0);
    rig.drag_title(to);
    assert!(only(&rig.idle().0, TITLE).distance(to) < 2.0);
    assert!(rig.child.borrow().labels.is_empty());
    rig.drag_out();
    // Each entry acts on the window that was right-clicked, and only on it.
    let focus = rig.click_child("dock to the right edge");
    rig.assert_closed(focus, "dock");
    assert!(is_docked(&rig.app, 3) && dock_edge(&rig.app, 3) == 1, "the mixer docked right");
    assert!(!is_docked(&rig.app, 0), "the rack did not");
    rig.float();
    rig.open(3);
    rig.drag_out();
    let focus = rig.click_child(CLOSE);
    rig.assert_closed(focus, "close this window");
    assert!(!rig.app.show_mixer && rig.app.show_rack, "only the mixer is hidden");
}

/// egui raised the menu and the window together and kept their old order, so
/// a menu dismissed by a click on its window came back behind it.
#[test]
fn v4010_window_menu_reopens_above_a_window_clicked_since() {
    let mut rig = Rig::new("v4010above");
    rig.open(3);
    rig.click(pos2(700.0, 420.0), PointerButton::Primary);
    assert!(rig.app.win_menu.is_none(), "a click on the mixer dismisses it");
    rig.open(3);
}

#[test]
fn v4010_separate_window_pick_leaves_the_focus_with_that_window() {
    let mut rig = Rig::new("v4010detach");
    rig.open(0);
    rig.drag_out();
    let focus = rig.click_child("open in separate window");
    let asked = (0..3).any(|_| rig.frame(vec![], vec![]).1);
    assert!(!focus && !asked, "the main window does not take it");
    rig.assert_gone("separate window");
    assert_eq!(rig.child.borrow().others, [win_title(&rig.app, 0)], "the rack has its own window");
}

#[test]
fn v4010_every_way_to_close_the_outside_window_menu_leaves_one_copy() {
    let mut rig = Rig::new("v4010close");
    let hide = "its window is hidden";
    for how in ["window close", "window close during a click on an entry", "Escape outside", "Escape in the main window", "click in the main window", hide] {
        rig.open(3);
        rig.drag_out();
        let escape = || vec![Event::Key {
            key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default(),
        }];
        let focus = match how {
            "window close" => { rig.child.borrow_mut().close = true; rig.frame(vec![], vec![]).1 }
            "Escape outside" => rig.frame(vec![], escape()).1,
            "Escape in the main window" => rig.frame(escape(), vec![]).1,
            "click in the main window" => rig.click(pos2(60.0, 800.0), PointerButton::Primary),
            "its window is hidden" => { set_visible(&mut rig.app, 3, false); rig.frame(vec![], vec![]).1 }
            _ => {
                let p = only(&rig.child.borrow().labels, CLOSE);
                rig.frame(vec![], vec![moved(p), button(p, PointerButton::Primary, true)]);
                rig.child.borrow_mut().close = true;
                rig.frame(vec![], vec![button(p, PointerButton::Primary, false)]).1
            }
        };
        rig.assert_closed(focus, how);
        assert_eq!(rig.app.show_mixer, how != hide, "{how}: nothing chosen");
        assert!(!is_docked(&rig.app, 3) && !is_docked(&rig.app, 0), "{how}: nothing docked");
        rig.float();
    }
    // Right-clicking another title while it is outside opens that window's
    // menu in the main window, and only that one.
    rig.open(3);
    rig.drag_out();
    rig.open(0);
}
