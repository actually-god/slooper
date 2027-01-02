//! Exercise the real title carry and the child UI, including two simultaneous
//! immediate viewports. Only the desktop is simulated.
use super::tests::{clear_canvas, headless_app, moved, test_time, v74_host_entry};
use super::*;
use egui::{Event, Key, Modifiers, Pos2, Rect, ViewportId, pos2, vec2};
use std::{cell::RefCell, rc::Rc};

type Text = Vec<(String, Pos2)>;

#[derive(Default)]
pub(super) struct Desktop {
    input: HashMap<ViewportId, Vec<Event>>,
    pub windows: HashMap<ViewportId, Text>,
    /// What each window painted, the main one included.
    pub shapes: HashMap<ViewportId, Vec<egui::epaint::ClippedShape>>,
    pub close: Option<ViewportId>,
}

fn visible(shapes: &[egui::epaint::ClippedShape]) -> Text {
    shapes.iter().filter_map(|s| {
        let egui::Shape::Text(t) = &s.shape else { return None };
        let p = t.pos + t.galley.rect.center().to_vec2();
        s.clip_rect.contains(p).then(|| (t.galley.text().into(), p))
    }).collect()
}

pub(super) fn button(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }
}
/// Also drives the primary panels (v4140).
pub(super) struct Rig {
    pub app: App,
    ctx: egui::Context,
    pub desktop: Rc<RefCell<Desktop>>,
    pub root: Text,
    /// How often the main window was asked to take the keyboard.
    pub focused: usize,
}

impl Rig {
    pub fn new(tag: &str) -> Self {
        let mut app = headless_app(tag);
        clear_canvas(&mut app);
        app.n_tracks = 2;
        app.show_mixer = false;
        app.show_master = false;
        app.vst_scanned = true;
        let ctx = egui::Context::default();
        ctx.set_embed_viewports(false);
        ctx.global_style_mut(|s| s.animation_time = 0.0);
        let desktop = Rc::new(RefCell::new(Desktop::default()));
        let display = desktop.clone();
        egui::Context::set_immediate_viewport_renderer(move |ctx, mut vp| {
            let id = vp.ids.this;
            assert_eq!(vp.ids.parent, ViewportId::ROOT);
            let mut d = display.borrow_mut();
            assert!(vp.builder.position.is_some_and(|p| p.x > 1440.0), "{id:?} outside root");
            let size = vec2(1050.0, 820.0);
            let mut input = egui::RawInput {
                viewport_id: id, time: Some(test_time()),
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                events: d.input.remove(&id).unwrap_or_default(), ..Default::default()
            };
            let info = input.viewports.entry(id).or_default();
            info.parent = Some(vp.ids.parent);
            info.inner_rect = Some(Rect::from_min_size(pos2(-1200.0, 50.0), size));
            if d.close == Some(id) { info.events.push(egui::ViewportEvent::Close); }
            let mut out = ctx.run_ui(input, |ui| (vp.viewport_ui_cb)(ui));
            out.textures_delta.clear();
            d.windows.insert(id, visible(&out.shapes));
            d.shapes.insert(id, out.shapes);
        });
        let mut rig = Self { app, ctx, desktop, root: vec![], focused: 0 };
        rig.settle();
        rig
    }

