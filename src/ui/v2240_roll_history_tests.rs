// v2240 (card t_eb1ed539): piano roll note edits live in the app's one undo
// history. Rigs: v64 (two MIDI clips, the roll button), v377 (keys), v1750
// (docked roll), v1780 (project edit).

/// The roll open on clip A's asset (notes 60 and 64), nothing edited yet.
fn v2240_rig(tag: &str) -> (App, egui::Context, usize) {
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    clear_canvas(&mut app);
    let (a, _) = v64_two_midi(&mut app);
    app.select_one((0, 0, 0));
    for _ in 0..2 {
        frame_keys(&mut app, &ctx, vec![]);
    }
    v64_click_roll_button(&mut app, &ctx);
    for _ in 0..3 {
        frame_keys(&mut app, &ctx, vec![]);
    }
    assert_eq!((v1780_roll(&app).edit_asset, app.hist.undo_len()), (Some(a), 0), "{}", app.status);
    (app, ctx, a as usize)
}

/// Delete one note with the real key.
fn v2240_delete(app: &mut App, ctx: &egui::Context, pitch: u8) {
    let r = app.piano_roll.as_mut().unwrap();
    r.focused = true;
    r.sel_notes = vec![r.pat.notes.iter().position(|n| n.note == pitch).expect("note")];
    v377_press(app, ctx, egui::Key::Delete);
}

fn v2240_save(app: &mut App, ctx: &egui::Context) {
    let p = galley_at_last(app, ctx, "save").expect("save button").center();
    click_pt(app, ctx, p);
    frame_keys(app, ctx, vec![]);
    assert!(app.status.contains("updated"), "{}", app.status);
}

/// Close the roll as its window's X does.
fn v2240_close(app: &mut App, ctx: &egui::Context) {
    dyn_set(app, DynKind::Roll, false);
    frame_keys(app, ctx, vec![]);
    assert!(app.piano_roll.is_none());
}

fn v2240_pitches(p: &Pattern) -> Vec<u8> {
    p.notes.iter().map(|n| n.note).collect()
}

/// Pitches in the saved pattern, checked against the file on disk.
fn v2240_saved(app: &App, a: usize) -> Vec<u8> {
    let asset = &app.assets[a];
    let now = v2240_pitches(asset.pattern.as_ref().unwrap());
    if asset.path.exists() {
        assert_eq!(v2240_pitches(&Pattern::load_mid(&asset.path).unwrap()), now, "file and memory agree");
    }
    now
}

#[test]
fn v2240_ctrl_z_walks_notes_and_clips_in_time_order_from_any_window() {
    // The same steps whether the roll or the arranger holds the keyboard.
    for focused in [true, false] {
        let (mut app, ctx, _) = v2240_rig(&format!("v2240-order-{focused}"));
        v2240_delete(&mut app, &ctx, 60);
        app.arr.tracks[1].lanes[0].clips[0].gain = 0.25118864;
        frame_keys(&mut app, &ctx, vec![]);
        v2240_delete(&mut app, &ctx, 64);
        let now = |app: &App| (v2240_pitches(&v1780_roll(app).pat), app.arr.tracks[1].lanes[0].clips[0].gain < 0.5);
        assert_eq!((now(&app), app.hist.undo_len()), ((vec![], true), 3));
        let undone = [(vec![64], true), (vec![64], false), (vec![60, 64], false)];
        let redone = [(vec![64], false), (vec![64], true), (vec![], true)];
        for (redo, wants) in [(false, undone), (true, redone)] {
            for want in wants {
                app.piano_roll.as_mut().unwrap().focused = focused;
                v377_combo(&mut app, &ctx, egui::Key::Z, redo);
                assert_eq!(now(&app), want, "focused {focused}, redo {redo}: {}", app.status);
            }
        }
    }
}

