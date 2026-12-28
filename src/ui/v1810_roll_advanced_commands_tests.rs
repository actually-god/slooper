// v1810 (card t_4a9e8844): Split, Join, Legato and Zoom to fit on the piano
// roll's toolbar. Rigs: v1800 (docked roll, notes), v1120 (icon probe,
// picker), v1770 (enabled click), v1780 (history), v64 (saved patterns),
// v1520/v1630 (audio thread that runs only when pumped).

/// Each button and its id, in registry order. Quantize and Velocity curve sit
/// between the third and the last.
const V1810_TOOLS: [(&str, &str); 4] = [
    ("Split notes", "split_notes"),
    ("Join notes", "join_notes"),
    ("Legato", "legato_notes"),
    ("Zoom to fit", "zoom_fit"),
];

fn v1810_show(app: &mut App) {
    for (_, id) in V1810_TOOLS {
        app.roll_toolbar_visibility.insert(id.into(), true);
    }
}

/// `v1800_rig` with the four buttons shown, over a project that has an undo
/// step of its own.
fn v1810_rig(tag: &str, notes: &[(u8, u32, u32)]) -> (App, egui::Context) {
    let (mut app, ctx) = v1800_rig(tag, notes);
    app.sample_rate = 48_000;
    v1810_show(&mut app);
    v1780_project_edit(&mut app, &ctx);
    app.piano_roll.as_mut().unwrap().hist.reset();
    frame(&mut app, &ctx, vec![]);
    (app, ctx)
}

fn v1810_edit(app: &mut App, ctx: &egui::Context, f: impl FnOnce(&mut PianoRoll)) {
    let r = app.piano_roll.as_mut().unwrap();
    f(r);
    r.hist.reset();
    for _ in 0..2 {
        frame(app, ctx, vec![]);
    }
}

/// Move the start marker with a click on the ruler.
fn v1810_seek(app: &mut App, ctx: &egui::Context, tick: u32) {
    let c = v1780_roll(app).canvas_rect.unwrap();
    let x = v1800_at(app, tick as f32, 62).x;
    v1800_left(app, ctx, &[egui::pos2(x, c.min.y + ROLL_RULER_H * 0.5)]);
    assert_eq!(v1780_roll(app).playhead_tick, tick);
}

/// Click `label`: one roll undo step that a single Ctrl+Z takes back and
/// Ctrl+Y replays, with the project left alone. Returns the status.
fn v1810_one_step(app: &mut App, ctx: &egui::Context, label: &str) -> String {
    let (before, hist) = (v1780_roll(app).pat.clone(), v1780_hist(app));
    let status = v1770_click(app, ctx, label);
    let (after, sel_after) = (v1780_roll(app).pat.clone(), v1780_roll(app).sel_notes.clone());
    assert_ne!(after.notes, before.notes, "{label}: {status}");
    assert_eq!(v1780_hist(app), [hist[0] + 1, 0, hist[2], hist[3]], "{label}: one step, project untouched");
    let same = |a: &Pattern, b: &Pattern| (&a.notes, &a.note_bends, &a.bends) == (&b.notes, &b.note_bends, &b.bends);
    for (key, want) in [(egui::Key::Z, &before), (egui::Key::Y, &after)] {
        app.piano_roll.as_mut().unwrap().focused = true;
        v377_combo(app, ctx, key, false);
        assert!(same(&v1780_roll(app).pat, want), "{label}: one Ctrl+{key:?}");
    }
    app.piano_roll.as_mut().unwrap().sel_notes = sel_after;
    status
}

/// Pitch of note `i` at `tick`, in cents off its row (0 without a curve).
fn v1810_cents(pat: &Pattern, i: usize, tick: f32) -> f32 {
    let n = pat.notes[i];
    n.bend.map_or(0.0, |c| pat.note_bends[c as usize].cents_at((tick - n.start as f32) / n.len as f32))
}

