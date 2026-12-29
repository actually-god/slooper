// v1730 (card t_eca7eecf): roll toolbar actions get the app as well as the
// roll, so a plain command is one registry entry. Helpers: v1120/v1101/v386.
#[test]
fn v1730_docked_roll_buttons_run_app_commands() {
    let (mut app, ctx) = v1101_toolbar_app("v1730-docked");
    let _ = v386_rig(&mut app, &ctx);
    let idx = 4 + app.dyn_wins.iter().position(|w| w.kind == DynKind::Roll).expect("roll registered");
    dock_at(&mut app, idx, 2, egui::pos2(60.0, 800.0));
    for _ in 0..4 {
        frame(&mut app, &ctx, vec![]);
    }
    assert!(is_docked(&app, idx));
    app.piano_roll.as_mut().unwrap().pat.notes = vec![v386_note(60, 7, 100)];
    // Left to right: Paint notes, Quantize notes, Velocity curve.
    let icons = ["Paint notes", "Quantize notes", "Velocity curve"]
        .map(|label| v1120_roll_icon(&mut app, &ctx, label).expect(label).0);
    assert!(icons.windows(2).all(|w| w[0].right() <= w[1].left()), "order: {icons:?}");

    click_pt(&mut app, &ctx, icons[1].center());
    assert_eq!(app.status, format!("quantized 1 note(s) to {}", app.q_label()));
    assert_eq!(app.piano_roll.as_ref().unwrap().pat.notes[0].start, 0);

    click_pt(&mut app, &ctx, icons[2].center());
    assert_eq!((app.vel_edit_mode, Config::load().vel_edit_mode), (1, 1), "{}", app.status);
    assert!(v1120_roll_icon(&mut app, &ctx, "Velocity curve").unwrap().3, "lit from the app's own state");

    click_pt(&mut app, &ctx, icons[0].center());
    assert_eq!(app.status, "Paint notes on: drag in the piano roll");
    click_pt(&mut app, &ctx, icons[0].center());
    assert_eq!(app.status, "Paint notes off");
}

/// A later button needs only its entry: disabled reason and shortcut from app
/// state, and a click that lands where Ctrl+V does.
#[test]
fn v1730_roll_action_entry_reads_the_app_and_pastes_where_ctrl_v_does() {
    let (mut app, ctx) = v1101_toolbar_app("v1730-entry");
    app.sample_rate = 48000;
    let _ = v386_rig(&mut app, &ctx);
    {
        let r = app.piano_roll.as_mut().unwrap();
        r.start_tick = 240;
        r.focused = true;
        r.pat.notes = vec![v386_note(60, 0, 100)];
        r.sel_notes = vec![0];
    }
    app.roll_clip = None;
    app.short_keys[MidiAction::idx(MidiAction::PasteClips)] = Some(KeyBind::bare(egui::Key::J));
    frame(&mut app, &ctx, vec![]);
    // The button row alone, with the roll moved out of the app as it is while
    // the roll window draws. Returns the icon's (centre, disabled, shortcut).
    let strip = |app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>| {
        ctx.enable_accesskit();
        let mut roll = app.piano_roll.take().unwrap();
        let mut out = ctx.run_ui(egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
            time: Some(test_time()),
            events,
            ..Default::default()
        }, |ui| {
            ui.horizontal_wrapped(|ui| main_toolbar::roll_probe_strip(ui, app, &mut roll));
        });
        app.piano_roll = Some(roll);
        out.textures_delta.clear();
        let tree = out.platform_output.accesskit_update.take().expect("accessibility enabled");
        let (_, n) = tree.nodes.iter().find(|(_, n)| n.label() == Some("Probe paste")).expect("button");
        let b = n.bounds().expect("bounds");
        (egui::pos2((b.x0 + b.x1) as f32 / 2.0, (b.y0 + b.y1) as f32 / 2.0), n.is_disabled(),
         n.keyboard_shortcut().map(str::to_owned))
    };
    let click = |app: &mut App, ctx: &egui::Context, at: egui::Pos2| {
        for pressed in [true, false] {
            strip(app, ctx, vec![moved(at), egui::Event::PointerButton {
                pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default(),
            }]);
        }
    };
    let (at, disabled, key) = strip(&mut app, &ctx, vec![]);
    assert!(disabled, "empty note clipboard disables it");
    assert_eq!(key.as_deref(), Some("J"), "shortcut read from the app");
    click(&mut app, &ctx, at);
    assert_eq!(app.piano_roll.as_ref().unwrap().pat.notes.len(), 1, "a disabled click runs nothing");

    let cmd = egui::Modifiers::COMMAND;
    frame_keys(&mut app, &ctx, vec![egui::Event::ModifiersChanged(cmd), key_ev(egui::Key::C, cmd)]);
    frame_keys(&mut app, &ctx, vec![egui::Event::ModifiersChanged(cmd), key_ev(egui::Key::V, cmd)]);
    frame(&mut app, &ctx, vec![egui::Event::ModifiersChanged(Default::default())]);
    let by_key = app.piano_roll.as_ref().unwrap().pat.notes.clone();
    assert_eq!(by_key.iter().map(|n| n.start).collect::<Vec<_>>(), [0, 240]);

    app.piano_roll.as_mut().unwrap().pat.notes.truncate(1);
    app.status.clear();
    assert!(!strip(&mut app, &ctx, vec![]).1, "a filled clipboard enables it");
    click(&mut app, &ctx, at);
    assert_eq!(app.piano_roll.as_ref().unwrap().pat.notes, by_key, "same tick as Ctrl+V");
    assert_eq!(app.status, "pasted 1 note(s) at the playhead");
}
