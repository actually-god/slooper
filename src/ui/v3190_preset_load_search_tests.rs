//! v3190 (card t_ab303d0e): the load dropdown of the preset bar has the shared
//! search box. Pins drive the five windows that draw the bar through `ui_root`,
//! with the app's own key handling.
use super::tests::{headless_app, moved, test_time, v74_host_entry};
use super::*;
use crate::vsthost::StageEntry;

/// As the list sorts them. "ROOM" matches only the last one.
const NAMES: [&str; 4] = ["Bright", "Deep", "Warm-Hall", "Warm-Room"];

/// One window with a preset bar.
struct Bar {
    /// Text of the closed dropdown, and its width.
    load: &'static str,
    width: f32,
    /// Hint of the empty name box, and its text.
    hint: &'static str,
    name: fn(&mut App) -> &mut String,
    /// The button under the rows.
    delete: Option<&'static str>,
}

pub(super) struct Rig {
    pub(super) app: App,
    pub(super) ctx: egui::Context,
    /// Width of the plain dropdown drawn to compare with.
    pub(super) plain: f32,
    /// Visible texts of the last frame.
    pub(super) texts: Vec<(String, egui::Rect)>,
    /// Those of them in an open list, from top to bottom.
    pub(super) list: Vec<(String, egui::Rect)>,
    /// Filled boxes of the last frame.
    boxes: Vec<egui::Rect>,
    /// Label and centre of the buttons of the last frame, after `click_icon`
    /// turned accessibility on.
    buttons: Vec<(String, egui::Pos2)>,
}

impl Rig {
    pub(super) fn new(tag: &str) -> Self {
        let mut app = headless_app(tag);
        app.show_rack = false;
        app.show_mixer = false;
        app.show_master = false;
        let ctx = egui::Context::default();
        ctx.global_style_mut(|s| s.animation_time = 0.0);
        let mut rig = Self { app, ctx, plain: 100.0, texts: vec![], list: vec![], boxes: vec![], buttons: vec![] };
        rig.step(vec![]);
        rig
    }

    /// The window of a built-in synth on track 1, large enough for its bar.
    pub(super) fn synth(tag: &str, stem: &str) -> Self {
        let mut rig = Self::new(tag);
        rig.app.set_track_synth_stem(0, stem);
        assert!(rig.app.track_synth_inst[0].is_some(), "{}", rig.app.status);
        rig.app.open_synth_window(0);
        rig.settle();
        let slot = win_slot(&rig.app, &DynKind::Synth(0).key()).expect("synth window");
        for _ in 0..2 {
            let r = [5.0, 40.0, 1100.0, 740.0];
            *win_rect_mut(&mut rig.app, slot) = r;
            rig.app.request_float_rect(slot, r);
            rig.settle();
        }
        rig
    }

