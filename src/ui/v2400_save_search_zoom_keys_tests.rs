// v2400 (card t_6190fb02): save, save as, rack search and interface zoom run
// from their key-table slot and from nothing else.

const V2400_CTRL: egui::Modifiers = egui::Modifiers::COMMAND;
const V2400_CTRL_SHIFT: egui::Modifiers = egui::Modifiers { shift: true, ..V2400_CTRL };

/// Action, Settings label, default key and modifiers, how the row reads, the
/// Ctrl key the tests move it to.
type V2400Row = (MidiAction, &'static str, egui::Key, egui::Modifiers, &'static str, egui::Key);
const V2400_ROWS: [V2400Row; 6] = [
    (MidiAction::SaveProject, "save project", egui::Key::S, V2400_CTRL, "Ctrl+S", egui::Key::J),
    (MidiAction::SaveProjectAs, "save project as", egui::Key::S, V2400_CTRL_SHIFT, "Ctrl+Shift+S", egui::Key::P),
    (MidiAction::SearchRack, "search the asset rack", egui::Key::F, V2400_CTRL, "Ctrl+F", egui::Key::G),
    (MidiAction::ZoomIn, "interface zoom in", egui::Key::Equals, V2400_CTRL, "Ctrl+=", egui::Key::B),
    (MidiAction::ZoomOut, "interface zoom out", egui::Key::Minus, V2400_CTRL, "Ctrl+-", egui::Key::L),
    (MidiAction::ZoomReset, "interface zoom 100%", egui::Key::Num0, V2400_CTRL, "Ctrl+0", egui::Key::O),
];
const V2400_MOVED: [&str; 6] = ["Ctrl+J", "Ctrl+P", "Ctrl+G", "Ctrl+B", "Ctrl+L", "Ctrl+O"];

fn v2400_cells(app: &mut App) -> [String; 6] {
    v2370_row_cells(app, V2400_ROWS.map(|r| r.1))
}

fn v2400_defaults() -> [String; 6] {
    V2400_ROWS.map(|r| r.4.to_owned())
}

fn v2400_is_zoom(a: MidiAction) -> bool {
    matches!(a, MidiAction::ZoomIn | MidiAction::ZoomOut | MidiAction::ZoomReset)
}

/// A project named `song`, so save writes its file without asking.
fn v2400_rig(tag: &str) -> (App, egui::Context) {
    let (mut app, ctx) = v2370_rig(tag);
    app.project_dir = std::env::temp_dir().join(format!("sp-uity-{tag}")).join("projects").display().to_string();
    app.proj_name = "song".into();
    frame_keys(&mut app, &ctx, vec![]);
    (app, ctx)
}

fn v2400_press(app: &mut App, ctx: &egui::Context, key: egui::Key, m: egui::Modifiers) {
    v2390_hold(app, ctx, key, m, 1);
}

/// Which of the six ran on this press. Puts everything back afterwards.
fn v2400_ran(app: &mut App, ctx: &egui::Context, press: impl FnOnce(&mut App, &egui::Context)) -> Vec<MidiAction> {
    let file = crate::project::project_path(&app.projects_dir(), "song");
    _ = std::fs::remove_file(&file);
    (app.gui_scale, app.rack_search, app.show_save_prompt) = (1.2, None, false);
    press(app, ctx);
    let mut ran = Vec::new();
    if file.exists() {
        ran.push(MidiAction::SaveProject);
    }
    if app.show_save_prompt {
        ran.push(MidiAction::SaveProjectAs);
    }
    if app.rack_search.is_some() {
        ran.push(MidiAction::SearchRack);
    }
    match (app.gui_scale * 100.0).round() as i32 {
        120 => {}
        130 => ran.push(MidiAction::ZoomIn),
        110 => ran.push(MidiAction::ZoomOut),
        100 => ran.push(MidiAction::ZoomReset),
        other => panic!("zoom {other}%"),
    }
    (app.gui_scale, app.rack_search, app.show_save_prompt) = (1.0, None, false);
    frame_keys(app, ctx, vec![]);
    ran
}

