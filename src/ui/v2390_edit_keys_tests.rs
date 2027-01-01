// v2390 (card t_00b0e421): duplicate, merge, select all, delete and the
// command palette run from their key-table slot. Backspace alone stays a
// fixed second delete key.

/// Action, Settings label, default key, the Ctrl combo the tests move it to.
const V2390_ROWS: [(MidiAction, &str, &str, egui::Key); 5] = [
    (MidiAction::DuplicateSelection, "duplicate selection", "Ctrl+D", egui::Key::J),
    (MidiAction::MergeSelection, "merge selection", "Ctrl+M", egui::Key::U),
    (MidiAction::SelectAllClips, "select all clips", "Ctrl+A", egui::Key::P),
    (MidiAction::DeleteSelection, "delete selected clips", "Delete", egui::Key::G),
    (MidiAction::CommandPalette, "command palette", "Ctrl+K", egui::Key::B),
];
const V2390_MOVED: [&str; 5] = ["Ctrl+J", "Ctrl+U", "Ctrl+P", "Ctrl+G", "Ctrl+B"];

fn v2390_cells(app: &mut App) -> [String; 5] {
    v2370_row_cells(app, V2390_ROWS.map(|r| r.1))
}

fn v2390_rebind_all(app: &mut App, ctx: &egui::Context) {
    for (a, .., key) in V2390_ROWS {
        v2370_learn(app, ctx, a, key);
    }
}

/// Press an action's default key, or the one it was moved to.
fn v2390_key(app: &mut App, ctx: &egui::Context, a: MidiAction, moved: bool) {
    let (_, _, default, key) = V2390_ROWS.into_iter().find(|r| r.0 == a).unwrap();
    if moved {
        v630_combo(app, ctx, key, None);
    } else if a == MidiAction::DeleteSelection {
        v377_press(app, ctx, egui::Key::Delete);
    } else {
        v630_combo(app, ctx, KeyBind::parse(default).unwrap().key, None);
    }
}

#[test]
fn v2390_fresh_and_old_configs_show_the_five_keys() {
    let want = V2390_ROWS.map(|r| r.2.to_owned());
    let mut app = headless_app("v2390rows");
    assert_eq!(v2390_cells(&mut app), want, "a fresh config");

    app.save_config();
    let mut app = App::new(Backend::start());
    assert_eq!(v2390_cells(&mut app), want, "saved and loaded");

    // What every version before this one saved for the five rows: null.
    let mut cfg = Config::load();
    for (a, ..) in V2390_ROWS {
        cfg.shortcuts[MidiAction::idx(a)] = None;
    }
    cfg.save().unwrap();
    let mut app = App::new(Backend::start());
    assert_eq!(v2390_cells(&mut app), want, "an old config");

    // A key the user had already given a row stays.
    cfg.shortcuts[MidiAction::idx(MidiAction::DeleteSelection)] = Some("J".into());
    cfg.save().unwrap();
    let mut app = App::new(Backend::start());
    assert_eq!(v2390_cells(&mut app), ["Ctrl+D", "Ctrl+M", "Ctrl+A", "J", "Ctrl+K"].map(str::to_owned));
}

