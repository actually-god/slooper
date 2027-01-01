// v760 (card t_bc642a7a): Escape dismisses one surface at a time and the mixer-layout
// shortcuts pass through a focused roll without taking its edit keys.
//
// Observation seams are the App fields the dialogs/menus live in. Escape is
// driven through the REAL pipeline (`frame_keys` = handle_shortcuts + ui_root).

fn v760_esc(app: &mut App, ctx: &egui::Context) {
    frame_keys(app, ctx, v124_tap(egui::Key::Escape));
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
            "script error",
            |a| a.script_failed("Script not run", "error: a.slscript:2: no".into(), "Nothing changed."),
            |a| a.script_error.is_some(),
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
fn v760_escape_leaves_the_palette_to_its_own_handler() {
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
    assert!(app.show_export, "learn mode owned the key");
}

/// The fixed F9 alias and a second, user-bound mixer-layout key both pass
/// through a focused roll. Neither is a piano-roll editing command.
#[test]
fn v760_mixer_layout_shortcuts_pass_through_a_focused_roll() {
    let (mut app, ctx) = v760_rig("v760mixer");
    app.show_mixer = true;
    app.piano_roll = Some(Box::new(v166_roll_rig()));
    app.short_keys[MidiAction::idx(MidiAction::ToggleMixPage)] = Some(KeyBind::bare(egui::Key::F8));
    frame_keys(&mut app, &ctx, vec![]);
    let before = effective_view(mixer_edge_class(&app), &app.mixer_view);
    app.piano_roll.as_mut().unwrap().focused = true;
    frame_keys(&mut app, &ctx, v124_tap(egui::Key::F9));
    let after = effective_view(mixer_edge_class(&app), &app.mixer_view);
    assert_ne!(before, after, "reserved F9 flips the mixer under a focused roll");

    app.piano_roll.as_mut().unwrap().focused = true;
    frame_keys(&mut app, &ctx, v124_tap(egui::Key::F8));
    assert_eq!(before, effective_view(mixer_edge_class(&app), &app.mixer_view),
        "the alternate mixer binding flips it back under a focused roll");
}