#[test]
fn v1810_docked_buttons_are_opt_in_and_in_registry_order() {
    let (mut app, ctx) = v1750_docked_roll("v1810-order");
    let last = v1120_roll_icon(&mut app, &ctx, "Velocity curve").unwrap().0;
    for (label, _) in V1810_TOOLS {
        assert!(v1120_roll_icon(&mut app, &ctx, label).is_none(), "{label}: hidden until the picker shows it");
        let tail = v1120_row_tail(&app, last);
        v1120_open_roll_picker(&mut app, &ctx, tail);
        let entry = painted_text_rect(&ctx, &mut app, label).expect("checklist row");
        click_pt(&mut app, &ctx, entry.center());
        assert_eq!(app.status, format!("Roll toolbar: {label} shown"));
        v377_press(&mut app, &ctx, egui::Key::Escape);
        frame(&mut app, &ctx, vec![]);
    }
    app.roll_toolbar_visibility.insert("octave_notes_up".into(), true);
    let row = ["Octave up", "Split notes", "Join notes", "Legato", "Quantize notes", "Velocity curve", "Zoom to fit"];
    let icons = row.map(|l| v1120_roll_icon(&mut app, &ctx, l).expect(l).0);
    assert!(icons.windows(2).all(|w| w[0].right() <= w[1].left() && w[0].top() == w[1].top()), "{icons:?}");
    let saved = Config::load().roll_toolbar_visibility;
    assert!(V1810_TOOLS.iter().all(|t| saved.get(t.1) == Some(&true)), "the choices are saved: {saved:?}");
}

#[test]
fn v1810_split_cuts_at_the_start_marker_and_keeps_each_part_of_the_curve() {
    let (mut app, ctx) = v1810_rig("v1810-split", &[(60, 240, 480), (62, 0, 960), (64, 360, 240), (65, 0, 360), (60, 960, 480)]);
    let curve = crate::midipat::NoteBend::new([(0.0, 0.0), (0.3, 700.0), (0.6, -300.0), (1.0, 200.0)]);
    v1810_edit(&mut app, &ctx, |r| {
        let n = &mut r.pat.notes[0];
        (n.vel, n.ch, n.press, n.bend) = (77, 3, 9, Some(0));
        // A copy shares the curve, as Duplicate leaves it.
        r.pat.notes[4].bend = Some(0);
        r.pat.note_bends = vec![curve.clone()];
    });
    v1810_seek(&mut app, &ctx, 360);
    app.piano_roll.as_mut().unwrap().sel_notes = vec![0, 3];
    let whole = v1780_roll(&app).pat.clone();

    // Selected: only note 0 crosses. Note 3 ends on the marker.
    assert_eq!(v1810_one_step(&mut app, &ctx, "Split notes"), "split 1 note(s) at the playhead");
    let r = v1780_roll(&app);
    let was = whole.notes[0];
    let (a, b) = (r.pat.notes[0], r.pat.notes[5]);
    assert_eq!(a, crate::midipat::Note { len: 120, bend: a.bend, ..was });
    assert_eq!(b, crate::midipat::Note { start: 360, len: 360, bend: b.bend, ..was });
    let bare = |ns: &[crate::midipat::Note]| -> Vec<_> { ns.iter().map(|n| crate::midipat::Note { bend: None, ..*n }).collect() };
    assert_eq!((bare(&r.pat.notes[1..5]), r.pat.notes.len()), (bare(&whole.notes[1..]), 6), "the others stay");
    assert_eq!(r.sel_notes, [0, 3, 5], "both halves are selected");
    for tick in (240..720).step_by(10) {
        let half = if tick < 360 { 0 } else { 5 };
        let d = v1810_cents(&r.pat, half, tick as f32) - v1810_cents(&whole, 0, tick as f32);
        assert!(d.abs() < 5.0, "tick {tick}: {d} cents off");
        let copy = tick as f32 + 720.0;
        assert_eq!(v1810_cents(&r.pat, 4, copy), v1810_cents(&whole, 4, copy), "the copy keeps its curve");
    }

    // Nothing selected: every note crossing the marker.
    v1810_seek(&mut app, &ctx, 480);
    v1810_edit(&mut app, &ctx, |r| r.sel_notes.clear());
    assert_eq!(v1810_one_step(&mut app, &ctx, "Split notes"), "split 3 note(s) at the playhead");
    assert_eq!(v1800_notes(&app), [
        (60, 240, 120), (60, 360, 120), (60, 480, 240), (60, 960, 480),
        (62, 0, 480), (62, 480, 480), (64, 360, 120), (64, 480, 120), (65, 0, 360),
    ]);
    assert!(v1780_roll(&app).sel_notes.is_empty());
}