    fn step(&mut self, events: Vec<egui::Event>) {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
            time: Some(test_time()),
            events,
            ..Default::default()
        };
        fn text(s: &egui::epaint::ClippedShape) -> Option<(String, egui::Rect)> {
            let egui::Shape::Text(t) = &s.shape else { return None };
            let r = t.galley.rect.translate(t.pos.to_vec2());
            let shown = !t.galley.text().is_empty() && s.clip_rect.contains(r.center());
            shown.then(|| (t.galley.text().to_string(), r))
        }
        let Self { app, list, plain, .. } = self;
        let mut out = self.ctx.run_ui(raw, |ui| {
            app.handle_shortcuts(ui.ctx());
            app.ui_root(ui);
            egui::Area::new(egui::Id::new("plain")).fixed_pos(egui::pos2(1200.0, 800.0)).show(ui.ctx(), |ui| {
                egui::ComboBox::from_id_salt("plain").width(*plain).selected_text("plain").show_ui(ui, |_| ());
            });
            let layers: Vec<_> = ui.memory(|m| m.layer_ids().collect());
            *list = ui.ctx().graphics(|g| {
                let open = layers.iter().filter(|l| l.order == egui::Order::Foreground);
                open.filter_map(|l| g.get(*l)).flat_map(|p| p.all_entries()).filter_map(text).collect()
            });
        });
        out.textures_delta.clear();
        let tree = out.platform_output.accesskit_update.take();
        let buttons = tree.iter().flat_map(|t| &t.nodes).filter_map(|(_, n)| {
            let (label, b) = (n.label()?, n.bounds()?);
            let at = egui::pos2((b.x0 + b.x1) as f32 / 2.0, (b.y0 + b.y1) as f32 / 2.0);
            (n.role() == egui::accesskit::Role::Button).then(|| (label.to_string(), at))
        });
        self.buttons = buttons.collect();
        self.texts = out.shapes.iter().filter_map(text).collect();
        let boxes = out.shapes.iter().filter_map(|s| match &s.shape {
            egui::Shape::Rect(r) => Some(r.rect),
            _ => None,
        });
        self.boxes = boxes.collect();
    }

    pub(super) fn settle(&mut self) {
        for _ in 0..5 {
            self.step(vec![]);
        }
    }

    pub(super) fn click(&mut self, label: &str) {
        self.click_at(self.at(label).center());
    }

    /// Click the open list's text number `n`, the search box being 0.
    pub(super) fn pick(&mut self, n: usize) {
        self.click_at(self.list[n].1.center());
    }

    /// Click the one button with this accessibility label.
    pub(super) fn click_icon(&mut self, label: &str) {
        self.ctx.enable_accesskit();
        self.settle();
        let hits: Vec<_> = self.buttons.iter().filter(|(l, _)| l == label).map(|(_, p)| *p).collect();
        assert_eq!(hits.len(), 1, "one {label:?} in {:?}", self.buttons);
        self.click_at(hits[0]);
    }

    fn click_at(&mut self, pos: egui::Pos2) {
        self.step(vec![moved(pos)]);
        for pressed in [true, false] {
            let (button, modifiers) = (egui::PointerButton::Primary, Default::default());
            self.step(vec![egui::Event::PointerButton { pos, button, pressed, modifiers }]);
        }
        self.settle();
    }

    /// Turn the wheel by `dy` points over `pos`, until the glide ends.
    pub(super) fn wheel(&mut self, pos: egui::Pos2, dy: f32) {
        self.step(vec![moved(pos)]);
        self.step(vec![egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, dy),
            phase: egui::TouchPhase::Move,
            modifiers: Default::default(),
        }]);
        for _ in 0..4 {
            self.settle();
        }
    }

    pub(super) fn key(&mut self, key: egui::Key, text: Option<&str>) {
        for pressed in [true, false] {
            let mut events = vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: Default::default(),
            }];
            events.extend(text.filter(|_| pressed).map(|t| egui::Event::Text(t.into())));
            self.step(events);
        }
        self.settle();
    }

    pub(super) fn type_text(&mut self, text: &str) {
        for c in text.chars() {
            let c = c.to_string();
            self.key(egui::Key::from_name(&c.to_uppercase()).expect("a letter key"), Some(&c));
        }
    }

    pub(super) fn listed(&self) -> Vec<&str> {
        self.list.iter().map(|(t, _)| t.as_str()).collect()
    }

    /// The topmost visible text `label`.
    fn at(&self, label: &str) -> egui::Rect {
        let hit = self.texts.iter().rev().find(|(t, _)| t == label);
        hit.unwrap_or_else(|| panic!("{label:?} is not visible in {:?}", self.texts)).1
    }

    /// The closed dropdown that shows `label`, with the pointer away from it.
    pub(super) fn button(&mut self, label: &str) -> egui::Rect {
        self.step(vec![moved(egui::pos2(1430.0, 400.0))]);
        self.settle();
        let text = self.at(label);
        let around = self.boxes.iter().filter(|b| b.contains_rect(text));
        *around.min_by(|a, b| a.area().total_cmp(&b.area())).expect("button")
    }

    /// The whole life of one dropdown, up to the pick of "Warm-Room".
    fn check<T: PartialEq + std::fmt::Debug>(&mut self, bar: &Bar, value: impl Fn(&App) -> T, want: T) {
        let load = bar.load;
        let all: Vec<&str> = std::iter::once("search").chain(NAMES).chain(bar.delete).collect();
        let found: Vec<&str> = ["ROOM", "Warm-Room"].into_iter().chain(bar.delete).collect();
        self.plain = bar.width;
        (bar.name)(&mut self.app).clear();
        self.settle();
        let closed = self.button(load);
        assert_eq!(closed.size(), self.button("plain").size(), "{load}: the size of a plain dropdown");

        // The name box has the keyboard, the opened list takes it over.
        self.click(bar.hint);
        self.type_text("my");
        assert_eq!(*(bar.name)(&mut self.app), "my", "{load}");
        let (old, status) = (value(&self.app), self.app.status.clone());
        assert_ne!(old, want, "{load}: the pick must be a change");
        self.click(load);
        assert_eq!(self.listed(), all, "{load}: a click opens the search box above every preset");
        assert!(self.ctx.text_edit_focused(), "{load}: the search box has the keyboard");

        // Typing narrows, Enter and the app's own keys do nothing, Escape cancels.
        self.type_text("ROOM");
        assert_eq!(self.listed(), found, "{load}");
        self.key(egui::Key::Enter, None);
        assert_eq!(self.listed(), found, "{load}: Enter loads nothing");
        assert_eq!(*(bar.name)(&mut self.app), "my", "{load}: the name to save under stays");
        self.key(egui::Key::Escape, None);
        assert!(self.list.is_empty(), "{load}: Escape closes the list: {:?}", self.listed());
        assert!(!self.ctx.text_edit_focused(), "{load}: and gives the keyboard back");
        assert_eq!((value(&self.app), &self.app.status), (old, &status), "{load}: nothing was loaded");
        assert_eq!(self.button(load), closed, "{load}: the window stays, the dropdown keeps its place and size");

        // The next opening starts clean.
        self.click(load);
        assert_eq!(self.listed(), all, "{load}: no search left from the last time");
        assert!(self.ctx.text_edit_focused(), "{load}: the search box has the keyboard");
        self.key(egui::Key::Escape, None);

        // The name box works as before.
        self.click("my");
        self.type_text("z");
        assert!((bar.name)(&mut self.app).contains('z'), "{load}");
        assert!(self.list.is_empty(), "{load}");

        // The one match is the original preset.
        self.click(load);
        self.type_text("ROOM");
        self.click("Warm-Room");
        assert!(self.list.is_empty(), "{load}: a pick closes the list");
        assert_eq!(value(&self.app), want, "{load}: {}", self.app.status);
        assert!(self.app.status.contains("Warm-Room"), "{load}: {}", self.app.status);
        assert_eq!(self.button(load), closed, "{load}: closed, it keeps its place and size");
    }
}

