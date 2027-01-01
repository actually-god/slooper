//! v3210 (card t_9eb3122b): the automation snap dropdown has the shared search
//! box. The pins drive the automation dock through `ui_root`, with the app's
//! own key handling.
use super::tests::{headless_app, moved, test_time};
use super::*;

/// The row under the list that adds a fraction.
const ENTRY: [&str; 4] = ["1", "/", "N", "save"];

struct Rig {
    app: App,
    ctx: egui::Context,
    /// Visible texts of the last frame.
    texts: Vec<(String, egui::Rect)>,
    /// Those of them in an open list, from top to bottom.
    list: Vec<(String, egui::Rect)>,
    /// Filled boxes of the last frame.
    boxes: Vec<egui::Rect>,
}

impl Rig {
    /// The automation dock, snapping to triplets, over these saved fractions.
    fn new(tag: &str, saved: Vec<u32>) -> Self {
        let mut app = headless_app(tag);
        app.show_rack = false;
        app.show_mixer = false;
        app.show_master = false;
        app.snap_custom_presets = saved;
        app.auto_snap_sub = 2;
        let ctx = egui::Context::default();
        ctx.global_style_mut(|s| s.animation_time = 0.0);
        app.open_auto_editor(None);
        let mut rig = Self { app, ctx, texts: vec![], list: vec![], boxes: vec![] };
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
                egui::ComboBox::from_id_salt("plain").selected_text("plain").show_ui(ui, |_| ());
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
            self.key(egui::Key::from_name(&c).expect("a key"), Some(&c));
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

    /// The snap choice of the dock, which the App keeps too.
    fn snap(&self) -> (usize, Option<u32>) {
        let ed = self.app.auto_edit.as_ref().expect("automation dock");
        let pick = (ed.snap_sub, ed.snap_custom);
        assert_eq!(pick, (self.app.auto_snap_sub, self.app.auto_snap_custom));
        pick
    }

    fn open(&mut self) {
        let label = self.app.auto_edit.as_ref().expect("automation dock").snap_label();
        let at = self.at(&label).center();
        self.click(at);
    }

    /// The dropdown button around a text, with the pointer away from it.
    fn button(&mut self, text: egui::Rect) -> egui::Rect {
        self.step(vec![moved(egui::pos2(1400.0, 840.0))]);
        self.settle();
        let around = self.boxes.iter().filter(|b| b.contains_rect(text));
        *around.min_by(|a, b| a.area().total_cmp(&b.area())).expect("button")
    }
}

/// What the open list shows: the search, these rows, the entry row.
fn list_of(search: &str, rows: &[&str]) -> Vec<String> {
    let all = std::iter::once(&search).chain(rows).chain(&ENTRY);
    all.map(|s| s.to_string()).collect()
}

#[test]
fn v3210_auto_snap_search_picks_the_original_row() {
    let mut rig = Rig::new("v3210", vec![5, 7, 9]);
    let names = SUBDIVISIONS.map(|s| s.1);
    let saved = ["1/5", "\u{d7}", "1/7", "\u{d7}", "1/9", "\u{d7}"];
    let full = list_of("search", &[&names[..], &saved[..]].concat());
    let header = (rig.app.snap_sub, rig.app.snap_custom, rig.app.q_sub, rig.app.q_custom);
    let closed = rig.button(rig.at("triplet"));
    let plain = rig.button(rig.at("plain"));
    assert_eq!(closed.size(), plain.size(), "closed, it has the size of a plain dropdown");

    rig.open();
    assert_eq!(rig.listed(), full, "a click opens the search box above every option");
    assert!(rig.ctx.text_edit_focused(), "the search box has the keyboard");

    // Typing narrows, Enter picks nothing, Escape cancels.
    let status = rig.app.status.clone();
    rig.type_text("TRIP");
    let hits = list_of("TRIP", &["triplet", "triplet eighths"]);
    assert_eq!(rig.listed(), hits);
    rig.key(egui::Key::Enter, None);
    assert_eq!(rig.listed(), hits, "Enter picks nothing");
    rig.key(egui::Key::Escape, None);
    assert!(rig.list.is_empty(), "Escape closes the list: {:?}", rig.listed());
    assert!(!rig.ctx.text_edit_focused(), "and gives the keyboard back");
    assert_eq!((rig.snap(), &rig.app.status), ((2, None), &status), "nothing was picked");
    assert_eq!(rig.button(rig.at("triplet")), closed, "the closed dropdown keeps its place and size");

    // The next opening starts clean. The one match is the original option.
    rig.open();
    assert_eq!(rig.listed(), full, "no search left from the last time");
    rig.type_text("EIGHTHS");
    assert_eq!(rig.listed(), list_of("EIGHTHS", &["triplet eighths"]));
    let hit = rig.list[1].1.center();
    rig.click(hit);
    assert!(rig.list.is_empty(), "a pick closes the list");
    assert_eq!(rig.snap(), (4, None));
    assert_eq!(rig.app.status, "automation snap \u{b7} triplet eighths");

    // A saved fraction is found by its name too.
    rig.open();
    rig.type_text("1/9");
    assert_eq!(rig.listed(), list_of("1/9", &["1/9", "\u{d7}"]));
    let hit = rig.list[1].1.center();
    rig.click(hit);
    assert_eq!(rig.snap(), (4, Some(9)));
    assert_eq!(rig.app.config_snapshot().auto_snap_custom, Some(9), "and is kept");
    assert_eq!(header, (rig.app.snap_sub, rig.app.snap_custom, rig.app.q_sub, rig.app.q_custom));
}

/// The list keeps its other tools: delete a saved fraction, add one.
#[test]
fn v3210_auto_snap_search_keeps_delete_and_add() {
    let mut rig = Rig::new("v3210edit", vec![5, 7, 9]);
    rig.open();
    rig.type_text("1/7");
    assert_eq!(rig.listed(), list_of("1/7", &["1/7", "\u{d7}"]));
    let delete = rig.list[2].1.center();
    rig.click(delete);
    assert_eq!(rig.app.snap_custom_presets, [5, 9], "only the row's own fraction is deleted");
    assert_eq!(rig.snap(), (2, None));
    rig.key(egui::Key::Escape, None);

    // Digits go to the field that was clicked, and Enter there saves.
    rig.open();
    let n = rig.at("N").center();
    rig.click(n);
    rig.type_text("11");
    assert_eq!(rig.app.snap_draft, "11");
    assert!(rig.find("search").is_some(), "the search stays empty: {:?}", rig.listed());
    rig.key(egui::Key::Enter, None);
    assert_eq!(rig.app.snap_custom_presets, [5, 9, 11]);
    assert_eq!(rig.snap(), (2, Some(11)));
}

/// With the longest saved list the row that adds a fraction is still in view.
#[test]
fn v3210_auto_snap_search_leaves_the_entry_row_in_view() {
    let cap = crate::config::SNAP_CUSTOM_CAP as u32;
    let mut rig = Rig::new("v3210cap", (100..100 + cap).collect());
    rig.open();
    let listed = rig.listed();
    assert_eq!(listed[..2], ["search", SUBDIVISIONS[0].1]);
    assert_eq!(listed[listed.len() - 4..], ENTRY);
    // Few rows match, and the entry row stays below them.
    rig.type_text("1/100");
    assert_eq!(rig.listed(), list_of("1/100", &["1/100", "\u{d7}"]));
}
