// v2380 (card t_836a1f21): the edit keys pressed in a plugin's window act here
// as in the main window. How the windows catch them is pinned in `vstedit`.

fn v2380_press(app: &mut App, ctx: &egui::Context, a: MidiAction) {
    crate::vstedit::edit_keys::press_for_test(a);
    frame_keys(app, ctx, vec![]);
    assert_eq!(crate::vstedit::edit_keys::next(), None, "the frame took it");
}

fn v2380_taken(app: &App, key: egui::Key, ctrl: bool, shift: bool) -> Option<MidiAction> {
    let want = crate::vstedit::edit_keys::Combo { key, ctrl, shift };
    app.plugin_key_table().iter().flatten().find(|(c, _)| *c == want).map(|(_, a)| *a)
}

#[test]
fn v2380_plugin_windows_give_up_the_bound_keys_only() {
    use egui::Key::*;
    let (mut app, ctx, _) = v377_rig("v2380table");
    let table = app.plugin_key_table();
    assert_eq!(v2380_taken(&app, Z, true, false), Some(MidiAction::Undo));
    assert_eq!(v2380_taken(&app, Z, true, true), Some(MidiAction::Redo));
    assert_eq!(v2380_taken(&app, Y, true, false), Some(MidiAction::Redo));
    assert_eq!(v2380_taken(&app, C, true, false), Some(MidiAction::CopyClips));
    assert_eq!(v2380_taken(&app, X, true, false), Some(MidiAction::CutClips));
    assert_eq!(v2380_taken(&app, V, true, false), Some(MidiAction::PasteClips));
    assert_eq!(table.iter().flatten().count(), 6, "{table:?}");

    // Rebound in Settings, through the learning cell.
    app.arm_key_slot(MidiAction::idx(MidiAction::Undo));
    v377_combo(&mut app, &ctx, U, false);
    app.arm_key_slot(MidiAction::idx(MidiAction::CopyClips));
    v377_press(&mut app, &ctx, F5);
    app.short_keys[MidiAction::idx(MidiAction::CutClips)] = None;
    assert_eq!(v2380_taken(&app, Z, true, false), None);
    assert_eq!(v2380_taken(&app, Z, true, true), None);
    assert_eq!(v2380_taken(&app, U, true, false), Some(MidiAction::Undo));
    assert_eq!(v2380_taken(&app, U, true, true), Some(MidiAction::Redo));
    assert_eq!(v2380_taken(&app, C, true, false), None);
    assert_eq!(v2380_taken(&app, F5, false, false), Some(MidiAction::CopyClips));
    assert_eq!(v2380_taken(&app, F5, false, true), Some(MidiAction::CopyClips), "Shift is ignored on a plain key");
    assert_eq!(v2380_taken(&app, X, true, false), None, "a cleared row");

    // Shift+undo bound to something else is not redo here either.
    app.short_keys[MidiAction::idx(MidiAction::ToggleSnap)] = Some(KeyBind { key: U, ctrl: true, shift: true });
    assert_eq!(v2380_taken(&app, U, true, true), None);
}

#[test]
fn v2380_every_edit_key_moves_in_the_open_editor_table() {
    use egui::Key::*;
    use MidiAction::{CopyClips, CutClips, PasteClips, Redo, Undo};
    let (mut app, ctx) = v2370_rig("v2380moved");
    let rows = [(Undo, Z, U), (Redo, Y, I), (CopyClips, C, J), (CutClips, X, P), (PasteClips, V, B)];
    for (action, _, new) in rows {
        v2370_learn(&mut app, &ctx, action, new);
    }
    frame_keys(&mut app, &ctx, vec![]);
    for (action, old, new) in rows {
        assert_eq!(v2380_taken(&app, old, true, false), None, "{action:?}");
        assert_eq!(v2380_taken(&app, new, true, false), Some(action));
    }
    assert_eq!(v2380_taken(&app, U, true, true), Some(Redo));
}

