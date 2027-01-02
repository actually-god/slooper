//! Drag the picker's real title bar out of the main window and give the
//! window it becomes its own pointer and keyboard input.
use super::tests::{headless_app, moved, test_time};
use super::*;
use crate::automation::{TARGET_MASTER_TEMPO, TARGET_TRACK_PAN};
use egui::{Event, Key, Pos2, Rect, ViewportId, pos2, vec2};
use std::{cell::RefCell, rc::Rc};

const TITLE: &str = "Select value to automate";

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

/// What one frame showed: the main window's labels, and whether the main
/// window / the picker's own window was asked to take the focus.
struct Seen {
    root: Vec<(String, Pos2)>,
    root_focus: bool,
    child_focus: bool,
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

fn button(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }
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
            assert_eq!(vp.builder.title.as_deref(), Some(TITLE));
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
        rig.app.show_mixer = false; // it has a MIXER heading too
        rig.frame(vec![], vec![]);
        rig.app.open_auto_editor(None);
        rig.app.auto_edit.as_mut().unwrap().target = TARGET_TRACK_PAN.into();
        rig.idle();
        rig
    }

    fn frame(&mut self, events: Vec<Event>, child: Vec<Event>) -> Seen {
        {
            let mut c = self.child.borrow_mut();
            c.labels.clear();
            c.events = child;
        }
        let size = vec2(1440.0, 853.0);
        let mut input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            events, time: Some(test_time()), ..Default::default()
        };
        input.viewports.entry(ViewportId::ROOT).or_default().inner_rect =
            Some(Rect::from_min_size(pos2(180.0, 60.0), size));
        let alive = self.child.borrow().alive;
        if let Some(id) = self.child.borrow().id.filter(|_| alive) {
            input.viewports.entry(id).or_default();
        }
        let app = &mut self.app;
        let out = self.ctx.run_ui(input, |ui| { app.handle_shortcuts(ui.ctx()); app.ui_root(ui); });
        let focused = |id: ViewportId| out.viewport_output.get(&id)
            .is_some_and(|v| v.commands.contains(&egui::ViewportCommand::Focus));
        let root_focus = focused(ViewportId::ROOT);
        let child_focus = self.child.borrow().id.is_some_and(focused);
        let listed = self.child.borrow().id.is_some_and(|id| out.viewport_output.contains_key(&id));
        self.child.borrow_mut().alive = listed;
        let root = visible(out);
        // v4110: KWin can drop the focus with a window that is still there.
        assert!(!root_focus || !alive, "asked for only once the picker is gone");
        Seen { root, root_focus, child_focus }
    }

    fn idle(&mut self) -> Seen {
        for _ in 0..3 { self.frame(vec![], vec![]); }
        self.frame(vec![], vec![])
    }

    fn click_root(&mut self, p: Pos2) -> Seen {
        self.frame(vec![moved(p), button(p, true)], vec![]);
        self.frame(vec![button(p, false)], vec![])
    }

    fn click_child(&mut self, p: Pos2) -> Seen {
        self.frame(vec![], vec![moved(p), button(p, true)]);
        self.frame(vec![], vec![button(p, false)])
    }

    /// Open the picker with the automation editor's own button: one copy, in
    /// the main window.
    fn open(&mut self) {
        let at = only(&self.idle().root, "Select value\u{2026}");
        self.click_root(at);
        let root = self.idle().root;
        assert_eq!(count(&root, TITLE), 1, "one picker in the main window");
        assert_eq!(count(&root, "MIXER"), 1);
        assert!(self.child.borrow().labels.is_empty(), "no second copy outside");
    }

    fn drag_title(&mut self, to: Pos2) {
        let from = only(&self.idle().root, TITLE);
        self.frame(vec![moved(from), button(from, true)], vec![]);
        self.frame(vec![moved(to)], vec![]);
        self.frame(vec![button(to, false)], vec![]);
    }

    fn drag_out(&mut self) {
        self.drag_title(pos2(2060.0, 250.0));
        self.assert_outside();
        assert!(self.app.status.contains("moved to a separate window"), "{}", self.app.status);
        assert!(self.child.borrow().position.unwrap().x > 1620.0, "past the main window's right edge");
    }

    fn assert_outside(&mut self) {
        let root = self.idle().root;
        assert_eq!(count(&root, TITLE) + count(&root, "MIXER"), 0, "the in-app copy is gone");
        assert_eq!(count(&self.child.borrow().labels, "MIXER"), 1, "one picker outside");
    }

    fn in_child(&self, label: &str) -> Pos2 { only(&self.child.borrow().labels, label) }

    /// The picker is closed, the main window took the focus once, and no
    /// window is left. `seen` is the frame that closed it.
    fn assert_closed(&mut self, seen: Seen, how: &str) {
        let asked = (0..3).filter(|_| self.frame(vec![], vec![]).root_focus).count() + seen.root_focus as usize;
        assert_eq!(asked, 1, "{how}: focus returns to the main window");
        assert!(!self.app.auto_pick_open, "{how}: closed");
        assert!(self.child.borrow().labels.is_empty(), "{how}: window gone");
        assert!(!self.idle().root_focus, "{how}: focus is asked for once");
    }
}