#[test]
fn v2390_keys_move_in_the_arranger() {
    for moved in [false, true] {
        let (mut app, ctx) = v2370_rig("v2390arr");
        if moved {
            v2390_rebind_all(&mut app, &ctx);
            assert_eq!(v2390_cells(&mut app), V2390_MOVED.map(str::to_owned));
        }
        // Each step first presses the key the action is NOT on.
        let step = |app: &mut App, a, on: bool| v2390_key(app, &ctx, a, on == moved);

        step(&mut app, MidiAction::DuplicateSelection, false);
        assert_eq!(v2370_clips(&app), 1, "moved {moved}: {}", app.status);
        step(&mut app, MidiAction::DuplicateSelection, true);
        assert_eq!(v2370_clips(&app), 2, "moved {moved}: {}", app.status);

        app.sel_clips.clear();
        step(&mut app, MidiAction::SelectAllClips, false);
        assert_eq!(app.sel_clips.len(), 0, "moved {moved}: {}", app.status);
        step(&mut app, MidiAction::SelectAllClips, true);
        assert_eq!(app.sel_clips.len(), 2, "moved {moved}: {}", app.status);

        step(&mut app, MidiAction::MergeSelection, false);
        assert_eq!(v2370_clips(&app), 2, "moved {moved}: {}", app.status);
        step(&mut app, MidiAction::MergeSelection, true);
        assert_eq!(v2370_clips(&app), 1, "moved {moved}: {}", app.status);

        step(&mut app, MidiAction::SelectAllClips, true);
        step(&mut app, MidiAction::DeleteSelection, false);
        assert_eq!(v2370_clips(&app), 1, "moved {moved}: {}", app.status);
        step(&mut app, MidiAction::DeleteSelection, true);
        assert_eq!(v2370_clips(&app), 0, "moved {moved}: {}", app.status);

        step(&mut app, MidiAction::CommandPalette, false);
        assert!(app.palette.is_none(), "moved {moved}");
        step(&mut app, MidiAction::CommandPalette, true);
        assert!(app.palette.is_some(), "moved {moved}: the key opens it");
        step(&mut app, MidiAction::CommandPalette, true);
        assert!(app.palette.is_none(), "moved {moved}: and closes it");

        // Undo and both redo keys are as before.
        v377_combo(&mut app, &ctx, egui::Key::Z, false);
        assert_eq!(v2370_clips(&app), 1, "moved {moved}: {}", app.status);
        v377_combo(&mut app, &ctx, egui::Key::Z, true);
        assert_eq!(v2370_clips(&app), 0, "Ctrl+Shift+Z redoes: {}", app.status);
    }
}

#[test]
fn v2390_keys_move_in_the_piano_roll() {
    for moved in [false, true] {
        let (mut app, ctx) = v1101_toolbar_app("v2390roll");
        let _ = v386_rig(&mut app, &ctx);
        if moved {
            v2390_rebind_all(&mut app, &ctx);
        }
        let r = app.piano_roll.as_mut().unwrap();
        r.pat.notes = vec![v386_note(60, 0, 100)];
        r.sel_notes = vec![0];
        r.focused = true;
        let step = |app: &mut App, a, on: bool| v2390_key(app, &ctx, a, on == moved);
        let count = |app: &App| {
            let r = app.piano_roll.as_ref().unwrap();
            (r.pat.notes.len(), r.sel_notes.len())
        };

        step(&mut app, MidiAction::DuplicateSelection, false);
        assert_eq!(count(&app).0, 1, "moved {moved}: {}", app.status);
        step(&mut app, MidiAction::DuplicateSelection, true);
        assert_eq!(count(&app).0, 2, "moved {moved}: {}", app.status);

        app.piano_roll.as_mut().unwrap().sel_notes.clear();
        step(&mut app, MidiAction::SelectAllClips, false);
        assert_eq!(count(&app), (2, 0), "moved {moved}: {}", app.status);
        step(&mut app, MidiAction::SelectAllClips, true);
        assert_eq!(count(&app), (2, 2), "moved {moved}: {}", app.status);

        // Merge is a clip command, so in the roll neither key does anything.
        for on in [false, true] {
            step(&mut app, MidiAction::MergeSelection, on);
            assert_eq!((count(&app), v2370_clips(&app)), ((2, 2), 1), "moved {moved}: {}", app.status);
        }

        step(&mut app, MidiAction::DeleteSelection, false);
        assert_eq!(count(&app).0, 2, "moved {moved}: {}", app.status);
        step(&mut app, MidiAction::DeleteSelection, true);
        assert_eq!(count(&app).0, 0, "moved {moved}: {}", app.status);
        assert_eq!(v2370_clips(&app), 1, "the clips behind the roll stay");

        step(&mut app, MidiAction::CommandPalette, false);
        assert!(app.palette.is_none(), "moved {moved}");
        step(&mut app, MidiAction::CommandPalette, true);
        assert!(app.palette.is_some(), "moved {moved}");
    }
}

