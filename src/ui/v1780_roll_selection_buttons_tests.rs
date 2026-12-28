// v1780 (card t_3169d4de): Undo, Redo, Select all, Deselect and Invert on the
// piano roll's toolbar. Rigs: v1750 (docked roll), v1120 (icon probe, picker),
// v1770 (state, enabled click), v377 (keys).

fn v1780_roll(app: &App) -> &PianoRoll {
    app.piano_roll.as_ref().unwrap()
}

/// Undo and redo depth of the roll, then of the project.
fn v1780_hist(app: &App) -> [usize; 4] {
    let r = &v1780_roll(app).hist;
    [r.undo_len(), r.redo_len(), app.hist.undo_len(), app.hist.redo_len()]
}

/// Press a key as the focused roll; returns the status it left.
fn v1780_key(app: &mut App, ctx: &egui::Context, key: egui::Key, mods: egui::Modifiers) -> String {
    app.piano_roll.as_mut().unwrap().focused = true;
    app.status.clear();
    let [press, release] = v1770_key(key, mods);
    frame_keys(app, ctx, press);
    let status = app.status.clone();
    frame_keys(app, ctx, release);
    frame(app, ctx, vec![]);
    status
}

fn v1780_clip(app: &mut App) -> &mut Clip {
    app.arr.tracks.iter_mut().flat_map(|t| &mut t.lanes).flat_map(|l| &mut l.clips).next().expect("a placed clip")
}

/// One finished project edit, so the project has something to undo too.
fn v1780_project_edit(app: &mut App, ctx: &egui::Context) {
    let undo = app.hist.undo_len();
    frame_keys(app, ctx, vec![]); // this path, not `frame`, records project history
    // -12 dB exactly: the clip's gain box rounds any other value, a second edit.
    v1780_clip(app).gain = 0.25118864;
    frame_keys(app, ctx, vec![]);
    frame_keys(app, ctx, vec![]);
    assert_eq!(app.hist.undo_len(), undo + 1, "the project has one more undo step");
}

#[test]
fn v1780_docked_buttons_sit_between_delete_and_quantize_and_invert_is_opt_in() {
    let (mut app, ctx) = v1750_docked_roll("v1780-order");
    let row = |app: &mut App, labels: &[&str]| {
        let icons: Vec<_> = labels.iter().map(|l| v1120_roll_icon(app, &ctx, l).expect(l).0).collect();
        assert!(icons.windows(2).all(|w| w[0].right() <= w[1].left() && w[0].top() == w[1].top()), "{icons:?}");
    };
    row(&mut app, &["Delete notes", "Undo note edit", "Redo note edit", "Select all notes", "Deselect notes", "Quantize notes"]);
    assert!(v1120_roll_icon(&mut app, &ctx, "Invert selection").is_none(), "hidden until the picker shows it");

    let last = v1120_roll_icon(&mut app, &ctx, "Velocity curve").unwrap().0;
    v1120_open_roll_picker(&mut app, &ctx, last.center() + egui::vec2(120.0, 0.0));
    let entry = painted_text_rect(&ctx, &mut app, "Invert selection").expect("checklist row");
    click_pt(&mut app, &ctx, entry.center());
    assert_eq!(app.status, "Roll toolbar: Invert selection shown");
    v377_press(&mut app, &ctx, egui::Key::Escape);
    row(&mut app, &["Deselect notes", "Invert selection", "Quantize notes"]);
    assert_eq!(Config::load().roll_toolbar_visibility.get("invert_notes"), Some(&true), "the choice is saved");
}

