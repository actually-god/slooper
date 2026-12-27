// v1760 (card t_3ec91c5f): Copy notes on the piano roll's toolbar. Rig from v1750.
#[test]
fn v1760_docked_copy_button_matches_ctrl_c_and_keeps_the_pattern() {
    let (mut app, ctx) = v1750_docked_roll("v1760-copy");
    let full = app.piano_roll.as_ref().unwrap().pat.notes.clone();
    let icons = ["Cut notes", "Copy notes", "Quantize notes"]
        .map(|label| v1120_roll_icon(&mut app, &ctx, label).expect(label).0);
    assert!(icons.windows(2).all(|w| w[0].right() <= w[1].left()), "order: {icons:?}");

    {
        let r = app.piano_roll.as_mut().unwrap();
        r.sel_notes = vec![1, 2];
        r.focused = true;
    }
    frame_keys(&mut app, &ctx, vec![egui::Event::Copy]); // how winit delivers Ctrl+C
    let by_key = (app.roll_clip.take(), std::mem::take(&mut app.status));
    let starts = by_key.0.as_ref().expect("Ctrl+C filled the note clipboard").iter().map(|n| (n.note, n.start));
    assert_eq!(starts.collect::<Vec<_>>(), [(64, 0), (67, 480)]);

    let undo = app.piano_roll.as_ref().unwrap().hist.undo_len();
    assert!(!v1120_roll_icon(&mut app, &ctx, "Copy notes").unwrap().1, "a selection enables it");
    click_pt(&mut app, &ctx, icons[1].center());
    let status = app.status.clone();
    frame(&mut app, &ctx, vec![]);
    assert_eq!((app.roll_clip.clone(), status), by_key, "same result as Ctrl+C");
    let r = app.piano_roll.as_ref().unwrap();
    assert_eq!(r.pat.notes, full, "the pattern is unchanged");
    assert_eq!((&r.sel_notes[..], r.hist.undo_len()), (&[1, 2][..], undo), "selection kept, no undo step");
}

#[test]
fn v1760_copy_button_is_disabled_with_a_reason_when_nothing_is_selected() {
    let (mut app, ctx) = v1750_docked_roll("v1760-empty");
    app.piano_roll.as_mut().unwrap().sel_notes.clear();
    let (icon, disabled, ..) = v1120_roll_icon(&mut app, &ctx, "Copy notes").expect("shown by default");
    assert!(disabled);
    let tips = hover_until_tip(&mut app, &ctx, icon.center(), &["no notes selected"]);
    assert!(tips.iter().any(|s| s.contains("Copy notes (key: Ctrl+C)") && s.contains("no notes selected")),
            "hover gives the shortcut and the reason: {tips:?}");
    let status = app.status.clone();
    click_pt(&mut app, &ctx, icon.center());
    frame(&mut app, &ctx, vec![]);
    assert!(app.roll_clip.is_none(), "a disabled click copies nothing");
    assert_eq!(app.status, status);
}