#[test]
fn v1810_split_follows_the_moving_playhead_and_answers_when_it_misses() {
    let (mut app, ctx) = v1810_rig("v1810-live", &[(60, 0, 960), (62, 0, 60)]);
    app.backend.engine.set_sample_rate(48_000);
    let entry = Arc::new(V1520Entry(crate::vsthost::VstParams::new(&[]), Default::default()));
    let h = Arc::new(crate::audio::SynthHandle::Vst(entry));
    app.track_synth_inst[0] = Some(h.clone());
    app.backend.engine.set_track_synth(0, Some(h));
    (app.preview_tracks, app.preview_picked) = (vec![0], true);
    frame(&mut app, &ctx, vec![]);
    let mut pump = crate::audio::test_synth_pump(&app.backend.engine, 1024);
    v1780_key(&mut app, &ctx, egui::Key::Space, Default::default());
    for _ in 0..12 {
        pump(&mut Vec::new());
    }
    frame(&mut app, &ctx, vec![]);
    let at = v1780_roll(&app).playhead_tick;
    assert!(app.preview_running() && v1780_roll(&app).start_tick == 0 && (60..960).contains(&at), "tick {at}: {}", app.status);

    v1810_edit(&mut app, &ctx, |r| r.sel_notes = vec![1]);
    let before = (v1770_state(&app), v1780_hist(&app));
    let status = v1770_click(&mut app, &ctx, "Split notes");
    assert_eq!(status, "split: no selected note crosses the playhead \u{b7} click the ruler to move it");
    assert_eq!((v1770_state(&app), v1780_hist(&app)), before, "a miss is no undo step");

    v1810_edit(&mut app, &ctx, |r| r.sel_notes = vec![0]);
    assert_eq!(v1770_click(&mut app, &ctx, "Split notes"), "split 1 note(s) at the playhead");
    assert_eq!(v1800_notes(&app), [(60, 0, at), (60, at, 960 - at), (62, 0, 60)]);
}

#[test]
fn v1810_join_makes_one_note_per_pitch_and_channel() {
    let start = [(60, 960, 240), (60, 0, 240), (60, 480, 240), (64, 0, 100), (64, 300, 100), (67, 0, 100), (60, 120, 100), (64, 600, 100)];
    let (mut app, ctx) = v1810_rig("v1810-join", &start);
    let curve = |c: f32| crate::midipat::NoteBend::new([(0.0, 0.0), (0.5, c), (1.0, 100.0)]);
    v1810_edit(&mut app, &ctx, |r| {
        r.pat.note_bends = vec![curve(300.0), curve(-500.0)];
        r.pat.notes[1].bend = Some(0); // the first of row 60, second in the list
        r.pat.notes[0].bend = Some(1);
        (r.pat.notes[1].vel, r.pat.notes[0].vel) = (55, 120);
        r.pat.notes[6].ch = 2; // same pitch, other channel
        r.sel_notes = vec![0, 1, 2, 3, 4, 5, 6];
    });
    let was = v1780_roll(&app).pat.clone();
    let status = v1810_one_step(&mut app, &ctx, "Join notes");
    assert_eq!(status, "joined 5 notes into 2 \u{b7} dropped 1 later pitch curve(s)");
    let r = v1780_roll(&app);
    let got: Vec<_> = r.pat.notes.iter().map(|n| (n.note, n.ch, n.start, n.len, n.vel)).collect();
    assert_eq!(got, [
        (60, 0, 0, 1200, 55), (64, 0, 0, 400, 100), (67, 0, 0, 100, 100), (60, 2, 120, 100, 100), (64, 0, 600, 100, 100),
    ]);
    assert_eq!(r.sel_notes, [0, 1, 2, 3], "what was selected still is");
    assert_eq!(r.pat.note_bends.len(), 1);
    for tick in (0..1200).step_by(20) {
        let want = if tick < 240 { v1810_cents(&was, 1, tick as f32) } else { 100.0 };
        let got = v1810_cents(&r.pat, 0, tick as f32);
        assert!((got - want).abs() < 0.1, "tick {tick}: {got}, not {want}");
    }

}

