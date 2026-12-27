// v1710 (card t_db1597bb): removing one point from a note's pitch curve, by
// right-click on its dot or Delete with the dot selected. Real clicks on the
// v1690 rig: note 60 at tick 0, 160 px long, 11 px = 100 cents.

const V1710_PTS: [(f32, f32); 4] = [(0.0, 0.0), (0.25, 300.0), (0.75, -300.0), (1.0, 0.0)];

/// Where point (t, cents) of the rig's note is painted.
fn v1710_dot(o: egui::Pos2, (t, cents): (f32, f32)) -> egui::Pos2 {
    o + egui::vec2(160.0 * t, -0.11 * cents)
}

fn v1710_click(app: &mut App, ctx: &egui::Context, p: egui::Pos2) {
    v1690_press(app, ctx, p, true);
    v1690_press(app, ctx, p, false);
    // Keep the next click from making this a double-click.
    for _ in 0..30 {
        frame(app, ctx, vec![]);
    }
}

fn v1710_menu(app: &mut App, ctx: &egui::Context) -> bool {
    galley_at(app, ctx, "pick an exact length").is_some()
}

fn v1710_without(i: usize) -> Vec<(f32, f32)> {
    let mut v = V1710_PTS.to_vec();
    v.remove(i);
    v
}

#[test]
fn v1710_right_click_removes_only_that_point_and_one_undo_restores_it() {
    // On the dot and 7 px off it, note selected or not.
    for (tag, i, off, sel) in [("on", 1, 0.0, false), ("off", 2, 7.0, false), ("sel", 1, 0.0, true)] {
        let (mut app, ctx, o) = v1690_rig(&format!("v1710-{tag}"), &V1710_PTS);
        if sel {
            app.piano_roll.as_mut().unwrap().sel_notes = vec![0];
        }
        let before = v1690_roll(&app).pat.clone();
        let steps = v1690_roll(&app).hist.undo_len();
        let p = v1710_dot(o, V1710_PTS[i]) + egui::vec2(off, 0.0);
        rmb(&mut app, &ctx, p);
        // The roll records its undo step on the next frame.
        frame(&mut app, &ctx, vec![]);
        assert_eq!(v1690_pts(&app), v1710_without(i), "{tag}");
        assert_eq!(v1690_roll(&app).pat.notes, before.notes, "{tag}: the note stays");
        assert!(app.status.contains("removed a curve point from C4"), "{tag}: {}", app.status);
        assert!(!egui::Popup::is_any_open(&ctx), "{tag}: no menu");
        assert_eq!(v1690_roll(&app).hist.undo_len(), steps + 1, "{tag}: one history step");
        v377_combo(&mut app, &ctx, egui::Key::Z, false);
        assert_eq!(v1690_roll(&app).pat.note_bends, before.note_bends, "{tag}: undo");
    }
}

#[test]
fn v1710_delete_and_backspace_remove_the_selected_point_not_the_note() {
    for (tag, key) in [("del", egui::Key::Delete), ("back", egui::Key::Backspace)] {
        let (mut app, ctx, o) = v1690_rig(&format!("v1710-{tag}"), &V1710_PTS);
        let before = v1690_roll(&app).pat.clone();
        v1710_click(&mut app, &ctx, v1710_dot(o, V1710_PTS[1]));
        assert_eq!(v1690_roll(&app).sel_nb_pt, Some((0, 1)), "{tag}");
        assert!(app.status.contains("Delete removes it"), "{tag}: {}", app.status);
        let steps = v1690_roll(&app).hist.undo_len();
        // A held key repeats: it removes the point once and never the note.
        for _ in 0..3 {
            frame_keys(&mut app, &ctx, vec![key_ev(key, Default::default())]);
        }
        frame_keys(&mut app, &ctx, vec![key_up(key, Default::default())]);
        assert_eq!(v1690_pts(&app), v1710_without(1), "{tag}: {}", app.status);
        assert_eq!(v1690_roll(&app).pat.notes, before.notes, "{tag}: the note stays");
        assert_eq!(v1690_roll(&app).sel_nb_pt, None, "{tag}");
        assert_eq!(v1690_roll(&app).hist.undo_len(), steps + 1, "{tag}: one history step");
        v377_combo(&mut app, &ctx, egui::Key::Z, false);
        assert_eq!(v1690_roll(&app).pat.note_bends, before.note_bends, "{tag}: undo");
    }
}

