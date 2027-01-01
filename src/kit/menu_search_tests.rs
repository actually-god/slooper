//! v2970 (card t_cba2e12f): the shared dropdown search, `kit::searchable`.

use super::*;

/// Two dropdowns and a submenu over the same rows; the menu around the submenu
/// has a search too. Row 31 repeats the label of row 30 in another case.
#[derive(Default)]
struct Bench {
    ctx: egui::Context,
    /// Draw the dropdowns without the search.
    plain: bool,
    picked: Vec<(&'static str, usize)>,
    closed: Vec<Rect>,
    texts: Vec<(String, Rect)>,
    popup: Option<Rect>,
    time: f64,
}

fn is_row(t: &str) -> bool {
    t.starts_with("Layer") || ["Kick", "kick", "no matches"].contains(&t)
}

impl Bench {
    fn new() -> Self {
        let mut b = Self::default();
        b.step(vec![]);
        b
    }

    fn step(&mut self, events: Vec<egui::Event>) {
        let mut labels: Vec<String> = (0..30).map(|i| format!("Layer {i:02}")).collect();
        labels.extend(["Kick".into(), "kick".into()]);
        self.time += 0.1;
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(700.0, 500.0))),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        let Self { ctx, plain, picked, closed, .. } = self;
        closed.clear();
        let mut out = ctx.run_ui(raw, |ui| {
            let mut list = |ui: &mut Ui, name: &'static str, search: Option<&MenuFilter>| {
                for (i, l) in labels.iter().enumerate() {
                    if search.is_none_or(|f| f.shows(l)) && ui.selectable_label(false, l).clicked() {
                        picked.push((name, i));
                    }
                }
            };
            ui.horizontal(|ui| {
                for name in ["one", "two"] {
                    // "two" stays open for a run of picks.
                    let combo = egui::ComboBox::from_id_salt(name).selected_text(name).close_behavior(
                        match name {
                            "two" => egui::PopupCloseBehavior::CloseOnClickOutside,
                            _ => egui::PopupCloseBehavior::CloseOnClick,
                        },
                    );
                    let shown = if *plain {
                        combo.show_ui(ui, |ui| list(ui, name, None))
                    } else {
                        combo.show_ui(ui, searchable(|ui, f| list(ui, name, Some(f))))
                    };
                    closed.push(shown.response.rect);
                }
                ui.menu_button("menu", scrolled(searchable(|ui, outer| {
                    if outer.shows("sub") {
                        ui.menu_button("sub", scrolled(searchable(|ui, f| list(ui, "sub", Some(f)))));
                    }
                })));
            });
        });
        out.textures_delta.clear();
        self.texts = out
            .shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                Shape::Text(t) => {
                    let r = Rect::from_min_size(t.pos, t.galley.rect.size());
                    cs.clip_rect.contains(r.center()).then(|| (t.galley.text().to_owned(), r))
                }
                _ => None,
            })
            .collect();
        let row = self.texts.iter().find(|(t, _)| is_row(t));
        self.popup = row
            .and_then(|(_, r)| self.ctx.layer_id_at(r.center()))
            .and_then(|l| self.ctx.memory(|m| m.area_rect(l.id)));
    }

    fn at(&self, want: &str) -> egui::Pos2 {
        let hit = self.texts.iter().rev().find(|(t, _)| t == want);
        hit.unwrap_or_else(|| panic!("{want:?} not painted in {:?}", self.texts)).1.center()
    }

    fn click_on(&mut self, want: &str) {
        let pos = self.at(want);
        self.step(vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            let (button, modifiers) = (PointerButton::Primary, Default::default());
            self.step(vec![egui::Event::PointerButton { pos, button, pressed, modifiers }]);
        }
        for _ in 0..3 {
            self.step(vec![]);
        }
    }

    fn key(&mut self, key: Key, modifiers: egui::Modifiers) {
        for pressed in [true, false] {
            self.step(vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            }]);
        }
        self.step(vec![]);
    }

    fn type_text(&mut self, text: &str) {
        for c in text.chars() {
            self.step(vec![egui::Event::Text(c.to_string())]);
        }
        self.step(vec![]);
    }

    fn rows(&self) -> Vec<&str> {
        self.texts.iter().map(|(t, _)| t.as_str()).filter(|t| is_row(t)).collect()
    }

    fn has_keyboard(&self) -> bool {
        self.ctx.memory(|m| m.focused()).is_some()
    }

    fn has(&self, want: &str) -> bool {
        self.texts.iter().any(|(t, _)| t == want)
    }
}

