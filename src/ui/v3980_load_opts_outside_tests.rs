//! Drag the "Load project" chooser's real title bar out of the main window and
//! give the window it becomes its own pointer and keyboard input.
use super::tests::{headless_app, moved, test_time};
use super::*;
use egui::{Event, Key, Pos2, Rect, ViewportId, pos2, vec2};
use std::{cell::RefCell, rc::Rc};

const TITLE: &str = "Load project";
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
    dir: PathBuf,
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

fn escape() -> Vec<Event> {
    vec![Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]
}

/// How many choosers are in `v`: each asks its question once.
fn choosers(v: &[(String, Pos2)]) -> usize {
    v.iter().filter(|(t, _)| t.ends_with("what should be imported?")).count()
}

/// The one place `label` is painted.
fn only(v: &[(String, Pos2)], label: &str) -> Pos2 {
    let mut at = v.iter().filter(|(t, _)| t == label);
    let p = at.next().unwrap_or_else(|| panic!("no {label:?} in {v:?}")).1;
    assert!(at.next().is_none(), "one {label:?} in {v:?}");
    p
}

impl Rig {
    /// Projects "one" and "two" on disk: 90 bpm, track 1 at volume 40. The
    /// open project, "mine", is at 140 bpm and volume 77.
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
        let mut app = headless_app(tag);
        let dir = crate::paths::data_dir().join(format!("{tag}-projects"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        app.project_dir = dir.to_string_lossy().into_owned();
        app.trk_vol[0] = 40;
        app.set_bpm_box("90".into());
        for name in ["one", "two"] { app.do_save(name); }
        let mut rig = Rig { app, ctx, child, dir };
        rig.mine();
        rig.idle();
        rig
    }

    fn mine(&mut self) {
        self.app.proj_name = "mine".into();
        self.app.set_trk_vol(0, 77);
        self.app.set_bpm_box("140".into());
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
        assert!(!focus || !alive, "asked for only once the chooser is gone");
        (labels, focus)
    }

    fn idle(&mut self) -> (Vec<(String, Pos2)>, bool) {
        for _ in 0..3 { self.frame(vec![], vec![]); }
        self.frame(vec![], vec![])
    }

    /// Choose a project file: one chooser, in the middle of the main window,
    /// with everything ticked.
    fn open(&mut self, name: &str) {
        self.app.start_project_load(&crate::project::project_path(&self.dir, name));
        let root = self.idle().0;
        assert_eq!(choosers(&root), 1, "one chooser in the main window");
        assert!(self.child.borrow().labels.is_empty(), "no second copy outside");
        let x = only(&root, TITLE).x;
        assert!((x - SIZE.x * 0.5).abs() < 2.0, "opens in the middle, not at the last drop: {x}");
        assert!(self.app.load_sel == LoadSel::all());
    }

    fn drag_title(&mut self, to: Pos2) {
        let from = only(&self.idle().0, TITLE);
        self.frame(vec![moved(from), button(from, true)], vec![]);
        self.frame(vec![moved(to)], vec![]);
        self.frame(vec![button(to, false)], vec![]);
    }

    fn drag_out(&mut self) {
        self.drag_title(pos2(2060.0, 250.0));
        assert!(self.app.status.contains("moved to a separate window"), "{}", self.app.status);
        assert_eq!(choosers(&self.idle().0), 0, "the in-app copy is gone");
        let c = self.child.borrow();
        assert_eq!(choosers(&c.labels), 1, "one chooser outside");
        assert!(c.position.unwrap().x > 1620.0, "past the main window's right edge");
    }

    fn click_child(&mut self, label: &str) -> bool {
        let p = only(&self.child.borrow().labels, label);
        self.frame(vec![], vec![moved(p), button(p, true)]);
        self.frame(vec![], vec![button(p, false)]).1
    }

    /// The chooser is gone and the main window took the focus once. `focus`
    /// is from the frame that closed it.
    fn assert_closed(&mut self, focus: bool, how: &str) {
        let asked = (0..3).filter(|_| self.frame(vec![], vec![]).1).count() + focus as usize;
        assert_eq!(asked, 1, "{how}: focus returns to the main window");
        assert!(!self.app.show_load_opts && self.app.pending_proj.is_none(), "{how}: closed");
        assert!(self.child.borrow().labels.is_empty(), "{how}: window gone");
        let (root, again) = self.idle();
        assert_eq!(choosers(&root), 0, "{how}: not back in the main window");
        assert!(!again, "{how}: focus is asked for once");
    }
}

#[test]
fn v3980_load_options_dragged_outside_keep_their_choices() {
    let mut rig = Rig::new("v3980import");
    rig.open("one");
    // Dropped inside, it stays an in-app window, where it was put.
    let before = only(&rig.idle().0, TITLE);
    rig.drag_title(before + vec2(-150.0, 90.0));
    let root = rig.idle().0;
    assert!(only(&root, TITLE).distance(before + vec2(-150.0, 90.0)) < 2.0);
    assert!(rig.child.borrow().labels.is_empty());
    // One choice made here, one in the separate window.
    let tempo = only(&root, "Tempo, meter and grid");
    rig.frame(vec![moved(tempo), button(tempo, true)], vec![]);
    rig.frame(vec![button(tempo, false)], vec![]);
    assert!(!rig.app.load_sel.tempo);
    rig.drag_out();
    assert!(!rig.app.load_sel.tempo, "the choice came along");
    rig.click_child("Mixer levels (volume / gain / pan / on)");
    assert!(rig.app.load_sel == LoadSel { tempo: false, mixer: false, ..LoadSel::all() });
    assert_eq!(rig.app.proj_name, "mine", "nothing loads before Import");
    let focus = rig.click_child("Import");
    assert_eq!(rig.app.proj_name, "one");
    assert_eq!((rig.app.trk_vol[0], rig.app.metro_bpm.as_str()), (77, "140"), "both unticked parts stay as they were");
    rig.assert_closed(focus, "import");
    // Again with everything ticked, as the control for the two above.
    rig.mine();
    rig.open("one");
    rig.drag_out();
    let focus = rig.click_child("Import");
    assert_eq!((rig.app.trk_vol[0], rig.app.metro_bpm.as_str()), (40, "90"));
    rig.assert_closed(focus, "second import");
}

#[test]
fn v3980_every_way_to_cancel_the_outside_load_options_leaves_one_copy() {
    let mut rig = Rig::new("v3980cancel");
    for how in ["Cancel", "window close", "window close during a click on Import", "Escape outside", "Escape in the main window"] {
        rig.open("one");
        rig.drag_out();
        let focus = match how {
            "Cancel" => rig.click_child("Cancel"),
            "window close" => { rig.child.borrow_mut().close = true; rig.frame(vec![], vec![]).1 }
            "Escape outside" => rig.frame(vec![], escape()).1,
            "Escape in the main window" => rig.frame(escape(), vec![]).1,
            _ => {
                let p = only(&rig.child.borrow().labels, "Import");
                rig.frame(vec![], vec![moved(p), button(p, true)]);
                rig.child.borrow_mut().close = true;
                rig.frame(vec![], vec![button(p, false)]).1
            }
        };
        assert!(rig.app.status.contains("load cancelled"), "{how}: {}", rig.app.status);
        rig.assert_closed(focus, how);
        assert_eq!((rig.app.proj_name.as_str(), rig.app.trk_vol[0]), ("mine", 77), "{how}: nothing loaded");
    }
    // Choosing another file while it is outside asks about that one, once.
    rig.open("one");
    rig.drag_out();
    rig.open("two");
    assert!(rig.idle().0.iter().any(|(t, _)| t.starts_with("\u{201c}two\u{201d}")));
}