#[test]
fn v1710_end_points_stay_and_say_how_to_clear_the_curve() {
    for i in [0, 3] {
        let (mut app, ctx, o) = v1690_rig(&format!("v1710-end{i}"), &V1710_PTS);
        let before = v1690_roll(&app).pat.clone();
        let steps = v1690_roll(&app).hist.undo_len();
        let p = v1710_dot(o, V1710_PTS[i]);
        let same = |app: &App, how: &str| {
            let r = v1690_roll(app);
            assert_eq!((&r.pat.notes, &r.pat.note_bends), (&before.notes, &before.note_bends), "{how} {i}");
            assert_eq!(r.hist.undo_len(), steps, "{how} {i}: no history step");
            assert!(app.status.contains("Shift+right-click the note clears the curve"), "{how} {i}: {}", app.status);
        };
        rmb(&mut app, &ctx, p);
        same(&app, "right-click");
        assert!(!egui::Popup::is_any_open(&ctx), "end {i}: no menu");
        v1710_click(&mut app, &ctx, p);
        assert_eq!(v1690_roll(&app).sel_nb_pt, Some((0, i)));
        app.status.clear();
        v377_press(&mut app, &ctx, egui::Key::Delete);
        same(&app, "Delete");
        // The hint is true.
        frame_keys(&mut app, &ctx, vec![v386_shift(true)]);
        let on_note = o + egui::vec2(80.0, 0.0);
        rmb(&mut app, &ctx, on_note);
        assert_eq!(v1690_roll(&app).pat.notes[0].bend, None, "{}", app.status);
        assert_eq!(v1690_roll(&app).pat.notes.len(), 1);
    }
}

#[test]
fn v1710_right_click_elsewhere_still_opens_the_menu() {
    // The curve's middle, 9 px past a dot, and beside an end dot on the note.
    for (tag, d) in [("mid", (80.0, 0.0)), ("near", (49.0, -33.0)), ("by-end", (6.0, 0.0))] {
        let (mut app, ctx, o) = v1690_rig(&format!("v1710-{tag}"), &V1710_PTS);
        let before = v1690_roll(&app).pat.clone();
        rmb(&mut app, &ctx, o + egui::vec2(d.0, d.1));
        assert!(v1690_roll(&app).menu_anchor.is_some(), "{tag}: a menu is open");
        // The bent body reaches the pointer at "near" too, so every spot
        // here is on the note.
        assert!(egui::Popup::is_any_open(&ctx) && v1710_menu(&mut app, &ctx), "{tag}: {}", app.status);
        assert_eq!(v1690_roll(&app).pat.note_bends, before.note_bends, "{tag}");
        assert_eq!(v1690_roll(&app).pat.notes, before.notes, "{tag}");
    }
    // Ctrl+right-click on a dot keeps opening the menu, like before.
    let (mut app, ctx, o) = v1690_rig("v1710-ctrl", &[(0.0, 0.0), (0.5, 0.0), (1.0, 0.0)]);
    frame(&mut app, &ctx, vec![egui::Event::ModifiersChanged(egui::Modifiers::COMMAND)]);
    rmb(&mut app, &ctx, o + egui::vec2(80.0, 0.0));
    assert_eq!(v1690_pts(&app).len(), 3);
    assert!(v1710_menu(&mut app, &ctx));
}