#[test]
fn v2390_keys_move_on_the_automation_canvas() {
    for moved in [false, true] {
        let (mut app, ctx, c) = v630_auto_app("v2390auto");
        if moved {
            v2390_rebind_all(&mut app, &ctx);
        }
        v670_hover(&mut app, &ctx, c);
        let n = v630_n_nodes(&app);
        let step = |app: &mut App, a, on: bool| v2390_key(app, &ctx, a, on == moved);
        step(&mut app, MidiAction::DuplicateSelection, false);
        assert_eq!(v630_n_nodes(&app), n, "moved {moved}: {}", app.status);
        step(&mut app, MidiAction::DuplicateSelection, true);
        assert_eq!(v630_n_nodes(&app), n + 1, "moved {moved}: {}", app.status);
        step(&mut app, MidiAction::DeleteSelection, false);
        assert_eq!(v630_n_nodes(&app), n + 1, "moved {moved}: {}", app.status);
        step(&mut app, MidiAction::DeleteSelection, true);
        assert_eq!(v630_n_nodes(&app), n, "moved {moved}: {}", app.status);
        assert_eq!((v2370_clips(&app), app.sel_clips.len()), (1, 1), "the clip behind the window stays");

        // The other three have no node meaning and act as in the arranger.
        app.arr.insert(0, 0, Clip::new(app.arr.tracks[0].lanes[0].clips[0].asset, 400_000));
        step(&mut app, MidiAction::SelectAllClips, false);
        assert_eq!(app.sel_clips.len(), 1, "moved {moved}: {}", app.status);
        step(&mut app, MidiAction::SelectAllClips, true);
        assert_eq!(app.sel_clips.len(), 2, "moved {moved}: {}", app.status);
        step(&mut app, MidiAction::MergeSelection, false);
        assert_eq!(v2370_clips(&app), 2, "moved {moved}: {}", app.status);
        step(&mut app, MidiAction::MergeSelection, true);
        assert_eq!((v2370_clips(&app), v630_n_nodes(&app)), (1, n), "moved {moved}: {}", app.status);
        step(&mut app, MidiAction::CommandPalette, false);
        assert!(app.palette.is_none(), "moved {moved}");
        step(&mut app, MidiAction::CommandPalette, true);
        assert!(app.palette.is_some(), "moved {moved}");
    }
}

/// Over the mixer the select-all key takes every track, wherever it is bound.
#[test]
fn v2390_the_mixer_keeps_its_own_select_all() {
    let (mut app, ctx, mix) = v670_mixer_rig("v2390mix");
    v2390_rebind_all(&mut app, &ctx);
    v670_hover(&mut app, &ctx, mix);
    v2390_key(&mut app, &ctx, MidiAction::SelectAllClips, false);
    assert_eq!(app.track_sel, [0], "the old key acted: {}", app.status);
    v2390_key(&mut app, &ctx, MidiAction::SelectAllClips, true);
    assert_eq!(app.track_sel, [0, 1, 2, 3], "{}", app.status);
    assert!(app.sel_clips.is_empty(), "clips untouched behind the mixer");
}

