// v1770 (card t_f2beaedf): Paste, Duplicate and Delete notes on the piano
// roll's toolbar. Rigs: v1750 (docked roll), v1120 (icon probe), v64 (two
// tracks), v1690/v1710 (curve points).

/// Click an enabled toolbar button; returns the status the click left.
fn v1770_click(app: &mut App, ctx: &egui::Context, label: &str) -> String {
    let (icon, disabled, ..) = v1120_roll_icon(app, ctx, label).expect(label);
    assert!(!disabled, "{label} is enabled");
    click_pt(app, ctx, icon.center());
    let status = app.status.clone();
    frame(app, ctx, vec![]); // the roll records its undo step here
    status
}

/// Notes, selection, selected glide, pattern glides and note clipboard.
type V1770State = (Pattern, Vec<usize>, Option<usize>, Option<Vec<crate::midipat::Note>>);

fn v1770_state(app: &App) -> V1770State {
    let r = app.piano_roll.as_ref().unwrap();
    (r.pat.clone(), r.sel_notes.clone(), r.sel_bend, app.roll_clip.clone())
}

fn v1770_key(key: egui::Key, mods: egui::Modifiers) -> [Vec<egui::Event>; 2] {
    let m = egui::Event::ModifiersChanged;
    [vec![m(mods), key_ev(key, mods)], vec![key_up(key, mods), m(egui::Modifiers::NONE)]]
}

/// From the same start (`arm`), the key (`[press, release]` frames) and a
/// click on `label` leave the same roll, clipboard and status, each in one
/// undo step.
fn v1770_same_as_key(
    app: &mut App, ctx: &egui::Context, label: &str, [press, release]: [Vec<egui::Event>; 2], arm: impl Fn(&mut App),
) -> V1770State {
    let run = |app: &mut App, by_key: bool| {
        arm(app);
        app.piano_roll.as_mut().unwrap().focused = true;
        app.status.clear();
        frame(app, ctx, vec![]);
        let before = v1770_state(app).0;
        let undo = app.piano_roll.as_ref().unwrap().hist.undo_len();
        let status = if by_key {
            frame_keys(app, ctx, press.clone());
            let status = app.status.clone();
            frame_keys(app, ctx, release.clone());
            status
        } else {
            v1770_click(app, ctx, label)
        };
        let after = v1770_state(app);
        assert_ne!(after.0, before, "{label}: the pattern changed");
        let undo_len = |app: &App| app.piano_roll.as_ref().unwrap().hist.undo_len();
        assert_eq!(undo_len(app), undo + 1, "{label}: one undo step");
        v377_combo(app, ctx, egui::Key::Z, false);
        let undone = v1770_state(app).0;
        assert_eq!((&undone.notes, &undone.bend_segs, &undone.glide_bends), (&before.notes, &before.bend_segs, &before.glide_bends));
        assert_eq!(undo_len(app), undo, "{label}: one Ctrl+Z restores the pattern");
        (after, status)
    };
    let by_key = run(app, true);
    let by_click = run(app, false);
    assert_eq!(by_click, by_key, "{label}: same result as the key");
    by_click.0
}

fn v1770_starts(pat: &Pattern) -> Vec<(u8, u32)> {
    pat.notes.iter().map(|n| (n.note, n.start)).collect()
}

#[test]
fn v1770_docked_buttons_sit_between_copy_and_quantize() {
    let (mut app, ctx) = v1750_docked_roll("v1770-order");
    let icons = ["Copy notes", "Paste notes", "Duplicate notes", "Delete notes", "Quantize notes"]
        .map(|label| v1120_roll_icon(&mut app, &ctx, label).expect(label).0);
    assert!(icons.windows(2).all(|w| w[0].right() <= w[1].left() && w[0].top() == w[1].top()), "{icons:?}");
}

#[test]
fn v1770_docked_paste_button_matches_ctrl_v_at_the_playhead() {
    let (mut app, ctx) = v1750_docked_roll("v1770-paste");
    app.sample_rate = 48000;
    app.piano_roll.as_mut().unwrap().start_tick = 720;
    let clip = vec![v386_note(72, 0, 100), v386_note(76, 240, 100)];
    // How winit delivers Ctrl+V.
    let key = [vec![egui::Event::Paste("x".into())], vec![]];
    let (pat, sel, ..) = v1770_same_as_key(&mut app, &ctx, "Paste notes", key, |app| {
        app.roll_clip = Some(clip.clone());
        app.piano_roll.as_mut().unwrap().sel_notes.clear();
    });
    assert_eq!(v1770_starts(&pat), [(60, 240), (64, 480), (67, 960), (72, 720), (76, 960)]);
    assert_eq!(sel, [3, 4], "the pasted notes end up selected");
}