#[test]
fn v3190_plugin_preset_search_loads_the_original_preset() {
    let mut rig = Rig::new("v3190-params");
    let entry = v74_host_entry();
    rig.app.track_synth_inst[0] = Some(Arc::new(SynthHandle::Vst(entry.clone())));
    for (i, name) in NAMES.iter().enumerate() {
        entry.set_param(0, 0.2 * i as f32);
        rig.app.save_param_preset(GuiTarget::Synth(0), name).unwrap();
    }
    entry.set_param(0, 1.0);
    rig.app.open_params_window(GuiTarget::Synth(0));
    rig.settle();
    let bar = Bar {
        load: "Load",
        width: 150.0,
        hint: "preset name",
        name: |app| &mut app.params_wins[0].preset_name,
        delete: Some("delete named preset"),
    };
    rig.check(&bar, |_| entry.params().get(0), 0.2 * 3.0);
}

/// First value of the synth on track 1, in tenths.
fn tenths(app: &App) -> i32 {
    match app.track_synth_inst[0].as_deref() {
        Some(SynthHandle::Script(i)) => (i.values()[0] * 10.0).round() as i32,
        _ => panic!("script synth expected: {}", app.status),
    }
}

fn set_tenths(app: &App, v: i32) {
    match app.track_synth_inst[0].as_deref() {
        Some(SynthHandle::Script(i)) => i.set_param(0, v as f32 * 0.1),
        _ => panic!("script synth expected: {}", app.status),
    };
}

/// Two bars in one window: the presets of the synth and the kits of its pads.
#[test]
fn v3190_synth_and_kit_search_load_the_original_preset() {
    if !fx::rustc_available() {
        return;
    }
    let mut rig = Rig::synth("v3190-synth", "piano");
    for (i, name) in NAMES.iter().enumerate() {
        set_tenths(&rig.app, 1 + i as i32);
        rig.app.synth_preset_save(0, name);
        rig.app.kit_mut(0)[0].vel = 10 + i as u8;
        rig.app.kit_preset_save(0, name);
    }
    rig.app.kit_preset_delete("808-Kit");
    set_tenths(&rig.app, 8);
    rig.app.kit_mut(0)[0].vel = 99;
    rig.app.synth_wins[0].presets = App::list_synth_presets("piano");
    rig.settle();

    let synth = Bar {
        load: "load",
        width: 110.0,
        hint: "preset name",
        name: |app| &mut app.synth_wins[0].preset_name,
        delete: Some("delete named preset"),
    };
    rig.check(&synth, tenths, 4);
    let kit = Bar {
        load: "load kit",
        width: 100.0,
        hint: "kit name",
        name: |app| &mut app.synth_wins[0].kit_name,
        delete: Some("delete kit"),
    };
    rig.check(&kit, |app| app.kit(0)[0].vel, 13);
}