/// Backspace deletes clips, notes and nodes whatever the delete row holds; a
/// cleared row silences Delete itself.
#[test]
fn v2390_backspace_always_deletes() {
    for cleared in [false, true] {
        let set = |app: &mut App, ctx: &egui::Context| {
            if cleared {
                app.arm_key_slot(MidiAction::idx(MidiAction::DeleteSelection));
                v377_press(app, ctx, egui::Key::Delete);
            } else {
                v2370_learn(app, ctx, MidiAction::DeleteSelection, egui::Key::G);
            }
        };
        let (mut app, ctx) = v2370_rig("v2390back");
        set(&mut app, &ctx);
        v377_press(&mut app, &ctx, egui::Key::Delete);
        assert_eq!(v2370_clips(&app), 1, "cleared {cleared}: {}", app.status);
        v377_press(&mut app, &ctx, egui::Key::Backspace);
        assert_eq!(v2370_clips(&app), 0, "cleared {cleared}: {}", app.status);

        let (mut app, ctx) = v1101_toolbar_app("v2390backroll");
        let _ = v386_rig(&mut app, &ctx);
        set(&mut app, &ctx);
        let r = app.piano_roll.as_mut().unwrap();
        r.pat.notes = vec![v386_note(60, 0, 100)];
        (r.sel_notes, r.focused) = (vec![0], true);
        let notes = |app: &App| app.piano_roll.as_ref().unwrap().pat.notes.len();
        v377_press(&mut app, &ctx, egui::Key::Delete);
        assert_eq!(notes(&app), 1, "cleared {cleared}: {}", app.status);
        v377_press(&mut app, &ctx, egui::Key::Backspace);
        assert_eq!(notes(&app), 0, "cleared {cleared}: {}", app.status);

        let (mut app, ctx, c) = v630_auto_app("v2390backauto");
        set(&mut app, &ctx);
        v670_hover(&mut app, &ctx, c);
        v2390_key(&mut app, &ctx, MidiAction::DuplicateSelection, false);
        let n = v630_n_nodes(&app);
        v377_press(&mut app, &ctx, egui::Key::Delete);
        assert_eq!(v630_n_nodes(&app), n, "cleared {cleared}: {}", app.status);
        v377_press(&mut app, &ctx, egui::Key::Backspace);
        assert_eq!(v630_n_nodes(&app), n - 1, "cleared {cleared}: {}", app.status);
    }
}

#[test]
fn v2390_cleared_rows_stay_cleared_until_reset() {
    let (mut app, ctx) = v2370_rig("v2390clear");
    for (a, ..) in V2390_ROWS {
        app.arm_key_slot(MidiAction::idx(a));
        v377_press(&mut app, &ctx, egui::Key::Delete);
    }
    for (a, ..) in V2390_ROWS {
        v2390_key(&mut app, &ctx, a, false);
    }
    assert!(v2370_clips(&app) == 1 && app.palette.is_none(), "a cleared key acted: {}", app.status);
    let mut app = App::new(Backend::start());
    assert_eq!(v2390_cells(&mut app), ["\u{2014}"; 5].map(str::to_owned), "after a restart");
    app.reset_bindings_now();
    assert_eq!(v2390_cells(&mut app), V2390_ROWS.map(|r| r.2.to_owned()), "after Reset to Defaults");
}

