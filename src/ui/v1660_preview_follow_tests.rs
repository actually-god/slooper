// v1660 (card t_7792b76f): previews follow the track selection, one track or
// many; a pick in the roll's list outranks it until a track is selected again.

/// A hosted instrument with no file behind it: only the live instance can
/// sound it.
struct V1660Entry(Arc<crate::vsthost::VstParams>);

impl crate::vsthost::StageEntry for V1660Entry {
    fn name(&self) -> &str {
        "v1660plug"
    }
    fn path(&self) -> &std::path::Path {
        std::path::Path::new("/nonexistent/v1660.so")
    }
    fn spec(&self) -> &(std::path::PathBuf, crate::vsthost::VstKind) {
        static S: std::sync::OnceLock<(std::path::PathBuf, crate::vsthost::VstKind)> =
            std::sync::OnceLock::new();
        S.get_or_init(|| ("/nonexistent/v1660.so".into(), crate::vsthost::VstKind::V2))
    }
    fn kind(&self) -> crate::vsthost::VstKind {
        crate::vsthost::VstKind::V2
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn descs(&self) -> &[crate::vsthost::VstParamDesc] {
        &[]
    }
    fn params(&self) -> &Arc<crate::vsthost::VstParams> {
        &self.0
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

/// Host that plugin on track `t`, in the UI and the engine table.
fn v1660_plugin(app: &mut App, t: usize) {
    let e = Arc::new(V1660Entry(crate::vsthost::VstParams::new(&[])));
    let h = Some(Arc::new(crate::audio::SynthHandle::Vst(e)));
    app.track_synth_inst[t] = h.clone();
    app.backend.engine.set_track_synth(t, h);
}

/// The collapsed text of the roll's `preview:` list.
fn v1660_label(app: &mut App, ctx: &egui::Context) -> String {
    painted_texts(app, ctx)
        .into_iter()
        .find(|t| t.starts_with("\u{266a} track ") || t == "\u{266a} default (piano)")
        .expect("preview route label")
}

/// Open the `preview:` list and click the row whose text is exactly `row`.
fn v1660_pick(app: &mut App, ctx: &egui::Context, row: &str) {
    let label = galley_at(app, ctx, "preview:").expect("route label").min;
    click_pt(app, ctx, egui::pos2(label.x + 120.0, label.y + 6.0));
    frame(app, ctx, vec![]);
    let p = exact_galley(app, ctx, row).expect("popup row");
    click_pt(app, ctx, p);
    frame(app, ctx, vec![key_ev(egui::Key::Escape, egui::Modifiers::NONE)]);
    frame(app, ctx, vec![]);
}

/// Press at `p`, return the staged (track, live instance?) voices, release.
fn v1660_press(app: &mut App, ctx: &egui::Context, p: egui::Pos2) -> Vec<(usize, bool)> {
    app.stop_previews();
    frame(app, ctx, vec![moved(p), btn(p, egui::PointerButton::Primary, true)]);
    let v = app
        .backend
        .engine
        .audition_snapshot()
        .iter()
        .map(|v| (v.track, v.inst.is_none()))
        .collect();
    frame(app, ctx, vec![btn(p, egui::PointerButton::Primary, false)]);
    v
}

#[test]
fn v1660_one_selected_track_plays_its_plugin() {
    // Nothing ever picked, and a pick saved earlier for another track.
    for saved in [vec![], vec![0]] {
        let (mut app, ctx) = v1307_app(&format!("v1660one{}", saved.len()));
        app.preview_tracks = saved.clone();
        v1660_plugin(&mut app, 1);
        v1307_click_strip(&mut app, &ctx, 2, false, false);
        let canvas = open_roll_headless(&mut app, &ctx);
        assert_eq!(v1660_label(&mut app, &ctx), "\u{266a} track 2 \u{b7} v1660plug");

        // Track 2, on the live plugin instance: what makes the plugin sound.
        let want = vec![(1, true)];
        let y = canvas.center().y;
        let piano_key = egui::pos2(canvas.min.x + 20.0, y);
        assert_eq!(v1660_press(&mut app, &ctx, piano_key), want, "piano key");
        let grid = egui::pos2(canvas.min.x + 200.0, y);
        assert_eq!(v1660_press(&mut app, &ctx, grid), want, "placed note");
        assert_eq!(app.piano_roll.as_ref().unwrap().pat.notes.len(), 1);
        app.stop_previews();
        let pv = label_center(&mut app, &ctx, "preview").expect("preview button");
        click_pt(&mut app, &ctx, pv);
        assert_eq!(v1307_voices(&app), vec![1], "pattern preview: {}", app.status);
        assert_eq!(app.preview_tracks, saved, "selecting leaves the saved pick alone");
    }
}

#[test]
fn v1660_pick_wins_until_a_track_is_selected_again() {
    let (mut app, ctx) = v1307_app("v1660pick");
    v1660_plugin(&mut app, 1);
    v1307_click_strip(&mut app, &ctx, 2, false, false);
    open_roll_headless(&mut app, &ctx);

    v1660_pick(&mut app, &ctx, "default (piano)");
    assert_eq!(v1660_label(&mut app, &ctx), "\u{266a} default (piano)");
    app.audition_note(60);
    assert_eq!(v1307_voices(&app), vec![crate::audio::AUD_PV], "the bundled piano");
    app.stop_previews();
    let saved = Config::load();
    assert!(saved.preview_piano && saved.preview_tracks.is_empty(), "the piano pick is saved");

    // A refused Ctrl+click and a re-seat of the same track select nothing new.
    app.select_track_click(1, true, false);
    app.select_track_plain(1);
    assert!(app.preview_route().is_empty(), "the pick stands");

    // Clicking the active track hands previews back to it.
    app.select_track_click(1, false, false);
    assert_eq!(v1660_label(&mut app, &ctx), "\u{266a} track 2 \u{b7} v1660plug");

    // A track pick, then another selection. No instrument there = the piano.
    v1660_pick(&mut app, &ctx, "track 1 \u{b7} default (piano)");
    assert_eq!(app.preview_route(), vec![0, 1]);
    app.fire_midi_action(MidiAction::Select(2));
    assert_eq!(v1660_label(&mut app, &ctx), "\u{266a} track 3 \u{b7} default (piano)");
    assert_eq!(app.preview_tracks, vec![0, 1], "the saved pick is not overwritten");
}

#[test]
fn v1660_saved_pick_is_used_after_launch_until_a_selection() {
    let boot = |tracks: Vec<usize>, piano: bool| {
        let mut app = headless_app("v1660boot");
        app.preview_tracks = tracks;
        app.preview_piano = piano;
        app.save_config();
        drop(app);
        App::new(Backend::start())
    };
    let mut app = boot(vec![2], false);
    assert_eq!(app.preview_route(), vec![2], "saved track pick");
    app.select_track_click(1, false, false);
    assert_eq!(app.preview_route(), vec![1]);
    app.save_config();
    assert_eq!(Config::load().preview_tracks, vec![2], "still the saved pick");
    drop(app);

    assert!(boot(vec![], true).preview_route().is_empty(), "saved piano pick");
    // Nothing ever picked (every older config with an empty list).
    let app = boot(vec![], false);
    assert_eq!(app.preview_route(), app.track_sel);
    drop(app);
    // A saved track beyond the track count is no pick.
    let app = boot(vec![MAX_LOOPS - 1], false);
    assert!(app.n_tracks < MAX_LOOPS, "fixture");
    assert_eq!(app.preview_route(), app.track_sel);
}
