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
