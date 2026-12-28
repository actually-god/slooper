// v1750 (card t_09a24be8): Cut notes on the piano roll's toolbar. Helpers come
// from v1120 (icon probe), v1101 and v386 (rigs), v377 (keys).
fn v1750_docked_roll(tag: &str) -> (App, egui::Context) {
    let (mut app, ctx) = v1101_toolbar_app(tag);
    let _ = v386_rig(&mut app, &ctx);
    let idx = 4 + app.dyn_wins.iter().position(|w| w.kind == DynKind::Roll).expect("roll registered");
    dock_at(&mut app, idx, 2, egui::pos2(60.0, 800.0));
    app.roll_clip = None;
    app.piano_roll.as_mut().unwrap().pat.notes =
        vec![v386_note(60, 240, 100), v386_note(64, 480, 100), v386_note(67, 960, 100)];
    for _ in 0..4 {
        frame(&mut app, &ctx, vec![]);
    }
    assert!(is_docked(&app, idx));
    (app, ctx)
}

#[test]
fn v1750_docked_cut_button_matches_ctrl_x_in_one_undo_step() {
    let (mut app, ctx) = v1750_docked_roll("v1750-cut");
    let full = app.piano_roll.as_ref().unwrap().pat.notes.clone();
    let icons = ["Paint notes", "Cut notes", "Quantize notes"]
        .map(|label| v1120_roll_icon(&mut app, &ctx, label).expect(label).0);
    assert!(icons.windows(2).all(|w| w[0].right() <= w[1].left()), "order: {icons:?}");

    // What Ctrl+X leaves behind, then back to the start.
    let select = |app: &mut App| {
        let r = app.piano_roll.as_mut().unwrap();
        r.sel_notes = vec![0, 1];
        r.focused = true;
    };
    select(&mut app);
    frame_keys(&mut app, &ctx, vec![egui::Event::Cut]); // how winit delivers Ctrl+X
    frame_keys(&mut app, &ctx, vec![]);
    let by_key = (app.piano_roll.as_ref().unwrap().pat.notes.clone(), app.roll_clip.take(), app.status.clone());
    assert_eq!(by_key.0, [full[2]], "Ctrl+X cut the two selected notes");
    v377_combo(&mut app, &ctx, egui::Key::Z, false);
    assert_eq!(app.piano_roll.as_ref().unwrap().pat.notes, full);

    select(&mut app);
    let undo = app.piano_roll.as_ref().unwrap().hist.undo_len();
    assert!(!v1120_roll_icon(&mut app, &ctx, "Cut notes").unwrap().1, "a selection enables it");
    click_pt(&mut app, &ctx, icons[1].center());
    let status = app.status.clone();
    frame(&mut app, &ctx, vec![]);
    let r = app.piano_roll.as_ref().unwrap();
    assert_eq!((r.pat.notes.clone(), app.roll_clip.clone(), status), by_key, "same result as Ctrl+X");
    assert!(r.sel_notes.is_empty());
    assert_eq!(r.hist.undo_len(), undo + 1, "one undo step");
    v377_combo(&mut app, &ctx, egui::Key::Z, false);
    let r = app.piano_roll.as_ref().unwrap();
    assert_eq!((&r.pat.notes, r.hist.undo_len()), (&full, undo), "one Ctrl+Z restores every note");
}

#[test]
fn v1750_cut_button_is_disabled_with_a_reason_when_nothing_is_selected() {
    let (mut app, ctx) = v1750_docked_roll("v1750-empty");
    app.piano_roll.as_mut().unwrap().sel_notes.clear();
    let (icon, disabled, ..) = v1120_roll_icon(&mut app, &ctx, "Cut notes").expect("shown by default");
    assert!(disabled);
    let tips = hover_until_tip(&mut app, &ctx, icon.center(), &["no notes selected"]);
    assert!(tips.iter().any(|s| s.contains("Cut notes (key: Ctrl+X)") && s.contains("no notes selected")),
            "hover gives the shortcut and the reason: {tips:?}");
    let undo = app.piano_roll.as_ref().unwrap().hist.undo_len();
    click_pt(&mut app, &ctx, icon.center());
    frame(&mut app, &ctx, vec![]);
    let r = app.piano_roll.as_ref().unwrap();
    assert_eq!((r.pat.notes.len(), r.hist.undo_len()), (3, undo), "a disabled click changes nothing");
    assert!(app.roll_clip.is_none());
}
