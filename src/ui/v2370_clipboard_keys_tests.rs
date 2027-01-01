// v2370 (card t_b12fc35f): copy, cut and paste run from their key-table slot
// and from nothing else. egui-winit delivers Ctrl+C/X/V as clipboard events
// without a key press, so every pin sends both forms.

const V2370_ROWS: [(MidiAction, &str, &str); 3] = [
    (MidiAction::CopyClips, "copy selection", "Ctrl+C"),
    (MidiAction::CutClips, "cut selection", "Ctrl+X"),
    (MidiAction::PasteClips, "paste at playhead", "Ctrl+V"),
];

fn v2370_cells(app: &mut App) -> [String; 3] {
    v2370_row_cells(app, V2370_ROWS.map(|r| r.1))
}

/// What the key cell of each Settings row (named by its label) reads.
fn v2370_row_cells<const N: usize>(app: &mut App, labels: [&str; N]) -> [String; N] {
    let ctx = egui::Context::default();
    (app.show_rack, app.show_mixer) = (false, false);
    super::tests::dock_settings(app);
    let mut texts: Vec<(String, egui::Rect)> = Vec::new();
    for _ in 0..4 {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 3400.0))),
            time: Some(test_time()),
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
        texts = out.shapes.iter().filter_map(|c| match &c.shape {
            egui::Shape::Text(t) => Some((t.galley.text().to_owned(), t.galley.rect.translate(t.pos.to_vec2()))),
            _ => None,
        }).collect();
        out.textures_delta.clear();
    }
    app.show_settings = false;
    labels.map(|label| {
        let row = texts.iter().find(|(s, _)| s == label).unwrap_or_else(|| panic!("no {label:?} row")).1;
        // Right of the label: the MIDI cell, then the key cell, then whatever
        // the main window shows at that height.
        let mut right: Vec<_> = texts.iter()
            .filter(|(_, r)| r.min.x > row.max.x && (r.center().y - row.center().y).abs() < 6.0)
            .collect();
        right.sort_by(|a, b| a.1.min.x.total_cmp(&b.1.min.x));
        right.get(1).unwrap_or_else(|| panic!("no key cell beside {label:?}")).0.clone()
    })
}

/// One selected clip in the arranger.
fn v2370_rig(tag: &str) -> (App, egui::Context) {
    let (mut app, ctx, _) = v377_rig(tag);
    app.sel_clips = vec![(0, 0, 0)];
    (app, ctx)
}

fn v2370_learn(app: &mut App, ctx: &egui::Context, a: MidiAction, key: egui::Key) {
    app.arm_key_slot(MidiAction::idx(a));
    v377_combo(app, ctx, key, false);
    assert_eq!(app.learning_slot, None, "{a:?}: {}", app.status);
}

/// Copy, cut and paste move to Ctrl+J, Ctrl+U and Ctrl+P.
fn v2370_rebind_all(app: &mut App, ctx: &egui::Context) {
    for ((a, ..), key) in V2370_ROWS.into_iter().zip([egui::Key::J, egui::Key::U, egui::Key::P]) {
        v2370_learn(app, ctx, a, key);
    }
}

/// Every form in which the default three can arrive.
fn v2370_old_keys(app: &mut App, ctx: &egui::Context) {
    for ev in [egui::Event::Copy, egui::Event::Cut, egui::Event::Paste("x".into())] {
        frame_keys(app, ctx, vec![ev]);
    }
    for key in [egui::Key::C, egui::Key::X, egui::Key::V] {
        v630_combo(app, ctx, key, None);
    }
}

fn v2370_clips(app: &App) -> usize {
    app.arr.tracks.iter().flat_map(|t| &t.lanes).map(|l| l.clips.len()).sum()
}

#[test]
fn v2370_fresh_and_old_configs_show_the_three_keys() {
    let want = V2370_ROWS.map(|r| r.2.to_owned());
    let mut app = headless_app("v2370rows");
    assert_eq!(v2370_cells(&mut app), want, "a fresh config");

    // What every version before this one saved for the three rows: null.
    app.save_config();
    let mut cfg = Config::load();
    for (a, ..) in V2370_ROWS {
        cfg.shortcuts[MidiAction::idx(a)] = None;
    }
    cfg.save().unwrap();
    let mut app = App::new(Backend::start());
    assert_eq!(v2370_cells(&mut app), want, "an old config");

    // A key the user had already given a row stays.
    let copy = MidiAction::idx(MidiAction::CopyClips);
    cfg.shortcuts[copy] = Some("J".into());
    cfg.save().unwrap();
    let mut app = App::new(Backend::start());
    assert_eq!(v2370_cells(&mut app), ["J", "Ctrl+X", "Ctrl+V"].map(str::to_owned));
}

