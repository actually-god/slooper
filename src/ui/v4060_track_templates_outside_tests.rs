//! Drag the track template window's real title bar out of the main window and
//! give the window it becomes its own pointer and keyboard input.
use super::tests::{clear_canvas, headless_app, moved, test_time};
use super::*;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, ViewportId, pos2, vec2};
use std::{cell::RefCell, rc::Rc};

const NOTE: &str = "a template keeps the instrument";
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
    labels: Labels,
    /// Text that is cut off.
    cut: Vec<String>,
}

struct Rig {
    app: App,
    ctx: egui::Context,
    child: Rc<RefCell<Child>>,
}

/// Painted text, and which of it is cut off.
fn visible(mut out: egui::FullOutput) -> (Labels, Vec<String>) {
    out.textures_delta.clear();
    let (mut seen, mut cut) = (vec![], vec![]);
    for s in &out.shapes {
        let egui::Shape::Text(t) = &s.shape else { continue };
        let r = t.galley.rect.translate(t.pos.to_vec2());
        if s.clip_rect.contains(r.center()) { seen.push((t.galley.text().into(), r.center())); }
        if !s.clip_rect.contains_rect(r.shrink(0.5)) { cut.push(t.galley.text().into()); }
    }
    (seen, cut)
}

fn press(pos: Pos2, button: PointerButton, pressed: bool) -> Event {
    Event::PointerButton { pos, button, pressed, modifiers: Default::default() }
}

fn button(pos: Pos2, pressed: bool) -> Event {
    press(pos, PointerButton::Primary, pressed)
}

fn key(key: Key, repeat: bool, modifiers: Modifiers) -> Vec<Event> {
    vec![Event::Key { key, physical_key: None, pressed: true, repeat, modifiers }]
}

/// Escape pressed (or held: `repeat`) and let go. egui takes another press of
/// a key that is still down for a repeat.
fn escape(repeat: bool) -> Vec<Event> {
    let mut events = key(Key::Escape, repeat, Modifiers::NONE);
    events.push(Event::Key {
        key: Key::Escape, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE,
    });
    events
}

/// How many painted texts contain `label`.
fn count(v: &Labels, label: &str) -> usize {
    v.iter().filter(|(t, _)| t.contains(label)).count()
}