/// What a save and reload leaves of `notes`.
fn v1810_reload(notes: &[(u8, u32, u32)]) -> Vec<(u8, u32, u32)> {
    let mut pat = Pattern::new(120);
    pat.notes = notes.iter().map(|&(n, s, l)| v386_note(n, s, l)).collect();
    let file = std::env::temp_dir().join("sp-uity-v1810-overlap.mid");
    pat.save_mid(&file).unwrap();
    let mut back: Vec<_> = Pattern::load_mid(&file).unwrap().notes.iter().map(|n| (n.note, n.start, n.len)).collect();
    back.sort_unstable();
    back
}

/// An unselected note of the same pitch in the way: a file cannot hold the
/// overlap, so Join leaves that pitch alone and Legato stops there. The
/// unselected note never changes.
#[test]
fn v1810_join_and_legato_never_touch_an_unselected_note() {
    let start = [(60, 0, 100), (60, 240, 100), (60, 480, 100), (62, 0, 100), (62, 480, 100)];
    // The joined or stretched note across the unselected one is cut on reload.
    assert_eq!(v1810_reload(&[(60, 0, 580), (60, 240, 100)])[0], (60, 0, 240));
    assert_eq!(v1810_reload(&[(60, 0, 480), (60, 240, 100)])[0], (60, 0, 240));

    let (mut app, ctx) = v1810_rig("v1810-between", &start);
    v1810_edit(&mut app, &ctx, |r| r.sel_notes = vec![0, 2, 3, 4]);
    assert_eq!(v1810_one_step(&mut app, &ctx, "Join notes"),
               "joined 2 notes into 1 \u{b7} 1 pitch(es) left alone, an unselected note lies between");
    let want = [(60, 0, 100), (60, 240, 100), (60, 480, 100), (62, 0, 580)];
    assert_eq!((v1800_notes(&app), v1810_reload(&want)), (want.to_vec(), want.to_vec()));
    // With the note selected too, the pitch joins from first start to last end.
    v1810_edit(&mut app, &ctx, |r| r.sel_notes = vec![0, 1, 2]);
    assert_eq!(v1810_one_step(&mut app, &ctx, "Join notes"), "joined 3 notes into 1");
    assert_eq!(v1800_notes(&app), [(60, 0, 580), (62, 0, 580)]);

    // Legato from 0 to 480: row 62 gets there, row 60 stops at 240.
    v1810_edit(&mut app, &ctx, |r| {
        r.pat.notes = start.map(|(n, s, l)| v386_note(n, s, l)).to_vec();
        r.sel_notes = vec![0, 2, 3, 4];
    });
    assert_eq!(v1810_one_step(&mut app, &ctx, "Legato"),
               "legato: changed the length of 2 note(s) \u{b7} 1 stopped at an unselected note of the same pitch");
    let want = [(60, 0, 240), (60, 240, 100), (60, 480, 100), (62, 0, 480), (62, 480, 100)];
    assert_eq!((v1800_notes(&app), v1810_reload(&want)), (want.to_vec(), want.to_vec()));
}