#[test]
fn v3190_sampler_preset_search_loads_the_original_preset() {
    if !fx::rustc_available() {
        return;
    }
    let mut rig = Rig::synth("v3190-sampler", "sampler");
    for (i, name) in NAMES.iter().enumerate() {
        rig.app.sampler_maps[0] = Some(crate::config::SamplerMapSave { xf_curve: i as u8, ..Default::default() });
        rig.app.sampler_preset_save(0, name);
    }
    rig.app.sampler_maps[0] = Some(Default::default());
    rig.settle();
    let bar = Bar {
        load: "load",
        width: 90.0,
        hint: "preset name",
        name: |app| &mut app.synth_wins[0].map.preset_name,
        delete: None,
    };
    rig.check(&bar, |app| app.sampler_maps[0].as_ref().unwrap().xf_curve, 3);
}

#[test]
fn v3190_template_search_loads_the_original_template() {
    let mut rig = Rig::new("v3190-templates");
    for (i, name) in NAMES.iter().enumerate() {
        rig.app.set_trk_vol(0, 10 + i as u8);
        rig.app.tpl_name = name.to_string();
        rig.app.track_template_save(0);
    }
    rig.app.set_trk_vol(0, 99);
    rig.app.show_tpl = true;
    rig.settle();
    let bar = Bar {
        load: "templates",
        width: 150.0,
        hint: "template name",
        name: |app| &mut app.tpl_name,
        delete: Some("delete template"),
    };
    rig.check(&bar, |app| app.trk_vol[0], 13);

    // A search without a match says so, with no delete button in its place.
    rig.app.tpl_name = "Deep".into();
    rig.settle();
    rig.click("templates");
    rig.type_text("QQ");
    assert_eq!(rig.listed(), ["QQ", "no matches"]);
    rig.key(egui::Key::Escape, None);

    // Deleting goes by the name box, not by what the search found.
    rig.click("templates");
    rig.type_text("ROOM");
    rig.click("delete template");
    assert_eq!(App::track_template_list(), ["Bright", "Warm-Hall", "Warm-Room"], "{}", rig.app.status);
    assert!(rig.app.status.contains("deleted: Deep"), "{}", rig.app.status);

    // One Escape closes one thing: the list, then the window.
    rig.click("templates");
    rig.key(egui::Key::Escape, None);
    assert!(rig.list.is_empty() && rig.app.show_tpl, "the first Escape closes only the list");
    rig.key(egui::Key::Escape, None);
    assert!(!rig.app.show_tpl, "the second Escape closes the window");
}

/// The same for the selections that Escape lets go of: clips, and notes of a
/// focused piano roll.
#[test]
fn v3190_escape_closes_a_dropdown_before_it_clears_a_selection() {
    let mut rig = Rig::new("v3190-selection");
    rig.app.arr.insert(0, 0, Clip::new(0, 0));
    rig.click("sixteenth note");
    rig.app.select_one((0, 0, 0));
    assert!(egui::Popup::is_any_open(&rig.ctx), "a dropdown of the grid is open");
    rig.key(egui::Key::Escape, None);
    assert!(!egui::Popup::is_any_open(&rig.ctx));
    assert_eq!(rig.app.sel_clips.len(), 1, "the clip stays selected: {}", rig.app.status);
    rig.key(egui::Key::Escape, None);
    assert!(rig.app.sel_clips.is_empty(), "the next Escape lets go of it");

    rig.click("\u{266b} Piano roll");
    rig.click("sixteenth note");
    let roll = rig.app.piano_roll.as_mut().expect("piano roll");
    let note = crate::midipat::Note { ch: 0, note: 60, vel: 100, press: 0, start: 0, len: 240, bend: None };
    roll.pat.notes.push(note);
    roll.sel_notes = vec![0];
    roll.focused = true;
    assert!(egui::Popup::is_any_open(&rig.ctx), "a dropdown of the roll is open");
    rig.key(egui::Key::Escape, None);
    assert!(!egui::Popup::is_any_open(&rig.ctx));
    let selected = |rig: &Rig| rig.app.piano_roll.as_ref().expect("piano roll").sel_notes.len();
    assert_eq!(selected(&rig), 1, "the note stays selected: {}", rig.app.status);
    rig.app.piano_roll.as_mut().unwrap().focused = true;
    rig.key(egui::Key::Escape, None);
    assert_eq!(selected(&rig), 0, "the next Escape lets go of it");
}

/// A bar without presets still says so under the search box.
#[test]
fn v3190_empty_preset_list_keeps_its_note() {
    if !fx::rustc_available() {
        return;
    }
    let mut rig = Rig::synth("v3190-empty", "piano");
    rig.click("load");
    assert_eq!(rig.listed(), ["search", "no presets saved yet"]);
    assert!(rig.ctx.text_edit_focused());
}