#[test]
fn v2370_rebound_keys_move_in_the_arranger() {
    let (mut app, ctx) = v2370_rig("v2370arr");
    // Controls: both forms of the defaults act.
    frame_keys(&mut app, &ctx, vec![egui::Event::Copy]);
    assert!(app.clipboard.take().is_some(), "{}", app.status);
    v630_combo(&mut app, &ctx, egui::Key::C, None);
    assert!(app.clipboard.take().is_some(), "{}", app.status);

    v2370_rebind_all(&mut app, &ctx);
    assert_eq!(v2370_cells(&mut app), ["Ctrl+J", "Ctrl+U", "Ctrl+P"].map(str::to_owned));
    v2370_old_keys(&mut app, &ctx);
    assert!(app.clipboard.is_none() && v2370_clips(&app) == 1, "an old key acted: {}", app.status);

    v377_combo(&mut app, &ctx, egui::Key::J, false);
    assert!(app.clipboard.is_some(), "Ctrl+J copies");
    assert!(app.status.contains("Ctrl+P pastes"), "the echo names the bound key: {}", app.status);
    v377_combo(&mut app, &ctx, egui::Key::P, false);
    assert_eq!(v2370_clips(&app), 2, "Ctrl+P pastes: {}", app.status);
    v377_combo(&mut app, &ctx, egui::Key::U, false);
    assert_eq!(v2370_clips(&app), 1, "Ctrl+U cuts: {}", app.status);
    v2370_old_keys(&mut app, &ctx);
    assert_eq!(v2370_clips(&app), 1, "an old key acted: {}", app.status);
}

#[test]
fn v2370_rebound_keys_move_in_the_piano_roll() {
    let (mut app, ctx) = v1101_toolbar_app("v2370roll");
    let _ = v386_rig(&mut app, &ctx);
    let reset = |app: &mut App| {
        let r = app.piano_roll.as_mut().unwrap();
        r.pat.notes = vec![v386_note(60, 0, 100)];
        r.sel_notes = vec![0];
        r.focused = true;
        app.roll_clip = None;
    };
    let notes = |app: &App| app.piano_roll.as_ref().unwrap().pat.notes.len();
    reset(&mut app);
    frame_keys(&mut app, &ctx, vec![egui::Event::Copy]);
    assert!(app.roll_clip.is_some(), "control: {}", app.status);

    v2370_rebind_all(&mut app, &ctx);
    reset(&mut app);
    v2370_old_keys(&mut app, &ctx);
    assert!(app.roll_clip.is_none() && notes(&app) == 1, "an old key acted: {}", app.status);

    v377_combo(&mut app, &ctx, egui::Key::J, false);
    assert_eq!(app.roll_clip.as_ref().map(Vec::len), Some(1), "{}", app.status);
    v377_combo(&mut app, &ctx, egui::Key::U, false);
    assert_eq!(notes(&app), 0, "{}", app.status);
    v377_combo(&mut app, &ctx, egui::Key::P, false);
    assert_eq!(notes(&app), 1, "{}", app.status);
    assert_eq!(v2370_clips(&app), 1, "the clips behind the roll stay");

    // A plain key works in the roll as well.
    app.roll_clip = None;
    app.short_keys[MidiAction::idx(MidiAction::CopyClips)] = Some(KeyBind::bare(egui::Key::J));
    v377_press(&mut app, &ctx, egui::Key::J);
    assert!(app.roll_clip.is_some(), "{}", app.status);
}

#[test]
fn v2370_rebound_keys_move_on_the_automation_canvas() {
    let (mut app, ctx, c) = v630_auto_app("v2370auto");
    v2370_rebind_all(&mut app, &ctx);
    frame(&mut app, &ctx, vec![moved(c)]);
    frame(&mut app, &ctx, vec![moved(c)]);
    let n = v630_n_nodes(&app);
    v2370_old_keys(&mut app, &ctx);
    assert!(app.auto_clip.is_none() && v630_n_nodes(&app) == n, "an old key acted: {}", app.status);
    v377_combo(&mut app, &ctx, egui::Key::J, false);
    assert!(app.auto_clip.is_some() && app.status.contains("Ctrl+P pastes at the pointer"), "{}", app.status);
    v377_combo(&mut app, &ctx, egui::Key::P, false);
    assert_eq!(v630_n_nodes(&app), n + 1, "{}", app.status);
    v377_combo(&mut app, &ctx, egui::Key::U, false);
    assert_eq!(v630_n_nodes(&app), n, "{}", app.status);
    assert!(app.clipboard.is_none() && v2370_clips(&app) == 1, "the clip behind the window stays");
}