#[test]
fn v1780_docked_select_all_button_matches_ctrl_a() {
    let (mut app, ctx) = v1750_docked_roll("v1780-all");
    let arm = |app: &mut App| app.piano_roll.as_mut().unwrap().sel_notes = vec![1];
    arm(&mut app);
    let (pat, hist) = (v1780_roll(&app).pat.clone(), v1780_hist(&app));
    let status = v1780_key(&mut app, &ctx, egui::Key::A, v377_cmd(false));
    let by_key = (v1770_state(&app), status);
    assert_eq!((&by_key.0.1[..], by_key.1.as_str()), (&[0, 1, 2][..], "selected all 3 note(s)"));

    arm(&mut app);
    let status = v1770_click(&mut app, &ctx, "Select all notes");
    assert_eq!((v1770_state(&app), status), by_key, "same result as Ctrl+A");
    assert_eq!((&v1780_roll(&app).pat, v1780_hist(&app)), (&pat, hist), "notes and history untouched");
}

#[test]
fn v1780_docked_deselect_button_keeps_notes_and_armed_tools() {
    let (mut app, ctx) = v1750_docked_roll("v1780-none");
    v1770_click(&mut app, &ctx, "Paint notes");
    v1770_click(&mut app, &ctx, "Velocity curve");
    {
        let r = app.piano_roll.as_mut().unwrap();
        r.pat.bend_segs = vec![crate::midipat::BendSeg { t0: 1200, v0: 0.0, t1: 1600, v1: 3.0, curve: 0.0 }];
        r.pat.bake_bends();
    }
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    let (pat, hist) = (v1780_roll(&app).pat.clone(), v1780_hist(&app));
    for (notes, glide, echo) in [
        (vec![0, 2], None, "deselected 2 note(s)"),
        (vec![0, 2], Some(0), "deselected 2 note(s)"),
        (vec![], Some(0), "deselected the glide"),
    ] {
        let r = app.piano_roll.as_mut().unwrap();
        (r.sel_notes, r.sel_bend) = (notes, glide);
        assert_eq!(v1770_click(&mut app, &ctx, "Deselect notes"), echo);
        let r = v1780_roll(&app);
        assert!(r.sel_notes.is_empty() && r.sel_bend.is_none(), "{echo}");
        assert_eq!((r.tool, app.vel_edit_mode), (Some(RollTool::Paint), 1), "both tools stay armed");
        assert_eq!((&r.pat, v1780_hist(&app)), (&pat, hist), "notes and history untouched");
    }
}

#[test]
fn v1780_docked_invert_button_flips_the_selection_only() {
    let (mut app, ctx) = v1750_docked_roll("v1780-invert");
    app.roll_toolbar_visibility.insert("invert_notes".into(), true);
    app.piano_roll.as_mut().unwrap().sel_notes = vec![1];
    let (pat, hist) = (v1780_roll(&app).pat.clone(), v1780_hist(&app));
    for want in [vec![0, 2], vec![1]] {
        let status = v1770_click(&mut app, &ctx, "Invert selection");
        assert_eq!(v1780_roll(&app).sel_notes, want);
        assert_eq!(status, format!("selection inverted \u{b7} {} of 3 note(s) selected", want.len()));
    }
    app.piano_roll.as_mut().unwrap().sel_notes.clear();
    for want in [vec![0, 1, 2], vec![]] {
        v1770_click(&mut app, &ctx, "Invert selection");
        assert_eq!(v1780_roll(&app).sel_notes, want, "none selected flips to all, and back");
    }
    assert_eq!((&v1780_roll(&app).pat, v1780_hist(&app)), (&pat, hist), "no edit, no undo step");
}