/// Split and Join, then the roll's save button, a saved project and a fresh
/// app that opens it.
#[test]
fn v1810_split_and_join_survive_save_and_reopen() {
    let open = |tag: &str, load: Option<(&Path, &Project)>| {
        let mut app = headless_app(tag);
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        app.sample_rate = 48_000;
        clear_canvas(&mut app);
        match load {
            Some((dir, saved)) => app.apply_load(dir, saved, &LoadSel::all()),
            None => {
                v64_two_midi(&mut app);
            }
        }
        app.select_one((0, 0, 0));
        frame(&mut app, &ctx, vec![]);
        v64_click_roll_button(&mut app, &ctx);
        frame(&mut app, &ctx, vec![]);
        let idx = 4 + app.dyn_wins.iter().position(|w| w.kind == DynKind::Roll).expect("roll registered");
        dock_at(&mut app, idx, 2, egui::pos2(60.0, 800.0));
        for w in (0..win_count(&app)).filter(|&w| w != idx) {
            set_visible(&mut app, w, false);
        }
        v1810_show(&mut app);
        for _ in 0..4 {
            frame(&mut app, &ctx, vec![]);
        }
        (app, ctx)
    };
    let (mut app, ctx) = open("v1810-save", None);
    v1810_edit(&mut app, &ctx, |r| {
        r.pat.notes = [(60, 0, 960), (64, 0, 240), (64, 480, 240)].map(|(n, s, l)| v386_note(n, s, l)).to_vec();
        r.pat.note_bends = vec![
            crate::midipat::NoteBend::new([(0.0, 0.0), (0.3, 700.0), (0.6, -300.0), (1.0, 200.0)]),
            crate::midipat::NoteBend::new([crate::midipat::NBPt::plain(0.0, 0.0), crate::midipat::NBPt::shaped(1.0, 400.0, 0.75)]),
        ];
        (r.pat.notes[0].bend, r.pat.notes[1].bend) = (Some(0), Some(1));
        (r.pat.notes[0].vel, r.pat.notes[1].vel) = (70, 50);
        (r.start_tick, r.sel_notes) = (360, vec![0]);
    });
    assert_eq!(v1770_click(&mut app, &ctx, "Split notes"), "split 1 note(s) at the playhead");
    app.piano_roll.as_mut().unwrap().sel_notes = vec![1, 2];
    assert_eq!(v1770_click(&mut app, &ctx, "Join notes"), "joined 2 notes into 1");
    let mut want = v1780_roll(&app).pat.clone();
    want.sort();
    let shape = |p: &Pattern| -> Vec<_> { p.notes.iter().map(|n| (n.note, n.start, n.len, n.vel)).collect() };
    assert_eq!(shape(&want), [(60, 0, 360, 70), (64, 0, 720, 50), (60, 360, 600, 70)]);

    let save = v1800_text_at(&mut app, &ctx, "save");
    click_pt(&mut app, &ctx, save);
    assert!(app.status.contains("in place"), "{}", app.status);
    let dir = std::env::temp_dir().join("sp-uity-v1810save");
    let path = crate::project::project_path(&dir, "v1810p");
    crate::project::save(&path, &app.build_project("v1810p".into())).expect("save");
    drop(app);

    let saved = crate::project::load(&path).expect("load");
    let (app, _) = open("v1810-reopen", Some((dir.as_path(), &saved)));
    let got = &v1780_roll(&app).pat;
    assert_eq!(shape(got), shape(&want));
    for (i, n) in want.notes.iter().enumerate() {
        for k in 0..=50 {
            let tick = n.start as f32 + n.len as f32 * k as f32 / 50.0;
            let d = v1810_cents(got, i, tick) - v1810_cents(&want, i, tick);
            assert!(d.abs() < 5.0, "note {i} at tick {tick}: {d} cents off after reopening");
        }
    }
}

#[test]
fn v1810_legato_reaches_the_next_start_in_the_acted_on_notes() {
    // A chord, a note that is too long, a late note and a last chord.
    let start = [(60, 0, 100), (64, 0, 700), (67, 480, 900), (65, 720, 60), (60, 960, 30), (72, 960, 200)];
    let (mut app, ctx) = v1810_rig("v1810-legato", &start);
    v1810_edit(&mut app, &ctx, |r| r.pat.notes[2].vel = 33);
    let was = v1780_roll(&app).pat.notes.clone();
    assert_eq!(v1810_one_step(&mut app, &ctx, "Legato"), "legato: changed the length of 4 note(s)");
    let now = &v1780_roll(&app).pat.notes;
    assert_eq!(now.iter().map(|n| n.len).collect::<Vec<_>>(), [480, 480, 240, 240, 30, 200]);
    for (a, b) in was.iter().zip(now) {
        assert_eq!(crate::midipat::Note { len: 0, ..*a }, crate::midipat::Note { len: 0, ..*b }, "only the length moves");
    }
    let before = (v1770_state(&app), v1780_hist(&app));
    assert_eq!(v1770_click(&mut app, &ctx, "Legato"), "legato: the notes already meet \u{b7} lengths unchanged");
    assert_eq!((v1770_state(&app), v1780_hist(&app)), before, "a second click is no undo step");

    // Only the selected notes count: 60 passes the start at 480 and reaches 720.
    let reset = |app: &mut App, sel: &[usize], more: &[(u8, u32, u32)]| {
        let notes: Vec<_> = start.iter().chain(more).map(|&(n, s, l)| v386_note(n, s, l)).collect();
        v1810_edit(app, &ctx, |r| (r.pat.notes, r.sel_notes) = (notes, sel.to_vec()));
    };
    reset(&mut app, &[0, 3], &[]);
    assert_eq!(v1810_one_step(&mut app, &ctx, "Legato"), "legato: changed the length of 1 note(s)");
    let mut want = start;
    want[0].2 = 720;
    want.sort_unstable();
    assert_eq!(v1800_notes(&app), want);
    // An unselected note of the same pitch is in the way.
    reset(&mut app, &[0, 3], &[(60, 240, 100)]);
    assert_eq!(v1810_one_step(&mut app, &ctx, "Legato"),
               "legato: changed the length of 1 note(s) \u{b7} 1 stopped at an unselected note of the same pitch");
    assert_eq!(v1780_roll(&app).pat.notes[0].len, 240);
    // One start only: nothing to reach.
    reset(&mut app, &[4, 5], &[]);
    let before = (v1770_state(&app), v1780_hist(&app));
    assert_eq!(v1770_click(&mut app, &ctx, "Legato"), "legato: no later note to reach \u{b7} lengths unchanged");
    assert_eq!((v1770_state(&app), v1780_hist(&app)), before);
}