/// The text field keeps the system keys, whatever the rows hold. The rack
/// search box is not modal, so only the focus rule guards the clips.
#[test]
fn v2370_a_text_field_keeps_the_system_keys() {
    for rebound in [false, true] {
        let (mut app, ctx) = v2370_rig("v2370text");
        if rebound {
            v2370_rebind_all(&mut app, &ctx);
        }
        app.open_rack_search();
        app.rack_search.as_mut().unwrap().query = "12".into();
        frame_keys(&mut app, &ctx, vec![]);
        frame_keys(&mut app, &ctx, vec![]);
        assert!(ctx.text_edit_focused());
        let send = |app: &mut App, ev: egui::Event| {
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
                events: vec![ev],
                time: Some(test_time()),
                ..Default::default()
            };
            let mut out = ctx.run_ui(raw, |ui| {
                app.handle_shortcuts(ui.ctx());
                app.ui_root(ui);
            });
            out.textures_delta.clear();
            out.platform_output.commands.into_iter().find_map(|c| match c {
                egui::OutputCommand::CopyText(s) => Some(s),
                _ => None,
            })
        };
        let all = egui::Event::Key {
            key: egui::Key::A, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND,
        };
        send(&mut app, all.clone());
        assert_eq!(send(&mut app, egui::Event::Copy).as_deref(), Some("12"), "rebound {rebound}");
        send(&mut app, egui::Event::Paste("34".into()));
        assert_eq!(app.rack_search.as_ref().unwrap().query, "34", "rebound {rebound}");
        send(&mut app, all);
        assert_eq!(send(&mut app, egui::Event::Cut).as_deref(), Some("34"), "rebound {rebound}");
        assert_eq!(app.rack_search.as_ref().unwrap().query, "", "rebound {rebound}");
        assert!(app.clipboard.is_none() && v2370_clips(&app) == 1, "the clips saw none of it");
    }
}

#[test]
fn v2370_a_cleared_row_stays_cleared() {
    let (mut app, ctx) = v2370_rig("v2370clear");
    for (a, ..) in V2370_ROWS {
        app.arm_key_slot(MidiAction::idx(a));
        v377_press(&mut app, &ctx, egui::Key::Delete);
    }
    v2370_old_keys(&mut app, &ctx);
    assert!(app.clipboard.is_none() && v2370_clips(&app) == 1, "a cleared key acted: {}", app.status);
    app.clipboard_copy();
    assert_eq!(app.status, "copied 1 clip(s)", "no key to name");

    let mut app = App::new(Backend::start());
    assert_eq!(v2370_cells(&mut app), ["\u{2014}"; 3].map(str::to_owned), "after a restart");
    app.save_config();
    let mut app = App::new(Backend::start());
    assert_eq!(v2370_cells(&mut app), ["\u{2014}"; 3].map(str::to_owned), "after another save");
}

/// Once copy has moved, Ctrl+C is a combo like any other: a cell learns it
/// from the clipboard event, and the action fires from both forms.
#[test]
fn v2370_a_freed_combo_can_run_another_action() {
    let (mut app, ctx) = v2370_rig("v2370free");
    let snap = MidiAction::idx(MidiAction::ToggleSnap);
    app.arm_key_slot(snap);
    frame_keys(&mut app, &ctx, vec![egui::Event::Copy]);
    assert!(app.status.contains("Ctrl+C is already bound"), "{}", app.status);
    v377_press(&mut app, &ctx, egui::Key::Escape);

    v2370_learn(&mut app, &ctx, MidiAction::CopyClips, egui::Key::J);
    app.arm_key_slot(snap);
    frame_keys(&mut app, &ctx, vec![egui::Event::Copy]);
    assert_eq!(app.short_keys[snap], Some(KeyBind::ctrl(egui::Key::C)), "{}", app.status);
    let on = app.snap_on;
    frame_keys(&mut app, &ctx, vec![egui::Event::Copy]);
    assert_eq!(app.snap_on, !on);
    v630_combo(&mut app, &ctx, egui::Key::C, None);
    assert_eq!(app.snap_on, on);
    assert!(app.clipboard.is_none());

    // The event has no modifiers of its own; the held Shift still counts.
    let held = egui::Event::ModifiersChanged(v377_cmd(true));
    frame_keys(&mut app, &ctx, vec![held, egui::Event::Copy]);
    frame_keys(&mut app, &ctx, vec![egui::Event::ModifiersChanged(Default::default())]);
    assert_eq!(app.snap_on, on, "Ctrl+Shift+C is not Ctrl+C");
}