#[test]
fn v2400_fresh_and_old_configs_show_the_six_keys() {
    let mut app = headless_app("v2400rows");
    assert_eq!(v2400_cells(&mut app), v2400_defaults(), "a fresh config");
    app.save_config();
    let mut app = App::new(Backend::start());
    assert_eq!(v2400_cells(&mut app), v2400_defaults(), "saved and loaded");

    // The table of every version from v377 to this one: 110 slots.
    let mut cfg = Config::load();
    cfg.shortcuts.truncate(110);
    cfg.shortcuts[0] = Some("Q".into());
    cfg.shortcuts[109] = Some("Ctrl+U".into());
    cfg.save().unwrap();
    let mut app = App::new(Backend::start());
    assert_eq!(v2400_cells(&mut app), v2400_defaults(), "an old config");
    assert_eq!(app.short_keys[0], Some(KeyBind::bare(egui::Key::Q)), "its own keys stay");
    assert_eq!(app.short_keys[109], Some(KeyBind::ctrl(egui::Key::U)));
}

/// Move each row in turn: the new key runs the action, the old one nothing,
/// the rows not moved yet are untouched, and a restart keeps it all.
#[test]
fn v2400_each_key_moves_alone_and_the_old_one_stops() {
    let (mut app, ctx) = v2400_rig("v2400move");
    for (a, _, key, m, ..) in V2400_ROWS {
        assert_eq!(v2400_ran(&mut app, &ctx, |app, ctx| v2400_press(app, ctx, key, m)), [a], "default {a:?}");
    }
    for (n, (a, _, key, m, _, new)) in V2400_ROWS.into_iter().enumerate() {
        assert_eq!(v2400_ran(&mut app, &ctx, |app, ctx| v2400_press(app, ctx, new, V2400_CTRL)), [], "{a:?} early");
        v2370_learn(&mut app, &ctx, a, new);
        assert_eq!(v2400_ran(&mut app, &ctx, |app, ctx| v2400_press(app, ctx, new, V2400_CTRL)), [a], "{a:?} moved");
        assert_eq!(v2400_ran(&mut app, &ctx, |app, ctx| v2400_press(app, ctx, key, m)), [], "{a:?}: its old key");
        for (other, _, key, m, ..) in V2400_ROWS.into_iter().skip(n + 1) {
            let ran = v2400_ran(&mut app, &ctx, |app, ctx| v2400_press(app, ctx, key, m));
            assert_eq!(ran, [other], "after moving {a:?}");
        }
    }
    let (dir, name) = (app.project_dir.clone(), app.proj_name.clone());
    drop(app);
    let mut app = App::new(Backend::start());
    assert_eq!(v2400_cells(&mut app), V2400_MOVED.map(str::to_owned), "after a restart");
    (app.project_dir, app.proj_name) = (dir, name);
    for (a, _, key, m, _, new) in V2400_ROWS {
        assert_eq!(v2400_ran(&mut app, &ctx, |app, ctx| v2400_press(app, ctx, new, V2400_CTRL)), [a], "{a:?} restarted");
        assert_eq!(v2400_ran(&mut app, &ctx, |app, ctx| v2400_press(app, ctx, key, m)), [], "{a:?}: old, restarted");
    }
}

#[test]
fn v2400_cleared_rows_stay_cleared_until_reset() {
    let (mut app, ctx) = v2400_rig("v2400clear");
    for (a, ..) in V2400_ROWS {
        app.arm_key_slot(MidiAction::idx(a));
        v377_press(&mut app, &ctx, egui::Key::Delete);
    }
    for (a, _, key, m, ..) in V2400_ROWS {
        assert_eq!(v2400_ran(&mut app, &ctx, |app, ctx| v2400_press(app, ctx, key, m)), [], "{a:?}");
    }
    let mut app = App::new(Backend::start());
    assert_eq!(v2400_cells(&mut app), ["\u{2014}"; 6].map(str::to_owned), "after a restart");
    app.reset_bindings_now();
    assert_eq!(v2400_cells(&mut app), v2400_defaults(), "after Reset to Defaults");
}