/// The palette key works over a text field and closes the palette from its
/// own box, unless it is a key the field needs.
#[test]
fn v2390_the_palette_key_and_text_fields() {
    let slot = MidiAction::idx(MidiAction::CommandPalette);
    let typed = |app: &mut App, ctx: &egui::Context, b: KeyBind| {
        let m = if b.ctrl { egui::Modifiers::COMMAND } else { Default::default() };
        let mut ev = vec![egui::Event::ModifiersChanged(m), key_ev(b.key, m)];
        if !b.ctrl && b.key == egui::Key::J {
            ev.push(egui::Event::Text("j".into()));
        }
        frame_keys(app, ctx, ev);
        frame_keys(app, ctx, vec![key_up(b.key, m), egui::Event::ModifiersChanged(Default::default())]);
        frame_keys(app, ctx, vec![]);
    };
    for (bind, over_text) in [
        (KeyBind::ctrl(egui::Key::K), true),
        (KeyBind::ctrl(egui::Key::B), true),
        (KeyBind::bare(egui::Key::F6), true),
        (KeyBind::bare(egui::Key::J), false),
        (KeyBind::ctrl(egui::Key::A), false),
    ] {
        let name = bind.label();
        let (mut app, ctx) = v2370_rig("v2390palette");
        app.short_keys[MidiAction::idx(MidiAction::SelectAllClips)] = None;
        app.short_keys[slot] = Some(bind);
        // From the arranger it always opens, and its own key press is not typed.
        typed(&mut app, &ctx, bind);
        assert_eq!(app.palette.as_ref().map(|p| p.0.as_str()), Some(""), "{name} opens");
        typed(&mut app, &ctx, bind);
        assert_eq!(app.palette.is_none(), over_text, "{name} from the palette's own box");
        if bind == KeyBind::bare(egui::Key::J) {
            assert_eq!(app.palette.as_ref().unwrap().0, "j", "the letter goes to the box");
        }
        app.palette = None;

        app.open_rack_search();
        frame_keys(&mut app, &ctx, vec![]);
        frame_keys(&mut app, &ctx, vec![]);
        assert!(ctx.text_edit_focused());
        typed(&mut app, &ctx, bind);
        assert_eq!(app.palette.is_some(), over_text, "{name} from the rack search box");
    }
}

/// Once an action has moved, its old combo is free for another one, and a
/// combo an old table gave to undo still runs the edit command.
#[test]
fn v2390_freed_and_shared_combos() {
    let (mut app, ctx) = v2370_rig("v2390free");
    let snap = MidiAction::idx(MidiAction::ToggleSnap);
    app.arm_key_slot(snap);
    v377_combo(&mut app, &ctx, egui::Key::D, false);
    assert!(app.status.contains("Ctrl+D is already bound"), "{}", app.status);
    v377_press(&mut app, &ctx, egui::Key::Escape);
    v2370_learn(&mut app, &ctx, MidiAction::DuplicateSelection, egui::Key::J);
    v2370_learn(&mut app, &ctx, MidiAction::ToggleSnap, egui::Key::D);
    let on = app.snap_on;
    v630_combo(&mut app, &ctx, egui::Key::D, None);
    assert_eq!((app.snap_on, v2370_clips(&app)), (!on, 1), "{}", app.status);

    let (mut app, ctx) = v2370_rig("v2390undo");
    app.short_keys[MidiAction::idx(MidiAction::Undo)] = Some(KeyBind::ctrl(egui::Key::D));
    frame_keys(&mut app, &ctx, vec![]);
    v630_combo(&mut app, &ctx, egui::Key::D, None);
    assert_eq!(v2370_clips(&app), 2, "duplicate, not undo: {}", app.status);

    // The same in a focused roll: the deleted clip does not come back.
    let (mut app, ctx) = v1101_toolbar_app("v2390undoroll");
    let _ = v386_rig(&mut app, &ctx);
    app.short_keys[MidiAction::idx(MidiAction::Undo)] = Some(KeyBind::ctrl(egui::Key::D));
    let r = app.piano_roll.as_mut().unwrap();
    r.pat.notes = vec![v386_note(60, 0, 100)];
    (r.sel_notes, r.focused) = (vec![0], false);
    frame_keys(&mut app, &ctx, vec![]);
    app.sel_clips = vec![(0, 0, 0)];
    app.delete_selection();
    frame_keys(&mut app, &ctx, vec![]);
    app.piano_roll.as_mut().unwrap().focused = true;
    v630_combo(&mut app, &ctx, egui::Key::D, None);
    let notes = app.piano_roll.as_ref().unwrap().pat.notes.len();
    assert_eq!((notes, v2370_clips(&app)), (2, 0), "duplicate only: {}", app.status);
}