/// With nothing to paste, egui-winit sends no event for Ctrl+V at all, only
/// the key's release. A listening cell still learns it.
#[test]
fn v2370_ctrl_v_is_learned_with_an_empty_system_clipboard() {
    let (mut app, ctx) = v2370_rig("v2370emptyv");
    let paste = MidiAction::idx(MidiAction::PasteClips);
    v2370_learn(&mut app, &ctx, MidiAction::PasteClips, egui::Key::P);
    app.arm_key_slot(paste);
    frame_keys(&mut app, &ctx, vec![key_up(egui::Key::V, Default::default())]);
    assert_eq!(app.learning_slot, Some(paste), "a bare release is not a press");
    frame_keys(&mut app, &ctx, vec![key_up(egui::Key::V, v377_cmd(false))]);
    assert_eq!(app.short_keys[paste], Some(KeyBind::ctrl(egui::Key::V)), "{}", app.status);
}

/// An old table could hold Ctrl+C for undo, where the fixed copy key won.
#[test]
fn v2370_copy_wins_over_an_old_undo_on_the_same_key() {
    for copy_moved in [false, true] {
        for event in [false, true] {
            let (mut app, ctx) = v2370_rig("v2370undo");
            app.short_keys[MidiAction::idx(MidiAction::Undo)] = Some(KeyBind::ctrl(egui::Key::C));
            if copy_moved {
                app.short_keys[MidiAction::idx(MidiAction::CopyClips)] = Some(KeyBind::ctrl(egui::Key::J));
            }
            frame_keys(&mut app, &ctx, vec![]);
            app.delete_selection();
            frame_keys(&mut app, &ctx, vec![]);
            if event {
                frame_keys(&mut app, &ctx, vec![egui::Event::Copy]);
            } else {
                v630_combo(&mut app, &ctx, egui::Key::C, None);
            }
            assert_eq!(v2370_clips(&app), usize::from(copy_moved), "event {event}: {}", app.status);
        }
    }
}

/// Menus and toolbars name the bound key, and no key when there is none.
#[test]
fn v2370_menus_and_toolbars_name_the_bound_key() {
    let (mut app, ctx) = v1107_app("v2370menus");
    for id in ["cut", "paste"] {
        app.main_toolbar_visibility.insert(id.to_owned(), true);
    }
    for unbound in [false, true] {
        let keys: [Option<&str>; 3] = if unbound {
            for (a, ..) in V2370_ROWS {
                app.short_keys[MidiAction::idx(a)] = None;
            }
            [None; 3]
        } else {
            v2370_rebind_all(&mut app, &ctx);
            [Some("Ctrl+J"), Some("Ctrl+U"), Some("Ctrl+P")]
        };
        let row = |label: &str, k: Option<&str>| k.map_or(label.to_owned(), |k| format!("{label}  ({k})"));
        for (name, key) in ["Copy", "Cut", "Paste"].into_iter().zip(keys) {
            assert_eq!(v1107_icon(&mut app, &ctx, name).expect(name).1.as_deref(), key, "{name}");
        }

        let body = COL_CLIP.linear_multiply(0.45).to_tuple();
        let clip = painted_rects(&mut app, &ctx, (body.0, body.1, body.2)).first().copied().expect("clip body");
        rmb(&mut app, &ctx, clip.center());
        for (label, key) in [("Copy", keys[0]), ("Cut", keys[1])] {
            let want = row(label, key);
            assert!(painted_text_rect(&ctx, &mut app, &want).is_some(), "clip menu {want:?}");
        }
        v377_press(&mut app, &ctx, egui::Key::Escape);
        rmb(&mut app, &ctx, clip.center() + egui::vec2(0.0, 200.0));
        let want = row("Paste here", keys[2]);
        assert!(painted_text_rect(&ctx, &mut app, &want).is_some(), "grid menu {want:?}");
        v377_press(&mut app, &ctx, egui::Key::Escape);
    }

    let (mut app, ctx) = v1101_toolbar_app("v2370rollmenus");
    let (canvas, _) = v386_rig(&mut app, &ctx);
    v2370_rebind_all(&mut app, &ctx);
    for (name, key) in [("Copy notes", "Ctrl+J"), ("Cut notes", "Ctrl+U"), ("Paste notes", "Ctrl+P")] {
        assert_eq!(v1107_icon(&mut app, &ctx, name).expect(name).1.as_deref(), Some(key), "{name}");
    }
    rmb(&mut app, &ctx, canvas.center());
    for want in ["Cut notes  (Ctrl+U)", "Copy notes  (Ctrl+J)", "Paste at playhead  (Ctrl+P)"] {
        assert!(painted_text_rect(&ctx, &mut app, want).is_some(), "roll menu {want:?}");
    }
}
