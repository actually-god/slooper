//! v3240 (card t_beb6a371): the piano roll's `preview:` list has the shared
//! search box and still ticks several tracks in one opening. The pin drives
//! the roll through `ui_root`, with the app's own key handling.
use super::tests::{headless_app, moved, test_time};
use super::*;

const PIANO: &str = "default (piano)";
/// Cut in its row: only the search sees the end.
const LONG: &str = "Very long choir name that no row has room to show at midnight";

struct Rig {
    app: App,
    ctx: egui::Context,
    /// Visible texts of the last frame.
    texts: Vec<(String, egui::Rect)>,
    /// Those of them in an open list, from top to bottom, without the synth buttons.
    list: Vec<(String, egui::Rect)>,
    /// Separator lines in an open list.
    rules: usize,
    /// Filled boxes of the last frame.
    boxes: Vec<egui::Rect>,
}

impl Rig {
    fn new(tag: &str) -> Self {
        let mut app = headless_app(tag);
        app.show_rack = false;
        app.show_mixer = false;
        app.show_master = false;
        app.n_tracks = 4;
        for (t, name) in ["Bass", "Lead", "Lead Double", LONG].into_iter().enumerate() {
            app.arr.set_track_name(t, name);
        }
        app.preview_piano = true; // no track ticked
        app.roll_open_or_retarget(None);
        let roll = app.piano_roll.as_mut().unwrap();
        let (ch, note, vel, press, start, len, bend) = (0, 60, 100, 0, 0, 480, None);
        roll.pat.notes.push(crate::midipat::Note { ch, note, vel, press, start, len, bend });
        roll.sel_notes = vec![0];
        let ctx = egui::Context::default();
        ctx.global_style_mut(|s| s.animation_time = 0.0);
        let mut rig = Self { app, ctx, texts: vec![], list: vec![], rules: 0, boxes: vec![] };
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
        let Self { app, list, rules, .. } = self;
        let mut out = self.ctx.run_ui(raw, |ui| {
            app.handle_shortcuts(ui.ctx());
            app.ui_root(ui);
            // A plain egui dropdown with the same label, to compare the closed size with.
            let route = app.preview_route();
            let label = if route.is_empty() { PIANO.into() } else { app.preview_set_label(&route) };
            egui::Area::new(egui::Id::new("plain")).fixed_pos(egui::pos2(20.0, 820.0)).show(ui.ctx(), |ui| {
                egui::ComboBox::from_id_salt("plain").width(122.0).selected_text(format!("\u{266a} {label}")).show_ui(ui, |_| ());
            });
            let layers: Vec<_> = ui.memory(|m| m.layer_ids().collect());
            (*list, *rules) = ui.ctx().graphics(|g| {
                let open = layers.iter().filter(|l| l.order == egui::Order::Foreground);
                let shapes: Vec<_> = open.filter_map(|l| g.get(*l)).flat_map(|p| p.all_entries()).collect();
                let flat = |s: &egui::Shape| matches!(s, egui::Shape::LineSegment { points: [a, b], .. } if a.y == b.y);
                let rules = shapes.iter().filter(|s| flat(&s.shape)).count();
                // v3570: each row also has a synth button, covered by its own pins.
                let names = shapes.into_iter().filter_map(text).filter(|t| t.0 != "\u{266a} synth");
                (names.collect(), rules)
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

    fn erase(&mut self, n: usize) {
        for _ in 0..n {
            self.key(egui::Key::Backspace, None);
        }
    }

    fn listed(&self) -> Vec<&str> {
        self.list.iter().map(|(t, _)| t.as_str()).collect()
    }

    fn at(&self, label: &str) -> egui::Rect {
        let hit = self.texts.iter().rev().find(|(t, _)| t == label);
        hit.unwrap_or_else(|| panic!("{label:?} is not visible in {:?}", self.texts)).1
    }

    /// Click the list's row number `n`, the search box being 0.
    fn pick(&mut self, n: usize) {
        let at = self.list[n].1.center();
        self.click(at);
    }

    /// Text of the closed dropdown, right of its caption.
    fn shown(&self) -> (String, egui::Rect) {
        let cap = self.at("preview:");
        let row = self.texts.iter().filter(|(_, r)| {
            (r.center().y - cap.center().y).abs() < 6.0 && r.left() > cap.right()
        });
        row.min_by(|a, b| a.1.left().total_cmp(&b.1.left())).expect("dropdown text").clone()
    }

    /// The dropdown button around a text, with the pointer away from it.
    fn button(&mut self, text: egui::Rect) -> egui::Rect {
        self.step(vec![moved(egui::pos2(1400.0, 840.0))]);
        self.settle();
        let around = self.boxes.iter().filter(|b| b.contains(text.left_center()));
        *around.min_by(|a, b| a.area().total_cmp(&b.area())).expect("button")
    }

    /// The closed dropdown, which must be as large as the plain one.
    fn closed(&mut self) -> egui::Rect {
        let at = self.shown().1;
        let button = self.button(at);
        let plain = self.texts.iter().find(|(_, r)| r.left() < 40.0 && r.top() > 815.0).expect("plain").1;
        assert_eq!(button.size(), self.button(plain).size(), "closed, it has the size of a plain dropdown");
        button
    }

    fn open(&mut self) {
        let at = self.shown().1.left_center() + egui::vec2(8.0, 0.0);
        self.click(at);
    }

    /// The ticked tracks, which must also be the saved ones.
    fn route(&self) -> Vec<usize> {
        let (route, saved) = (self.app.preview_route(), Config::load());
        let tracks: Vec<usize> = saved.preview_tracks.iter().map(|&t| t as usize).collect();
        assert_eq!((&tracks, saved.preview_piano), (&route, route.is_empty()), "saved");
        route
    }
}

#[test]
fn v3240_roll_route_search_ticks_the_original_tracks() {
    let mut rig = Rig::new("v3240");
    rig.app.save_config();
    let (label, closed) = (rig.shown().0, rig.closed());
    assert_eq!(label, format!("\u{266a} {PIANO}"));

    rig.open();
    let all: Vec<String> = rig.listed().iter().map(|t| t.to_string()).collect();
    let [bass, lead, double] = ["Bass", "Lead", "Lead Double"].map(|n| format!("{n} \u{b7} {PIANO}"));
    assert_eq!(all[..5], ["search", PIANO, &bass, &lead, &double], "a click opens the search box above every choice");
    assert!(all.len() == 6 && all[5].starts_with("Very long") && all[5].ends_with('\u{2026}'), "{all:?}");
    assert_eq!(rig.rules, 1, "a line between the piano and the tracks");
    assert!(rig.ctx.text_edit_focused(), "the search box has the keyboard");

    // Typing narrows and picks nothing. The roll behind it gets none of the keys.
    rig.type_text("LEAD");
    assert_eq!(rig.listed(), ["LEAD", &lead, &double]);
    assert_eq!(rig.rules, 0, "no line without the piano above it");
    for (key, text) in [(egui::Key::Enter, None), (egui::Key::Delete, None), (egui::Key::Space, Some(" "))] {
        rig.key(key, text);
        assert_eq!(rig.listed()[1..], [&lead, &double], "{key:?}");
    }
    assert!(!rig.app.preview_running(), "Space types a space");
    let roll = rig.app.piano_roll.as_ref().unwrap();
    assert_eq!((roll.pat.notes.len(), roll.sel_notes.as_slice()), (1, &[0][..]), "the selected note is untouched");
    assert!(rig.route().is_empty(), "nothing was picked");
    rig.key(egui::Key::Escape, None);
    assert!(rig.list.is_empty(), "Escape closes the list: {:?}", rig.listed());
    assert!(!rig.ctx.text_edit_focused(), "and gives the keyboard back");
    assert!(rig.route().is_empty(), "nothing was picked");
    assert!(rig.app.piano_roll.is_some(), "the roll stays open");
    assert_eq!((rig.shown().0, rig.closed()), (label, closed), "the closed dropdown is unchanged");

    // The next opening starts clean. Several tracks can be ticked from one
    // search, and a tick taken back; each match is its original track.
    rig.open();
    assert_eq!(rig.listed(), all, "no search left from the last time");
    rig.type_text("LEAD");
    for (row, want) in [(2, vec![2]), (1, vec![1, 2]), (2, vec![1])] {
        rig.pick(row);
        assert_eq!(rig.route(), want);
        assert_eq!(rig.listed(), ["LEAD", &lead, &double], "the list and its search stay open");
        assert!(rig.ctx.text_edit_focused(), "ready for the next search");
    }

    // A cut row is found by the end of its name, which it does not show.
    rig.erase(4);
    assert_eq!(rig.listed(), all);
    rig.type_text("MIDNIGHT");
    assert_eq!(rig.listed(), ["MIDNIGHT", &all[5]]);
    rig.pick(1);
    assert_eq!(rig.route(), [1, 3], "it joins the track ticked before");
    assert!(rig.app.status.contains("Lead") && rig.app.status.contains(LONG), "{}", rig.app.status);
    rig.key(egui::Key::Escape, None);
    assert_eq!(rig.route(), [1, 3], "Escape keeps what was ticked");
    let label = rig.shown().0;
    assert!(label.contains("Lead") && label.contains(LONG), "{label}");
    assert_eq!(rig.closed().min, closed.min, "the closed dropdown keeps its place");

    // The piano still clears every tick.
    rig.open();
    rig.type_text("DEFAULT");
    assert_eq!(rig.rules, 1);
    rig.pick(1);
    assert!(rig.route().is_empty());
}