/// A moved key takes the same extras as the default did: held it repeats, and
/// Shift or Alt on top is ignored, unless that Shift combo is bound itself.
#[test]
fn v2390_a_moved_key_repeats_and_ignores_extra_modifiers() {
    for roll in [false, true] {
        let (mut app, ctx) = if roll { v1101_toolbar_app("v2390variants") } else { v2370_rig("v2390variants") };
        if roll {
            let _ = v386_rig(&mut app, &ctx);
        }
        v2390_rebind_all(&mut app, &ctx);
        if roll {
            let r = app.piano_roll.as_mut().unwrap();
            r.pat.notes = vec![v386_note(60, 0, 100)];
            (r.sel_notes, r.focused) = (vec![0], true);
        }
        let count = |app: &App| if roll { app.piano_roll.as_ref().unwrap().pat.notes.len() } else { v2370_clips(app) };
        let [ctrl, shift, alt] = v2390_ctrl_variants();
        v2390_hold(&mut app, &ctx, egui::Key::J, ctrl, 3);
        assert_eq!(count(&app), 4, "roll {roll}: {}", app.status);
        for (m, want) in [(shift, 5), (alt, 6)] {
            v2390_hold(&mut app, &ctx, egui::Key::D, m, 1);
            assert_eq!(count(&app), want - 1, "roll {roll}, the old key with {m:?}: {}", app.status);
            v2390_hold(&mut app, &ctx, egui::Key::J, m, 1);
            assert_eq!(count(&app), want, "roll {roll} {m:?}: {}", app.status);
        }
        app.short_keys[MidiAction::idx(MidiAction::ToggleSnap)] = KeyBind::parse("Ctrl+Shift+J");
        let on = app.snap_on;
        v2390_hold(&mut app, &ctx, egui::Key::J, shift, 1);
        assert_eq!(count(&app), 6, "roll {roll}: Ctrl+Shift+J belongs to snap: {}", app.status);
        assert_eq!(app.snap_on, on == roll, "roll {roll}: a focused roll has no snap key");
    }
}

/// A plain key works in all three editors as well, with their own meaning.
#[test]
fn v2390_plain_keys_keep_the_context() {
    let plain = |app: &mut App| {
        for (a, key) in [(MidiAction::DuplicateSelection, egui::Key::J), (MidiAction::SelectAllClips, egui::Key::U)] {
            app.short_keys[MidiAction::idx(a)] = Some(KeyBind::bare(key));
        }
    };
    let (mut app, ctx, mix) = v670_mixer_rig("v2390plainmix");
    plain(&mut app);
    v670_hover(&mut app, &ctx, mix);
    v377_press(&mut app, &ctx, egui::Key::U);
    assert_eq!((app.track_sel.len(), app.sel_clips.len()), (4, 0), "{}", app.status);

    let (mut app, ctx, c) = v630_auto_app("v2390plainauto");
    plain(&mut app);
    v670_hover(&mut app, &ctx, c);
    let n = v630_n_nodes(&app);
    v377_press(&mut app, &ctx, egui::Key::J);
    assert_eq!((v630_n_nodes(&app), v2370_clips(&app)), (n + 1, 1), "{}", app.status);

    let (mut app, ctx) = v1101_toolbar_app("v2390plainroll");
    let _ = v386_rig(&mut app, &ctx);
    plain(&mut app);
    let r = app.piano_roll.as_mut().unwrap();
    r.pat.notes = vec![v386_note(60, 0, 100)];
    (r.sel_notes, r.focused) = (vec![0], true);
    v377_press(&mut app, &ctx, egui::Key::J);
    app.piano_roll.as_mut().unwrap().sel_notes.clear();
    v377_press(&mut app, &ctx, egui::Key::U);
    let r = app.piano_roll.as_ref().unwrap();
    assert_eq!((r.pat.notes.len(), r.sel_notes.len()), (2, 2), "{}", app.status);
}

