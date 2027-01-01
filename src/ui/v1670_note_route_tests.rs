// v1670 (card t_5f102ac3): the Route popup's "Plugin notes" entry.

/// A hosted plugin with a note output.
struct V1670Entry(V1660Entry);

impl crate::vsthost::StageEntry for V1670Entry {
    fn emits_notes(&self) -> bool {
        true
    }
    fn name(&self) -> &str {
        "v1670seq"
    }
    fn path(&self) -> &std::path::Path {
        self.0.path()
    }
    fn spec(&self) -> &(std::path::PathBuf, crate::vsthost::VstKind) {
        self.0.spec()
    }
    fn kind(&self) -> crate::vsthost::VstKind {
        crate::vsthost::VstKind::V3
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn descs(&self) -> &[crate::vsthost::VstParamDesc] {
        &[]
    }
    fn params(&self) -> &Arc<crate::vsthost::VstParams> {
        self.0.params()
    }
    fn has_editor(&self) -> bool {
        false
    }
    fn set_param(&self, _: usize, _: f32) {}
    fn set_param_rt(&self, _: usize, _: f32) {}
    fn process(&self, _: &[f32], _: &mut [f32]) {}
    fn process_with_midi(&self, _: &[f32], _: &mut [f32], _: &[(usize, [u8; 3])]) {}
    fn all_notes_off(&self) {}
    fn flush(&self) {}
    fn midi_drops(&self) -> u64 {
        0
    }
}

fn v1670_sequencer(app: &mut App, t: usize) {
    let e = V1670Entry(V1660Entry(crate::vsthost::VstParams::new(&[])));
    app.track_synth_inst[t] = Some(Arc::new(crate::audio::SynthHandle::Vst(Arc::new(e))));
}

/// Open track `t`'s Route popup, then its "Plugin notes" list, and click `row`.
fn v1670_pick(app: &mut App, ctx: &egui::Context, t: usize, row: &str) {
    v197_open(app, ctx, t);
    let p = galley_at_last(app, ctx, "Plugin notes: ").expect("entry listed").center();
    click_pt(app, ctx, p);
    for _ in 0..3 {
        frame(app, ctx, vec![]);
    }
    let p = galley_at_last(app, ctx, row).expect("row listed").center();
    click_pt(app, ctx, p);
    for _ in 0..2 {
        frame(app, ctx, vec![key_ev(egui::Key::Escape, egui::Modifiers::NONE)]);
    }
    frame(app, ctx, vec![]);
}

#[test]
fn v1670_route_popup_sends_plugin_notes_to_a_track() {
    let (mut app, ctx) = v197_mix("v1670pick");
    v197_open(&mut app, &ctx, 0);
    assert!(galley_at_last(&mut app, &ctx, "Plugin notes").is_none(), "no note output, no entry");
    frame(&mut app, &ctx, vec![key_ev(egui::Key::Escape, egui::Modifiers::NONE)]);
    v1670_sequencer(&mut app, 0);
    v1670_sequencer(&mut app, 2);
    v1670_pick(&mut app, &ctx, 0, "Track 3");
    assert_eq!(app.backend.engine.note_dest(0), Some(2));
    assert_eq!(app.status, "plugin notes 1 > track 3");
    assert_eq!((app.trk_route[0], app.trk_route_master[0]), (0, true), "audio routing untouched");
    // Track 3 back to Track 1 would loop: its row is disabled, so the click
    // leaves the list open.
    v197_open(&mut app, &ctx, 2);
    let p = galley_at_last(&mut app, &ctx, "Plugin notes: ").unwrap().center();
    click_pt(&mut app, &ctx, p);
    (0..3).for_each(|_| { frame(&mut app, &ctx, vec![]); });
    let p = galley_at_last(&mut app, &ctx, "Off").expect("list open").center();
    let row = galley_at_last(&mut app, &ctx, "Track 1").unwrap().center();
    assert!(row.y > p.y, "the list's own row");
    click_pt(&mut app, &ctx, row);
    (0..3).for_each(|_| { frame(&mut app, &ctx, vec![]); });
    assert!(galley_at_last(&mut app, &ctx, "Off").is_some(), "a greyed row does not answer");
    assert_eq!(app.backend.engine.note_dest(2), None);
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![key_ev(egui::Key::Escape, egui::Modifiers::NONE)]);
    }
    v1670_pick(&mut app, &ctx, 0, "Off");
    assert_eq!(app.backend.engine.note_dest(0), None);
    assert_eq!(app.status, "plugin notes 1 > off");
}