#[test]
fn v2380_undo_and_redo_from_a_plugin_window_turn_the_knob_back() {
    let (mut app, ctx, _) = v377_rig("v2380undo");
    let e = v74_host_entry();
    app.fx_rows[0].push(ChainRow::Vst {
        bypass: false,
        sc_srcs: 0,
        path: "/v74".into(),
        kind: crate::vsthost::VstKind::V2,
        plugin_id: None,
        name: "v74host".into(),
        params: vec![0.25, 0.0, 0.0],
        entry: Some(e.clone()),
        state: None,
        open_rx: None,
        program: None,
    });
    app.hist.reset();
    frame_keys(&mut app, &ctx, vec![]);
    e.params.adopt(0, 0.75);
    e.params.file_gesture(crate::vstedit::knobs::Gesture::new(vec![(0, 0.25, 0.75)], false, std::time::Instant::now()));
    // The edit and the key arrive in the same frame.
    v2380_press(&mut app, &ctx, MidiAction::Undo);
    assert_eq!(e.params.get(0), 0.25, "{}", app.status);
    v2380_press(&mut app, &ctx, MidiAction::Redo);
    assert_eq!(e.params.get(0), 0.75, "{}", app.status);
}

#[test]
fn v2380_copy_cut_paste_from_a_plugin_window_act_on_the_clips() {
    let (mut app, ctx, _) = v377_rig("v2380clips");
    app.sel_clips = vec![(0, 0, 0)];
    v2380_press(&mut app, &ctx, MidiAction::CopyClips);
    assert!(app.clipboard.is_some() && v2370_clips(&app) == 1, "{}", app.status);
    v2380_press(&mut app, &ctx, MidiAction::PasteClips);
    assert_eq!(v2370_clips(&app), 2, "{}", app.status);
    v2380_press(&mut app, &ctx, MidiAction::CutClips);
    assert_eq!(v2370_clips(&app), 1, "{}", app.status);
    assert!(app.status.starts_with("cut 1 clip(s)"), "{}", app.status);
}

/// A search box left focused in the main window is not where the user types.
#[test]
fn v2380_a_dialog_blocks_plugin_window_keys_and_a_text_field_does_not() {
    let (mut app, ctx, _) = v377_rig("v2380modal");
    app.sel_clips = vec![(0, 0, 0)];
    app.show_export = true;
    v2380_press(&mut app, &ctx, MidiAction::CutClips);
    assert_eq!(v2370_clips(&app), 1, "a dialog is open: {}", app.status);
    app.show_export = false;
    app.open_rack_search();
    frame_keys(&mut app, &ctx, vec![]);
    frame_keys(&mut app, &ctx, vec![]);
    assert!(ctx.text_edit_focused());
    v2380_press(&mut app, &ctx, MidiAction::CutClips);
    assert_eq!(v2370_clips(&app), 0, "{}", app.status);
}

#[test]
fn v2380_copy_cut_paste_from_a_plugin_window_act_on_the_focused_roll() {
    let (mut app, ctx) = v1101_toolbar_app("v2380roll");
    let _ = v386_rig(&mut app, &ctx);
    let r = app.piano_roll.as_mut().unwrap();
    (r.pat.notes, r.sel_notes, r.focused) = (vec![v386_note(60, 0, 100)], vec![0], true);
    let notes = |app: &App| app.piano_roll.as_ref().unwrap().pat.notes.len();
    let before = v2370_clips(&app);
    v2380_press(&mut app, &ctx, MidiAction::CopyClips);
    assert_eq!(app.roll_clip.as_ref().map(Vec::len), Some(1), "{}", app.status);
    v2380_press(&mut app, &ctx, MidiAction::CutClips);
    assert_eq!(notes(&app), 0, "{}", app.status);
    v2380_press(&mut app, &ctx, MidiAction::PasteClips);
    assert_eq!(notes(&app), 1, "{}", app.status);
    assert!(app.clipboard.is_none() && v2370_clips(&app) == before, "the clips behind the roll stay");
}

/// A config from when Ctrl+D, Ctrl+S and Ctrl+C were fixed keys may have undo
/// on one of them. A plugin window then does what the main window does.
#[test]
fn v2380_an_old_undo_key_acts_as_in_the_main_window() {
    use egui::Key::*;
    let (mut app, ctx, _) = v377_rig("v2380old");
    for (key, want) in [(D, None), (S, None), (C, Some(MidiAction::CopyClips)), (J, Some(MidiAction::Undo))] {
        app.short_keys[MidiAction::idx(MidiAction::Undo)] = Some(KeyBind::ctrl(key));
        assert_eq!(v2380_taken(&app, key, true, false), want, "Ctrl+{key:?}");
        let mut raw = egui::RawInput::default();
        raw.events.push(egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        });
        let mut main = None;
        let mut out = ctx.run_ui(raw, |ui| main = undo_combo(ui.ctx(), &app.short_keys));
        out.textures_delta.clear();
        assert_eq!(main == Some(false), want == Some(MidiAction::Undo), "main window, Ctrl+{key:?}");
    }
}