#[test]
fn v2240_saved_edits_undo_with_the_roll_open_closed_and_reopened() {
    let (mut app, ctx, a) = v2240_rig("v2240-saved");
    v2240_delete(&mut app, &ctx, 60);
    v2240_save(&mut app, &ctx);
    assert_eq!((v2240_saved(&app, a), app.hist.undo_len()), (vec![64], 1), "saving is not a step");
    // Open: the roll and the saved pattern move together.
    v377_combo(&mut app, &ctx, egui::Key::Z, false);
    assert_eq!((v2240_pitches(&v1780_roll(&app).pat), v2240_saved(&app, a)), (vec![60, 64], vec![60, 64]), "{}", app.status);
    v377_combo(&mut app, &ctx, egui::Key::Z, true);
    assert_eq!((v2240_pitches(&v1780_roll(&app).pat), v2240_saved(&app, a)), (vec![64], vec![64]), "{}", app.status);
    // Closed: the saved pattern moves on its own.
    v2240_close(&mut app, &ctx);
    v377_combo(&mut app, &ctx, egui::Key::Z, false);
    assert_eq!(v2240_saved(&app, a), [60, 64], "{}", app.status);
    assert!(app.status.contains("notes in \u{201c}v64song-a\u{201d}"), "the echo names the pattern: {}", app.status);
    // Reopened: a new roll on the same pattern follows too.
    app.roll_open_or_retarget(Some(a as u32));
    frame_keys(&mut app, &ctx, vec![]);
    v377_combo(&mut app, &ctx, egui::Key::Z, true);
    assert_eq!((v2240_pitches(&v1780_roll(&app).pat), v2240_saved(&app, a)), (vec![64], vec![64]), "{}", app.status);
}

#[test]
fn v2240_closing_without_saving_leaves_no_dead_entries() {
    let (mut app, ctx, a) = v2240_rig("v2240-discard");
    v2240_delete(&mut app, &ctx, 60);
    v2240_save(&mut app, &ctx);
    app.arr.tracks[1].lanes[0].clips[0].gain = 0.25118864;
    frame_keys(&mut app, &ctx, vec![]);
    v2240_delete(&mut app, &ctx, 64);
    app.piano_roll.as_mut().unwrap().pat.notes.push(v386_note(72, 0, 240));
    frame_keys(&mut app, &ctx, vec![]);
    v377_combo(&mut app, &ctx, egui::Key::Z, false);
    assert_eq!((app.hist.undo_len(), app.hist.redo_len()), (3, 1), "one unsaved edit on each side");
    v2240_close(&mut app, &ctx);
    assert_eq!((app.hist.undo_len(), app.hist.redo_len()), (2, 0), "both are gone, the rest stays");
    assert_eq!(v2240_saved(&app, a), [64], "the discarded edits never reached the pattern");
    v377_combo(&mut app, &ctx, egui::Key::Z, false);
    assert!(app.arr.tracks[1].lanes[0].clips[0].gain > 0.5, "the next press does something: {}", app.status);
    v377_combo(&mut app, &ctx, egui::Key::Z, false);
    assert_eq!(v2240_saved(&app, a), [60, 64], "and the saved edit is still there: {}", app.status);
}

#[test]
fn v2240_switching_the_roll_to_another_clip_keeps_the_steps() {
    // Switching saves the first pattern, so its edits stay undoable.
    let (mut app, ctx, a) = v2240_rig("v2240-switch");
    v2240_delete(&mut app, &ctx, 60);
    app.select_one((1, 0, 0));
    frame_keys(&mut app, &ctx, vec![]);
    v64_click_roll_button(&mut app, &ctx);
    frame_keys(&mut app, &ctx, vec![]);
    assert_eq!((v2240_saved(&app, a), v1780_roll(&app).pat.notes.len()), (vec![64], 0), "{}", app.status);
    app.piano_roll.as_mut().unwrap().pat.notes.push(v386_note(72, 0, 240));
    frame_keys(&mut app, &ctx, vec![]);
    v377_combo(&mut app, &ctx, egui::Key::Z, false);
    assert_eq!((v2240_saved(&app, a), v1780_roll(&app).pat.notes.len()), (vec![64], 0), "newest first: {}", app.status);
    v377_combo(&mut app, &ctx, egui::Key::Z, false);
    assert_eq!((v2240_saved(&app, a), v1780_roll(&app).pat.notes.len()), (vec![60, 64], 0), "{}", app.status);
}

