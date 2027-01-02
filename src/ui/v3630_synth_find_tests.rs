//! v3630 (card t_814f60d2): the search key filters the synth picker while it is
//! the window opened or clicked last, floating or docked. Otherwise the key
//! still searches the rack. The pins drive `handle_shortcuts` and `ui_root`.
use super::tests::{headless_app, moved, test_time};
use super::*;

const SCREEN: egui::Vec2 = egui::vec2(1440.0, 853.0);
const BOX: &str = "name or type";
const PIANO: &str = "[rust]  piano";
const SAMPLER: &str = "[rust]  sampler";
const HOSTED: &str = "[vst3]  FakeSynth";

struct Rig {
    app: App,
    ctx: egui::Context,
    texts: Vec<(String, egui::Rect)>,
}

impl Rig {
    /// The picker of the second of two tracks, opened but not clicked.
    fn new(tag: &str, docked: bool) -> Self {
        let mut app = headless_app(tag);
        (app.show_mixer, app.show_master) = (false, false);
        app.n_tracks = 2;
        app.vst_scanned = true; // no live plugin scan
        let plugin = |i: usize| crate::vsthost::VstEntry {
            path: format!("/nonexistent/{i}.vst3").into(),
            kind: crate::vsthost::VstKind::V3,
            plugin_id: None,
            name: if i == 0 { "FakeSynth".into() } else { format!("Other {i:02}") },
            vendor: String::new(),
            instrument: true,
            error: None,
        };
        app.vst_scan = (0..30).map(plugin).collect();
        let ctx = egui::Context::default();
        ctx.global_style_mut(|s| s.animation_time = 0.0);
        let mut rig = Self { app, ctx, texts: vec![] };
        rig.settle();
        rig.app.synth_pick = Some(1);
        rig.settle();
        if docked {
            let idx = rig.idx();
            dock_at(&mut rig.app, idx, 1, egui::pos2(1430.0, 400.0));
            rig.settle();
        }
        assert_eq!(is_docked(&rig.app, rig.idx()), docked);
        rig
    }

    fn idx(&self) -> usize {
        4 + self.app.dyn_wins.iter().position(|w| w.kind == DynKind::Synths(1)).expect("picker")
    }

    fn step(&mut self, modifiers: egui::Modifiers, mut events: Vec<egui::Event>) {
        events.insert(0, egui::Event::ModifiersChanged(modifiers));
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
            time: Some(test_time()),
            events,
            ..Default::default()
        };
        let app = &mut self.app;
        let mut out = self.ctx.run_ui(raw, |ui| {
            app.handle_shortcuts(ui.ctx());
            app.ui_root(ui);
        });
        out.textures_delta.clear();
        let text = |s: &egui::epaint::ClippedShape| {
            let egui::Shape::Text(t) = &s.shape else { return None };
            let r = t.galley.rect.translate(t.pos.to_vec2());
            s.clip_rect.contains(r.center()).then(|| (t.galley.text().to_string(), r))
        };
        self.texts = out.shapes.iter().filter_map(text).collect();
    }

    fn settle(&mut self) {
        for _ in 0..4 {
            self.step(Default::default(), vec![]);
        }
    }

    fn key(&mut self, key: egui::Key, modifiers: egui::Modifiers) {
        for pressed in [true, false] {
            let event = egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
            self.step(modifiers, vec![event]);
        }
        self.settle();
    }

    fn find(&mut self) {
        self.key(egui::Key::F, egui::Modifiers::COMMAND);
    }

    fn escape(&mut self) {
        self.key(egui::Key::Escape, Default::default());
    }

    fn type_text(&mut self, text: &str) {
        self.step(Default::default(), vec![egui::Event::Text(text.into())]);
        self.settle();
    }

    fn click(&mut self, pos: egui::Pos2) {
        self.step(Default::default(), vec![moved(pos)]);
        for pressed in [true, false] {
            let (button, modifiers) = (egui::PointerButton::Primary, Default::default());
            self.step(modifiers, vec![egui::Event::PointerButton { pos, button, pressed, modifiers }]);
        }
        self.settle();
    }

    /// A click on a free spot of the grid. Where the docks end depends on the
    /// layout, so the spot comes from the grid as painted.
    fn click_elsewhere(&mut self) {
        let grid = self.app.grid_vis;
        let pos = egui::pos2(grid.right() - 100.0, grid.bottom() - 20.0);
        assert!(grid.contains(pos) && !self.app.dyn_win_under(&self.ctx, DynKind::Synths(1), pos), "{grid:?}");
        self.click(pos);
        assert!(self.app.knob_learn.is_none(), "the click hit a control of another window");
    }

    fn at(&self, label: &str) -> Option<egui::Rect> {
        self.texts.iter().rev().find(|(t, _)| t.starts_with(label)).map(|(_, r)| *r)
    }

    fn shows(&self, label: &str) -> bool {
        self.at(label).is_some()
    }

    fn click_text(&mut self, label: &str) {
        let r = self.at(label).unwrap_or_else(|| panic!("{label:?} in {:?}", self.texts));
        self.click(r.center());
    }

    fn rack_searching(&self) -> bool {
        self.app.rack_search.is_some()
    }
}