/// Menus and toolbars name the bound key, and no key when there is none.
#[test]
fn v2390_menus_and_toolbars_name_the_bound_key() {
    let (mut app, ctx) = v1107_app("v2390menus");
    for id in ["duplicate", "merge", "select_all_clips", "select_all_tracks", "delete", "palette"] {
        app.main_toolbar_visibility.insert(id.to_owned(), true);
    }
    for unbound in [false, true] {
        let keys: [Option<&str>; 5] = if unbound {
            for (a, ..) in V2390_ROWS {
                app.short_keys[MidiAction::idx(a)] = None;
            }
            [None; 5]
        } else {
            v2390_rebind_all(&mut app, &ctx);
            V2390_MOVED.map(Some)
        };
        let [dup, merge, all, del, pal] = keys;
        for (name, key) in [
            ("Duplicate", dup), ("Merge", merge), ("Select all clips", all), ("Select all tracks", all),
            ("Delete", del), ("Command palette", pal),
        ] {
            assert_eq!(v1107_icon(&mut app, &ctx, name).expect(name).1.as_deref(), key, "{name}");
        }
        let row = |label: &str, k: Option<&str>| k.map_or(label.to_owned(), |k| format!("{label}  ({k})"));
        app.sel_clips = vec![(0, 0, 0), (1, 0, 0)];
        let body = COL_CLIP.linear_multiply(0.45).to_tuple();
        let clip = painted_rects(&mut app, &ctx, (body.0, body.1, body.2)).first().copied().expect("clip body");
        rmb(&mut app, &ctx, clip.center());
        for want in [row("Duplicate", dup), row("Merge into one asset", merge), row("Delete", del)] {
            assert!(painted_text_rect(&ctx, &mut app, &want).is_some(), "clip menu {want:?}");
        }
        v377_press(&mut app, &ctx, egui::Key::Escape);
        v930_open_windows_menu(&mut app, &ctx);
        let want = format!("{}\u{2026}", row("search commands", pal));
        assert!(painted_text_rect(&ctx, &mut app, &want).is_some(), "Windows menu {want:?}");
        v377_press(&mut app, &ctx, egui::Key::Escape);
    }

    let (mut app, ctx) = v1101_toolbar_app("v2390rollmenus");
    let (canvas, _) = v386_rig(&mut app, &ctx);
    v2390_rebind_all(&mut app, &ctx);
    for (name, key) in [("Duplicate notes", "Ctrl+J"), ("Select all notes", "Ctrl+P"), ("Delete notes", "Ctrl+G")] {
        assert_eq!(v1107_icon(&mut app, &ctx, name).expect(name).1.as_deref(), Some(key), "{name}");
    }
    rmb(&mut app, &ctx, canvas.center());
    assert!(painted_text_rect(&ctx, &mut app, "Duplicate notes  (Ctrl+J)").is_some(), "roll menu");
}

/// The grid menu's select-all hover follows the row too.
#[test]
fn v2390_the_select_all_hover_names_the_bound_key() {
    let mut app = headless_app("v2390hover");
    let ctx = egui::Context::default();
    clear_canvas(&mut app);
    frame(&mut app, &ctx, vec![]);
    app.short_keys[MidiAction::idx(MidiAction::SelectAllClips)] = Some(KeyBind::ctrl(egui::Key::P));
    let top = app.grid_anchor - app.vscroll;
    let at = egui::pos2(app.grid_vis.right() - 100.0, top + app.track_h(0) * 0.5);
    rmb(&mut app, &ctx, at);
    let item = painted_text_rect(&ctx, &mut app, "Select all clips").expect("grid menu");
    let tips = hover_until_tip(&mut app, &ctx, item.center(), &["EVERY clip"]);
    let tip = tips.iter().map(|t| t.replace('\n', " ")).find(|t| t.contains("EVERY clip")).expect("hover");
    assert!(tip.contains("(key: Ctrl+P)") && !tip.contains("Ctrl+A"), "{tip:?}");
}