#[test]
fn v2240_a_new_pattern_undoes_after_its_first_save() {
    let (mut app, ctx) = v1750_docked_roll("v2240-fresh");
    frame_keys(&mut app, &ctx, vec![]);
    app.roll_rebase();
    v2240_delete(&mut app, &ctx, 60);
    let p = galley_at_last(&mut app, &ctx, "save").expect("save button").center();
    click_pt(&mut app, &ctx, p);
    frame_keys(&mut app, &ctx, vec![]);
    let a = app.assets.len() - 1;
    assert_eq!(v2240_saved(&app, a), [64, 67], "{}", app.status);
    let clips = n_clips(&app);
    v377_combo(&mut app, &ctx, egui::Key::Z, false);
    assert_eq!((n_clips(&app), v2240_saved(&app, a)), (clips - 1, vec![64, 67]), "the clip the save placed: {}", app.status);
    v377_combo(&mut app, &ctx, egui::Key::Z, false);
    assert_eq!((v2240_pitches(&v1780_roll(&app).pat), v2240_saved(&app, a)), (vec![60, 64, 67], vec![60, 64, 67]), "{}", app.status);
}

#[test]
fn v2240_mcp_note_edits_are_steps_too() {
    let (mut app, ctx, a) = v2240_rig("v2240-mcp");
    v2240_close(&mut app, &ctx);
    let mut pat = app.mcp05_pattern(a).unwrap();
    pat.notes.retain(|n| n.note != 60);
    app.mcp05_pattern_commit(a, pat);
    frame_keys(&mut app, &ctx, vec![]);
    assert_eq!((v2240_saved(&app, a), app.hist.undo_len()), (vec![64], 1));
    v377_combo(&mut app, &ctx, egui::Key::Z, false);
    assert_eq!(v2240_saved(&app, a), [60, 64], "{}", app.status);
}

#[test]
fn v2240_an_unwritable_file_keeps_the_step() {
    let (mut app, ctx, a) = v2240_rig("v2240-busy");
    v2240_delete(&mut app, &ctx, 60);
    v2240_save(&mut app, &ctx);
    let good = app.assets[a].path.clone();
    app.assets[a].path = std::env::temp_dir().join("slooper-v2240-missing").join("x.mid");
    v377_combo(&mut app, &ctx, egui::Key::Z, false);
    assert!(app.status.starts_with("cannot undo"), "{}", app.status);
    assert_eq!((v2240_pitches(&v1780_roll(&app).pat), app.hist.undo_len()), (vec![64], 1), "nothing moved");
    // Nor does switching clips drop the notes it could not save.
    app.piano_roll.as_mut().unwrap().pat.notes.push(v386_note(72, 0, 240));
    frame_keys(&mut app, &ctx, vec![]);
    app.roll_open_or_retarget(Some(a as u32 + 1));
    assert_eq!((v1780_roll(&app).edit_asset, v2240_pitches(&v1780_roll(&app).pat)), (Some(a as u32), vec![72, 64]), "{}", app.status);
    app.assets[a].path = good;
    v377_combo(&mut app, &ctx, egui::Key::Z, false);
    v377_combo(&mut app, &ctx, egui::Key::Z, false);
    assert_eq!(v2240_saved(&app, a), [60, 64], "{}", app.status);
}

#[test]
fn v2240_over_the_automation_canvas_the_newest_change_still_goes_first() {
    for focused in [false, true] {
        let (mut app, ctx, canvas) = v406_rig(&format!("v2240-auto-{focused}"), true, "volume");
        app.piano_roll = Some(Box::new(v166_roll_rig()));
        let now = |app: &App| (app.auto_edit.as_ref().unwrap().nodes[0].v, v1780_roll(app).pat.notes.len());
        let node = |app: &mut App, v: f32| app.auto_edit.as_mut().unwrap().nodes[0].v = v;
        let note = |app: &mut App, n: u8| app.piano_roll.as_mut().unwrap().pat.notes.push(v386_note(n, 0, 240));
        let settle = |app: &mut App| {
            for _ in 0..2 {
                frame_keys(app, &ctx, vec![moved(canvas.center())]);
            }
        };
        settle(&mut app);
        assert!(app.auto_canvas_has(canvas.center()), "the pointer is on the curve");
        note(&mut app, 60);
        settle(&mut app);
        node(&mut app, 0.75);
        settle(&mut app);
        note(&mut app, 64);
        settle(&mut app);
        assert_eq!(now(&app), (0.75, 2));
        for (redo, wants) in [(false, [(0.75, 1), (0.5, 1), (0.5, 0)]), (true, [(0.5, 1), (0.75, 1), (0.75, 2)])] {
            for want in wants {
                app.piano_roll.as_mut().unwrap().focused = focused;
                v377_combo(&mut app, &ctx, egui::Key::Z, redo);
                assert_eq!(now(&app), want, "roll focused {focused}, redo {redo}: {}", app.status);
            }
        }
    }
}