#[test]
fn v1710_a_dot_beside_another_note_leaves_that_note_its_menu() {
    // Note 61 spans the same time, one row up; the pointer is on it, 7 px
    // above note 60's dot.
    let pts = [(0.0, 0.0), (0.5, 0.0), (1.0, 0.0)];
    let (mut app, ctx, o) = v1690_rig("v1710-neighbour", &pts);
    app.piano_roll.as_mut().unwrap().pat.notes.push(v386_note(61, 0, 480));
    frame(&mut app, &ctx, vec![]);
    rmb(&mut app, &ctx, o + egui::vec2(80.0, -7.0));
    assert_eq!(v1690_roll(&app).pat.note_bends[0].pts.len(), 3, "{}", app.status);
    assert!(v1710_menu(&mut app, &ctx));
    assert_eq!(v1690_roll(&app).sel_notes, [1], "the menu is about note 61");
}

#[test]
fn v1710_overlapping_dots_the_right_one_goes() {
    // 3 px apart: each goes from its own spot.
    let close = [(0.0, 0.0), (0.5, 0.0), (0.51875, 0.0), (1.0, 0.0)];
    for (x, left) in [(79.0, 0.51875), (84.0, 0.5)] {
        let (mut app, ctx, o) = v1690_rig(&format!("v1710-close{x}"), &close);
        rmb(&mut app, &ctx, o + egui::vec2(x, 0.0));
        assert_eq!(v1690_pts(&app), [(0.0, 0.0), (left, 0.0), (1.0, 0.0)]);
    }
    // Two notes' dots on one spot: the selected note's goes.
    for sel in [0, 1] {
        let (mut app, ctx, o) = v1690_rig(&format!("v1710-stack{sel}"), &[(0.0, 0.0), (0.5, 300.0), (1.0, 0.0)]);
        let r = app.piano_roll.as_mut().unwrap();
        r.pat.notes.push(v386_note(62, 0, 480));
        r.pat.note_bends.push(crate::midipat::NoteBend::new([(0.0, 0.0), (0.5, 100.0), (1.0, 0.0)]));
        r.pat.notes[1].bend = Some(1);
        r.sel_notes = vec![sel];
        frame(&mut app, &ctx, vec![]);
        rmb(&mut app, &ctx, o + egui::vec2(80.0, -33.0));
        let n: Vec<_> = v1690_roll(&app).pat.note_bends.iter().map(|b| b.pts.len()).collect();
        assert_eq!(n[sel], 2, "{n:?} {}", app.status);
        assert_eq!(n[1 - sel], 3, "{n:?}");
    }
}

#[test]
fn v1710_selection_follows_the_removal_and_other_presses_drop_it() {
    // Removing another point keeps the selected one selected.
    for (gone, want) in [(1, Some((0, 1))), (2, None)] {
        let (mut app, ctx, o) = v1690_rig(&format!("v1710-sel{gone}"), &V1710_PTS);
        v1710_click(&mut app, &ctx, v1710_dot(o, V1710_PTS[2]));
        rmb(&mut app, &ctx, v1710_dot(o, V1710_PTS[gone]));
        assert_eq!(v1690_roll(&app).sel_nb_pt, want, "removed {gone}");
    }
    // Clicking the note's body, or Ctrl+A, means notes again: Delete takes
    // the note.
    for all in [false, true] {
        let (mut app, ctx, o) = v1690_rig(&format!("v1710-body{all}"), &V1710_PTS);
        v1710_click(&mut app, &ctx, v1710_dot(o, V1710_PTS[1]));
        if all {
            let m = |m| egui::Event::ModifiersChanged(m);
            frame_keys(&mut app, &ctx, vec![m(v377_cmd(false)), key_ev(egui::Key::A, v377_cmd(false))]);
            frame_keys(&mut app, &ctx, vec![key_up(egui::Key::A, v377_cmd(false)), m(egui::Modifiers::NONE)]);
        } else {
            v1710_click(&mut app, &ctx, o + egui::vec2(80.0, 0.0));
        }
        assert_eq!(v1690_roll(&app).sel_nb_pt, None);
        v377_press(&mut app, &ctx, egui::Key::Delete);
        assert!(v1690_roll(&app).pat.notes.is_empty(), "{}", app.status);
    }
}

