// v650 (card t_fbac06a8): undo/redo keys from every window. The audit found
// ONE gap: a piano roll that was focused and then stopped painting (docked
// panel collapsed, or hidden behind a sibling tab) kept `focused = true`
// forever — `handle_shortcuts` returns early for a focused roll and the
// roll's own key block never runs, so Ctrl+Z / Ctrl+Y were dead app-wide.
// Focus now follows PAINT (`roll_painted`).

fn v650_cmd_z(shift: bool) -> Vec<egui::Event> {
    let m = egui::Modifiers { command: true, ctrl: true, shift, ..Default::default() };
    vec![key_ev(egui::Key::Z, m)]
}

/// App with one kick clip deleted (one undo step on the project stack) and
/// the roll open, docked and COLLAPSED while still flagged `focused`.
fn v650_rig(tag: &str, collapse: bool) -> (App, egui::Context, usize) {
    let (mut app, ctx, _c) = v377_rig(tag);
    app.piano_roll = Some(Box::new(v166_roll_rig()));
    frame_keys(&mut app, &ctx, vec![]);
    let ridx = app
        .dyn_wins
        .iter()
        .position(|w| w.kind == DynKind::Roll)
        .map(|n| 4 + n)
        .expect("roll slot registered");
    dock_at(&mut app, ridx, 0, egui::pos2(60.0, 200.0));
    for _ in 0..4 {
        frame_keys(&mut app, &ctx, vec![]);
    }
    assert!(is_docked(&app, ridx), "roll docked");
    app.select_one((0, 0, 0));
    v377_press(&mut app, &ctx, egui::Key::Delete);
    assert_eq!(n_clips(&app), 0, "fixture: clip deleted: {}", app.status);
    app.piano_roll.as_mut().unwrap().focused = true;
    if collapse {
        app.dock_collapsed[ridx] = true;
    }
    for _ in 0..4 {
        frame_keys(&mut app, &ctx, vec![]);
    }
    (app, ctx, ridx)
}

/// RED before the fix: collapsed-but-focused roll swallowed Ctrl+Z.
#[test]
fn v650_ctrl_z_reaches_project_history_with_a_collapsed_focused_roll() {
    let (mut app, ctx, _r) = v650_rig("v650collapse", true);
    assert!(
        !app.piano_roll.as_ref().unwrap().focused,
        "an unpainted roll must not hold the keyboard"
    );
    frame_keys(&mut app, &ctx, v650_cmd_z(false));
    assert_eq!(n_clips(&app), 1, "Ctrl+Z undid the delete: {}", app.status);
    frame_keys(&mut app, &ctx, v650_cmd_z(true));
    assert_eq!(n_clips(&app), 0, "Ctrl+Shift+Z redid it: {}", app.status);
}

/// v2240: a painted, focused roll keeps its other keys, but Ctrl+Z is the one
/// global undo: here the latest change is the deleted clip.
#[test]
fn v650_ctrl_z_in_a_focused_roll_undoes_the_latest_change() {
    let (mut app, ctx, _r) = v650_rig("v650painted", false);
    app.piano_roll.as_mut().unwrap().focused = true;
    for _ in 0..3 {
        frame_keys(&mut app, &ctx, vec![]);
        app.piano_roll.as_mut().unwrap().focused = true;
    }
    assert!(app.piano_roll.as_ref().unwrap().focused, "painted roll stays focused");
    let u = app.hist.undo_len();
    frame_keys(&mut app, &ctx, v650_cmd_z(false));
    assert_eq!(n_clips(&app), 1, "the clip is back: {}", app.status);
    assert_eq!(app.hist.undo_len(), u - 1);
    assert!(app.piano_roll.as_ref().unwrap().focused, "the roll keeps the keyboard");
}

/// Typing in a text field: the combo belongs to the field, never the history.
#[test]
fn v650_ctrl_z_is_inert_while_a_text_field_has_focus() {
    let (mut app, ctx, _r) = v650_rig("v650text", true);
    app.value_dialog = Some((
        0,
        crate::automation::TARGET_TRACK_VOL.to_string(),
        "0".to_string(),
    ));
    app.value_dialog_focus = true;
    frame_keys(&mut app, &ctx, vec![]);
    assert!(ctx.text_edit_focused(), "the dialog field holds the keyboard");
    frame_keys(&mut app, &ctx, v650_cmd_z(false));
    assert_eq!(n_clips(&app), 0, "typing never undoes: {}", app.status);
}
