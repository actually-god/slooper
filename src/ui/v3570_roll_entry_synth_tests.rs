//! v3570 (card t_749f6c58): every row of the piano roll's `preview:` list has
//! a synth button. It opens the synth picker for that row's track, whatever is
//! selected or ticked; the default row's picks the synth of previews that go
//! through no track. The pins drive the roll through `ui_root`.
use super::tests::{headless_app, moved, test_time};
use super::*;

const CHIP: &str = "\u{266a} synth";
const NAMES: [&str; 3] = ["Bass", "Lead", "Keys"];

struct Rig {
    app: App,
    ctx: egui::Context,
    /// Visible texts of the last frame, in paint order.
    texts: Vec<(String, egui::Rect)>,
    /// Those of them in an open list.
    list: Vec<(String, egui::Rect)>,
}

impl Rig {
    /// Three tracks: the first is selected, the last is ticked for previews.
    fn new(tag: &str) -> Self {
        let mut app = headless_app(tag);
        (app.show_rack, app.show_mixer, app.show_master) = (false, false, false);
        app.n_tracks = 3;
        for (t, name) in NAMES.into_iter().enumerate() {
            app.arr.set_track_name(t, name);
        }
        app.vst_scanned = true; // no live plugin scan
        app.track_sel = vec![0];
        (app.preview_tracks, app.preview_picked) = (vec![2], true);
        app.save_config();
        app.roll_open_or_retarget(None);
        let ctx = egui::Context::default();
        ctx.global_style_mut(|s| s.animation_time = 0.0);
        let mut rig = Self { app, ctx, texts: vec![], list: vec![] };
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
            let layers: Vec<_> = ui.memory(|m| m.layer_ids().collect());
            *list = ui.ctx().graphics(|g| {
                let open = layers.iter().filter(|l| l.order == egui::Order::Foreground);
                open.filter_map(|l| g.get(*l)).flat_map(|p| p.all_entries()).filter_map(text).collect()
            });
        });
        out.textures_delta.clear();
        self.texts = out.shapes.iter().filter_map(text).collect();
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

    fn type_text(&mut self, text: &str) {
        for c in text.chars() {
            self.step(vec![egui::Event::Text(c.to_string())]);
        }
        self.settle();
    }

    /// The last painted text that starts with `label`.
    fn at(&self, label: &str) -> egui::Rect {
        let hit = self.texts.iter().rev().find(|(t, _)| t.starts_with(label));
        hit.unwrap_or_else(|| panic!("{label:?} is not visible in {:?}", self.texts)).1
    }

    fn open_list(&mut self) {
        let cap = self.at("preview:");
        self.click(egui::pos2(cap.right() + 40.0, cap.center().y));
        assert!(!self.list.is_empty(), "the list is open");
    }

    /// Ticking leaves the list open; a click outside closes it.
    fn close_list(&mut self) {
        self.click(egui::pos2(1430.0, 845.0));
        assert!(self.list.is_empty(), "the list is closed");
    }

    /// The list's rows: name and the synth button beside it.
    fn rows(&self) -> Vec<(String, egui::Rect, egui::Rect)> {
        let names = self.list.iter().filter(|(t, _)| t.starts_with("default (") || t.contains(" \u{b7} "));
        let rows = names.map(|(name, r)| {
            let chip = self.list.iter().find(|(t, c)| t == CHIP && (c.center().y - r.center().y).abs() < 4.0);
            (name.clone(), *r, chip.unwrap_or_else(|| panic!("{name:?} has no synth button: {:?}", self.list)).1)
        });
        rows.collect()
    }

    /// Open the list, click the synth button of the row called `name`.
    fn chip(&mut self, name: &str) {
        self.open_list();
        let rows = self.rows();
        let row = rows.iter().find(|r| r.0.starts_with(name)).unwrap_or_else(|| panic!("{name:?} in {rows:?}"));
        self.click(row.2.center());
        assert!(self.list.is_empty(), "the list closes so that it cannot cover the picker");
    }

    /// Ticked tracks, now and in the saved config.
    fn ticks(&self) -> (Vec<usize>, Vec<u32>) {
        (self.app.preview_route(), Config::load().preview_tracks)
    }

    fn synths(&self) -> Vec<Option<String>> {
        self.app.track_synth[..3].to_vec()
    }

    /// Is the picker the window under the pointer at its own first row?
    fn picker_in_front(&self) -> bool {
        let at = self.at("[rust]  piano").center();
        self.ctx.layer_id_at(at) == Some(egui::LayerId::new(egui::Order::Middle, synth_pick_id(self.app.synth_pick.unwrap())))
    }

    /// Which script a held key plays without a track, by its number of knobs.
    fn held_knobs(&mut self) -> usize {
        self.app.stop_previews();
        self.app.audition_note(60);
        let voices = self.app.backend.engine.audition_snapshot();
        assert_eq!(voices.iter().map(|v| v.track).collect::<Vec<_>>(), [crate::audio::AUD_PV]);
        let n = knobs(voices[0].inst.as_deref());
        self.app.stop_previews();
        n
    }
}

