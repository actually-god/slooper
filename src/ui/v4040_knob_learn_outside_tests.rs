//! Drag the knob wizard's real title bar out of the main window and give the
//! window it becomes its own pointer and keyboard input.
use super::tests::{dock_settings, headless_app, moved, test_time};
use super::*;
use egui::{Event, Key, Modifiers, Pos2, Rect, ViewportId, pos2, vec2};
use std::{cell::RefCell, rc::Rc};

// Tall enough for the whole bindings section.
const SIZE: egui::Vec2 = vec2(1440.0, 1500.0);
const SUBJECT: &str = "Bind knob: master volume (knob)";
/// What the master volume row was bound to before.
const OLD: MidiBind = MidiBind { ty: 1, ch: 4, d1: 21 };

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

fn button(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }
}

/// A key pressed and let go.
fn tap(key: Key) -> Vec<Event> {
    [true, false].map(|pressed| Event::Key {
        key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE,
    }).into()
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
            assert_eq!(vp.builder.title.as_deref(), Some("Learn knob"));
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
        dock_settings(&mut app);
        app.sett_filter = "midi".into();
        let mut rig = Rig { app, ctx, child };
        rig.idle();
        rig
    }

    /// Run one frame. Returns the main window's labels and whether it was
    /// asked to take the focus.
    fn frame(&mut self, events: Vec<Event>, child: Vec<Event>) -> (Labels, bool) {
        let (alive, id) = {
            let mut c = self.child.borrow_mut();
            c.labels.clear();
            c.events = child;
            (c.alive, c.id)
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
        let focus = out.viewport_output[&ViewportId::ROOT].commands.contains(&egui::ViewportCommand::Focus);
        // KWin can drop the focus with a window that is still there.
        assert!(!focus || !alive, "asked for only once the wizard's window is gone");
        let mut c = self.child.borrow_mut();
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

    fn press(&mut self, label: &str) -> Labels {
        let p = only(&self.idle().0, label);
        self.frame(vec![moved(p), button(p, true)], vec![]);
        self.frame(vec![button(p, false)], vec![]);
        self.idle().0
    }

    /// Open it from the master volume row's MIDI cell, in the main window.
    fn open(&mut self) {
        let slot = self.slot();
        self.app.midi_binds[slot] = Some(OLD);
        self.app.knob_cal[slot] = None;
        let root = self.press(&OLD.axis_label());
        assert_eq!((count(&root, "Learn knob"), count(&root, SUBJECT)), (1, 1), "one in the main window");
        assert!((only(&root, "Learn knob").x - SIZE.x * 0.5).abs() < 2.0, "opens centered");
        assert!(self.outside().is_empty(), "no second copy outside");
    }

    fn slot(&self) -> usize {
        MidiAction::idx(MidiAction::VolMaster)
    }

    fn drag_title(&mut self, to: Pos2) {
        let from = only(&self.idle().0, "Learn knob");
        self.frame(vec![moved(from), button(from, true)], vec![]);
        self.frame(vec![moved(to)], vec![]);
        self.frame(vec![button(to, false)], vec![]);
    }

    fn drag_out(&mut self, subject: &str) {
        self.drag_title(pos2(2060.0, 250.0));
        assert_eq!(self.app.status, "knob learn: moved to a separate window");
        assert_eq!(count(&self.idle().0, subject), 0, "the in-app copy is gone");
        assert_eq!(count(&self.outside(), subject), 1, "one window outside");
        let x = self.child.borrow().position.unwrap().x;
        assert!(x > 180.0 + SIZE.x, "past the main window's right edge: {x}");
    }

    /// Click `label` outside. Returns whether the main window was asked to
    /// take the focus in that frame.
    fn click(&mut self, label: &str) -> bool {
        let p = only(&self.outside(), label);
        self.frame(vec![], vec![moved(p), button(p, true)]);
        let focus = self.frame(vec![], vec![button(p, false)]).1;
        if self.app.knob_learn.is_some() { self.idle(); }
        focus
    }

    /// The controller moves: controller number 7, on MIDI channel `ch`.
    fn cc(&mut self, ch: u8, v: u8) {
        self.app.handle_evt(crate::audio::Evt::Midi(crate::audio::RawMidiMsg { bytes: vec![0xB0 | ch, 7, v] }));
        self.idle();
    }

    fn fits(&self, step: &str) {
        let c = self.child.borrow();
        assert!(c.cut.is_empty(), "{step}: cut off {:?}", c.cut);
        only(&c.labels, "Cancel");
    }

    /// The window is gone and the main window took the focus once. `focus`
    /// is from the frame that closed it.
    fn assert_closed(&mut self, focus: bool, how: &str) {
        let asked = (0..3).filter(|_| self.frame(vec![], vec![]).1).count() + focus as usize;
        assert_eq!(asked, 1, "{how}: focus returns to the main window");
        assert!(self.app.knob_learn.is_none(), "{how}: closed");
        let (root, again) = self.idle();
        assert!(self.outside().is_empty(), "{how}: window gone");
        assert_eq!(count(&root, "Learn knob"), 0, "{how}: not back in the main window");
        assert!(!again, "{how}: focus is asked for once");
    }
}

#[test]
fn v4040_knob_wizard_dragged_outside_finishes_the_capture_it_started() {
    let mut rig = Rig::new("v4040learn");
    rig.open();
    // Dropped inside, it stays an in-app window.
    rig.drag_title(pos2(500.0, 430.0));
    assert!(only(&rig.idle().0, "Learn knob").distance(pos2(500.0, 430.0)) < 2.0);
    assert!(rig.outside().is_empty());
    // The axis is found here, the rest happens in the separate window.
    rig.cc(2, 64);
    let axis = rig.app.knob_learn.as_ref().unwrap().bind.axis_label();
    rig.drag_out(SUBJECT);
    rig.fits("axis");
    only(&rig.outside(), &format!("1. Axis found: {axis}"));
    assert_eq!(count(&rig.idle().0, "learning knob\u{2026}"), 1, "its row still waits for it");
    rig.click("Lock axis");
    rig.cc(5, 1);
    assert!(rig.app.status.contains("min and max must use the axis"), "{}", rig.app.status);
    rig.cc(2, 9);
    rig.fits("minimum");
    only(&rig.outside(), "minimum raw value: 9");
    rig.click("Lock min");
    // Turned the other way: the longest step.
    rig.cc(2, 3);
    rig.fits("maximum, inverted");
    rig.cc(2, 118);
    rig.fits("maximum");
    // Keys pressed in the main window still do nothing behind it.
    rig.frame(tap(Key::Space), vec![]);
    assert!(!rig.app.backend.engine.transport_on());
    let focus = rig.click("Finish");
    rig.assert_closed(focus, "finish");
    let slot = rig.slot();
    assert_eq!(rig.app.midi_binds[slot], Some(MidiBind { ty: 1, ch: 2, d1: 7 }));
    let cal = rig.app.knob_cal[slot].unwrap();
    assert_eq!((cal.lo, cal.hi), (9, 118));
    rig.open();
}

/// A wizard for a project value names and binds that value outside too, and
/// a second one is refused while it is out.
#[test]
fn v4040_value_capture_outside_binds_its_own_target_once() {
    let mut rig = Rig::new("v4040value");
    rig.app.show_settings = false;
    rig.app.vb_target = Some(crate::automation::TARGET_TRACK_VOL.into());
    rig.app.open_auto_editor(None);
    let subject = "Bind knob: track volume";
    let root = rig.press("bind knob\u{2026}");
    assert_eq!(count(&root, subject), 1, "{} {:?}", rig.app.status, root.iter().filter(|(t, _)| t.contains("ind")).collect::<Vec<_>>());
    rig.drag_out(subject);
    rig.fits("first step");
    rig.cc(2, 64);
    rig.click("Restart");
    only(&rig.outside(), subject);
    rig.cc(2, 0);
    rig.click("Lock axis");
    rig.click("Lock min");
    let root = rig.press("bind knob\u{2026}");
    assert!(rig.app.status.contains("already in progress"), "{}", rig.app.status);
    assert_eq!((count(&root, subject), count(&rig.outside(), subject)), (0, 1), "still one");
    rig.cc(2, 127);
    let focus = rig.click("Finish");
    rig.assert_closed(focus, "finish");
    assert_eq!(rig.app.value_binds.len(), 1);
    let b = &rig.app.value_binds[0];
    assert_eq!((b.target.as_str(), b.bind, b.lo, b.hi),
        (crate::automation::TARGET_TRACK_VOL, MidiBind { ty: 1, ch: 2, d1: 7 }, 0, 127));
    assert!(rig.app.midi_binds[0].is_none(), "no action was bound");
}

#[test]
fn v4040_every_way_to_close_the_outside_wizard_leaves_one_copy() {
    let mut rig = Rig::new("v4040close");
    let slot = rig.slot();
    for how in [
        "window close", "window close during a click on Finish", "Cancel", "Escape outside",
        "Escape in the main window", "the row's cell", "Delete outside",
    ] {
        rig.open();
        rig.cc(2, 10);
        rig.drag_out(SUBJECT);
        let focus = match how {
            "window close" => { rig.child.borrow_mut().close = true; rig.frame(vec![], vec![]).1 }
            "Cancel" => rig.click("Cancel"),
            "Escape outside" => rig.frame(vec![], tap(Key::Escape)).1,
            "Delete outside" => rig.frame(vec![], tap(Key::Delete)).1,
            "Escape in the main window" => rig.frame(tap(Key::Escape), vec![]).1,
            "the row's cell" => {
                let p = only(&rig.idle().0, "learning knob\u{2026}");
                rig.frame(vec![moved(p), button(p, true)], vec![]);
                rig.frame(vec![button(p, false)], vec![]).1
            }
            _ => {
                rig.click("Lock axis");
                rig.click("Lock min");
                rig.cc(2, 90);
                let p = only(&rig.outside(), "Finish");
                rig.frame(vec![], vec![moved(p), button(p, true)]);
                rig.child.borrow_mut().close = true;
                rig.frame(vec![], vec![button(p, false)]).1
            }
        };
        let delete = how == "Delete outside";
        let said = if delete { "cleared knob binding" } else { "cancelled" };
        assert!(rig.app.status.contains(said), "{how}: {}", rig.app.status);
        assert_eq!(rig.app.midi_binds[slot], (!delete).then_some(OLD), "{how}");
        rig.assert_closed(focus, how);
    }
    rig.open();
}
