//! v3320 (card t_9ee58c31): the chooser a dropped patch cable opens has the
//! shared search box. The pins drag real cables in both mixer layouts, with
//! the app's own key handling.
use super::tests::{clear_canvas, headless_app, moved, test_time, v197_mix};
use super::*;
use egui::Key;

const TITLE: &str = "patch T1 OUT > T2 IN";

/// Everything a pick can change: track sidechains, routes, and the sidechain
/// pick of each effect on track 2.
type Patch = (Vec<u128>, Vec<u128>, Vec<Option<u128>>);

struct Rig {
    app: App,
    ctx: egui::Context,
    columns: bool,
    height: f32,
    /// Visible texts of the open chooser, from top to bottom.
    list: Vec<(String, egui::Rect)>,
}

impl Rig {
    /// Four tracks, these effects on track 2, and tracks 1 and 2 selected.
    fn new(tag: &str, columns: bool, stems: &[&str]) -> Self {
        let (mut app, ctx) = if columns {
            v197_mix(tag)
        } else {
            let mut app = headless_app(tag);
            app.drain_events();
            clear_canvas(&mut app);
            (app.show_mixer, app.n_tracks) = (true, 4);
            (app, egui::Context::default())
        };
        ctx.global_style_mut(|s| s.animation_time = 0.0);
        for stem in stems {
            app.add_fx_script(1, stem);
        }
        app.ui_theme = "analog".to_string();
        (app.track_sel, app.selected) = (vec![0, 1], 0);
        let mut rig = Self { app, ctx, columns, height: 853.0, list: vec![] };
        rig.settle();
        rig
    }