#[test]
fn v1780_docked_undo_and_redo_buttons_match_the_keys_and_leave_the_project_alone() {
    let (mut app, ctx) = v1750_docked_roll("v1780-hist");
    v1780_project_edit(&mut app, &ctx);
    let gain = v1780_clip(&mut app).gain;
    for i in [1, 0] {
        app.piano_roll.as_mut().unwrap().sel_notes = vec![i];
        v1770_click(&mut app, &ctx, "Delete notes");
    }
    let start = (v1770_state(&app), v1780_hist(&app));
    assert_eq!(v1770_starts(&start.0.0), [(67, 960)]);

    let (z, y) = (egui::Key::Z, egui::Key::Y);
    let steps = [("Undo note edit", z, false), ("Undo note edit", z, false), ("Redo note edit", y, false), ("Redo note edit", z, true)];
    let run = |app: &mut App, by_key: bool| {
        steps.map(|(label, key, shift)| {
            app.piano_roll.as_mut().unwrap().sel_notes = vec![0];
            let status = if by_key {
                v1780_key(app, &ctx, key, v377_cmd(shift))
            } else {
                v1770_click(app, &ctx, label)
            };
            (v1770_state(app), v1780_hist(app), status)
        })
    };
    let by_key = run(&mut app, true);
    assert_eq!(by_key.each_ref().map(|s| s.0.0.notes.len()), [2, 3, 2, 1], "each key took one step");
    assert_eq!((&by_key[3].0.0.notes, by_key[3].1), (&start.0.0.notes, start.1), "back where it began");
    let by_click = run(&mut app, false);
    assert_eq!(by_click, by_key, "same steps, history and status as the keys");
    assert_eq!(v1780_clip(&mut app).gain, gain, "the project edit stands");
    assert!(by_click.iter().all(|s| s.1[2..] == start.1[2..]), "project history never moved");
}

#[test]
fn v1780_undo_and_redo_buttons_follow_the_rolls_own_history() {
    let (mut app, ctx) = v1750_docked_roll("v1780-state");
    v1780_project_edit(&mut app, &ctx);
    app.piano_roll.as_mut().unwrap().hist.reset();
    frame(&mut app, &ctx, vec![]);
    let off = |app: &mut App| ["Undo note edit", "Redo note edit"].map(|l| v1120_roll_icon(app, &ctx, l).expect(l).1);
    assert_eq!(off(&mut app), [true, true], "the project's undo step does not count");
    app.piano_roll.as_mut().unwrap().sel_notes = vec![0];
    v1770_click(&mut app, &ctx, "Delete notes");
    assert_eq!(off(&mut app), [false, true]);
    v1770_click(&mut app, &ctx, "Undo note edit");
    assert_eq!(off(&mut app), [true, false]);
    app.piano_roll.as_mut().unwrap().sel_notes = vec![1];
    v1770_click(&mut app, &ctx, "Delete notes");
    assert_eq!(off(&mut app), [false, true], "a new edit drops the redo step");
}

#[test]
fn v1780_buttons_are_disabled_with_a_reason_when_they_have_nothing_to_do() {
    let (mut app, ctx) = v1750_docked_roll("v1780-empty");
    app.roll_toolbar_visibility.insert("invert_notes".into(), true);
    {
        let r = app.piano_roll.as_mut().unwrap();
        r.pat.notes.clear();
        r.sel_notes.clear();
        r.sel_bend = Some(0); // stale: this pattern has no glides
        r.hist.reset();
    }
    v1780_project_edit(&mut app, &ctx);
    let before = (v1770_state(&app), v1780_hist(&app));
    for (title, reason) in [
        ("Undo note edit (key: Ctrl+Z)", "nothing to undo in this piano roll"),
        ("Redo note edit (key: Ctrl+Y)", "nothing to redo in this piano roll"),
        ("Select all notes (key: Ctrl+A)", "no notes in this pattern"),
        ("Deselect notes (key: Esc)", "nothing selected"),
        ("Invert selection", "no notes in this pattern"),
    ] {
        let label = title.split(" (").next().unwrap();
        let (icon, disabled, ..) = v1120_roll_icon(&mut app, &ctx, label).expect(label);
        assert!(disabled, "{label}");
        let tips = hover_until_tip(&mut app, &ctx, icon.center(), &[reason]);
        assert!(tips.iter().any(|s| s.starts_with(title) && s.contains(reason)), "{label}: {tips:?}");
        app.status.clear();
        click_pt(&mut app, &ctx, icon.center());
        frame(&mut app, &ctx, vec![]);
        assert_eq!(((v1770_state(&app), v1780_hist(&app)), app.status.as_str()), (before.clone(), ""), "{label}");
    }
}