    pub fn frame(&mut self, id: ViewportId, events: Vec<Event>) {
        let mut d = self.desktop.borrow_mut();
        d.windows.clear();
        d.shapes.clear();
        d.input.insert(id, events);
        let size = vec2(1440.0, 853.0);
        let mut input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)), time: Some(test_time()),
            events: d.input.remove(&ViewportId::ROOT).unwrap_or_default(), ..Default::default()
        };
        drop(d);
        input.viewports.entry(ViewportId::ROOT).or_default().inner_rect =
            Some(Rect::from_min_size(pos2(100.0, 50.0), size));
        let mut out = self.ctx.run_ui(input, |ui| {
            self.app.handle_shortcuts(ui.ctx());
            self.app.ui_root(ui);
        });
        out.textures_delta.clear();
        self.focused += out.viewport_output[&ViewportId::ROOT].commands.contains(&egui::ViewportCommand::Focus) as usize;
        self.root = visible(&out.shapes);
        self.desktop.borrow_mut().shapes.insert(ViewportId::ROOT, out.shapes);
    }

    pub fn settle(&mut self) {
        for _ in 0..4 { self.frame(ViewportId::ROOT, vec![]); }
    }

    fn detach(&mut self, kind: DynKind) -> ViewportId {
        self.carry_out(&kind.key())
    }

    /// Drag the window `key` out of the main one by its title.
    pub fn carry_out(&mut self, key: &str) -> ViewportId {
        self.settle();
        let before = self.desktop.borrow().windows.keys().copied().collect::<Vec<_>>();
        let idx = win_slot(&self.app, key).expect("registered owner");
        let dock = is_docked(&self.app, idx);
        let [x, y, w, _] = if dock { self.app.dock_rects[idx] } else { win_rect(&self.app, idx) };
        let from = pos2(x + w * 0.4, y + WIN_HEAD_H * 0.5);
        let to = pos2(2200.0, 180.0);
        self.frame(ViewportId::ROOT, vec![moved(from), button(from, true)]);
        self.frame(ViewportId::ROOT, vec![moved(to)]);
        assert_eq!(self.app.free_drag.map(|d| d.0), Some(idx), "{key} title at {from:?}");
        self.frame(ViewportId::ROOT, vec![button(to, false)]);
        self.settle();
        let d = self.desktop.borrow();
        assert_eq!(d.windows.len(), before.len() + 1, "{key}: one new native child");
        assert!(before.iter().all(|id| d.windows.contains_key(id)));
        let id = *d.windows.keys().find(|i| !before.contains(i)).unwrap();
        assert_eq!(d.windows[&id].iter().filter(|(t, _)| t == "dock").count(), 1);
        assert!(self.app.win_float_layers[idx].is_none());
        assert!(!is_docked(&self.app, idx));
        assert!(win_rect(&self.app, idx)[0] < 1440.0);
        id
    }

    pub fn at(&self, id: ViewportId, label: &str) -> Pos2 {
        let d = self.desktop.borrow();
        let text = &d.windows[&id];
        text.iter().find(|(t, _)| t.trim() == label).unwrap_or_else(|| panic!("{label} in {text:?}")).1
    }

    pub fn click(&mut self, id: ViewportId, p: Pos2) {
        self.frame(id, vec![moved(p), button(p, true)]);
        self.frame(id, vec![button(p, false)]);
        self.settle();
    }

    pub fn key(&mut self, id: ViewportId, key: Key, modifiers: Modifiers) {
        for pressed in [true, false] {
            self.frame(id, vec![Event::ModifiersChanged(modifiers), Event::Key {
                key, physical_key: None, pressed, repeat: false, modifiers,
            }]);
        }
    }

    fn type_in(&mut self, id: ViewportId, hint: &str, text: &str) {
        self.click(id, self.at(id, hint));
        self.frame(id, vec![Event::ModifiersChanged(Modifiers::NONE), Event::Text(text.into())]);
        self.settle();
        self.at(id, text);
    }

    fn dock(&mut self, id: ViewportId, kind: DynKind) {
        self.click(id, self.at(id, "dock"));
        self.returned(id, &kind.key());
    }

    pub fn returned(&self, id: ViewportId, key: &str) {
        assert!(!self.desktop.borrow().windows.contains_key(&id));
        let idx = win_slot(&self.app, key).unwrap();
        assert!(is_docked(&self.app, idx) && win_visible(&self.app, idx));
        assert!(self.app.dock_rects[idx][2] > 8.0);
    }
}

#[test]
fn v3920_roll_owns_drag_wheel_and_keys_outside_then_returns_unsaved_notes() {
    let mut r = Rig::new("v3920roll");
    r.app.roll_open_or_retarget(None);
    let id = r.detach(DynKind::Roll);
    let roll = r.app.piano_roll.as_ref().unwrap();
    let before = roll.px_per_beat;
    let cv = roll.canvas_rect.unwrap();
    let p = pos2(cv.left() + 118.0, cv.center().y);
    r.frame(id, vec![moved(p), Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line, delta: vec2(0.0, 1.0),
        phase: egui::TouchPhase::Move, modifiers: Modifiers::CTRL,
    }]);
    assert!(r.app.piano_roll.as_ref().unwrap().px_per_beat > before);
    let end = p + vec2(90.0, 0.0);
    for ev in [button(p, true), moved(p.lerp(end, 0.5)), moved(end), button(end, false)] {
        r.frame(id, vec![ev]);
    }
    r.settle();
    let roll = r.app.piano_roll.as_ref().unwrap();
    assert_eq!(roll.pat.notes.len(), 1);
    let pitch = roll.pat.notes[0].note;
    r.key(id, Key::A, Modifiers::COMMAND);
    r.key(id, Key::PageUp, Modifiers::NONE);
    r.dock(id, DynKind::Roll);
    let roll = r.app.piano_roll.as_ref().unwrap();
    assert!(roll.changed);
    assert_eq!(roll.pat.notes[0].note, pitch + 12);
}