/// The one place exactly `label` is painted.
fn only(v: &Labels, label: &str) -> Pos2 {
    let hits: Vec<Pos2> = v.iter().filter(|(t, _)| t == label).map(|(_, p)| *p).collect();
    assert_eq!(hits.len(), 1, "one {label:?} in {v:?}");
    hits[0]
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
            assert_eq!(vp.builder.title.as_deref(), Some("TRACK TEMPLATES"));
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
            (c.labels, c.cut) = visible(ctx.run_ui(input, |ui| (vp.viewport_ui_cb)(ui)));
        });
        let mut app = headless_app(tag);
        clear_canvas(&mut app);
        app.show_master = false;
        let mut rig = Rig { app, ctx, child };
        rig.idle();
        rig
    }

    /// Run one frame. Returns the main window's labels and whether it was
    /// asked to take the focus.
    fn frame(&mut self, events: Vec<Event>, child: Vec<Event>) -> (Labels, bool) {
        let (id, alive) = {
            let mut c = self.child.borrow_mut();
            c.labels.clear();
            c.events = child;
            (c.id, c.alive)
        };
        let mut input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, SIZE)),
            events, time: Some(test_time()), ..Default::default()
        };
        input.viewports.entry(ViewportId::ROOT).or_default().inner_rect =
            Some(Rect::from_min_size(pos2(180.0, 60.0), SIZE));
        if let Some(id) = id.filter(|_| alive) {
            input.viewports.entry(id).or_default();
        }
        let app = &mut self.app;
        let out = self.ctx.run_ui(input, |ui| { app.handle_shortcuts(ui.ctx()); app.ui_root(ui); });
        let asked = |id: ViewportId| {
            out.viewport_output.get(&id).is_some_and(|v| v.commands.contains(&egui::ViewportCommand::Focus))
        };
        let focus = asked(ViewportId::ROOT);
        // KWin can drop the focus with a window that is still there.
        assert!(!focus || !alive, "asked for only once the template window is gone");
        let mut c = self.child.borrow_mut();
        c.focused += c.id.is_some_and(asked) as usize;
        c.alive = c.id.is_some_and(|id| out.viewport_output.contains_key(&id));
        drop(c);
        (visible(out).0, focus)
    }

    fn idle(&mut self) -> (Labels, bool) {
        for _ in 0..3 { self.frame(vec![], vec![]); }
        self.frame(vec![], vec![])
    }

    fn outside(&self) -> Labels {
        self.child.borrow().labels.clone()
    }

    /// Right-click the mixer strip of `track` and pick "Track templates".
    fn pick_from_strip(&mut self, track: &str) -> Labels {
        let root = self.idle().0;
        let p = root.iter().find(|(t, p)| t == track && p.x > 1000.0).expect("mixer strip").1;
        self.frame(vec![moved(p), press(p, PointerButton::Secondary, true)], vec![]);
        self.frame(vec![press(p, PointerButton::Secondary, false)], vec![]);
        let p = only(&self.idle().0, "Track templates\u{2026}");
        self.frame(vec![moved(p), button(p, true)], vec![]);
        self.frame(vec![button(p, false)], vec![]);
        self.idle().0
    }

    /// One template window, in the main window. Returns its title's place.
    fn open(&mut self) -> Pos2 {
        let root = self.pick_from_strip("Track 1");
        assert_eq!(count(&root, NOTE), 1, "one window in the main window");
        assert!(self.outside().is_empty(), "no second copy outside");
        only(&root, "TRACK TEMPLATES")
    }

    fn drag_title(&mut self, to: Pos2) {
        let from = only(&self.idle().0, "TRACK TEMPLATES");
        self.frame(vec![moved(from), button(from, true)], vec![]);
        self.frame(vec![moved(to)], vec![]);
        self.frame(vec![button(to, false)], vec![]);
    }

    fn drag_out(&mut self) {
        self.drag_title(pos2(2060.0, 250.0));
        assert_eq!(self.app.status, "track templates: moved to a separate window");
        self.one_outside("Track 1");
        let x = self.child.borrow().position.unwrap().x;
        assert!(x > 180.0 + SIZE.x, "past the main window's right edge: {x}");
    }

    /// The only template window is outside, and it is for `track`.
    fn one_outside(&mut self, track: &str) {
        assert_eq!(count(&self.idle().0, NOTE), 0, "no copy in the main window");
        let out = self.outside();
        assert_eq!((count(&out, NOTE), count(&out, &format!("{track} - a template"))), (1, 1), "{out:?}");
    }

    fn click(&mut self, label: &str) {
        let p = only(&self.outside(), label);
        self.frame(vec![], vec![moved(p), button(p, true)]);
        self.frame(vec![], vec![button(p, false)]);
        self.idle();
    }

    fn type_text(&mut self, text: &str) {
        self.frame(vec![], vec![Event::Text(text.into())]);
        self.idle();
    }

    /// The window is gone and the main window took the focus once. `focus`
    /// is from the frame that closed it.
    fn assert_closed(&mut self, focus: bool, how: &str) {
        let asked = (0..3).filter(|_| self.frame(vec![], vec![]).1).count() + focus as usize;
        assert_eq!(asked, 1, "{how}: focus returns to the main window");
        assert!(!self.app.show_tpl, "{how}: closed");
        let (root, again) = self.idle();
        assert!(self.outside().is_empty(), "{how}: window gone");
        assert_eq!(count(&root, NOTE), 0, "{how}: not back in the main window");
        assert!(!again, "{how}: focus is asked for once");
    }
}