/// Save, save as and search work while a text field has the keyboard, on
/// their default and on a moved key, unless the field needs that key itself.
/// Zoom waits for the field, as before.
#[test]
fn v2400_text_fields_let_save_and_search_through() {
    // The field: the rack search box, with something typed in it.
    let over_text = |app: &mut App, ctx: &egui::Context, b: KeyBind| {
        let m = egui::Modifiers { shift: b.shift, ..if b.ctrl { V2400_CTRL } else { Default::default() } };
        v2400_ran(app, ctx, |app, ctx| {
            app.open_rack_search();
            app.rack_search.as_mut().unwrap().query = "kick".into();
            frame_keys(app, ctx, vec![]);
            frame_keys(app, ctx, vec![]);
            assert!(ctx.text_edit_focused());
            app.status.clear();
            v2400_press(app, ctx, b.key, m);
            assert_eq!(app.rack_search.as_ref().unwrap().query, "kick", "{b:?}");
            // The box is open either way: search itself shows in the status.
            if !app.status.starts_with("rack search") {
                app.rack_search = None;
            }
        })
    };
    let (mut app, ctx) = v2400_rig("v2400text");
    for (a, _, key, m, ..) in V2400_ROWS {
        let want = if v2400_is_zoom(a) { vec![] } else { vec![a] };
        assert_eq!(over_text(&mut app, &ctx, KeyBind { key, ctrl: true, shift: m.shift }), want, "{a:?}");
    }
    app.short_keys[MidiAction::idx(MidiAction::SelectAllClips)] = None;
    for a in [MidiAction::SaveProject, MidiAction::SaveProjectAs, MidiAction::SearchRack] {
        let old = app.short_keys[MidiAction::idx(a)];
        for (b, through) in [
            (KeyBind::ctrl(egui::Key::J), true),
            (KeyBind::bare(egui::Key::F6), true),
            (KeyBind::bare(egui::Key::J), false),
            (KeyBind::ctrl(egui::Key::A), false),
        ] {
            app.short_keys[MidiAction::idx(a)] = Some(b);
            assert_eq!(over_text(&mut app, &ctx, b), if through { vec![a] } else { vec![] }, "{a:?} on {b:?}");
            let m = if b.ctrl { V2400_CTRL } else { Default::default() };
            let ran = v2400_ran(&mut app, &ctx, |app, ctx| v2400_press(app, ctx, b.key, m));
            assert_eq!(ran, [a], "{a:?} on {b:?} with no field");
        }
        app.short_keys[MidiAction::idx(a)] = old;
    }
}

/// A focused piano roll and an open dialog see the same keys as before: save
/// works over both, search over the roll only, zoom over neither.
#[test]
fn v2400_the_roll_and_dialogs_keep_their_rules() {
    let (mut app, ctx) = v2400_rig("v2400roll");
    app.piano_roll = Some(Box::new(v166_roll_rig()));
    frame_keys(&mut app, &ctx, vec![]);
    for (a, _, key, m, ..) in V2400_ROWS {
        let ran = v2400_ran(&mut app, &ctx, |app, ctx| {
            app.piano_roll.as_mut().unwrap().focused = true;
            v2400_press(app, ctx, key, m);
        });
        assert_eq!(ran, if v2400_is_zoom(a) { vec![] } else { vec![a] }, "roll: {a:?}");
    }
    app.piano_roll = None;
    for (a, _, key, m, ..) in V2400_ROWS {
        let save = matches!(a, MidiAction::SaveProject | MidiAction::SaveProjectAs);
        let ran = v2400_ran(&mut app, &ctx, |app, ctx| {
            app.show_export = true;
            v2400_press(app, ctx, key, m);
            app.show_export = false;
        });
        assert_eq!(ran, if save { vec![a] } else { vec![] }, "export window: {a:?}");
    }
}

