//! Drag the right-click value menu's real title bar out of the main window and
//! give the window it becomes its own pointer and keyboard input.
use super::tests::{headless_app, moved, test_time};
use super::*;
use crate::automation::{TARGET_MASTER_VOL, TARGET_TRACK_VOL, describe_target};
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, ViewportId, pos2, vec2};
use std::{cell::RefCell, rc::Rc};

const CREATE: &str = "Create automation clip";
const SIZE: egui::Vec2 = vec2(1440.0, 853.0);

#[derive(Default)]
struct Child {
    events: Vec<Event>,
    close: bool,
    id: Option<ViewportId>,
    position: Option<Pos2>,
    /// eframe still has the window: it was in the last frame's output.
    alive: bool,
    labels: Vec<(String, Pos2)>,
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

fn key(key: Key, modifiers: Modifiers) -> Event {
    Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
}

/// How many value menus are in `v`: each offers this once.
fn menus(v: &[(String, Pos2)]) -> usize {
    v.iter().filter(|(t, _)| t == CREATE).count()
}

/// The one place a text starting with `label` is painted.
fn only(v: &[(String, Pos2)], label: &str) -> Pos2 {
    let mut at = v.iter().filter(|(t, _)| t.starts_with(label));
    let p = at.next().unwrap_or_else(|| panic!("no {label:?} in {v:?}")).1;
    assert!(at.next().is_none(), "one {label:?} in {v:?}");
    p
}

impl Rig {
    /// Track 1 at volume 32 and the master at 70, so each readout is unique.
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
            assert_eq!(*c.id.get_or_insert(vp.ids.this), vp.ids.this, "always the same window");
            assert_eq!(vp.builder.title, Some(describe_target(TARGET_TRACK_VOL)));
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
            assert!(c.labels.is_empty(), "painted once per frame");
            c.labels = visible(ctx.run_ui(input, |ui| (vp.viewport_ui_cb)(ui)));
        });
        let mut rig = Rig { app: headless_app(tag), ctx, child };
        rig.app.set_trk_vol(0, 32);
        rig.app.set_master_midi(70);
        rig.idle();
        rig
    }

    /// Run one frame. Returns the main window's labels and whether it was
    /// asked to take the focus.
    fn frame(&mut self, events: Vec<Event>, child: Vec<Event>) -> (Vec<(String, Pos2)>, bool) {
        {
            let mut c = self.child.borrow_mut();
            c.labels.clear();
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

    /// Right-click the volume readout showing `vol`: one menu for `target`,
    /// at the pointer.
    fn open(&mut self, vol: u8, target: &str) {
        let readout = format!("{:>5}", db_num(vol_amp(vol)));
        let p = only(&self.idle().0, &readout);
        self.click(p, PointerButton::Secondary);
        let root = self.idle().0;
        assert_eq!(menus(&root), 1, "one menu in the main window");
        assert!(self.child.borrow().labels.is_empty(), "no second copy outside");
        assert_eq!(self.app.value_menu.as_ref().unwrap().1, target);
        let r = self.ctx.memory(|m| m.area_rect(egui::Id::new("value_menu"))).unwrap();
        // Its corner is at the pointer, or as near as the window's edge allows.
        let want = p.min(SIZE.to_pos2() - r.size());
        assert!(r.min.distance(want) < 2.0, "opens at the pointer {p:?}, not at the last drop: {r:?}");
    }

    fn title(&mut self) -> Pos2 {
        let root = self.idle().0;
        let r = self.ctx.memory(|m| m.area_rect(egui::Id::new("value_menu"))).unwrap();
        let inside: Vec<_> = root.into_iter().filter(|(_, p)| r.contains(*p)).collect();
        only(&inside, &describe_target(TARGET_TRACK_VOL))
    }

    fn drag_title(&mut self, to: Pos2) {
        let from = self.title();
        self.frame(vec![moved(from), button(from, PointerButton::Primary, true)], vec![]);
        self.frame(vec![moved(to)], vec![]);
        self.frame(vec![button(to, PointerButton::Primary, false)], vec![]);
    }

    fn drag_out(&mut self) {
        self.drag_title(pos2(2060.0, 250.0));
        assert!(self.app.status.contains("moved to a separate window"), "{}", self.app.status);
        assert_eq!(menus(&self.idle().0), 0, "the in-app copy is gone");
        let c = self.child.borrow();
        assert_eq!(menus(&c.labels), 1, "one menu outside");
        assert!(c.position.unwrap().x > 1620.0, "past the main window's right edge");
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
        assert!(self.app.value_menu.is_none(), "{how}: closed");
        assert!(self.child.borrow().labels.is_empty(), "{how}: window gone");
        let (root, again) = self.idle();
        assert_eq!(menus(&root), 0, "{how}: not back in the main window");
        assert!(!again, "{how}: focus is asked for once");
    }
}

#[test]
fn v4000_value_menu_dragged_outside_still_binds_its_target() {
    let mut rig = Rig::new("v4000bind");
    rig.open(32, TARGET_TRACK_VOL);
    // Dropped inside, it stays an in-app menu, where it was put.
    let to = pos2(700.0, 330.0);
    rig.drag_title(to);
    assert!(rig.title().distance(to) < 2.0);
    assert!(rig.child.borrow().labels.is_empty());
    rig.drag_out();
    // The curve it makes belongs to the control that was right-clicked.
    let assets = rig.app.assets.len();
    let focus = rig.click_child(CREATE);
    let ed = rig.app.auto_edit.as_ref().expect("automation editor open");
    assert_eq!((ed.target.as_str(), ed.host, ed.asset), (TARGET_TRACK_VOL, Some(0), None));
    assert!(!ed.nodes.is_empty() && ed.nodes.iter().all(|n| (n.v - vol_amp(32)).abs() < 1e-6), "flat at the current value: {:?}", ed.nodes);
    assert_eq!(rig.app.assets.len(), assets, "nothing is saved yet");
    rig.assert_closed(focus, "create");
    rig.app.auto_edit = None;
    // Its other item asks for the same control's value in the main window.
    rig.open(32, TARGET_TRACK_VOL);
    rig.drag_out();
    let focus = rig.click_child("Set value");
    rig.assert_closed(focus, "set value");
    assert_eq!(rig.app.value_dialog.as_ref().unwrap().1, TARGET_TRACK_VOL);
    rig.frame(vec![key(Key::A, Modifiers::COMMAND)], vec![]);
    rig.frame(vec![Event::Text("0".into())], vec![]);
    rig.frame(vec![key(Key::Enter, Modifiers::NONE)], vec![]);
    assert!(rig.app.value_dialog.is_none(), "{}", rig.app.status);
    assert!((vol_amp(rig.app.trk_vol[0]) - 1.0).abs() < 0.02, "typed 0 dB: {}", rig.app.trk_vol[0]);
    assert_eq!(rig.app.master_midi, 70);
}

#[test]
fn v4000_every_way_to_close_the_outside_value_menu_leaves_one_copy() {
    let mut rig = Rig::new("v4000close");
    for how in ["window close", "window close during a click on an item", "Escape outside", "Escape in the main window", "click in the main window"] {
        rig.open(32, TARGET_TRACK_VOL);
        rig.drag_out();
        let escape = || vec![key(Key::Escape, Modifiers::NONE)];
        let focus = match how {
            "window close" => { rig.child.borrow_mut().close = true; rig.frame(vec![], vec![]).1 }
            "Escape outside" => rig.frame(vec![], escape()).1,
            "Escape in the main window" => rig.frame(escape(), vec![]).1,
            "click in the main window" => rig.click(pos2(60.0, 800.0), PointerButton::Primary),
            _ => {
                let p = only(&rig.child.borrow().labels, CREATE);
                rig.frame(vec![], vec![moved(p), button(p, PointerButton::Primary, true)]);
                rig.child.borrow_mut().close = true;
                rig.frame(vec![], vec![button(p, PointerButton::Primary, false)]).1
            }
        };
        rig.assert_closed(focus, how);
        assert!(rig.app.auto_edit.is_none() && rig.app.value_dialog.is_none(), "{how}: nothing chosen");
    }
    rig.open(32, TARGET_TRACK_VOL);
    // An in-app menu holds the wheel; this one covers nothing here.
    let wheel = |rig: &mut Rig| {
        let g = rig.app.grid_vis.left_center() + vec2(80.0, 0.0);
        rig.frame(vec![moved(g), Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line, delta: vec2(0.0, 1.0),
            phase: egui::TouchPhase::Move, modifiers: Modifiers::ALT,
        }], vec![]);
        rig.idle();
        rig.app.track_h(0)
    };
    let height = rig.app.track_h(0);
    assert_eq!(wheel(&mut rig), height, "behind the in-app menu");
    rig.drag_out();
    assert_ne!(wheel(&mut rig), height, "the main window's wheel works again");
    // Right-clicking another control while it is outside opens that one's
    // menu in the main window, and only that one.
    rig.open(70, TARGET_MASTER_VOL);
}
