//! v3690 (card t_714f6f4d): the search key finds effects to add in the FX chain
//! window opened or clicked last, floating or docked. The pins drive
//! `handle_shortcuts` and `ui_root`, and read what is painted.
use super::tests::{headless_app, moved, test_time};
use super::*;

const SCREEN: egui::Vec2 = egui::vec2(1440.0, 853.0);
const BOX: &str = "name or type";
/// In the chain of track 2 from the start.
const INSTALLED: &str = "overdrive";
/// Two plugins of one name, in two files.
const TWIN: &str = "[VST3] Twin \u{2014} ";
/// A free spot of the arranger, beside the window in both placements.
const ELSEWHERE: egui::Pos2 = egui::pos2(720.0, 500.0);

struct Rig {
    app: App,
    ctx: egui::Context,
    texts: Vec<(String, egui::Rect)>,
}

impl Rig {
    /// Two tracks and the chain window of `t`, opened but not clicked.
    fn new(tag: &str, t: usize, docked: bool) -> Self {
        let mut app = headless_app(tag);
        (app.show_mixer, app.show_master) = (false, false);
        app.n_tracks = 2;
        app.vst_scanned = true; // no live plugin scan
        let plugin = |file: &str, name: &str, vendor: &str| crate::vsthost::VstEntry {
            path: format!("/nonexistent/{file}.vst3").into(),
            kind: crate::vsthost::VstKind::V3,
            plugin_id: None,
            name: name.into(),
            vendor: vendor.into(),
            instrument: name == "TwinSynth",
            error: (name == "TwinBroken").then(|| "no entry point".into()),
        };
        app.vst_scan = vec![
            plugin("a", "Twin", "First"),
            plugin("b", "Twin", "Second"),
            plugin("c", "TwinSynth", "First"),
            plugin("d", "TwinBroken", "First"),
            plugin("e", "Other", "First"),
        ];
        app.add_fx_script(t, INSTALLED);
        let ctx = egui::Context::default();
        ctx.global_style_mut(|s| s.animation_time = 0.0);
        let mut rig = Self { app, ctx, texts: vec![] };
        rig.settle();
        rig.app.open_chain_window(t);
        rig.settle();
        if docked {
            let idx = rig.idx(t);
            dock_at(&mut rig.app, idx, 1, egui::pos2(1430.0, 400.0));
            rig.settle();
        }
        assert_eq!(is_docked(&rig.app, rig.idx(t)), docked);
        rig
    }

