// v760 (card t_bc642a7a): window-management keys (Escape-closes-topmost, F9
// mixer-layout flip) behave the same from every window.
//
// Observation seams are the App fields the dialogs/menus live in. Escape is
// driven through the REAL pipeline (`frame_keys` = handle_shortcuts + ui_root).

fn v760_esc(app: &mut App, ctx: &egui::Context) {
    frame_keys(app, ctx, vec![key_ev(egui::Key::Escape, Default::default())]);
    frame_keys(app, ctx, vec![key_up(egui::Key::Escape, Default::default())]);
    frame_keys(app, ctx, vec![]);
}

fn v760_rig(tag: &str) -> (App, egui::Context) {
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    app.sample_rate = 48_000;
    frame_keys(&mut app, &ctx, vec![]);
    frame_keys(&mut app, &ctx, vec![]);
    (app, ctx)
}

/// Every dialog / menu that has no Escape of its own closes on ONE Escape,
/// with NO pointer movement (the pre-fix menus needed the pointer OUTSIDE).
#[test]
fn v760_escape_closes_each_dialog_and_menu() {
    type Open = fn(&mut App);
    type Open1 = fn(&App) -> bool;
    let cases: Vec<(&str, Open, Open1)> = vec![
        ("save prompt", |a| a.show_save_prompt = true, |a| a.show_save_prompt),
        ("load browser", |a| a.show_load = true, |a| a.show_load),
        ("track templates", |a| a.show_tpl = true, |a| a.show_tpl),
        ("export", |a| a.show_export = true, |a| a.show_export),
        (
            "drum commit notice",
            |a| a.drum_commit_note = Some("empty".into()),
            |a| a.drum_commit_note.is_some(),
        ),
        (
            "value menu",
            |a| {
                a.value_menu = Some((
                    0,
                    crate::automation::TARGET_TRACK_VOL.into(),
                    0.5,
                    egui::pos2(300.0, 300.0),
                ));
                a.value_menu_armed = false;
            },
            |a| a.value_menu.is_some(),
        ),
        (
            "window slot menu",
            |a| {
                a.show_mixer = true;
                a.win_menu = Some((3, [300.0, 300.0]));
                a.win_menu_armed = false;
            },
            |a| a.win_menu.is_some(),
        ),
        (
            "automation picker",
            |a| a.auto_pick_open = true,
            |a| a.auto_pick_open,
        ),
    ];
    for (name, open, is_open) in cases {
        let (mut app, ctx) = v760_rig("v760each");
        open(&mut app);
        frame_keys(&mut app, &ctx, vec![]);
        frame_keys(&mut app, &ctx, vec![]);
        // Positive control: it STAYS open without a key.
        assert!(is_open(&app), "{name}: fixture must be open before Escape");
        v760_esc(&mut app, &ctx);
        assert!(!is_open(&app), "{name}: Escape must close it");
    }
}

/// Load-options chooser: Escape cancels (and drops the pending project).
#[test]
fn v760_escape_cancels_the_load_options_chooser() {
    let (mut app, ctx) = v760_rig("v760lopts");
    let pdir = std::env::temp_dir().join("sp-uity-v760lopts").join("projs");
    let _ = std::fs::remove_dir_all(&pdir);
    std::fs::create_dir_all(&pdir).unwrap();
    app.project_dir = pdir.display().to_string();
    app.do_save("v760proj");
    let path = crate::project::project_path(&pdir, "v760proj");
    app.start_project_load(&path);
    assert!(app.show_load_opts && app.pending_proj.is_some(), "fixture: chooser open");
    frame_keys(&mut app, &ctx, vec![]);
    v760_esc(&mut app, &ctx);
    assert!(!app.show_load_opts && app.pending_proj.is_none(), "Escape cancels the chooser");
}

/// One Escape closes ONE thing, topmost first: menus before dialogs.
#[test]
fn v760_escape_closes_topmost_first() {
    let (mut app, ctx) = v760_rig("v760order");
    app.show_export = true;
    app.value_menu = Some((
        0,
        crate::automation::TARGET_TRACK_VOL.into(),
        0.5,
        egui::pos2(300.0, 300.0),
    ));
    app.value_menu_armed = false;
    frame_keys(&mut app, &ctx, vec![]);
    v760_esc(&mut app, &ctx);
    assert!(app.value_menu.is_none(), "the menu closes first");
    assert!(app.show_export, "the dialog behind it survives the first Escape");
    v760_esc(&mut app, &ctx);
    assert!(!app.show_export, "the second Escape closes the dialog");
}

/// Surfaces that own their Escape keep it: the palette closes itself and the
/// save prompt behind it stays (the router must not double-consume).
#[test]
fn v760_escape_leaves_palette_and_rename_to_their_own_handlers() {
    let (mut app, ctx) = v760_rig("v760own");
    app.show_save_prompt = true;
    app.palette = Some((String::new(), 0));
    app.palette_armed = false;
    frame_keys(&mut app, &ctx, vec![]);
    frame_keys(&mut app, &ctx, vec![]);
    v760_esc(&mut app, &ctx);
    assert!(app.palette.is_none(), "the palette closes on Escape");
    assert!(app.show_save_prompt, "one Escape = one close: the dialog stays");
}

/// Escape mid key-learn belongs to the learn cell (cancel), never the dialog.
#[test]
fn v760_escape_during_key_learn_does_not_close_dialogs() {
    let (mut app, ctx) = v760_rig("v760learn");
    app.show_export = true;
    app.learning_slot = Some(MidiAction::idx(MidiAction::Metronome));
    frame_keys(&mut app, &ctx, vec![]);
    v760_esc(&mut app, &ctx);
    assert!(app.show_export, "learn mode swallowed the key");
}

/// F9 flips the mixer layout from anywhere — including while the piano roll
/// has the keyboard (it used to be dead there).
#[test]
fn v760_f9_flips_the_mixer_layout_while_the_roll_is_focused() {
    let (mut app, ctx) = v760_rig("v760f9");
    app.show_mixer = true;
    app.piano_roll = Some(Box::new(v166_roll_rig()));
    frame_keys(&mut app, &ctx, vec![]);
    app.piano_roll.as_mut().unwrap().focused = true;
    let class = mixer_edge_class(&app);
    let before = effective_view(class, &app.mixer_view);
    frame_keys(&mut app, &ctx, vec![key_ev(egui::Key::F9, Default::default())]);
    frame_keys(&mut app, &ctx, vec![key_up(egui::Key::F9, Default::default())]);
    let after = effective_view(mixer_edge_class(&app), &app.mixer_view);
    assert_ne!(before, after, "F9 flipped the layout under a focused roll");
    // Positive control: unfocused roll flips back (the long-standing path).
    app.piano_roll.as_mut().unwrap().focused = false;
    frame_keys(&mut app, &ctx, vec![key_ev(egui::Key::F9, Default::default())]);
    frame_keys(&mut app, &ctx, vec![key_up(egui::Key::F9, Default::default())]);
    assert_eq!(before, effective_view(mixer_edge_class(&app), &app.mixer_view));
}
