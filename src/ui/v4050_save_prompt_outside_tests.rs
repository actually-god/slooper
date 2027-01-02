//! Drag the save dialog's real title bar out of the main window and give the
//! window it becomes its own pointer and keyboard input.
use super::tests::{headless_app, moved, test_time};
use super::*;
use egui::{Event, Key, Modifiers, Pos2, Rect, ViewportId, pos2, vec2};
use std::{cell::RefCell, rc::Rc};

const TITLE: &str = "SAVE PROJECT";
const CAPTION: &str = "Project name:";
const QUESTION: &str = "Overwrite project file?";
const SIZE: egui::Vec2 = vec2(1440.0, 853.0);

type Labels = Vec<(String, Pos2)>;

#[derive(Default)]
struct Child {
    events: Vec<Event>,
    close: bool,
    id: Option<ViewportId>,
    position: Option<Pos2>,
    focused: usize,
    /// eframe still has the window: it was in the last frame's output.
    alive: bool,
    /// The main window asks something, so it may take the focus meanwhile.
    asking: bool,
    labels: Labels,
}

struct Rig {
    app: App,
    ctx: egui::Context,
    child: Rc<RefCell<Child>>,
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

fn key(key: Key) -> Vec<Event> {
    vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]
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
        let dir = crate::paths::data_dir().join("projects");
        std::fs::create_dir_all(&dir).unwrap();
        rig.app.project_dir = dir.to_string_lossy().into_owned();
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
        let asked = |id: ViewportId| {
            out.viewport_output.get(&id).is_some_and(|v| v.commands.contains(&egui::ViewportCommand::Focus))
        };
        let focus = asked(ViewportId::ROOT);
        // KWin can drop the focus with a window that is still there.
        assert!(!focus || !alive || self.child.borrow().asking, "asked for only once the dialog is gone");
        let raised = self.child.borrow().id.is_some_and(asked);
        let mut c = self.child.borrow_mut();
        c.focused += raised as usize;
        c.alive = c.id.is_some_and(|id| out.viewport_output.contains_key(&id));
        drop(c);
        (visible(out), focus)
    }

    fn idle(&mut self) -> (Labels, bool) {
        for _ in 0..3 { self.frame(vec![], vec![]); }
        self.frame(vec![], vec![])
    }

    fn outside(&self) -> Labels {
        self.child.borrow().labels.clone()
    }

    fn file(&self, name: &str) -> PathBuf {
        project::project_path(&self.app.projects_dir(), name)
    }

    fn click_root(&mut self, label: &str) -> Labels {
        let root = self.idle().0;
        let p = only(&root, label);
        self.frame(vec![moved(p), button(p, true)], vec![]);
        self.frame(vec![button(p, false)], vec![]);
        self.idle().0
    }

    /// One dialog, in the middle of the main window.
    fn open(&mut self) {
        let root = self.click_root("Save as");
        assert_eq!((count(&root, TITLE), count(&root, CAPTION)), (1, 1), "one dialog in the main window");
        assert!(self.outside().is_empty(), "no second copy outside");
        let mid = self.ctx.memory(|m| m.area_rect(egui::Id::new(TITLE))).unwrap().center();
        assert!(mid.distance((SIZE * 0.5).to_pos2()) < 2.0, "opens in the middle: {mid:?}");
    }

    fn drag_title(&mut self, to: Pos2) {
        let from = only(&self.idle().0, TITLE);
        self.frame(vec![moved(from), button(from, true)], vec![]);
        self.frame(vec![moved(to)], vec![]);
        self.frame(vec![button(to, false)], vec![]);
    }

    fn drag_out(&mut self) {
        self.drag_title(pos2(2060.0, 250.0));
        assert_eq!(self.app.status, "save dialog: moved to a separate window");
        assert_eq!(count(&self.idle().0, CAPTION), 0, "the in-app copy is gone");
        assert_eq!(count(&self.outside(), CAPTION), 1, "one dialog outside");
        let x = self.child.borrow().position.unwrap().x;
        assert!(x > 180.0 + SIZE.x, "past the main window's right edge: {x}");
    }

    fn click_at(&mut self, p: Pos2) -> bool {
        self.frame(vec![], vec![moved(p), button(p, true)]);
        self.frame(vec![], vec![button(p, false)]).1
    }

    /// Click Save outside. Returns whether the main window was asked to take
    /// the focus in that frame.
    fn save(&mut self) -> bool {
        let p = only(&self.outside(), "Save");
        self.click_at(p)
    }

    /// Put `name` into the box outside, which is beside its caption.
    fn type_name(&mut self, name: &str) {
        let at = only(&self.outside(), CAPTION);
        self.click_at(pos2(at.x + 120.0, at.y));
        self.app.save_draft.clear();
        self.frame(vec![], vec![Event::Text(name.into())]);
        assert_eq!(self.app.save_draft, name);
    }

    /// The dialog is gone and the main window took the focus once. `focus`
    /// is from the frame that closed it.
    fn assert_closed(&mut self, focus: bool, how: &str) {
        let asked = (0..3).filter(|_| self.frame(vec![], vec![]).1).count() + focus as usize;
        assert_eq!(asked, 1, "{how}: focus returns to the main window");
        assert!(!self.app.show_save_prompt, "{how}: closed");
        let (root, again) = self.idle();
        assert!(self.outside().is_empty(), "{how}: window gone");
        assert_eq!(count(&root, CAPTION), 0, "{how}: not back in the main window");
        assert!(!again, "{how}: focus is asked for once");
    }
}

