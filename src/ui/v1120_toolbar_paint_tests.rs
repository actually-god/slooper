// Use the actual icon bounds from AccessKit (there is no text galley on a
// vector icon). Check its selected chrome independently of its toggle state.
fn v1120_paint_icon(
    app: &mut App, ctx: &egui::Context,
) -> Option<(egui::Rect, bool, egui::accesskit::Toggled, bool)> {
    let mut out = ctx.run_ui(egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    }, |ui| app.ui_root(ui));
    let tree = out.platform_output.accesskit_update.take().expect("accessibility enabled");
    let mut icons = tree.nodes.iter().filter(|(_, node)| {
        node.role() == egui::accesskit::Role::Button && node.label() == Some("Paint notes")
    });
    let result = icons.next().map(|(_, node)| {
        let b = node.bounds().expect("Paint notes button bounds");
        let rect = egui::Rect::from_min_max(egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32));
        let mut vector = false;
        let mut selected_fill = false;
        let fill = ctx.global_style().visuals.selection.bg_fill;
        for cs in &out.shapes {
            match &cs.shape {
                egui::Shape::LineSegment { points, .. } => {
                    vector |= points.iter().all(|p| rect.contains(*p) && cs.clip_rect.contains(*p));
                }
                egui::Shape::Rect(r) if (r.rect.center() - rect.center()).length() < 1.0 => {
                    selected_fill |= r.fill == fill && (r.rect.size() - rect.size()).length() < 5.0;
                }
                _ => {}
            }
        }
        assert!(vector && (rect.width() - rect.height()).abs() < 0.1, "square vector icon: {rect:?}");
        (rect, node.is_disabled(), node.toggled().expect("toggle semantics"), selected_fill)
    });
    assert!(icons.next().is_none(), "one accessible Paint notes toggle");
    out.textures_delta.clear();
    result
}

fn v1120_toggle_visibility(app: &mut App, ctx: &egui::Context) {
    let tools = painted_text_rect(ctx, app, "Tools").expect("Tools picker anchor");
    click_pt(app, ctx, tools.center());
    frame(app, ctx, vec![]);
    let row = painted_text_rect(ctx, app, "Paint notes").expect("Paint notes checklist row");
    click_pt(app, ctx, row.center());
    v377_press(app, ctx, egui::Key::Escape);
}

fn v1120_park_roll_below_toolbar(app: &mut App, ctx: &egui::Context) -> egui::Rect {
    let idx = 4 + app.dyn_wins.iter().position(|w| w.kind == DynKind::Roll).expect("roll registered");
    app.request_float_rect(idx, [36.0, 195.0, 1170.0, 580.0]);
    for _ in 0..4 {
        frame(app, ctx, vec![]);
    }
    painted_rect(app, ctx, (22, 22, 26)).expect("roll canvas after moving below toolbar")
}

#[test]
fn v1120_toolbar_paint_reuses_snap_cursor_and_one_roll_undo() {
    use egui::accesskit::Toggled;
    let (mut app, ctx) = v1101_toolbar_app("v1120-paint-stroke");
    assert!(v1120_paint_icon(&mut app, &ctx).is_none(), "opt-in icon");
    v1120_toggle_visibility(&mut app, &ctx);
    let (c, _) = v386_rig(&mut app, &ctx);
    let (icon, disabled, toggle, selected) = v1120_paint_icon(&mut app, &ctx).expect("enabled, visible icon");
    assert!(!app.piano_roll.as_ref().unwrap().win_rect.unwrap().contains(icon.center()),
            "default roll must not cover toolbar {icon:?}; roll {:?}", app.piano_roll.as_ref().unwrap().win_rect);
    assert!(!disabled && toggle == Toggled::False && !selected, "showing the icon doesn't arm it");
    click_pt(&mut app, &ctx, icon.center());
    assert!(app.status.contains("Paint notes on"), "toggle echo: {}", app.status);

    let a = egui::pos2(c.min.x + 58.0 + 2.0 * 40.0 + 10.0, v386_row_y(c, 60));
    let b = a + egui::vec2(4.0 * 40.0, -25.0);
    assert_eq!(v386_frame_cursor(&mut app, &ctx, vec![moved(a)]), ROLL_PAINT_CURSOR);
    let (_, _, toggle, selected) = v1120_paint_icon(&mut app, &ctx).unwrap();
    assert!(toggle == Toggled::True && selected, "selected chrome persists after moving off the icon");
    let undo = app.piano_roll.as_ref().unwrap().hist.undo_len();
    drag_pt(&mut app, &ctx, a, b);
    frame(&mut app, &ctx, vec![]);
    let roll = app.piano_roll.as_ref().unwrap();
    let got: Vec<_> = roll.pat.notes.iter().map(|n| (n.note, n.start, n.len)).collect();
    assert_eq!(got, (2..=6).map(|k| (60, k * 120, 120)).collect::<Vec<_>>());
    assert_eq!(roll.hist.undo_len(), undo + 1);
    assert!(app.status.contains("painted 5 note(s)"), "stroke echo: {}", app.status);
    assert_eq!(n_clips(&app), 1, "roll painting never edits the arranger");

    v377_combo(&mut app, &ctx, egui::Key::Z, false);
    assert!(app.piano_roll.as_ref().unwrap().pat.notes.is_empty(), "one real Ctrl+Z removes the entire stroke");
    let (icon, ..) = v1120_paint_icon(&mut app, &ctx).unwrap();
    click_pt(&mut app, &ctx, icon.center());
    assert_eq!(app.status, "Paint notes off");
    assert_ne!(v386_frame_cursor(&mut app, &ctx, vec![moved(a)]), ROLL_PAINT_CURSOR);
    frame(&mut app, &ctx, vec![v386_shift(false)]);
    drag_pt(&mut app, &ctx, a, b);
    assert_eq!(app.piano_roll.as_ref().unwrap().pat.notes.len(), 1, "ordinary draw drag restored");
}