#[test]
fn v2970_dropdown_search_filters_and_picks_the_original_row() {
    let mut plain = Bench { plain: true, ..Default::default() };
    plain.step(vec![]);
    let mut b = Bench::new();
    let closed = b.closed.clone();
    assert_eq!(closed, plain.closed, "a closed dropdown keeps its size");

    b.click_on("one");
    assert!(b.has("search"), "the search box shows: {:?}", b.texts);
    assert!(b.has_keyboard(), "the click put the keyboard in the search box");
    assert_eq!(b.rows()[0], "Layer 00");
    let full = b.popup.expect("open list");

    b.type_text("KICK");
    assert_eq!(b.rows(), ["Kick", "kick"]);
    assert_eq!(b.popup, Some(full), "the list keeps its place while typing");
    b.key(Key::Enter, Default::default());
    assert_eq!(b.rows(), ["Kick", "kick"]);
    assert!(b.picked.is_empty(), "typing picks nothing: {:?}", b.picked);

    b.click_on("kick");
    assert_eq!(b.picked, [("one", 31)], "the row's own index, not its place in the results");
    assert!(b.rows().is_empty(), "a pick closes the list");
    assert!(!b.has_keyboard(), "and gives the keyboard back");
    assert_eq!(b.closed, closed);
}

#[test]
fn v2970_escape_closes_and_the_next_opening_is_clean() {
    let mut b = Bench::new();
    b.click_on("one");
    let (full, rows) = (b.popup.expect("open list"), b.rows().len());
    b.type_text("zz");
    assert_eq!(b.rows(), ["no matches"]);
    for _ in 0..2 {
        b.key(Key::Backspace, Default::default());
    }
    assert_eq!((b.popup, b.rows().len()), (Some(full), rows), "clearing brings every row back");
    b.type_text("KICK");
    b.key(Key::Escape, Default::default());
    assert!(b.rows().is_empty() && !b.has("search"), "Escape closes the list");
    assert!(!b.has_keyboard() && b.picked.is_empty());

    // Another dropdown has its own search, and so has the next opening.
    for name in ["two", "one"] {
        b.click_on(name);
        assert!(b.has("search") && b.has_keyboard(), "{name} opens with an empty search");
        assert_eq!(b.rows()[0], "Layer 00", "{name}");
        b.key(Key::Z, egui::Modifiers::COMMAND);
        assert_eq!(b.rows().len(), rows, "{name}: undo does not bring the old search back");
        b.key(Key::Escape, Default::default());
    }
}

#[test]
fn v2970_clicking_the_search_box_keeps_the_list_open() {
    let mut b = Bench::new();
    for (path, name) in [(&["one"][..], "one"), (&["menu", "sub"][..], "sub")] {
        for item in path {
            b.click_on(item);
        }
        assert!(b.has("search") && b.has_keyboard(), "{name}");
        b.click_on("search");
        assert!(b.has("search") && b.has_keyboard(), "{name}: still open");
        b.type_text("KICK");
        b.click_on("kick");
        assert_eq!(b.picked.pop(), Some((name, 31)));
        assert!(b.rows().is_empty(), "{name}: a pick closes it");
    }
}

#[test]
fn v2970_a_list_that_stays_open_keeps_its_search_after_a_pick() {
    let mut b = Bench::new();
    b.click_on("two");
    b.type_text("KICK");
    b.click_on("kick");
    b.click_on("Kick");
    assert_eq!(b.picked, [("two", 31), ("two", 30)]);
    assert_eq!(b.rows(), ["Kick", "kick"]);
    assert!(b.has_keyboard(), "typing goes on after a pick");
    b.click_on("menu");
    assert!(b.rows().is_empty() && b.has("sub"), "a click outside closes it");
}

#[test]
fn v2970_each_list_has_its_own_search_and_focus() {
    let mut b = Bench::new();
    b.click_on("one");
    let first = b.ctx.memory(|m| m.focused());
    b.type_text("KICK");
    // Straight to the other dropdown: no pass without an open list between.
    b.click_on("two");
    let second = b.ctx.memory(|m| m.focused());
    assert!(b.has("search") && b.rows()[0] == "Layer 00", "no search carried over: {:?}", b.texts);
    assert!(first.is_some() && second.is_some() && first != second, "{first:?} {second:?}");
    b.key(Key::Escape, Default::default());

    // A menu and its submenu are open together, each with its own search.
    b.click_on("menu");
    b.type_text("SU");
    let outer = b.ctx.memory(|m| m.focused());
    b.click_on("sub");
    assert!(b.has("SU") && b.has("search"), "{:?}", b.texts);
    assert_ne!(b.ctx.memory(|m| m.focused()), outer);
    b.type_text("KICK");
    assert!(b.has("SU") && b.has("KICK"), "{:?}", b.texts);
    assert_eq!(b.rows(), ["Kick", "kick"]);
}

#[test]
fn v2970_search_box_stays_in_view_while_the_rows_scroll() {
    let mut b = Bench::new();
    b.click_on("one");
    assert!(b.has("search"), "the search box shows");
    let (top, list) = (b.at("search"), b.popup.expect("open list"));
    b.step(vec![egui::Event::PointerMoved(list.center())]);
    for _ in 0..30 {
        b.step(vec![egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -200.0),
            modifiers: Default::default(),
            phase: egui::TouchPhase::Move,
        }]);
    }
    assert_eq!(b.rows().last(), Some(&"kick"), "the wheel reaches the last row");
    assert_eq!((b.at("search"), b.popup), (top, Some(list)));
    b.type_text("layer");
    assert_eq!(b.rows()[0], "Layer 00", "a new search starts at the top");
}