/// Shift on top of the save key is save as or nothing, never a plain save.
/// On search and zoom it is ignored; Ctrl+Alt+F was never the search key.
#[test]
fn v2400_extra_modifiers() {
    let (mut app, ctx) = v2400_rig("v2400mods");
    let alt = egui::Modifiers { alt: true, ..V2400_CTRL };
    for (key, m, want) in [
        (egui::Key::F, V2400_CTRL_SHIFT, vec![MidiAction::SearchRack]),
        (egui::Key::F, alt, vec![]),
        (egui::Key::S, alt, vec![MidiAction::SaveProject]),
        (egui::Key::Minus, V2400_CTRL_SHIFT, vec![MidiAction::ZoomOut]),
    ] {
        assert_eq!(v2400_ran(&mut app, &ctx, |app, ctx| v2400_press(app, ctx, key, m)), want, "{key:?} {m:?}");
    }
    app.short_keys[MidiAction::idx(MidiAction::SaveProjectAs)] = None;
    let ran = v2400_ran(&mut app, &ctx, |app, ctx| v2400_press(app, ctx, egui::Key::S, V2400_CTRL_SHIFT));
    assert_eq!(ran, [], "a cleared save as must not overwrite the project");
}

/// `+` zooms in beside `=` until another row takes it or zoom in moves. A
/// held key keeps zooming, and egui's own zoom keys are off.
#[test]
fn v2400_zoom_plus_repeat_and_egui_zoom() {
    let (mut app, ctx) = v2400_rig("v2400zoom");
    for m in [V2400_CTRL, V2400_CTRL_SHIFT] {
        let ran = v2400_ran(&mut app, &ctx, |app, ctx| v2400_press(app, ctx, egui::Key::Plus, m));
        assert_eq!(ran, [MidiAction::ZoomIn], "{m:?}");
    }
    app.gui_scale = 1.0;
    v2390_hold(&mut app, &ctx, egui::Key::Equals, V2400_CTRL, 3);
    assert_eq!((app.gui_scale, ctx.zoom_factor()), (1.3, 1.3), "{}", app.status);
    assert_eq!(app.status, "interface zoom 130%");
    assert_eq!(Config::load().gui_scale, 1.3, "saved");
    v2390_hold(&mut app, &ctx, egui::Key::Equals, V2400_CTRL, 9);
    assert_eq!(app.gui_scale, 1.6, "the slider's limit");

    let snap = MidiAction::idx(MidiAction::ToggleSnap);
    app.short_keys[snap] = Some(KeyBind::ctrl(egui::Key::Plus));
    let on = app.snap_on;
    let ran = v2400_ran(&mut app, &ctx, |app, ctx| v2400_press(app, ctx, egui::Key::Plus, V2400_CTRL));
    assert_eq!((ran, app.snap_on), (vec![], !on), "Ctrl++ belongs to snap");
    app.short_keys[snap] = None;

    for (a, _, _, _, _, new) in V2400_ROWS {
        v2370_learn(&mut app, &ctx, a, new);
    }
    app.short_keys[MidiAction::idx(MidiAction::ZoomOut)] = Some(KeyBind::bare(egui::Key::F6));
    let ran = v2400_ran(&mut app, &ctx, |app, ctx| v2400_press(app, ctx, egui::Key::F6, Default::default()));
    assert_eq!(ran, [MidiAction::ZoomOut], "a plain key");
    let zoom = ctx.zoom_factor();
    for key in [egui::Key::Equals, egui::Key::Plus, egui::Key::Minus, egui::Key::Num0] {
        let ran = v2400_ran(&mut app, &ctx, |app, ctx| v2400_press(app, ctx, key, V2400_CTRL));
        assert_eq!((ran, ctx.zoom_factor()), (vec![], zoom), "{key:?}");
    }
}

/// An old undo or redo key on Ctrl+S saves only; on Ctrl+0 it still undoes.
#[test]
fn v2400_old_history_keys_on_the_new_combos() {
    for (key, saves, clips) in [(egui::Key::S, vec![MidiAction::SaveProject], 0), (egui::Key::Num0, vec![], 1)] {
        let (mut app, ctx) = v2400_rig("v2400undo");
        app.short_keys[MidiAction::idx(MidiAction::Undo)] = Some(KeyBind::ctrl(key));
        frame_keys(&mut app, &ctx, vec![]); // a changed key is an undo step too
        app.delete_selection();
        frame_keys(&mut app, &ctx, vec![]);
        let ran = v2400_ran(&mut app, &ctx, |app, ctx| v2400_press(app, ctx, key, V2400_CTRL));
        assert_eq!((ran, v2370_clips(&app)), (saves, clips), "{key:?}: {}", app.status);
    }
}