#[test]
fn v1770_copy_in_one_track_pastes_in_another_with_the_buttons() {
    let mut app = headless_app("v1770-tracks");
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    app.sample_rate = 48000;
    clear_canvas(&mut app);
    let (a, b) = v64_two_midi(&mut app);
    app.select_one((0, 0, 0));
    frame(&mut app, &ctx, vec![]);
    // Found before docking: the dock header is titled "Piano roll" too.
    let top_bar = galley_at(&mut app, &ctx, "Piano roll").expect("top-bar button").center();
    click_pt(&mut app, &ctx, top_bar);
    frame(&mut app, &ctx, vec![]);
    let idx = 4 + app.dyn_wins.iter().position(|w| w.kind == DynKind::Roll).expect("roll registered");
    dock_at(&mut app, idx, 2, egui::pos2(60.0, 800.0));
    app.piano_roll.as_mut().unwrap().sel_notes = vec![0, 1];
    for _ in 0..4 {
        frame(&mut app, &ctx, vec![]);
    }
    assert!(is_docked(&app, idx));
    assert_eq!(app.piano_roll.as_ref().unwrap().edit_asset, Some(a));
    v1770_click(&mut app, &ctx, "Copy notes");

    app.select_one((1, 0, 0));
    frame(&mut app, &ctx, vec![]);
    click_pt(&mut app, &ctx, top_bar);
    frame(&mut app, &ctx, vec![]);
    app.piano_roll.as_mut().unwrap().start_tick = 480;
    frame(&mut app, &ctx, vec![]);
    let status = v1770_click(&mut app, &ctx, "Paste notes");
    let r = app.piano_roll.as_ref().unwrap();
    assert_eq!(r.edit_asset, Some(b), "the roll edits the other track's pattern");
    assert_eq!(v1770_starts(&r.pat), [(60, 480), (64, 960)]);
    assert_eq!(status, "pasted 2 note(s) at the playhead");
}

#[test]
fn v1770_docked_duplicate_button_matches_ctrl_d_after_the_selection() {
    let (mut app, ctx) = v1750_docked_roll("v1770-dup");
    let key = v1770_key(egui::Key::D, v377_cmd(false));
    let (pat, sel, ..) = v1770_same_as_key(&mut app, &ctx, "Duplicate notes", key, |app| {
        app.roll_clip = None;
        app.piano_roll.as_mut().unwrap().sel_notes = vec![0, 1];
    });
    // The selection ends at tick 580, so the copies start there.
    assert_eq!(v1770_starts(&pat), [(60, 240), (64, 480), (67, 960), (60, 580), (64, 820)]);
    assert_eq!(sel, [3, 4], "the copies end up selected");
}

#[test]
fn v1770_docked_delete_button_matches_the_delete_key() {
    let (mut app, ctx) = v1750_docked_roll("v1770-del");
    let glide = |t0| crate::midipat::BendSeg { t0, v0: 0.0, t1: t0 + 400, v1: 3.0, curve: 0.0 };
    {
        let r = app.piano_roll.as_mut().unwrap();
        r.pat.bend_segs = vec![glide(1200), glide(1920)];
        r.pat.bake_bends();
    }
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    let key = v1770_key(egui::Key::Delete, Default::default());
    // Selected notes go first, and the glide stays.
    let (pat, ..) = v1770_same_as_key(&mut app, &ctx, "Delete notes", key.clone(), |app| {
        let r = app.piano_roll.as_mut().unwrap();
        (r.sel_notes, r.sel_bend) = (vec![0, 2], Some(1));
    });
    assert_eq!((v1770_starts(&pat), pat.bend_segs.len()), (vec![(64, 480)], 2));
    // With no notes selected, the selected glide goes. It is the last one, so
    // a stale index in the glide controls would be out of range.
    let (pat, _, sel_bend, _) = v1770_same_as_key(&mut app, &ctx, "Delete notes", key, |app| {
        let r = app.piano_roll.as_mut().unwrap();
        (r.sel_notes, r.sel_bend) = (vec![], Some(1));
    });
    assert_eq!((pat.notes.len(), pat.bend_segs, sel_bend), (3, vec![glide(1200)], None));
}

#[test]
fn v1770_delete_button_takes_the_selected_curve_point_not_its_note() {
    let (mut app, ctx, o) = v1690_rig("v1770-point", &V1710_PTS);
    ctx.enable_accesskit();
    v1710_click(&mut app, &ctx, v1710_dot(o, V1710_PTS[1]));
    assert_eq!(v1690_roll(&app).sel_nb_pt, Some((0, 1)));
    let status = v1770_click(&mut app, &ctx, "Delete notes");
    assert_eq!(v1690_pts(&app), v1710_without(1), "{status}");
    assert_eq!(v1690_roll(&app).pat.notes.len(), 1, "the note stays");
}

#[test]
fn v1770_buttons_are_disabled_with_a_reason_when_they_have_nothing_to_act_on() {
    let (mut app, ctx) = v1750_docked_roll("v1770-empty");
    {
        let r = app.piano_roll.as_mut().unwrap();
        r.sel_notes.clear();
        r.sel_bend = Some(0); // stale: this pattern has no glides
    }
    let before = v1770_state(&app);
    let undo = app.piano_roll.as_ref().unwrap().hist.undo_len();
    for (label, key, reason) in [
        ("Paste notes", "Ctrl+V", "note clipboard is empty"),
        ("Duplicate notes", "Ctrl+D", "no notes selected"),
        ("Delete notes", "Delete", "nothing selected"),
    ] {
        let (icon, disabled, ..) = v1120_roll_icon(&mut app, &ctx, label).expect("shown by default");
        assert!(disabled, "{label}");
        let tips = hover_until_tip(&mut app, &ctx, icon.center(), &[reason]);
        assert!(tips.iter().any(|s| s.contains(&format!("{label} (key: {key})")) && s.contains(reason)), "{tips:?}");
        app.status.clear();
        click_pt(&mut app, &ctx, icon.center());
        frame(&mut app, &ctx, vec![]);
        assert_eq!((v1770_state(&app), app.status.as_str()), (before.clone(), ""), "{label}: a disabled click does nothing");
    }
    assert_eq!(app.piano_roll.as_ref().unwrap().hist.undo_len(), undo);
}