fn knobs(h: Option<&SynthHandle>) -> usize {
    match h {
        Some(SynthHandle::Script(s)) => s.values().len(),
        _ => panic!("a script"),
    }
}

#[test]
fn v3570_each_track_row_picks_its_own_synth() {
    let mut rig = Rig::new("v3570rows");
    rig.open_list();
    let rows = rig.rows();
    assert_eq!(rows.len(), 4, "the default row and three tracks: {rows:?}");
    for (name, text, chip) in &rows {
        assert!(chip.left() > text.right(), "{name}: the button is right of the name");
        assert_eq!(chip.left(), rows[0].2.left(), "{name}: the buttons share one column");
    }
    let lead = rows[2].1.center();
    rig.click(lead);
    assert_eq!(rig.ticks(), (vec![1, 2], vec![1, 2]), "a name still ticks");
    assert!(!rig.list.is_empty(), "and the list stays open for the next one");
    rig.click(lead);
    assert_eq!(rig.ticks(), (vec![2], vec![2]), "and unticks");
    rig.close_list();

    // Track 2 is neither selected nor ticked.
    rig.chip("Lead");
    assert_eq!(rig.app.synth_pick, Some(1), "the row's own track, not the selected one");
    assert!(rig.texts.iter().any(|t| t.0.contains("SYNTHS \u{2014} Lead")), "the window names it");
    assert!(rig.picker_in_front());
    assert_eq!(rig.ticks(), (vec![2], vec![2]), "opening it ticks nothing");
    let pad = rig.at("[rust]  pad").center();
    rig.click(pad);
    assert_eq!(rig.synths(), [None, Some("pad".into()), None], "only that track changes: {}", rig.app.status);
    assert_eq!((rig.ticks(), &rig.app.track_sel), ((vec![2], vec![2]), &vec![0]), "routing and selection stay");
    assert!(rig.app.status.starts_with("Lead: synth"), "{}", rig.app.status);

    // Found by search, and asked for again while the picker is behind the roll.
    let roll = rig.app.dyn_wins.iter().find(|w| w.kind == DynKind::Roll).unwrap().rect;
    rig.click(egui::pos2(roll[0] + roll[2] * 0.5, roll[1] + roll[3] - 6.0));
    assert!(!rig.picker_in_front());
    rig.open_list();
    rig.type_text("lead");
    let rows = rig.rows();
    assert_eq!(rows.len(), 1, "{rows:?}");
    rig.click(rows[0].2.center());
    assert_eq!(rig.app.synth_pick, Some(1));
    assert!(rig.picker_in_front(), "it comes to the front");
    let fm = rig.at("[rust]  fm").center();
    rig.click(fm);
    assert_eq!(rig.synths(), [None, Some("fm".into()), None]);
    rig.chip("Keys");
    let drums = rig.at("[rust]  drums").center();
    rig.click(drums);
    assert_eq!(rig.synths(), [None, Some("fm".into()), Some("drums".into())], "a ticked track");
    assert_eq!(rig.ticks(), (vec![2], vec![2]));
}