#[test]
fn v4060_templates_dragged_outside_save_find_load_undo_and_delete() {
    let mut rig = Rig::new("v4060use");
    rig.app.set_trk_vol(0, 90);
    let first = rig.open();
    // Dropped inside, it stays an in-app window.
    rig.drag_title(pos2(500.0, 430.0));
    let put = only(&rig.idle().0, "TRACK TEMPLATES");
    assert!(put.distance(pos2(500.0, 430.0)) < 2.0 && put.distance(first) > 20.0, "{first:?} {put:?}");
    assert!(rig.outside().is_empty());

    // A name begun in the main window is finished and saved outside.
    rig.app.tpl_name = "Warm".into();
    rig.drag_out();
    rig.click("Warm");
    rig.frame(vec![], key(Key::End, false, Modifiers::NONE));
    rig.type_text(" Hall");
    rig.click("save");
    assert_eq!(rig.app.status, "track template saved: Warm-Hall");
    rig.app.set_trk_vol(0, 40);
    rig.app.tpl_name = "Dry".into();
    rig.idle();
    rig.click("save");
    assert_eq!(App::track_template_list(), ["Dry", "Warm-Hall"]);

    // Find one by name and load it.
    rig.click("templates");
    rig.type_text("hall");
    rig.click("Warm-Hall");
    assert_eq!(rig.app.trk_vol[0], 90, "{}", rig.app.status);
    assert!(rig.app.status.contains("loaded onto track 1"), "{}", rig.app.status);
    // The load is undone and redone from the same window, one step a press.
    let steps = rig.app.hist.undo_len();
    rig.frame(vec![], key(Key::Z, false, Modifiers::COMMAND));
    assert_eq!((rig.app.trk_vol[0], rig.app.hist.undo_len()), (40, steps - 1), "{}", rig.app.status);
    rig.frame(vec![], key(Key::Z, false, Modifiers::COMMAND | Modifiers::SHIFT));
    assert_eq!((rig.app.trk_vol[0], rig.app.hist.undo_len()), (90, steps), "{}", rig.app.status);
    // Not while the name box has the keyboard: it has its own undo.
    rig.click("Dry");
    rig.frame(vec![], key(Key::Z, false, Modifiers::COMMAND));
    assert_eq!(rig.app.trk_vol[0], 90, "{}", rig.app.status);

    // Another strip's menu entry points the same window at that track.
    let raised = rig.child.borrow().focused;
    assert_ne!(rig.app.trk_vol[1], 40);
    rig.pick_from_strip("Track 2");
    rig.one_outside("Track 2");
    assert_eq!(rig.child.borrow().focused, raised + 1, "brought forward");
    assert_eq!(rig.app.tpl_name, "Track 2");
    rig.click("templates");
    rig.click("Dry");
    assert_eq!((rig.app.trk_vol[0], rig.app.trk_vol[1]), (90, 40), "{}", rig.app.status);

    rig.app.tpl_name = "Dry".into();
    rig.idle();
    rig.click("templates");
    rig.click("delete template");
    assert_eq!(App::track_template_list(), ["Warm-Hall"], "{}", rig.app.status);

    rig.child.borrow_mut().close = true;
    let focus = rig.frame(vec![], vec![]).1;
    rig.assert_closed(focus, "window close");
    // It opens again where it was picked up.
    let again = rig.open();
    assert!(again.distance(put) < 2.0, "{again:?} {put:?}");
}

#[test]
fn v4060_every_way_to_close_the_outside_templates_leaves_one_copy() {
    let mut rig = Rig::new("v4060close");
    rig.app.tpl_name = "one".into();
    rig.app.track_template_save(0);
    for how in ["window close", "Escape outside", "Escape in the main window"] {
        rig.open();
        rig.drag_out();
        // Escape closes only the open list, also held down.
        rig.click("templates");
        only(&rig.outside(), "delete template");
        rig.frame(vec![], key(Key::Escape, false, Modifiers::NONE));
        rig.frame(vec![], escape(true));
        rig.one_outside("Track 1");
        assert_eq!(count(&rig.outside(), "delete template"), 0, "{how}: list closed");
        let focus = match how {
            "window close" => { rig.child.borrow_mut().close = true; rig.frame(vec![], vec![]).1 }
            "Escape outside" => rig.frame(vec![], escape(false)).1,
            _ => rig.frame(escape(false), vec![]).1,
        };
        rig.assert_closed(focus, how);
    }
    rig.open();
}

/// The question is in the main window, so the keys are for it alone.
#[test]
fn v4060_the_outside_templates_leave_their_keys_to_an_open_question() {
    let mut rig = Rig::new("v4060ask");
    rig.app.tpl_name = "one".into();
    rig.app.track_template_save(0);
    rig.app.set_trk_vol(0, 33);
    rig.open();
    rig.drag_out();
    rig.click("templates");
    rig.click("one");
    let (vol, steps) = (rig.app.trk_vol[0], rig.app.hist.undo_len());
    assert!(vol != 33 && steps > 0, "{}", rig.app.status);
    let file = rig.app.rack[0].files[0].path.to_string_lossy().into_owned();
    rig.app.request_rack_delete(&file);
    rig.idle();
    for keys in [escape(false), key(Key::Z, false, Modifiers::COMMAND)] {
        rig.frame(vec![], keys);
        assert!(rig.app.show_tpl && rig.app.pending_confirm.is_some(), "{}", rig.app.status);
        assert_eq!((rig.app.trk_vol[0], rig.app.hist.undo_len()), (vol, steps), "{}", rig.app.status);
    }
}

/// In the main window it grows with its text, and its list may hang over the
/// edge. Outside neither can.
#[test]
fn v4060_the_outside_templates_have_room_for_their_list() {
    let mut rig = Rig::new("v4060room");
    rig.open();
    rig.drag_out();
    only(&rig.outside(), "no saved templates yet");
    rig.app.arr.set_track_name(0, "Lead vocal double tracked through the old ribbon mic");
    rig.idle();
    assert_eq!(rig.child.borrow().cut, Vec::<String>::new());
    for i in 0..30 {
        rig.app.tpl_name = format!("take {i:02}");
        rig.app.track_template_save(0);
    }
    rig.idle();
    rig.click("templates");
    let out = rig.outside();
    assert!(count(&out, "take-") >= 6, "{out:?}");
}
