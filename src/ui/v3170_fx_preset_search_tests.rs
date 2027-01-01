//! v3170 (card t_76e6a8f9): the user preset dropdown of an effect editor has
//! the shared search box. The pin drives the editor window through `ui_root`,
//! with the app's own key handling.
use super::tests::{headless_app, moved, test_time};
use super::*;

/// In the order of the list. Each sets the first parameter to its own value.
const PRESETS: [&str; 4] = ["Bright", "Dark", "Dark Room", "Warm Hall"];

struct Rig {
    app: App,
    ctx: egui::Context,
    dir: PathBuf,
    inst: Arc<fx::Instance>,
    values: Vec<f32>,
    /// Visible texts of the last frame.
    texts: Vec<(String, egui::Rect)>,
    /// Those of them in an open list, from top to bottom.
    list: Vec<(String, egui::Rect)>,
    /// Filled boxes of the last frame.
    boxes: Vec<egui::Rect>,
}

impl Rig {
    fn new(tag: &str) -> Self {
        let mut app = headless_app(tag);
        app.show_rack = false;
        app.show_mixer = false;
        app.show_master = false;
        let ctx = egui::Context::default();
        ctx.global_style_mut(|s| s.animation_time = 0.0);
        app.add_fx_script(0, "autopan");
        app.open_fx_editor(0, 0);

        // The same editor over a preset folder of its own.
        let ed = app.fx_editors.pop().expect("effect editor");
        let dir = crate::paths::data_dir().join("v3170-effects");
        fx::ensure_user_presets_dir(&dir).unwrap();
        let p = &ed.desc.params[0];
        let values: Vec<f32> = (1..=4).map(|i| p.min + (p.max - p.min) * i as f32 / 5.0).collect();
        for (name, v) in PRESETS.iter().zip(&values) {
            let json = fx::preset_to_json(&ed.stem, name, &[(p.label.clone(), *v)]).unwrap();
            std::fs::write(fx::user_preset_path(&dir, &ed.stem, name), json).unwrap();
        }
        let inst = ed.inst.clone();
        app.fx_editors.push(crate::fxgui::FxEditor::new(
            ed.loop_i,
            ed.slot,
            ed.stem.clone(),
            ed.desc.clone(),
            inst.clone(),
            app.fx_registry.gui(&ed.stem),
            app.sample_rate as f64,
            dir.clone(),
        ));
        let mut rig = Self { app, ctx, dir, inst, values, texts: vec![], list: vec![], boxes: vec![] };
        rig.settle();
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
        let Self { app, list, .. } = self;
        let mut out = self.ctx.run_ui(raw, |ui| {
            app.handle_shortcuts(ui.ctx());
            app.ui_root(ui);
            // The plain egui dropdown, to compare the closed size with.
            egui::Area::new(egui::Id::new("plain")).fixed_pos(egui::pos2(20.0, 800.0)).show(ui.ctx(), |ui| {
                egui::ComboBox::from_id_salt("plain").width(150.0).selected_text("plain").show_ui(ui, |_| ());
            });
            let layers: Vec<_> = ui.memory(|m| m.layer_ids().collect());
            *list = ui.ctx().graphics(|g| {
                let open = layers.iter().filter(|l| l.order == egui::Order::Foreground);
                open.filter_map(|l| g.get(*l)).flat_map(|p| p.all_entries()).filter_map(text).collect()
            });
        });
        out.textures_delta.clear();
        self.texts = out.shapes.iter().filter_map(text).collect();
        let boxes = out.shapes.iter().filter_map(|s| match &s.shape {
            egui::Shape::Rect(r) => Some(r.rect),
            _ => None,
        });
        self.boxes = boxes.collect();
    }

    fn settle(&mut self) {
        for _ in 0..5 {
            self.step(vec![]);
        }
    }

    fn click(&mut self, pos: egui::Pos2) {
        self.step(vec![moved(pos)]);
        for pressed in [true, false] {
            let (button, modifiers) = (egui::PointerButton::Primary, Default::default());
            self.step(vec![egui::Event::PointerButton { pos, button, pressed, modifiers }]);
        }
        self.settle();
    }

