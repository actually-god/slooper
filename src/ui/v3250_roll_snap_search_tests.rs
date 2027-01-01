//! v3250 (card t_f0920e3b): the piano roll's snap dropdown has the shared search
//! box. The pins drive the roll through `ui_root`, with the app's own key
//! handling.
use super::tests::{headless_app, moved, test_time};
use super::*;
use egui::Key;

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
    /// A roll with one selected note, snapping to triplets, over these saved
    /// fractions.
    fn new(tag: &str, saved: Vec<u32>) -> Self {
        let mut app = headless_app(tag);
        app.show_rack = false;
        app.show_mixer = false;
        app.show_master = false;
        (app.snap_on, app.snap_sub, app.snap_custom) = (true, 2, None);
        app.snap_custom_presets = saved;
        app.roll_open_or_retarget(None);
        let roll = app.piano_roll.as_mut().unwrap();
        let (ch, note, vel, press, start, len, bend) = (0, 60, 100, 0, 480, 120, None);
        roll.pat.notes = vec![crate::midipat::Note { ch, note, vel, press, start, len, bend }];
        roll.sel_notes = vec![0];
        roll.focused = true;
        let ctx = egui::Context::default();
        ctx.global_style_mut(|s| s.animation_time = 0.0);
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
            egui::Area::new(egui::Id::new("plain")).fixed_pos(egui::pos2(20.0, 820.0)).show(ui.ctx(), |ui| {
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

    fn key(&mut self, key: Key, text: Option<&str>) {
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
            self.key(Key::from_name(&c).expect("a key"), Some(&c));
        }
    }

    fn listed(&self) -> Vec<&str> {
        self.list.iter().map(|(t, _)| t.as_str()).collect()
    }

    fn at(&self, label: &str) -> egui::Rect {
        let hit = self.texts.iter().rev().find(|(t, _)| t == label);
        hit.unwrap_or_else(|| panic!("{label:?} is not visible in {:?}", self.texts)).1
    }

    /// Text of the closed dropdown, right of the roll's `snap` caption. The
    /// main header has the same pair.
    fn shown(&self) -> egui::Rect {
        let (cap, label) = (self.at("snap"), self.app.snap_label());
        assert!(cap.top() > self.at("preview:").top() - 4.0, "the roll's own caption: {cap:?}");
        let row = self.texts.iter().filter(|(t, r)| {
            *t == label && (r.center().y - cap.center().y).abs() < 6.0 && r.left() > cap.right()
        });
        row.min_by(|a, b| a.1.left().total_cmp(&b.1.left())).expect("dropdown text").1
    }

    /// The dropdown button around a text, with the pointer away from it.
    fn button(&mut self, text: egui::Rect) -> egui::Rect {
        self.step(vec![moved(egui::pos2(1400.0, 840.0))]);
        self.settle();
        let around = self.boxes.iter().filter(|b| b.contains_rect(text));
        *around.min_by(|a, b| a.area().total_cmp(&b.area())).expect("button")
    }

    fn open(&mut self) {
        let at = self.shown().center();
        self.click(at);
    }

    /// Click the list's text number `n`, the search box being 0.
    fn pick(&mut self, n: usize) {
        let at = self.list[n].1.center();
        self.click(at);
    }

    /// The snap choice, which must also be the saved one.
    fn snap(&self) -> (usize, Option<u32>) {
        let (sub, custom, saved) = (self.app.snap_sub, self.app.snap_custom, Config::load());
        assert_eq!((saved.snap_sub, saved.snap_custom), (SUBDIVISIONS[sub].0, custom), "saved");
        (sub, custom)
    }

    /// Where the notes start, and which are selected.
    fn notes(&self) -> (Vec<i64>, Vec<usize>) {
        let roll = self.app.piano_roll.as_ref().expect("the roll stays open");
        (roll.pat.notes.iter().map(|n| n.start as i64).collect(), roll.sel_notes.clone())
    }
}

/// What the open list shows: the search, these rows, the entry row.
fn list_of(search: &str, rows: &[&str]) -> Vec<String> {
    let all = std::iter::once(&search).chain(rows).chain(&ENTRY);
    all.map(|s| s.to_string()).collect()
}

#[test]
fn v3250_roll_snap_search_picks_the_original_row() {
    let mut rig = Rig::new("v3250", vec![5, 7, 9]);
    rig.app.save_config();
    let names = SUBDIVISIONS.map(|s| s.1);
    let saved = ["1/5", "\u{d7}", "1/7", "\u{d7}", "1/9", "\u{d7}"];
    let full = list_of("search", &[&names[..], &saved[..]].concat());
    let (note, others) = (rig.notes(), (rig.app.q_sub, rig.app.q_custom, rig.app.auto_snap_sub));
    let closed = rig.button(rig.shown());
    let plain = rig.button(rig.at("plain"));
    assert_eq!(closed.size(), plain.size(), "closed, it has the size of a plain dropdown");

    rig.open();
    assert_eq!(rig.listed(), full, "a click opens the search box above every option");
    assert!(rig.ctx.text_edit_focused(), "the search box has the keyboard");

    // Typing narrows and picks nothing. The notes behind it get none of the keys.
    let status = rig.app.status.clone();
    rig.type_text("TRIP");
    let hits = list_of("TRIP", &["triplet", "triplet eighths"]);
    assert_eq!(rig.listed(), hits);
    for (key, text) in [(Key::Enter, None), (Key::ArrowRight, None), (Key::Delete, None), (Key::Space, Some(" "))] {
        rig.key(key, text);
        assert_eq!(rig.listed()[1..], hits[1..], "{key:?}");
    }
    assert!(!rig.app.preview_running(), "Space types a space");
    rig.key(Key::Escape, None);
    assert!(rig.list.is_empty(), "Escape closes the list: {:?}", rig.listed());
    assert!(!rig.ctx.text_edit_focused(), "and gives the keyboard back");
    assert_eq!((rig.snap(), &rig.app.status), ((2, None), &status), "nothing was picked");
    assert_eq!(rig.notes(), note, "the notes are untouched");
    assert_eq!(rig.button(rig.shown()), closed, "the closed dropdown keeps its place and size");

    // The next opening starts clean. The one match is the original option.
    rig.open();
    assert_eq!(rig.listed(), full, "no search left from the last time");
    rig.type_text("EIGHTHS");
    assert_eq!(rig.listed(), list_of("EIGHTHS", &["triplet eighths"]));
    rig.pick(1);
    assert!(rig.list.is_empty(), "a pick closes the list");
    assert_eq!(rig.snap(), (4, None));
    assert_eq!(rig.app.status, "note snap \u{b7} triplet eighths");

    // A saved fraction is found by its name too, and the notes snap to it.
    rig.open();
    rig.type_text("1/7");
    assert_eq!(rig.listed(), list_of("1/7", &["1/7", "\u{d7}"]));
    rig.pick(1);
    assert_eq!(rig.snap(), (4, Some(7)));
    assert_eq!(rig.app.status, "note snap \u{b7} 1/7");
    assert_eq!(others, (rig.app.q_sub, rig.app.q_custom, rig.app.auto_snap_sub));
    assert_eq!(rig.notes(), note, "a pick adds and moves no note");
    rig.app.piano_roll.as_mut().unwrap().focused = true;
    rig.key(Key::ArrowRight, None);
    let line = quantize::grid_line(2, quantize::denom_step_f(PPQ as u32, 7));
    assert_eq!(rig.notes(), (vec![line], vec![0]), "the arrow key moves the note by 1/7");
}

/// The list keeps its other tools: delete a saved fraction, add one.
#[test]
fn v3250_roll_snap_search_keeps_delete_and_add() {
    let last = 99 + crate::config::SNAP_CUSTOM_CAP as u32;
    let mut rig = Rig::new("v3250edit", (100..=last).collect());
    rig.open();
    let listed = rig.listed();
    assert_eq!(listed[..2], ["search", SUBDIVISIONS[0].1], "the longest list");
    assert_eq!(listed[listed.len() - 4..], ENTRY, "the entry row is in view");
    rig.type_text("1/101");
    assert_eq!(rig.listed(), list_of("1/101", &["1/101", "\u{d7}"]));
    rig.pick(2);
    let mut want: Vec<u32> = (100..=last).filter(|n| *n != 101).collect();
    assert_eq!(rig.app.snap_custom_presets, want, "only the row's own fraction is deleted");
    assert_eq!(rig.snap(), (2, None));
    rig.key(Key::Escape, None);

    // Digits go to the field that was clicked, and Enter there saves.
    rig.open();
    let n = rig.at("N").center();
    rig.click(n);
    rig.type_text("11");
    assert_eq!(rig.app.snap_draft, "11");
    assert_eq!(rig.listed()[0], "search", "the search stays empty");
    rig.key(Key::Enter, None);
    want.insert(0, 11);
    assert_eq!(rig.app.snap_custom_presets, want);
    assert_eq!(rig.snap(), (2, Some(11)));
}