#[test]
fn v4050_save_dialog_dragged_outside_saves_under_the_typed_name() {
    let mut rig = Rig::new("v4050save");
    rig.open();
    // Dropped inside, it stays an in-app dialog, where it was put.
    let to = only(&rig.idle().0, TITLE) + vec2(-150.0, 90.0);
    rig.drag_title(to);
    assert!(only(&rig.idle().0, TITLE).distance(to) < 2.0);
    assert!(rig.outside().is_empty());
    rig.drag_out();
    rig.type_name("first");
    // Asked for again: the same dialog comes forward, its name kept.
    let raised = rig.child.borrow().focused;
    let root = rig.click_root("Save as");
    assert_eq!((count(&root, CAPTION), count(&rig.outside(), CAPTION)), (0, 1), "still one");
    assert_eq!(rig.child.borrow().focused, raised + 1);
    assert_eq!(rig.app.save_draft, "first");
    assert!(!rig.file("first").exists(), "nothing is written before Save");
    let focus = rig.save();
    assert!(rig.app.status.starts_with("saved project \u{201c}first\u{201d}"), "{}", rig.app.status);
    rig.assert_closed(focus, "save");
    assert_eq!(project::load(&rig.file("first")).unwrap().name, "first");
    // It opens in the main window again, and Enter saves as well.
    rig.open();
    assert_eq!(rig.app.save_draft, "first");
    rig.drag_out();
    rig.type_name("second");
    let focus = rig.frame(vec![], key(Key::Enter)).1;
    rig.assert_closed(focus, "Enter");
    assert_eq!(rig.app.proj_name, "second");
    assert!(rig.file("second").is_file());
    rig.open();
}

#[test]
fn v4050_every_way_to_cancel_the_outside_save_dialog_writes_nothing() {
    let mut rig = Rig::new("v4050cancel");
    for how in ["window close", "window close during a click on Save", "Escape outside", "Escape in the main window"] {
        rig.open();
        rig.drag_out();
        rig.type_name("never");
        let focus = match how {
            "window close" => { rig.child.borrow_mut().close = true; rig.frame(vec![], vec![]).1 }
            "Escape outside" => rig.frame(vec![], key(Key::Escape)).1,
            "Escape in the main window" => rig.frame(key(Key::Escape), vec![]).1,
            _ => {
                let p = only(&rig.outside(), "Save");
                rig.frame(vec![], vec![moved(p), button(p, true)]);
                rig.child.borrow_mut().close = true;
                rig.frame(vec![], vec![button(p, false)]).1
            }
        };
        assert_eq!(rig.app.status, "save prompt closed \u{2014} nothing was written", "{how}");
        rig.assert_closed(focus, how);
        assert!(!rig.file("never").exists() && rig.app.proj_name.is_empty(), "{how}: nothing saved");
    }
    rig.open();
}

#[test]
fn v4050_the_overwrite_question_gets_the_focus_and_keeps_the_dialog() {
    let mut rig = Rig::new("v4050over");
    rig.app.do_save("taken");
    rig.app.proj_name = "mine".into();
    let before = std::fs::read(rig.file("taken")).unwrap();
    rig.app.metro_bpm = "77".into();
    rig.open();
    rig.drag_out();
    rig.type_name("taken");
    for answer in ["Cancel", "Overwrite"] {
        rig.child.borrow_mut().asking = true;
        assert!(rig.save(), "{answer}: the main window, which asks, gets the focus");
        assert_eq!(count(&rig.idle().0, QUESTION), 1);
        rig.frame(vec![], key(Key::Escape));
        assert_eq!((count(&rig.idle().0, QUESTION), count(&rig.outside(), CAPTION)), (1, 1), "both stay");
        rig.child.borrow_mut().asking = false;
        assert!(std::fs::read(rig.file("taken")).unwrap() == before, "{answer}: not written yet");
        if answer == "Cancel" {
            let root = rig.click_root(answer);
            assert_eq!((count(&root, QUESTION), count(&rig.outside(), CAPTION)), (0, 1), "the dialog waits for another name");
            assert!(std::fs::read(rig.file("taken")).unwrap() == before);
        } else {
            let p = only(&rig.idle().0, answer);
            rig.frame(vec![moved(p), button(p, true)], vec![]);
            let focus = rig.frame(vec![button(p, false)], vec![]).1;
            rig.assert_closed(focus, answer);
        }
    }
    assert_eq!(rig.app.proj_name, "taken");
    assert!(std::fs::read(rig.file("taken")).unwrap() != before, "overwritten");
}