    fn idx(&self, t: usize) -> usize {
        4 + self.app.dyn_wins.iter().position(|w| w.kind == DynKind::Chain(t)).expect("chain window")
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

    fn all(&self, label: &str) -> Vec<egui::Rect> {
        self.texts.iter().filter(|(t, _)| t.starts_with(label)).map(|(_, r)| *r).collect()
    }

    fn shows(&self, label: &str) -> bool {
        !self.all(label).is_empty()
    }

    fn click_text(&mut self, label: &str) {
        let r = *self.all(label).last().unwrap_or_else(|| panic!("{label:?} in {:?}", self.texts));
        self.click(r.center());
    }

    fn rack_searching(&self) -> bool {
        self.app.rack_search.is_some()
    }

    /// The row of script `stem` as the add dropdown and the results show it.
    fn script(&self, stem: &str) -> String {
        format!("{}  ({stem})", self.app.fx_registry.desc(stem).expect("bundled effect").name)
    }

    /// The chain of `t`: script stems and plugin paths.
    fn chain(&self, t: usize) -> Vec<String> {
        let rows = if t == FX_MASTER { &self.app.master_fx_rows } else { &self.app.fx_rows[t] };
        let id = |r: &ChainRow| match r {
            ChainRow::Script { stem, .. } => stem.clone(),
            ChainRow::Vst { path, .. } => path.clone(),
        };
        rows.iter().map(id).collect()
    }
}

#[test]
fn v3690_ctrl_f_finds_scripts_and_plugins_for_this_chain() {
    for docked in [false, true] {
        let mut rig = Rig::new("v3690pick", 1, docked);
        let (chorus, own) = (rig.script("chorus"), rig.app.fx_registry.desc(INSTALLED).unwrap().name.clone());
        assert!(!rig.shows(BOX) && rig.shows(&own), "docked {docked}: no box before the key");

        rig.find();
        assert!(rig.shows(BOX), "docked {docked}: the chain window's box opens");
        assert!(rig.ctx.text_edit_focused(), "docked {docked}: and has the keyboard");
        assert!(!rig.rack_searching(), "docked {docked}: the rack stays as it is");
        assert!(!rig.shows(&chorus), "docked {docked}: nothing is listed for an empty box");

        // Hosted effects, in any letter case. An instrument is no effect, and
        // a file that failed to open says so.
        rig.type_text("tWiN");
        assert_eq!(rig.all(TWIN).len(), 2, "docked {docked}: {:?}", rig.texts);
        assert!(rig.shows("\u{d7} TwinBroken") && !rig.shows("[VST3] TwinSynth"), "docked {docked}");
        assert!(!rig.shows("[VST3] Other") && !rig.shows(&chorus), "docked {docked}");
        assert!(rig.shows(&own), "docked {docked}: the chain itself is not filtered");
        assert_eq!(rig.app.status, "effect search \u{b7} 3 match(es)");
        rig.click_text("\u{d7} TwinBroken");
        assert_eq!(rig.chain(1), [INSTALLED], "docked {docked}: a broken file adds nothing");
        // Two of one name: the clicked row's own file is added.
        rig.click_text("[VST3] Twin \u{2014} Second");
        assert_eq!(rig.chain(1), [INSTALLED, "/nonexistent/b.vst3"], "docked {docked}");

        // Esc closes the box; the next search is empty.
        rig.escape();
        assert!(!rig.shows(BOX) && !rig.shows(TWIN), "docked {docked}: the window is as before");
        assert_eq!(rig.app.status, "effect search closed");
        assert!(rig.app.chain_open(1) && !rig.rack_searching(), "docked {docked}");
        rig.find();
        assert!(rig.shows(BOX), "docked {docked}: an empty box");

        // A stock effect.
        rig.type_text("chorus");
        assert!(rig.shows(&chorus) && !rig.shows("[VST3] "), "docked {docked}");
        rig.click_text(&chorus);
        assert_eq!(rig.chain(1), [INSTALLED, "/nonexistent/b.vst3", "chorus"], "docked {docked}");
        assert!(rig.chain(0).is_empty() && rig.chain(FX_MASTER).is_empty(), "docked {docked}: this chain only");
    }
}

/// Ctrl+F with a dropdown open: the search takes its place. Afterwards both
/// dropdowns list everything again.
#[test]
fn v3690_the_search_replaces_an_open_dropdown() {
    let mut rig = Rig::new("v3690drop", 1, false);
    let first = rig.script(&rig.app.fx_registry.pickable_stems()[0]);
    rig.click_text("+ effect");
    assert!(rig.shows(&first));
    rig.find();
    assert!(!egui::Popup::is_any_open(&rig.ctx) && !rig.shows(&first), "the dropdown closed");
    assert!(rig.shows(BOX) && rig.ctx.text_edit_focused() && !rig.rack_searching());
    rig.type_text("zzz");
    assert!(rig.shows("no matches") && rig.app.status.contains("no match for"), "{}", rig.app.status);

    rig.escape();
    assert!(!rig.shows("no matches"));
    rig.click_text("+ effect");
    assert!(rig.shows(&first), "the whole script list");
    rig.escape();
    rig.click_text("+ VST plugin");
    assert!(rig.shows(TWIN) && rig.shows("[VST3] Other"), "the whole plugin list");

    // v4070: the plugin dropdown has its own search, and Ctrl+F replaces it too.
    rig.type_text("other");
    assert!(rig.shows("[VST3] Other") && !rig.shows(TWIN), "{:?}", rig.texts);
    rig.find();
    assert!(!egui::Popup::is_any_open(&rig.ctx) && rig.shows(BOX), "an empty window search");
    rig.type_text("second twin");
    assert_eq!(rig.all(TWIN).len(), 1, "the window still matches words in any order");
    assert_eq!(rig.chain(1), [INSTALLED]);
}

#[test]
fn v3690_the_key_goes_to_the_chain_window_used_last() {
    for docked in [false, true] {
        let mut rig = Rig::new("v3690route", 1, docked);
        rig.click(ELSEWHERE);
        rig.find();
        assert!(rig.rack_searching() && !rig.shows(BOX), "docked {docked}: away from it the rack is searched");

        // Back in the window, with the rack's search still open.
        rig.click_text("Chain (top = first)");
        rig.find();
        assert!(rig.shows(BOX), "docked {docked}");
        rig.escape();
        assert!(!rig.shows(BOX) && rig.rack_searching(), "docked {docked}: Esc closes only this search");
        rig.escape();
        assert!(!rig.rack_searching() && rig.app.chain_open(1), "docked {docked}: the next one the rack's");

        // A closed window leaves the key to the rack.
        rig.click_text("Chain (top = first)");
        rig.app.close_chain_window(1);
        rig.settle();
        rig.find();
        assert!(rig.rack_searching(), "docked {docked}");
    }
}

/// Several chain windows: each keeps its own search and adds to its own chain.
/// Asking for an open one again hands it the key.
#[test]
fn v3690_each_chain_window_searches_for_itself() {
    let mut rig = Rig::new("v3690many", 1, false);
    let idx = rig.idx(1);
    dock_at(&mut rig.app, idx, 1, egui::pos2(1430.0, 400.0));
    rig.settle();
    rig.find();
    rig.type_text("chorus");
    let chorus = rig.script("chorus");
    assert_eq!(rig.all(&chorus).len(), 1);

    // MASTER hosts no plugins, so it finds none.
    rig.app.open_chain_window(FX_MASTER);
    rig.settle();
    assert_eq!(rig.all(&chorus).len(), 1, "the new window has no query");
    rig.find();
    rig.type_text("twin");
    assert!(rig.shows("no matches") && !rig.shows(TWIN), "{:?}", rig.texts);
    rig.escape();
    assert_eq!(rig.all(&chorus).len(), 1, "the other window's results stay");
    rig.find();
    rig.type_text("flanger");
    let flanger = rig.script("flanger");
    rig.click_text(&flanger);
    assert_eq!(rig.chain(FX_MASTER), ["flanger"]);
    assert_eq!(rig.chain(1), [INSTALLED]);

    rig.app.open_chain_window(1);
    rig.settle();
    rig.escape();
    assert!(!rig.shows(&chorus) && rig.shows(&flanger), "the key went back to track 2's window");
}

/// The box is above the scrolling part, and a new query starts at the top.
#[test]
fn v3690_the_box_stays_in_view_and_results_start_at_the_top() {
    let mut rig = Rig::new("v3690scroll", 1, true);
    for _ in 0..40 {
        rig.app.add_fx_script(1, INSTALLED);
    }
    rig.settle();
    rig.find();
    let (hint, head) = (rig.all(BOX), rig.all("Chain (top = first)")[0]);
    rig.step(Default::default(), vec![moved(head.center())]);
    for _ in 0..4 {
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
    assert!(!rig.shows("Chain (top = first)"), "the chain scrolled");
    assert_eq!(rig.all(BOX), hint, "the box did not");
    rig.type_text("chorus");
    assert!(rig.shows(&rig.script("chorus")), "the result is in view");
}