#[test]
fn v1670_note_routes_are_saved_with_the_project() {
    let (mut app, ctx) = v197_mix("v1670save");
    v1670_sequencer(&mut app, 0);
    v1670_pick(&mut app, &ctx, 0, "Track 3");
    let dir = std::env::temp_dir().join("sp-uity-v1670save");
    let path = crate::project::project_path(&dir, "v1670p");
    crate::project::save(&path, &app.build_project("v1670p".into())).expect("save");
    let mut saved = crate::project::load(&path).expect("load");
    assert_eq!(saved.note_routes, [[0, 2]]);

    let (mut app, _) = v197_mix("v1670load");
    app.backend.engine.set_note_dest(3, Some(1)); // the previous project's
    app.apply_load(&dir, &saved, &LoadSel::all());
    let routes = |app: &App| -> Vec<_> { (0..4).map(|t| app.backend.engine.note_dest(t)).collect() };
    assert_eq!(routes(&app), [Some(2), None, None, None]);
    // A damaged file: loops and unknown tracks are left out.
    saved.note_routes = vec![[0, 1], [1, 0], [2, 9_999]];
    app.apply_load(&dir, &saved, &LoadSel::all());
    assert_eq!(routes(&app), [Some(1), None, None, None]);
    // A project from before this feature.
    let mut old = serde_json::to_value(&saved).unwrap();
    old.as_object_mut().unwrap().remove("note_routes");
    app.apply_load(&dir, &serde_json::from_value(old).unwrap(), &LoadSel::all());
    assert_eq!(routes(&app), [None; 4]);
}

/// v3310 (card t_ff061410): one frame with the app's own key handling. The
/// open popups from back to front: where each is, and its visible texts from
/// top to bottom.
fn v3310_popups(app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>) -> Vec<(egui::Rect, Vec<(String, egui::Pos2)>)> {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        events,
        ..Default::default()
    };
    let mut popups = vec![];
    let mut out = ctx.run_ui(raw, |ui| {
        app.handle_shortcuts(ui.ctx());
        app.ui_root(ui);
        let layers: Vec<_> = ui.memory(|m| m.layer_ids().filter(|l| l.order == egui::Order::Foreground).collect());
        popups = layers
            .into_iter()
            .filter_map(|l| {
                let texts: Vec<_> = ui.ctx().graphics(|g| {
                    let shapes = g.get(l).into_iter().flat_map(|p| p.all_entries());
                    shapes
                        .filter_map(|s| {
                            let egui::Shape::Text(t) = &s.shape else { return None };
                            let at = t.galley.rect.translate(t.pos.to_vec2()).center();
                            (!t.galley.text().is_empty() && s.clip_rect.contains(at)).then(|| (t.galley.text().to_string(), at))
                        })
                        .collect()
                });
                let area = ui.memory(|m| m.area_rect(l.id))?;
                (!texts.is_empty()).then_some((area, texts))
            })
            .collect();
    });
    out.textures_delta.clear();
    popups
}

/// The Route popup of one track, and the destination list opened from it.
struct V3310 {
    app: App,
    ctx: egui::Context,
    /// As [`v3310_popups`]: the Route popup, then the list while it is open.
    popups: Vec<(egui::Rect, Vec<(String, egui::Pos2)>)>,
}

impl V3310 {
    fn step(&mut self, events: Vec<egui::Event>) {
        self.popups = v3310_popups(&mut self.app, &self.ctx, events);
    }

    fn click(&mut self, p: egui::Pos2) {
        self.step(vec![moved(p)]);
        for down in [true, false] {
            self.step(vec![btn(p, egui::PointerButton::Primary, down)]);
        }
        (0..5).for_each(|_| self.step(vec![]));
    }

    fn key(&mut self, key: egui::Key, text: Option<&str>) {
        let mut down = vec![key_ev(key, egui::Modifiers::NONE)];
        down.extend(text.map(|t| egui::Event::Text(t.into())));
        self.step(down);
        self.step(vec![key_up(key, egui::Modifiers::NONE)]);
        (0..3).for_each(|_| self.step(vec![]));
    }

    fn type_text(&mut self, text: &str) {
        for c in text.chars() {
            let c = c.to_string();
            self.key(egui::Key::from_name(&c).expect("a letter key"), Some(&c));
        }
    }

    /// The Route popup of track `t`, with the list still closed: where it is,
    /// and the entry's text with its place.
    fn route(&mut self, t: usize) -> (egui::Rect, (String, egui::Pos2)) {
        v197_open(&mut self.app, &self.ctx, t);
        (0..3).for_each(|_| self.step(vec![]));
        assert_eq!(self.popups.len(), 1, "only the Route popup: {:?}", self.popups);
        let (area, texts) = &self.popups[0];
        (*area, texts[0].clone())
    }