    fn key(&mut self, key: egui::Key, text: Option<&str>) {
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

    fn type_text(&mut self, text: &str) {
        for c in text.chars() {
            let c = c.to_string();
            self.key(egui::Key::from_name(&c).expect("a letter key"), Some(&c));
        }
    }

    fn listed(&self) -> Vec<&str> {
        self.list.iter().map(|(t, _)| t.as_str()).collect()
    }

    fn find(&self, label: &str) -> Option<egui::Rect> {
        self.texts.iter().rev().find(|(t, _)| t == label).map(|(_, r)| *r)
    }

    fn at(&self, label: &str) -> egui::Rect {
        self.find(label).unwrap_or_else(|| panic!("{label:?} is not visible in {:?}", self.texts))
    }

    /// Text of the closed preset dropdown, right of the row's caption.
    fn shown(&self) -> (String, egui::Rect) {
        let cap = self.at("user preset");
        let row = self.texts.iter().filter(|(_, r)| {
            (r.center().y - cap.center().y).abs() < 6.0 && r.left() > cap.right()
        });
        row.min_by(|a, b| a.1.left().total_cmp(&b.1.left())).expect("dropdown text").clone()
    }

    /// The dropdown button around a text, with the pointer away from it.
    fn button(&mut self, text: egui::Rect) -> egui::Rect {
        self.step(vec![moved(egui::pos2(1400.0, 840.0))]);
        self.settle();
        let around = self.boxes.iter().filter(|b| b.contains_rect(text));
        *around.min_by(|a, b| a.area().total_cmp(&b.area())).expect("button")
    }

    fn open(&mut self) {
        let at = self.shown().1.center();
        self.click(at);
    }

    fn files(&self) -> Vec<String> {
        fx::list_user_presets(&self.dir, "autopan")
    }
}

#[test]
fn v3170_fx_preset_search_picks_the_original_preset() {
    if !fx::rustc_available() {
        return;
    }
    let mut rig = Rig::new("v3170");
    let start = rig.inst.param(0);
    assert!(!rig.values.contains(&start), "every preset must be a change");
    let all: Vec<&str> = std::iter::once("search").chain(PRESETS).collect();
    let (label, at) = rig.shown();
    assert_eq!(label, "select…");
    let closed = rig.button(at);
    let plain = rig.at("plain");
    assert_eq!(closed.size(), rig.button(plain).size(), "closed, it has the size of a plain dropdown");

    rig.open();
    assert_eq!(rig.listed(), all, "a click opens the search box above every preset");
    assert!(rig.ctx.text_edit_focused(), "the search box has the keyboard");

    // Typing narrows, Enter and the app's own keys do nothing, Escape cancels.
    rig.type_text("DARK");
    assert_eq!(rig.listed(), ["DARK", "Dark", "Dark Room"]);
    rig.key(egui::Key::Enter, None);
    assert_eq!(rig.listed(), ["DARK", "Dark", "Dark Room"], "Enter picks nothing");
    assert!(rig.find("new preset name").is_some(), "the name for Save stays empty");
    rig.key(egui::Key::Escape, None);
    assert!(rig.list.is_empty(), "Escape closes the list: {:?}", rig.listed());
    assert!(!rig.ctx.text_edit_focused(), "and gives the keyboard back");
    assert_eq!((rig.inst.param(0), rig.shown().0.as_str()), (start, "select…"), "nothing was picked");
    assert_eq!(rig.button(at), closed, "the closed dropdown keeps its place and size");

    // Delete has no preset to work on after a cancelled search.
    let delete = rig.at("Delete").center();
    rig.click(delete);
    assert!(rig.find("pick a preset to delete first").is_some());
    assert_eq!(rig.files(), PRESETS);

    // The next opening starts clean. The one match is the original preset.
    rig.open();
    assert_eq!(rig.listed(), all, "no search left from the last time");
    rig.type_text("HALL");
    assert_eq!(rig.listed(), ["HALL", "Warm Hall"]);
    let hit = rig.list[1].1.center();
    rig.click(hit);
    assert!(rig.list.is_empty(), "a pick closes the list");
    assert_eq!((rig.inst.param(0), rig.shown().0.as_str()), (rig.values[3], "Warm Hall"));
    assert!(rig.find("loaded preset 'Warm Hall' (1 params)").is_some(), "{:?}", rig.texts);
    let picked = rig.shown().1;
    assert_eq!(rig.button(picked), closed, "the closed dropdown keeps its place and size");

    // Delete removes the preset that was picked, Save adds one; both are listed.
    let delete = rig.at("Delete").center();
    rig.click(delete);
    assert_eq!(rig.files(), PRESETS[..3], "only the picked preset is deleted");
    let name = rig.at("new preset name").center();
    rig.click(name);
    rig.type_text("NEW");
    let save = rig.at("Save").center();
    rig.click(save);
    assert_eq!(rig.shown().0, "NEW");
    rig.open();
    assert_eq!(rig.listed(), ["search", "Bright", "Dark", "Dark Room", "NEW"]);
}
