// v2590 (card t_bfe6a8b5): "Undo and redo" in docs/USAGE.md matches the app.
// What undo covers is pinned next to each kind of edit; here are the key table
// and the claims no other test makes.

fn v2590_section() -> &'static str {
    let (_, s) = include_str!("../../docs/USAGE.md").split_once("\n## Undo and redo\n").expect("undo section");
    s.split_once("\n## ").expect("next section").0
}

#[test]
fn v2590_usage_lists_every_edit_key_as_settings_shows_it() {
    let (_, keys) = v2590_section().split_once("\n### Edit keys\n").expect("key table");
    let rows: Vec<(&str, &str)> = keys
        .lines()
        .filter(|l| l.starts_with("| ") && l.contains('`'))
        .map(|l| {
            let (name, key) = l.trim_matches('|').split_once('|').expect("two cells");
            (name.trim(), key.trim().trim_matches('`'))
        })
        .collect();
    let rows: [(&str, &str); 10] = rows.try_into().expect("ten rows");
    // The editing rows that change the project or its clipboard, and no other.
    let mut documented = rows.map(|r| r.0.to_owned());
    let mut wanted = [
        MidiAction::Undo, MidiAction::Redo, MidiAction::CopyClips, MidiAction::CutClips, MidiAction::PasteClips,
        MidiAction::DuplicateSelection, MidiAction::MergeSelection, MidiAction::SelectAllClips,
        MidiAction::DeleteSelection, MidiAction::SplitSelection,
    ]
    .map(|a| {
        assert!(SETTINGS_EDITING_ROWS.contains(&a), "{a:?} is under editing");
        a.label()
    });
    documented.sort();
    wanted.sort();
    assert_eq!(documented, wanted);

    let mut app = headless_app("v2590keys");
    assert_eq!(rows.map(|r| r.1.to_owned()), v2370_row_cells(&mut app, rows.map(|r| r.0)));
}

#[test]
fn v2590_resetting_the_bindings_undoes() {
    assert!(v2590_section().contains("including **Reset to Defaults**"));
    let (mut app, ctx, _) = v377_rig("v2590reset");
    let copy = MidiAction::idx(MidiAction::CopyClips);
    app.short_keys[copy] = Some(KeyBind::ctrl(egui::Key::J));
    app.midi_binds[copy] = Some(crate::midi::MidiBind { ty: 1, ch: 0, d1: 21 });
    frame_keys(&mut app, &ctx, vec![]);
    let (keys, midi) = (app.short_keys, app.midi_binds);
    app.reset_bindings_now();
    frame_keys(&mut app, &ctx, vec![]);
    assert_ne!(app.short_keys, keys);
    v377_combo(&mut app, &ctx, egui::Key::Z, false);
    assert_eq!((app.short_keys, app.midi_binds), (keys, midi), "{}", app.status);
}

/// Rest on the open dialog's `button`, read its hover, then press it unless
/// the hover says there is no way back.
fn v2830_accept(app: &mut App, ctx: &egui::Context, button: &str, is_final: bool) {
    frame(app, ctx, vec![]);
    let at = v170_click_target(app, ctx, button);
    let hover = hover_until_tip(app, ctx, at, &["do it now"]);
    let hover = hover.iter().find(|t| t.contains("do it now")).expect("the button's hover");
    assert_eq!(hover.contains("cannot be undone"), is_final, "{button}: {hover}");
    if !is_final {
        click_pt(app, ctx, at);
        assert!(app.pending_confirm.is_none(), "{button}: accepted");
    }
}