#[test]
fn v3630_ctrl_f_filters_the_picker_and_picks_for_its_track() {
    for docked in [false, true] {
        let mut rig = Rig::new("v3630pick", docked);
        assert!(rig.shows(PIANO) && !rig.shows(BOX), "docked {docked}: no box before the key");

        rig.find();
        assert!(rig.shows(BOX), "docked {docked}: the picker's box opens");
        assert!(rig.ctx.text_edit_focused(), "docked {docked}: and has the keyboard");
        assert!(!rig.rack_searching(), "docked {docked}: the rack stays as it is");

        // A hosted instrument, in any letter case.
        rig.type_text("fAkE");
        assert!(rig.shows(HOSTED), "docked {docked}");
        assert!(!rig.shows(PIANO) && !rig.shows(SAMPLER) && !rig.shows("[vst3]  Other"), "docked {docked}");
        assert!(rig.app.status.contains("1 match"), "{}", rig.app.status);
        rig.click_text(HOSTED);
        assert_eq!(rig.app.track_synth[1].as_deref(), Some("vst3:/nonexistent/0.vst3"), "docked {docked}");
        assert_eq!(rig.app.track_synth[0], None, "docked {docked}: the other track is left alone");

        // Esc closes the box and shows everything; the next search is empty.
        rig.escape();
        assert!(rig.shows(PIANO) && !rig.shows(BOX), "docked {docked}: the list is whole again");
        assert_eq!(rig.app.status, "synth search closed");
        assert_eq!(rig.app.synth_pick, Some(1), "docked {docked}: the picker stays open");
        assert!(!rig.rack_searching(), "docked {docked}");
        rig.find();
        assert!(rig.shows(BOX), "docked {docked}: an empty box");

        // A script synth, by type and name.
        rig.type_text("rust sampler");
        assert!(rig.shows(SAMPLER) && !rig.shows(PIANO) && !rig.shows("[vst3]"), "docked {docked}");
        rig.click_text(SAMPLER);
        assert_eq!(rig.app.track_synth[1].as_deref(), Some("sampler"), "docked {docked}");
        assert_eq!(rig.app.track_synth[0], None, "docked {docked}");
    }
}

#[test]
fn v3630_the_key_goes_to_the_window_used_last() {
    for docked in [false, true] {
        let mut rig = Rig::new("v3630route", docked);
        rig.click_elsewhere();
        rig.find();
        assert!(rig.rack_searching(), "docked {docked}: away from the picker the rack is searched");
        assert!(!rig.shows(BOX), "docked {docked}");

        // Back in the picker, with the rack's search still open.
        rig.click_text("Synthesizers (click");
        rig.find();
        assert!(rig.shows(BOX), "docked {docked}: a click in the picker makes the key its own");
        rig.type_text("zzz");
        assert!(rig.shows("no matches") && rig.app.status.contains("no match for"), "{}", rig.app.status);
        rig.escape();
        assert!(rig.shows(PIANO) && rig.rack_searching(), "docked {docked}: Esc closes only the picker's search");
        rig.escape();
        assert!(!rig.rack_searching(), "docked {docked}: the next one closes the rack's");
        assert_eq!(rig.app.synth_pick, Some(1), "docked {docked}");

        // A closed picker leaves the key to the rack.
        rig.click_text("Synthesizers (click");
        rig.app.synth_pick = None;
        rig.settle();
        rig.find();
        assert!(rig.rack_searching(), "docked {docked}");
    }
}

/// The mixer's synth button asks for the picker, also when it is open already.
#[test]
fn v3630_the_synth_button_hands_the_key_to_an_open_picker() {
    let mut rig = Rig::new("v3630chip", false);
    rig.app.show_mixer = true;
    rig.settle();
    rig.click_elsewhere();
    let chip = |(t, r): &(String, egui::Rect)| t.starts_with("\u{266a} piano").then_some(*r);
    let chips: Vec<_> = rig.texts.iter().filter_map(chip).collect();
    assert_eq!(chips.len(), 2, "one synth button per track: {:?}", rig.texts);
    rig.click(chips[1].center());
    assert_eq!(rig.app.synth_pick, Some(1));
    rig.find();
    assert!(rig.shows(BOX) && !rig.rack_searching());
    rig.type_text("/");
    assert!(rig.shows("no matches"), "only the displayed row is searched, not a folder separator");

    // Switch tracks while the first search is still open.
    rig.click(chips[0].center());
    assert_eq!(rig.app.synth_pick, Some(0));
    assert!(rig.shows(PIANO) && !rig.shows(BOX), "the new track has no filter yet");
    rig.find();
    rig.type_text("sampler");
    rig.click_text(SAMPLER);
    assert_eq!(rig.app.track_synth[0].as_deref(), Some("sampler"));
    assert_eq!(rig.app.track_synth[1], None);
}

/// The box is above the scrolling list, and a new query starts at the top.
#[test]
fn v3630_the_box_stays_in_view_and_results_start_at_the_top() {
    for docked in [false, true] {
        let mut rig = Rig::new("v3630scroll", docked);
        rig.find();
        let (hint, piano) = (rig.at(BOX).expect("box"), rig.at(PIANO).expect("first row"));
        rig.step(Default::default(), vec![moved(piano.center())]);
        for _ in 0..6 {
            rig.step(Default::default(), vec![egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -120.0),
                phase: egui::TouchPhase::Move,
                modifiers: Default::default(),
            }]);
        }
        for _ in 0..4 {
            rig.settle(); // the wheel's glide ends
        }
        assert!(!rig.shows(PIANO), "docked {docked}: the list scrolled");
        assert_eq!(rig.at(BOX), Some(hint), "docked {docked}: the box did not");
        rig.type_text("o");
        assert!(rig.shows(PIANO), "docked {docked}: the first match is in view");
    }
}