#[test]
fn v1710_delete_during_a_dot_drag_ends_the_drag() {
    let (mut app, ctx, o) = v1690_rig("v1710-held", &V1710_PTS);
    let p = v1710_dot(o, V1710_PTS[1]);
    v1690_press(&mut app, &ctx, p, true);
    frame_keys(&mut app, &ctx, v124_tap(egui::Key::Delete));
    frame(&mut app, &ctx, vec![moved(p + egui::vec2(10.0, 20.0))]);
    v1690_press(&mut app, &ctx, p, false);
    assert_eq!(v1690_pts(&app), v1710_without(1), "the next point is not dragged along");

    // On the second press of a double-click, the release adds nothing back.
    let (mut app, ctx, o) = v1690_rig("v1710-held2", &V1710_PTS);
    let p = v1710_dot(o, V1710_PTS[1]);
    for down in [true, false, true] {
        v1690_press(&mut app, &ctx, p, down);
    }
    frame_keys(&mut app, &ctx, v124_tap(egui::Key::Delete));
    v1690_press(&mut app, &ctx, p, false);
    assert_eq!(v1690_pts(&app), v1710_without(1), "{}", app.status);
}

#[test]
fn v1710_a_wheel_notch_with_the_delete_bends_no_other_point() {
    let (mut app, ctx, o) = v1690_rig("v1710-wheel", &V1710_PTS);
    let p = v1710_dot(o, V1710_PTS[1]);
    v1710_click(&mut app, &ctx, p);
    let mut ev = v124_tap(egui::Key::Delete);
    ev.extend([moved(p), egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: egui::vec2(0.0, 1.0),
        phase: egui::TouchPhase::Move,
        modifiers: egui::Modifiers::NONE,
    }]);
    frame_keys(&mut app, &ctx, ev);
    assert_eq!(v1690_pts(&app), v1710_without(1));
    let pts = &v1690_roll(&app).pat.note_bends[0].pts;
    assert!(pts.iter().all(|p| p.c.is_none()), "{pts:?}");
}

#[test]
fn v1710_right_click_on_a_dot_closes_an_open_menu() {
    let (mut app, ctx, o) = v1690_rig("v1710-reopen", &V1710_PTS);
    rmb(&mut app, &ctx, o + egui::vec2(80.0, 0.0));
    assert!(v1710_menu(&mut app, &ctx));
    // Left of the menu, so the click reaches the canvas.
    rmb(&mut app, &ctx, v1710_dot(o, V1710_PTS[1]));
    frame(&mut app, &ctx, vec![]);
    assert!(!egui::Popup::is_any_open(&ctx), "{}", app.status);
    assert_eq!(v1690_pts(&app), v1710_without(1), "{}", app.status);
}

#[test]
fn v1710_copied_notes_share_the_curve_and_the_selection_follows() {
    let (mut app, ctx, o) = v1690_rig("v1710-shared", &V1710_PTS);
    let r = app.piano_roll.as_mut().unwrap();
    r.pat.notes.push(crate::midipat::Note { bend: Some(0), ..v386_note(60, 960, 480) });
    frame(&mut app, &ctx, vec![]);
    v1710_click(&mut app, &ctx, v1710_dot(o, V1710_PTS[2]));
    // The same curve's first inner dot, on the copy (320 px to the right).
    rmb(&mut app, &ctx, v1710_dot(o, V1710_PTS[1]) + egui::vec2(320.0, 0.0));
    assert_eq!(v1690_pts(&app), v1710_without(1));
    assert_eq!(v1690_roll(&app).sel_nb_pt, Some((0, 1)), "still the -300 cent point");
}

#[test]
fn v1710_hover_says_what_a_right_click_does() {
    let (mut app, ctx, o) = v1690_rig("v1710-hover", &V1710_PTS);
    for (p, want) in [
        (v1710_dot(o, V1710_PTS[1]), "RMB: remove nearest point"),
        (v1710_dot(o, V1710_PTS[0]), "end point stays"),
        (o + egui::vec2(80.0, 0.0), "RMB: length"),
    ] {
        frame(&mut app, &ctx, vec![moved(p)]);
        assert!(galley_at(&mut app, &ctx, want).is_some(), "{want}");
    }
}