#[test]
fn v3960_picker_dragged_outside_binds_and_returns_focus() {
    let mut rig = Rig::new("v3960bind");
    rig.open();
    // Dropped inside, it stays an in-app window.
    rig.drag_title(pos2(900.0, 300.0));
    assert_eq!(count(&rig.idle().root, TITLE), 1);
    assert!(rig.child.borrow().labels.is_empty());
    rig.drag_out();
    // Asking again raises the window that is already there.
    let at = only(&rig.idle().root, "Select value\u{2026}");
    assert!(rig.click_root(at).child_focus, "the open picker comes forward");
    rig.assert_outside();
    // Its filter box takes the keys of its own window.
    let filter = rig.in_child("filter parameter names");
    rig.click_child(filter);
    rig.frame(vec![], vec![Event::Text("zzz".into())]);
    rig.idle();
    assert_eq!(count(&rig.child.borrow().labels, "zzz"), 1, "typed into the filter");
    // A bind drives the curve, rescales it and closes the picker.
    let nodes = rig.app.auto_edit.as_ref().unwrap().nodes.len();
    let tempo = rig.in_child("tempo");
    let seen = rig.click_child(tempo);
    let ed = rig.app.auto_edit.as_ref().unwrap();
    assert_eq!(ed.target, TARGET_MASTER_TEMPO);
    assert_eq!(ed.nodes.len(), nodes);
    assert!(ed.nodes.iter().all(|n| (20.0..=300.0).contains(&n.v)), "rescaled to bpm");
    assert!(rig.app.status.contains("automation now drives"), "{}", rig.app.status);
    rig.assert_closed(seen, "bind");
    rig.open();
}

#[test]
fn v3960_every_way_to_close_the_outside_picker_leaves_one_copy() {
    let mut rig = Rig::new("v3960close");
    let esc = || vec![Event::Key {
        key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default(),
    }];
    for how in ["window close", "Escape outside", "Escape in the main window"] {
        rig.open();
        rig.drag_out();
        let seen = match how {
            "window close" => { rig.child.borrow_mut().close = true; rig.frame(vec![], vec![]) }
            "Escape outside" => rig.frame(vec![], esc()),
            _ => rig.frame(esc(), vec![]),
        };
        rig.assert_closed(seen, how);
        assert_eq!(rig.app.auto_edit.as_ref().unwrap().target, TARGET_TRACK_PAN, "{how}: nothing bound");
    }
    // Closing the automation editor takes its picker with it, for good.
    rig.open();
    rig.drag_out();
    let idx = rig.app.dyn_wins.iter().position(|w| w.kind == DynKind::Auto).expect("automation window") + 4;
    set_visible(&mut rig.app, idx, false);
    let seen = rig.frame(vec![], vec![]);
    rig.assert_closed(seen, "editor closed");
    rig.app.open_auto_editor(None);
    assert_eq!(count(&rig.idle().root, TITLE), 0, "a new editor starts without a picker");
    rig.open();
}