/// The value a zoom slider shows, found by the top of its range.
fn v1810_slider(app: &mut App, ctx: &egui::Context, max: f64) -> f64 {
    let mut out = ctx.run_ui(egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    }, |ui| app.ui_root(ui));
    out.textures_delta.clear();
    let tree = out.platform_output.accesskit_update.take().expect("accessibility enabled");
    let sliders: Vec<_> = tree.nodes.iter()
        .filter(|(_, n)| n.role() == egui::accesskit::Role::Slider && n.max_numeric_value() == Some(max))
        .filter_map(|(_, n)| n.numeric_value())
        .collect();
    assert_eq!(sliders.len(), 1, "one slider up to {max}");
    sliders[0]
}

#[test]
fn v1810_zoom_to_fit_shows_the_notes_and_edits_nothing() {
    let notes = [(36, 1920, 240), (60, 0, 240), (62, 3840, 480), (84, 7680, 1920), (61, 4000, 100)];
    let (mut app, ctx) = v1810_rig("v1810-fit", &notes);
    v1810_edit(&mut app, &ctx, |r| {
        r.pat.len_ticks = 9600;
        // Bends five rows up from row 62.
        r.pat.note_bends = vec![crate::midipat::NoteBend::new([(0.0, 0.0), (1.0, 500.0)])];
        r.pat.notes[2].bend = Some(0);
        r.changed = false;
    });
    // Everything; a pair; the bent note with a neighbour; one short note.
    for (sel, rows) in [(vec![], 36..=84), (vec![0, 1], 36..=60), (vec![2, 4], 61..=67), (vec![4], 61..=61)] {
        v1810_edit(&mut app, &ctx, |r| {
            (r.px_per_beat, r.row_h, r.scroll_sec, r.vscroll_px) = (333.0, 21.0, 2.0, 100.0);
            r.sel_notes = sel.clone();
        });
        let before = (v1770_state(&app), v1780_hist(&app));
        let ids: Vec<usize> = if sel.is_empty() { (0..5).collect() } else { sel.clone() };
        let status = v1770_click(&mut app, &ctx, "Zoom to fit");
        assert!(status.starts_with(&format!("zoomed to fit {} note(s)", ids.len())), "{status}");
        assert_eq!((v1770_state(&app), v1780_hist(&app)), before, "{sel:?}: no edit, no undo step");
        let r = v1780_roll(&app);
        assert!(!r.changed, "nothing to save");
        let (area, x0) = r.wheel_vel.note_area.unwrap();
        let (ppb, row_h) = (r.px_per_beat, r.row_h);
        let bottom = r.canvas_rect.unwrap().max.y - crate::kit::SCROLLBAR_W + r.vscroll_px;
        let x = |tick: u32| x0 + (tick as f32 / PPQ as f32 - (r.scroll_sec * r.pat.bpm as f64 / 60.0) as f32) * ppb;
        let left = ids.iter().map(|&i| x(notes[i].1)).fold(f32::MAX, f32::min);
        let right = ids.iter().map(|&i| x(notes[i].1 + notes[i].2)).fold(f32::MIN, f32::max);
        let (top, low) = (bottom - (*rows.end() as f32 + 1.0) * row_h, bottom - *rows.start() as f32 * row_h);
        assert!(left >= area.min.x - 0.1 && right <= area.max.x + 0.1, "{sel:?}: {left}..{right} in {area:?}");
        // The smallest rows can still be too tall together; the status says so.
        let tall = low - top > area.height();
        assert_eq!(status.contains("more room"), tall, "{status}");
        assert!(tall && row_h == 6.0 || top >= area.min.y - 0.1 && low <= area.max.y + 0.1, "{sel:?}: {top}..{low} in {area:?}");
        // As close as the ranges allow, bar the margin.
        assert!(ppb == 400.0 || area.width() - (right - left) < 35.0, "{sel:?}: {ppb}");
        assert!(row_h == 22.0 || area.height() - (low - top) < 35.0, "{sel:?}: {row_h}");
        for (max, want) in [(400.0, ppb), (22.0, row_h)] {
            let shown = v1810_slider(&mut app, &ctx, max);
            assert!((shown - want as f64).abs() < 0.1, "{sel:?}: the slider shows {shown}, not {want}");
        }
        assert_eq!((v1780_roll(&app).px_per_beat, v1780_roll(&app).row_h), (ppb, row_h), "and it holds");
    }
    // Longer than the smallest zoom can show: the view starts at the first note.
    v1810_edit(&mut app, &ctx, |r| {
        r.sel_notes = vec![1, 2];
        r.pat.notes[2].start = 480_000;
        r.pat.len_ticks = 480_480;
    });
    let status = v1770_click(&mut app, &ctx, "Zoom to fit");
    assert_eq!(status, "zoomed to fit 2 note(s) \u{b7} they need more room than the smallest zoom gives");
    assert_eq!((v1780_roll(&app).px_per_beat, v1780_roll(&app).scroll_sec), (30.0, 0.0));
}