#[test]
fn v1120_toolbar_paint_hidden_or_unavailable_never_arms_shift_still_paints() {
    use egui::accesskit::Toggled;
    let (mut app, ctx) = v1101_toolbar_app("v1120-paint-picker");
    v1120_toggle_visibility(&mut app, &ctx);
    let (icon, disabled, toggle, selected) = v1120_paint_icon(&mut app, &ctx).expect("disabled icon visible without roll");
    assert!(disabled && toggle == Toggled::False && !selected);
    assert_eq!(Config::load().main_toolbar_visibility.get("paint_notes"), Some(&true));
    click_pt(&mut app, &ctx, icon.center());
    assert!(app.piano_roll.is_none(), "disabled icon doesn't open or arm a roll");
    let _ = v386_rig(&mut app, &ctx);
    let c = v1120_park_roll_below_toolbar(&mut app, &ctx);
    let (icon, disabled, toggle, _) = v1120_paint_icon(&mut app, &ctx).unwrap();
    assert!(!disabled && toggle == Toggled::False, "opening a roll doesn't arm paint");
    click_pt(&mut app, &ctx, icon.center());
    v1120_toggle_visibility(&mut app, &ctx);
    assert!(v1120_paint_icon(&mut app, &ctx).is_none(), "hiding removes the button");
    assert!(!Config::load().main_toolbar_visibility.contains_key("paint_notes"));
    assert_eq!(app.piano_roll.as_ref().unwrap().toolbar_paint, Some(false));
    let a = egui::pos2(c.min.x + 58.0 + 10.0, v386_row_y(c, 60));
    assert_ne!(v386_frame_cursor(&mut app, &ctx, vec![moved(a)]), ROLL_PAINT_CURSOR);
    frame(&mut app, &ctx, vec![v386_shift(true), moved(a)]);
    drag_pt(&mut app, &ctx, a, a + egui::vec2(80.0, 0.0));
    frame(&mut app, &ctx, vec![v386_shift(false)]);
    assert_eq!(app.piano_roll.as_ref().unwrap().pat.notes.len(), 3, "Shift+drag still paints with icon hidden");
    v1120_toggle_visibility(&mut app, &ctx);
    let (icon, _, toggle, _) = v1120_paint_icon(&mut app, &ctx).unwrap();
    assert_eq!(toggle, Toggled::False, "reshowing does not re-arm");
    click_pt(&mut app, &ctx, icon.center());
    let idx = 4 + app.dyn_wins.iter().position(|w| w.kind == DynKind::Roll).expect("roll registered");
    dock_at(&mut app, idx, 2, egui::pos2(60.0, 800.0));
    app.dock_collapsed[idx] = true;
    frame(&mut app, &ctx, vec![]);
    let (_, disabled, toggle, _) = v1120_paint_icon(&mut app, &ctx).unwrap();
    assert!(disabled && toggle == Toggled::False, "a collapsed roll is not an active paint target");
}