/// The rows' MIDI cells work like every other row's.
#[test]
fn v2400_midi_runs_all_six() {
    let (mut app, ctx) = v2400_rig("v2400midi");
    for (n, (a, ..)) in V2400_ROWS.into_iter().enumerate() {
        app.midi_binds[MidiAction::idx(a)] = Some(MidiBind { ty: 1, ch: 0, d1: 20 + n as u8 });
    }
    for (n, (a, ..)) in V2400_ROWS.into_iter().enumerate() {
        let ran = v2400_ran(&mut app, &ctx, |app, ctx| {
            app.handle_evt(crate::audio::Evt::Midi(crate::audio::RawMidiMsg {
                bytes: vec![0xB0, 20 + n as u8, 127],
            }));
            frame_keys(app, ctx, vec![]);
        });
        assert_eq!(ran, [a], "{}", app.status);
    }
}

/// The key brings a floating rack in front of the other windows, once.
#[test]
fn v2400_search_raises_a_floating_rack() {
    let (mut app, ctx) = v2400_rig("v2400raise");
    for idx in [0, 3] {
        if is_docked(&app, idx) {
            float_out(&mut app, idx);
        }
        set_visible(&mut app, idx, true);
    }
    for _ in 0..4 {
        frame_keys(&mut app, &ctx, vec![]);
    }
    let layer = |idx: u8| egui::LayerId::new(egui::Order::Middle, egui::Id::new(("sidewin", idx)));
    let top = || ctx.memory(|m| m.areas().top_layer_id(egui::Order::Middle));
    ctx.move_to_top(layer(3));
    frame_keys(&mut app, &ctx, vec![]);
    assert_eq!(top(), Some(layer(3)), "rig: the mixer is in front");
    v2400_press(&mut app, &ctx, egui::Key::F, V2400_CTRL);
    frame_keys(&mut app, &ctx, vec![]);
    assert_eq!(top(), Some(layer(0)));
    ctx.move_to_top(layer(3));
    frame_keys(&mut app, &ctx, vec![]);
    assert_eq!(top(), Some(layer(3)), "an open search does not hold the rack in front");
}

/// Buttons name the bound key, and no key when there is none.
#[test]
fn v2400_hovers_and_the_load_window_name_the_bound_key() {
    let (mut app, ctx) = v2400_rig("v2400tips");
    app.show_rack = true;
    for unbound in [false, true] {
        let keys: [String; 3] = std::array::from_fn(|n| {
            let (a, .., new) = V2400_ROWS[n];
            app.short_keys[MidiAction::idx(a)] = (!unbound).then_some(KeyBind::ctrl(new));
            if unbound { String::new() } else { format!(" ({})", V2400_MOVED[n]) }
        });
        let save = painted_text_rect(&ctx, &mut app, "Save").expect("Save button");
        let tip = hover_until_tip(&mut app, &ctx, save.center(), &["Save \u{201c}"]);
        assert!(tip.iter().any(|t| *t == format!("Save \u{201c}song\u{201d}{}", keys[0])), "{tip:?}");
        let save_as = painted_text_rect(&ctx, &mut app, "Save as").expect("Save as button");
        let tip = hover_until_tip(&mut app, &ctx, save_as.center(), &["Save under"]);
        assert!(tip.iter().any(|t| *t == format!("Save under a new name{}", keys[1])), "{tip:?}");
        let group = painted_text_rect(&ctx, &mut app, "group: type").expect("rack toolbar");
        let glyph = egui::pos2(group.max.x + 20.0, group.center().y);
        let tip = hover_until_tip(&mut app, &ctx, glyph, &["Search the rack by"]);
        let want = format!("Search the rack by name or sub-folder{}", keys[2]);
        assert!(tip.iter().any(|t| t.replace('\n', " ") == want), "{tip:?}");

        app.show_load = true;
        frame_keys(&mut app, &ctx, vec![]);
        let how = if unbound { "the Save button" } else { V2400_MOVED[0] };
        let want = format!("No projects here yet \u{2014} {how} saves the first one.");
        assert!(painted_text_rect(&ctx, &mut app, &want).is_some(), "{want}");
        app.show_load = false;
        frame_keys(&mut app, &ctx, vec![]);
    }
}