    fn step(&mut self, events: Vec<egui::Event>) {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, self.height))),
            time: Some(test_time()),
            events,
            ..Default::default()
        };
        let Self { app, list, .. } = self;
        let mut out = self.ctx.run_ui(raw, |ui| {
            app.handle_shortcuts(ui.ctx());
            app.ui_root(ui);
            let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::new("cable_chooser"));
            *list = ui.ctx().graphics(|g| {
                let shapes = g.get(layer).into_iter().flat_map(|p| p.all_entries());
                let texts = shapes.filter_map(|s| {
                    let egui::Shape::Text(t) = &s.shape else { return None };
                    let r = t.galley.rect.translate(t.pos.to_vec2());
                    let shown = !t.galley.text().is_empty() && s.clip_rect.contains(r.center());
                    shown.then(|| (t.galley.text().to_string(), r))
                });
                texts.collect()
            });
        });
        out.textures_delta.clear();
    }

    fn settle(&mut self) {
        (0..5).for_each(|_| self.step(vec![]));
    }

    fn button(&mut self, pos: egui::Pos2, pressed: bool) {
        let (button, modifiers) = (egui::PointerButton::Primary, Default::default());
        self.step(vec![egui::Event::PointerButton { pos, button, pressed, modifiers }]);
    }

    fn key(&mut self, key: Key, text: Option<&str>) {
        for pressed in [true, false] {
            let (physical_key, repeat, modifiers) = (None, false, Default::default());
            let mut events = vec![egui::Event::Key { key, physical_key, pressed, repeat, modifiers }];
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

    fn jacks(&self) -> Vec<egui::Rect> {
        let g = &self.app.mix_geom;
        if self.columns { g.column_jack.clone() } else { g.strip_jack.clone() }
    }

    /// Drag a cable from the OUT jack of track 1 to the IN jack of track 2, or
    /// the other way round. Both mean track 1 feeds track 2.
    fn patch(&mut self, from_out: bool) {
        let jacks = self.jacks();
        let half = |t: usize| cable_drag::plate_halves_for_pins(jacks[t], self.columns);
        let (out, into) = (half(0).0.center(), half(1).1.center());
        let (from, to) = if from_out { (out, into) } else { (into, out) };
        self.step(vec![moved(from)]);
        self.button(from, true);
        for p in [from + (to - from) * 0.5, to, to] {
            self.step(vec![moved(p)]);
        }
        self.button(to, false);
        self.settle();
        assert_eq!(self.ends(), Some((0, 1)), "the drop opens the chooser: {}", self.app.status);
    }

    /// Sender and receiver of the open chooser.
    fn ends(&self) -> Option<(usize, usize)> {
        self.app.cable_choose.map(|c| (c.snd, c.rcv))
    }

    fn listed(&self) -> Vec<&str> {
        self.list.iter().map(|(t, _)| t.as_str()).collect()
    }

    fn pick(&mut self, label: &str) {
        let hit = self.list.iter().find(|(t, _)| t == label);
        let at = hit.unwrap_or_else(|| panic!("no {label:?} in {:?}", self.list)).1.center();
        self.step(vec![moved(at)]);
        self.button(at, true);
        self.button(at, false);
        self.settle();
        assert!(self.list.is_empty() && self.ends().is_none(), "a pick closes the chooser");
    }

    fn state(&self) -> Patch {
        let (a, n) = (&self.app, self.app.n_tracks);
        (a.sc_send[..n].to_vec(), a.trk_route[..n].to_vec(), a.fx_rows[1].iter().map(chain_row_sc_pick).collect())
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        crate::kit::set_active_palette(None);
        crate::theme::set_active_theme(None);
    }
}

#[test]
fn v3320_cable_choice_search_picks_the_original_row() {
    for columns in [false, true] {
        let tag = if columns { "v3320c" } else { "v3320s" };
        // The overdrive hears no sidechain, so rows and effect slots differ.
        let mut rig = Rig::new(tag, columns, &["overdrive", "sidechain_comp", "vocoder"]);
        let effect = |k: usize| format!("effect {} \u{b7} {}", k + 1, rig.app.fx_slot_name(1, k));
        let (comp, voc) = (effect(1), effect(2));
        let full = [TITLE, "search", "Route (audio)", "Sidechain", "whole track", &comp, &voc];
        let (start, jacks) = (rig.state(), rig.jacks());

        rig.patch(true);
        assert_eq!(rig.listed(), full, "{tag}: the search box sits above every choice");
        assert!(rig.ctx.text_edit_focused(), "{tag}: the search box has the keyboard");

        // Typing narrows the rows. It writes nothing and keeps both ends.
        let status = rig.app.status.clone();
        rig.type_text("EFFECT");
        for (key, text) in [(Key::Enter, None), (Key::ArrowRight, None), (Key::Delete, None), (Key::Space, Some(" "))] {
            rig.key(key, text);
            let rows = rig.listed();
            assert_eq!((rows[0], &rows[2..]), (TITLE, &["Sidechain", &comp, &voc][..]), "{tag}: {key:?}");
        }
        rig.type_text("X");
        assert_eq!(rig.listed(), [TITLE, "EFFECT X", "no matches"], "{tag}");
        assert_eq!((rig.ends(), rig.state()), (Some((0, 1)), start.clone()), "{tag}: typing applies nothing");

        // Escape only closes the chooser: the selected tracks stay selected,
        // and a window behind it stays open.
        rig.app.show_export = true;
        rig.key(Key::Escape, None);
        assert!(std::mem::take(&mut rig.app.show_export), "{tag}: the export window stays open");
        assert!(rig.list.is_empty() && rig.ends().is_none(), "{tag}: {:?}", rig.listed());
        assert!(!rig.ctx.text_edit_focused(), "{tag}: the keyboard is free again");
        assert_eq!((rig.state(), &rig.app.status), (start, &status), "{tag}: nothing was picked");
        assert_eq!(rig.app.track_sel, [0, 1], "{tag}");
        assert_eq!(rig.jacks(), jacks, "{tag}: the jacks keep their place and size");

        // The next cable starts clean, and a match is the original choice.
        rig.patch(false);
        assert_eq!(rig.listed(), full, "{tag}: no search left from the last time");
        rig.type_text("VOC");
        assert_eq!(rig.listed(), [TITLE, "VOC", "Sidechain", &voc], "{tag}");
        rig.pick(&voc);
        let want = |sc, route, comp, voc| (vec![0, sc, 0, 0], vec![route, 0, 0, 0], vec![Some(0), Some(comp), Some(voc)]);
        assert_eq!(rig.state(), want(0, 0, 0, 1), "{tag}: only the vocoder hears track 1");

        rig.patch(true);
        rig.type_text("ROUTE");
        assert_eq!(rig.listed(), [TITLE, "ROUTE", "Route (audio)"], "{tag}");
        rig.pick("Route (audio)");
        assert_eq!(rig.state(), want(0, 1 << 1, 0, 1), "{tag}");

        // The heading finds every row below it.
        rig.patch(true);
        rig.type_text("SIDECHAIN");
        assert_eq!(rig.listed(), [TITLE, "SIDECHAIN", "Sidechain", "whole track", &comp, &voc], "{tag}");
        rig.pick("whole track");
        assert_eq!(rig.state(), want(1, 1 << 1, 0, 1), "{tag}");
    }
}

/// Dropping a cable is no click, so a focused piano roll keeps the keyboard.
/// Escape in the chooser leaves its notes selected.
#[test]
fn v3320_cable_choice_escape_keeps_the_roll_selection() {
    let mut rig = Rig::new("v3320roll", true, &[]);
    rig.patch(true);
    rig.app.roll_open_or_retarget(None);
    let roll = rig.app.piano_roll.as_mut().unwrap();
    let (ch, note, vel, press, start, len, bend) = (0, 60, 100, 0, 480, 120, None);
    roll.pat.notes = vec![crate::midipat::Note { ch, note, vel, press, start, len, bend }];
    roll.sel_notes = vec![0];
    rig.settle();
    rig.app.piano_roll.as_mut().unwrap().focused = true;
    assert!(rig.ctx.text_edit_focused() && rig.ends().is_some());
    rig.key(Key::Escape, None);
    assert!(rig.ends().is_none(), "the first Escape closes the chooser");
    let selected = |rig: &Rig| rig.app.piano_roll.as_ref().unwrap().sel_notes.len();
    assert_eq!(selected(&rig), 1);
    rig.key(Key::Escape, None);
    assert_eq!(selected(&rig), 0, "the next one is the roll's");
}

/// In a low window the rows scroll and the search box stays. The note of a
/// track without sidechain effects is no search result.
#[test]
fn v3320_cable_choice_search_stays_in_view_and_skips_the_note() {
    let mut rig = Rig::new("v3320long", true, &["vocoder"; 12]);
    let last = format!("effect 12 \u{b7} {}", rig.app.fx_slot_name(1, 11));
    rig.patch(true);
    rig.height = 260.0;
    rig.settle();
    assert_eq!(rig.listed()[..3], [TITLE, "search", "Route (audio)"]);
    assert!(!rig.listed().contains(&last.as_str()), "the list is longer than the window");
    let at = rig.list[3].1.center();
    rig.step(vec![moved(at)]);
    for _ in 0..30 {
        let (unit, delta) = (egui::MouseWheelUnit::Point, egui::vec2(0.0, -40.0));
        let (phase, modifiers) = (egui::TouchPhase::Move, Default::default());
        rig.step(vec![egui::Event::MouseWheel { unit, delta, phase, modifiers }]);
    }
    let rows = rig.listed();
    assert_eq!((rows[..2].to_vec(), *rows.last().unwrap()), (vec![TITLE, "search"], last.as_str()));
    rig.type_text("12");
    assert_eq!(rig.listed(), [TITLE, "12", "Sidechain", &last]);
    rig.pick(&last);
    let (picks, others) = (rig.state().2, vec![Some(0); 11]);
    assert_eq!((&picks[..11], picks[11]), (&others[..], Some(1)));

    let mut rig = Rig::new("v3320note", true, &["overdrive"]);
    let note = "no effects with sidechain on in Track 2";
    rig.patch(true);
    assert_eq!(rig.listed(), [TITLE, "search", "Route (audio)", "Sidechain", "whole track", note]);
    rig.type_text("TRACK");
    assert_eq!(rig.listed(), [TITLE, "TRACK", "Sidechain", "whole track"]);
}