#[test]
fn v3570_the_default_row_picks_a_preview_only_synth() {
    let mut rig = Rig::new("v3570default");
    let plugin = crate::vsthost::VstEntry {
        path: "/v3570/Organ.vst3".into(),
        kind: crate::vsthost::VstKind::V3,
        name: "Organ".into(),
        vendor: String::new(),
        instrument: true,
        plugin_id: None,
        error: None,
    };
    rig.app.vst_scan = vec![plugin];
    assert_eq!(rig.app.preview_default_label(), "default (piano)");

    rig.chip("default (piano)");
    let choices: Vec<&str> = rig.texts.iter().map(|t| t.0.as_str()).filter(|t| t.starts_with('[')).collect();
    assert!(choices.contains(&"[rust]  pad") && choices.contains(&"[rust]  drums"), "{choices:?}");
    let needs_track = ["sampler", "granular", "Organ"];
    assert!(!choices.iter().any(|c| needs_track.iter().any(|n| c.contains(n))), "{choices:?}");
    assert!(rig.picker_in_front());
    assert!(rig.texts.iter().any(|t| t.0 == "SYNTHS \u{2014} preview"), "the whole title shows");
    let pad = rig.at("[rust]  pad").center();
    rig.click(pad);
    assert_eq!(rig.synths(), [None, None, None], "no track changed");
    assert_eq!(rig.ticks(), (vec![2], vec![2]), "no tick changed");
    assert_eq!(rig.app.status, "preview without a track: default (pad)");

    // Its row says so, and previews through it once it is the route.
    rig.open_list();
    let row = rig.rows()[0].clone();
    assert_eq!(row.0, "default (pad)");
    rig.click(row.1.center());
    rig.close_list();
    assert!(rig.app.preview_route().is_empty());
    assert_eq!(rig.app.status, "preview \u{b7} default (pad)");
    let (pad_knobs, piano_knobs) = (6, 2);
    assert_eq!(rig.held_knobs(), pad_knobs, "a held key");
    let events = [(0, 3, 0, 60, 100)];
    let through_pad = rig.app.audition_render(&events, 1.0).unwrap();
    // A track without an instrument keeps the piano, even its last resort.
    rig.app.backend.engine.set_default_synth(None);
    let voice = rig.app.audition_voice(0).unwrap();
    assert_eq!(knobs(voice.as_deref()), piano_knobs);

    // The next launch has it; the piano comes back from the same list.
    let saved = Config::load();
    assert_eq!((saved.preview_synth.as_str(), saved.preview_piano), ("pad", true));
    assert_eq!(App::new(Backend::start()).preview_default_label(), "default (pad)");
    rig.chip("default (pad)");
    let piano = rig.at("[rust]  piano").center();
    rig.click(piano);
    assert_eq!(rig.app.status, "preview without a track: default (piano)");
    assert_eq!(rig.held_knobs(), piano_knobs);
    let through_piano = rig.app.audition_render(&events, 1.0).unwrap();
    assert!(through_pad[..] != through_piano[..] && through_pad.iter().any(|s| s.abs() > 1e-3), "a pattern preview");

    // A script that is gone, or one that needs a track's sample, is not used.
    for stem in ["gone", "sampler"] {
        rig.app.use_preview_synth(stem);
        assert_eq!(rig.app.preview_default_label(), "default (piano)", "{stem}");
        assert_eq!(rig.held_knobs(), piano_knobs, "{stem}");
    }
}

#[test]
fn v3570_the_preview_picker_has_its_own_window_key() {
    let kind = DynKind::Synths(PREVIEW_SYNTH);
    assert_eq!(kind.key(), "synths:preview");
    assert!(DynKind::from_key("synths:preview") == Some(kind));
    assert!(DynKind::from_key("synths:4") == Some(DynKind::Synths(4)));
    assert!(DynKind::from_key("synths:128").is_none(), "no second name for it");

    let mut app = headless_app("v3570key");
    app.vst_scanned = true;
    reopen_dyn(&mut app, kind, true);
    let ctx = egui::Context::default();
    for _ in 0..3 {
        super::tests::frame(&mut app, &ctx, vec![]);
    }
    assert!(app.dyn_wins.iter().any(|w| w.kind == kind && w.title == "SYNTHS \u{2014} preview"));
    dyn_set(&mut app, kind, false);
    assert_eq!(app.synth_pick, None);
}