/// v2830 (card t_7f6f484f): what a hover says about undo is what undo does.
#[test]
fn v2830_undo_hovers_match_what_undo_does() {
    let (_, undo) = include_str!("main_toolbar.rs").split_once("        id: \"undo\",\n").expect("undo tool");
    let help = undo.lines().find(|l| l.contains("help: ")).expect("its help");
    assert!(help.contains("automation curves") && !help.contains("own undo"), "{help}");

    // Reset to Defaults: the confirm button, then every table comes back.
    let (mut app, ctx, _) = v377_rig("v2830reset");
    let copy = MidiAction::idx(MidiAction::CopyClips);
    app.short_keys[copy] = Some(KeyBind::ctrl(egui::Key::J));
    app.midi_binds[copy] = Some(crate::midi::MidiBind { ty: 1, ch: 0, d1: 21 });
    app.knob_cal[copy] = Some(crate::config::MidiAxisCal { slot: copy as u16, lo: 10, hi: 100 });
    frame_keys(&mut app, &ctx, vec![]);
    let before = (app.short_keys, app.midi_binds, app.knob_cal.clone());
    app.show_settings = true;
    app.sett_filter = "keyboard".into();
    frame(&mut app, &ctx, vec![]);
    let reset = v170_click_target(&mut app, &ctx, "Reset to Defaults");
    click_pt(&mut app, &ctx, reset);
    v2830_accept(&mut app, &ctx, "Reset", false);
    assert_ne!(app.short_keys, before.0, "{}", app.status);
    assert!(app.knob_cal.iter().all(Option::is_none));
    app.show_settings = false;
    frame_keys(&mut app, &ctx, vec![]);
    v377_combo(&mut app, &ctx, egui::Key::Z, false);
    assert!((app.short_keys, app.midi_binds, app.knob_cal.clone()) == before, "{}", app.status);

    // Removing a child track.
    let mut app = headless_app("v2830lane");
    let ctx = egui::Context::default();
    v170_lane_with_clip(&mut app);
    frame_keys(&mut app, &ctx, vec![]);
    let arr = app.arr.clone();
    app.request_lane_removal(0);
    v2830_accept(&mut app, &ctx, "Remove", false);
    assert!(app.arr != arr, "{}", app.status);
    frame_keys(&mut app, &ctx, vec![]);
    v377_combo(&mut app, &ctx, egui::Key::Z, false);
    assert!(app.arr == arr, "{}", app.status);

    // Deleting a file still says so.
    app.request_rack_delete("/nowhere/v2830.wav");
    v2830_accept(&mut app, &ctx, "Delete", true);
}

/// The exclusions: each really changes something and leaves no step.
#[test]
fn v2590_what_usage_excludes_adds_no_step() {
    assert!(v2590_section().contains("**Undo does not cover:**"));
    let (mut app, ctx, _) = v377_rig("v2590out");
    app.set_track_synth_stem(0, "sampler");
    let (path, k) = (app.assets[0].path.with_file_name("v2590.wav"), app.assets.len());
    std::fs::copy(&app.assets[0].path, &path).unwrap();
    assert_eq!(app.ensure_asset(&path), Some(k));
    frame_keys(&mut app, &ctx, vec![]);
    frame_keys(&mut app, &ctx, vec![]);
    let steps = app.hist.undo_len();
    type Change = (&'static str, fn(&mut App), fn(&App) -> String);
    let changes: [Change; 8] = [
        ("sampler sample", |a| a.sampler_set_asset(0, 1), |a| format!("{:?}", a.track_synth_params[0])),
        ("sampler key map", |a| a.sampler_maps[0] = Some(Default::default()), |a| a.sampler_maps[0].is_some().to_string()),
        ("drum kit", |a| a.kit_mut(0)[0].muted ^= true, |a| a.kit(0)[0].muted.to_string()),
        ("drum grid", |a| a.drum.grid[0][0] ^= 100, |a| a.drum.grid[0][0].to_string()),
        ("clip crossfade", |a| a.track_xf[0] = (3, String::new()), |a| format!("{:?}", a.track_xf[0])),
        ("loop", |a| a.toggle_loop_tl(), |a| a.loop_tl.to_string()),
        ("snap", |a| a.toggle_snap(), |a| a.snap_on.to_string()),
        ("track count", |a| a.n_tracks += 1, |a| a.n_tracks.to_string()),
    ];
    for (what, change, read) in changes {
        let before = read(&app);
        change(&mut app);
        frame_keys(&mut app, &ctx, vec![]);
        frame_keys(&mut app, &ctx, vec![]);
        assert_ne!(read(&app), before, "{what}: changed");
        assert_eq!(app.hist.undo_len(), steps, "{what}: no step");
    }
}