#[test]
fn v1810_buttons_are_disabled_with_a_reason_when_they_have_nothing_to_do() {
    let (mut app, ctx) = v1810_rig("v1810-off", &[(60, 240, 240), (62, 240, 240), (60, 960, 240)]);
    v1810_edit(&mut app, &ctx, |r| r.pat.notes[2].ch = 1);
    let check = |app: &mut App, label: &str, reason: &str| {
        let before = (v1770_state(app), v1780_hist(app));
        let (icon, disabled, ..) = v1120_roll_icon(app, &ctx, label).expect(label);
        assert!(disabled, "{label}: {reason}");
        // A clicked icon shows no tooltip again until the pointer leaves it.
        frame(app, &ctx, vec![moved(icon.center() + egui::vec2(0.0, 200.0))]);
        let tips = hover_until_tip(app, &ctx, icon.center(), &[reason]);
        assert!(tips.iter().any(|s| s.starts_with(label) && s.contains(reason)), "{label}: {tips:?}");
        app.status.clear();
        click_pt(app, &ctx, icon.center());
        frame(app, &ctx, vec![]);
        assert_eq!(((v1770_state(app), v1780_hist(app)), app.status.as_str()), (before, ""), "{label}: {reason}");
    };
    // The marker rests at tick 0, before every note, then right on an edge.
    check(&mut app, "Split notes", "no note crosses the playhead");
    v1810_seek(&mut app, &ctx, 480);
    check(&mut app, "Split notes", "no note crosses the playhead");
    v1810_seek(&mut app, &ctx, 360);
    app.piano_roll.as_mut().unwrap().sel_notes = vec![2];
    check(&mut app, "Split notes", "no selected note crosses the playhead");
    // One note, then different pitches, then different channels.
    for sel in [vec![0], vec![0, 1], vec![0, 2]] {
        app.piano_roll.as_mut().unwrap().sel_notes = sel;
        check(&mut app, "Join notes", "no two selected notes share a pitch and channel");
    }
    app.piano_roll.as_mut().unwrap().sel_notes.clear();
    check(&mut app, "Join notes", "no notes selected");
    v1810_edit(&mut app, &ctx, |r| {
        r.pat.notes = [0, 240, 480].map(|s| v386_note(60, s, 100)).to_vec();
        r.sel_notes = vec![0, 2];
    });
    check(&mut app, "Join notes", "an unselected note of the same pitch lies between them");
    v1810_edit(&mut app, &ctx, |r| r.pat.notes.clear());
    for label in ["Split notes", "Legato", "Zoom to fit"] {
        check(&mut app, label, "no notes in this pattern");
    }
}