    fn open(&mut self, t: usize) {
        let entry = self.route(t).1;
        assert!(entry.0.starts_with("Plugin notes: "), "{entry:?}");
        self.click(entry.1);
    }

    /// Rows of the open list, the search box first.
    fn list(&self) -> Vec<&str> {
        let [_, list] = &self.popups[..] else { panic!("no open list: {:?}", self.popups) };
        list.1.iter().map(|(t, _)| t.as_str()).collect()
    }

    fn pick(&mut self, row: usize) {
        let at = self.popups[1].1[row].1;
        self.click(at);
    }

    fn close(&mut self) {
        (0..2).for_each(|_| self.key(egui::Key::Escape, None));
        assert!(self.popups.is_empty(), "{:?}", self.popups);
    }
}

/// Tracks 1 and 3 have a plugin with a note output.
fn v3310_rig(tag: &str) -> V3310 {
    let (mut app, ctx) = v197_mix(tag);
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    for (t, name) in ["Bass", "Lead", "Lead Double"].into_iter().enumerate() {
        app.arr.set_track_name(t, name);
    }
    v1670_sequencer(&mut app, 0);
    v1670_sequencer(&mut app, 2);
    V3310 { app, ctx, popups: vec![] }
}

#[test]
fn v3310_note_destination_search_picks_the_original_track() {
    let mut r = v3310_rig("v3310pick");
    let all = ["search", "Off", "Lead", "Lead Double", "Track 4"];
    let closed = r.route(0);
    assert_eq!(closed.1.0, "Plugin notes: off");
    r.close();

    r.open(0);
    assert_eq!(r.list(), all, "a click opens the search box above every choice");
    assert!(r.ctx.text_edit_focused(), "the search box has the keyboard");

    // Typing narrows and picks nothing, nor does Enter; Escape cancels.
    let status = r.app.status.clone();
    r.type_text("LEAD");
    assert_eq!(r.list(), ["LEAD", "Lead", "Lead Double"]);
    r.key(egui::Key::Enter, None);
    assert_eq!(r.list(), ["LEAD", "Lead", "Lead Double"], "Enter picks nothing");
    r.key(egui::Key::Escape, None);
    assert!(r.popups.len() < 2, "Escape closes the list: {:?}", r.popups);
    assert!(!r.ctx.text_edit_focused(), "and gives the keyboard back");
    assert_eq!((r.app.backend.engine.note_dest(0), &r.app.status), (None, &status), "nothing was picked");
    r.close();
    assert_eq!(r.route(0), closed, "the entry and its popup keep their size and place");
    r.close();

    // The next opening starts clean. The second match is still track 3.
    r.open(0);
    assert_eq!(r.list(), all, "no search left from the last time");
    r.type_text("LEAD");
    r.pick(2);
    assert!(r.popups.len() < 2, "a pick closes the list: {:?}", r.popups);
    assert_eq!(r.app.backend.engine.note_dest(0), Some(2));
    assert_eq!(r.app.status, "plugin notes Bass > Lead Double");
    r.close();

    // Off is found like any other choice.
    r.open(0);
    r.type_text("OFF");
    assert_eq!(r.list(), ["OFF", "Off"]);
    r.pick(1);
    assert_eq!(r.app.backend.engine.note_dest(0), None);
    assert_eq!(r.app.status, "plugin notes Bass > off");
    r.close();
    assert_eq!(r.route(0), closed, "off again, the entry looks as at first");
}

#[test]
fn v3310_note_destination_search_keeps_the_routing_limits() {
    let mut r = v3310_rig("v3310loop");
    assert!(r.app.backend.engine.set_note_dest(0, Some(2)));
    r.open(2);
    assert_eq!(r.list(), ["search", "Off", "Bass", "Lead", "Track 4"], "every track but its own");
    r.type_text("DOUBLE");
    assert_eq!(r.list(), ["DOUBLE", "no matches"], "a search does not bring its own track in");
    (0..6).for_each(|_| r.key(egui::Key::Backspace, None));

    // Bass already plays on this track: found, but still greyed.
    r.type_text("BASS");
    r.pick(1);
    assert_eq!(r.list(), ["BASS", "Bass"], "a greyed row does not answer");
    assert_eq!(r.app.backend.engine.note_dest(2), None);
    assert!(r.ctx.text_edit_focused(), "ready for the next search");
    (0..4).for_each(|_| r.key(egui::Key::Backspace, None));
    r.type_text("TRACK");
    r.pick(1);
    assert_eq!(r.app.backend.engine.note_dest(2), Some(3), "an allowed track still answers");
}