#[test]
fn v3920_auto_child_adds_node_and_returns_on_os_close() {
    let mut r = Rig::new("v3920auto");
    r.app.open_auto_editor(None);
    let id = r.detach(DynKind::Auto);
    let p = r.app.auto_canvas_rect.unwrap().center();
    let n = r.app.auto_edit.as_ref().unwrap().nodes.len();
    r.click(id, p);
    assert_eq!(r.app.auto_edit.as_ref().unwrap().nodes.len(), n + 1);
    let pt = r.app.auto_edit_pts[1].1;
    // The same coordinates in the root are not over a node.
    r.frame(ViewportId::ROOT, vec![moved(pt)]);
    r.key(ViewportId::ROOT, Key::Delete, Modifiers::NONE);
    assert_eq!(r.app.auto_edit.as_ref().unwrap().nodes.len(), n + 1, "root deleted a child node");
    r.frame(id, vec![moved(pt), Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line, delta: vec2(0.0, 1.0),
        phase: egui::TouchPhase::Move, modifiers: Modifiers::NONE,
    }]);
    r.desktop.borrow_mut().close = Some(id);
    r.settle();
    r.returned(id, &DynKind::Auto.key());
    let ed = r.app.auto_edit.as_ref().unwrap();
    assert!(ed.changed);
    assert_eq!(ed.nodes.len(), n + 1);
    assert_eq!(ed.nodes[1].c, 0.1);
}

#[test]
fn v3920_master_from_dock() {
    let mut r = Rig::new("v3920master");
    r.app.show_master = true;
    let id = r.detach(DynKind::Master);
    assert!(!r.root.iter().any(|(t, _)| t == "reset I"));
    r.click(id, r.at(id, "reset I"));
    assert!(r.app.status.contains("loudness + clip LED reset"));
    r.dock(id, DynKind::Master);
    assert_eq!(r.root.iter().filter(|(t, _)| t == "reset I").count(), 1);
}

#[test]
fn v3920_drum_step() {
    let mut r = Rig::new("v3920drums");
    r.app.show_drums = true;
    let id = r.detach(DynKind::Drums);
    let p = r.app.drum_probe[0].2.center();
    r.click(id, p);
    assert!(r.app.drum.grid[0][0] > 0);
    r.key(ViewportId::ROOT, Key::Delete, Modifiers::NONE);
    assert!(r.app.drum.grid[0][0] > 0, "root deleted a child step");
    r.key(id, Key::Delete, Modifiers::NONE);
    assert_eq!(r.app.drum.grid[0][0], 0);
    r.click(id, p);
    r.dock(id, DynKind::Drums);
    assert!(r.app.drum.grid[0][0] > 0);
}

#[test]
fn v3920_two_piano_editors_keep_their_own_names_and_viewports() {
    let mut r = Rig::new("v3920pair");
    let mut ids = vec![];
    for t in 0..2 {
        r.app.set_track_synth_stem(t, "piano");
        r.app.open_synth_window(t);
        ids.push(r.detach(DynKind::Synth(t)));
    }
    r.type_in(ids[1], "preset name", "warm");
    r.type_in(ids[0], "preset name", "cool");
    r.dock(ids[0], DynKind::Synth(0));
    r.at(ids[1], "warm");
    r.dock(ids[1], DynKind::Synth(1));
    assert_eq!(r.app.synth_window(0).unwrap().preset_name, "cool");
    assert_eq!(r.app.synth_window(1).unwrap().preset_name, "warm");
}

#[test]
fn v3920_script_fx_editor() {
    let mut r = Rig::new("v3920fx");
    r.app.add_fx_script(0, "overdrive");
    r.app.open_fx_editor(0, 0);
    let id = r.detach(DynKind::Fx(0, 0));
    r.type_in(id, "new preset name", "drive test");
    r.dock(id, DynKind::Fx(0, 0));
    assert!(r.root.iter().any(|(t, _)| t == "drive test"));
}

#[test]
fn v3920_params_filter() {
    let mut r = Rig::new("v3920params");
    r.app.track_synth_inst[0] = Some(Arc::new(SynthHandle::Vst(v74_host_entry())));
    let target = GuiTarget::Synth(0);
    r.app.open_params_window(target);
    let kind = DynKind::Params(Some(target));
    let id = r.detach(kind);
    r.at(id, "V74mode");
    r.type_in(id, "parameter name", "hz");
    r.at(id, "V74hz");
    assert!(!r.desktop.borrow().windows[&id].iter().any(|(t, _)| t == "V74mode"));
    r.dock(id, kind);
    assert_eq!(r.app.params_wins[0].filter, "hz");
}

fn search(kind: DynKind) {
    let mut r = Rig::new(&format!("v3920{kind:?}"));
    if kind == DynKind::Chain(0) { r.app.open_chain_window(0); } else { r.app.synth_pick = Some(0); }
    let id = r.detach(kind);
    r.key(id, Key::F, Modifiers::COMMAND);
    r.type_in(id, "name or type", "zebra");
    assert!(r.app.rack_search.is_none());
    r.dock(id, kind);
    assert!(r.root.iter().any(|(t, _)| t == "zebra"));
}

#[test]
fn v3920_chain_search() { search(DynKind::Chain(0)); }

#[test]
fn v3920_synth_picker_search() { search(DynKind::Synths(0)); }
