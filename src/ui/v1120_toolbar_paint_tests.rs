// Use the actual icon bounds from AccessKit (there is no text galley on a
// vector icon). Check its selected chrome independently of its toggle state.
// v1254: the toggle lives on the piano roll's own toolbar (it left the
// arranger header), so these pins drive it there.
fn v1120_paint_icon(
    app: &mut App, ctx: &egui::Context,
) -> Option<(egui::Rect, bool, egui::accesskit::Toggled, bool)> {
    v1120_roll_icon(app, ctx, "Paint notes")
}

fn v1120_roll_icon(
    app: &mut App, ctx: &egui::Context, label: &str,
) -> Option<(egui::Rect, bool, egui::accesskit::Toggled, bool)> {
    let mut out = ctx.run_ui(egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    }, |ui| app.ui_root(ui));
    let tree = out.platform_output.accesskit_update.take().expect("accessibility enabled");
    let mut icons = tree.nodes.iter().filter(|(_, node)| {
        node.role() == egui::accesskit::Role::Button && node.label() == Some(label)
    });
    let result = icons.next().map(|(_, node)| {
        let b = node.bounds().expect("roll toolbar button bounds");
        let rect = egui::Rect::from_min_max(egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32));
        let mut vector = false;
        let mut selected_fill = false;
        let fill = ctx.global_style().visuals.selection.bg_fill;
        for cs in &out.shapes {
            match &cs.shape {
                egui::Shape::LineSegment { points, .. } => {
                    vector |= points.iter().all(|p| rect.contains(*p) && cs.clip_rect.contains(*p));
                }
                // An outline well inside the button (Copy's squares), not its frame.
                egui::Shape::Rect(r) if r.fill == egui::Color32::TRANSPARENT && r.stroke.width > 0.0
                    && rect.shrink(2.0).contains_rect(r.rect) => {
                    vector |= cs.clip_rect.contains_rect(r.rect);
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
    assert!(icons.next().is_none(), "one accessible {label} toggle");
    out.textures_delta.clear();
    result
}

/// Right-click the blank tail of the roll's icon row (`row` = a point on it).
fn v1120_open_roll_picker(app: &mut App, ctx: &egui::Context, row: egui::Pos2) {
    rmb(app, ctx, row);
    frame(app, ctx, vec![]);
    assert!(egui::Popup::is_id_open(ctx, egui::Id::new("roll_toolbar_tool_picker")));
}

/// A point on the icon row well past the last icon.
fn v1120_row_tail(app: &App, icon: egui::Rect) -> egui::Pos2 {
    let roll = app.piano_roll.as_ref().unwrap().win_rect.expect("roll rect");
    egui::pos2(roll.right() - 40.0, icon.center().y)
}

fn v1120_toggle_visibility(app: &mut App, ctx: &egui::Context, row: egui::Pos2) {
    v1120_open_roll_picker(app, ctx, row);
    let entry = painted_text_rect(ctx, app, "Paint notes").expect("Paint notes checklist row");
    click_pt(app, ctx, entry.center());
    v377_press(app, ctx, egui::Key::Escape);
    frame(app, ctx, vec![]);
}

#[test]
fn v1120_toolbar_paint_reuses_snap_cursor_and_one_roll_undo() {
    use egui::accesskit::Toggled;
    let (mut app, ctx) = v1101_toolbar_app("v1120-paint-stroke");
    let (c, _) = v386_rig(&mut app, &ctx);
    let (icon, disabled, toggle, selected) = v1120_paint_icon(&mut app, &ctx).expect("icon on the roll toolbar");
    let roll_rect = app.piano_roll.as_ref().unwrap().win_rect.unwrap();
    assert!(roll_rect.contains(icon.center()) && icon.bottom() <= c.top(),
            "floating roll: icon {icon:?} sits in {roll_rect:?} above the canvas {c:?}");
    assert!(!disabled && toggle == Toggled::False && !selected, "opening a roll doesn't arm paint");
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
    assert!(v1120_paint_icon(&mut app, &ctx).is_none(), "no roll, no roll toolbar");
    let (c, _) = v386_rig(&mut app, &ctx);
    let (icon, ..) = v1120_paint_icon(&mut app, &ctx).unwrap();
    let row = v1120_row_tail(&app, icon);
    click_pt(&mut app, &ctx, icon.center());
    v1120_toggle_visibility(&mut app, &ctx, row);
    assert!(v1120_paint_icon(&mut app, &ctx).is_none(), "hiding removes the button");
    assert_eq!(app.status, "Roll toolbar: Paint notes hidden (mode off)");
    assert_eq!(app.piano_roll.as_ref().unwrap().tool, Some(RollTool::Draw));
    let a = egui::pos2(c.min.x + 58.0 + 10.0, v386_row_y(c, 60));
    assert_ne!(v386_frame_cursor(&mut app, &ctx, vec![moved(a)]), ROLL_PAINT_CURSOR);
    frame(&mut app, &ctx, vec![v386_shift(true), moved(a)]);
    drag_pt(&mut app, &ctx, a, a + egui::vec2(80.0, 0.0));
    frame(&mut app, &ctx, vec![v386_shift(false)]);
    assert_eq!(app.piano_roll.as_ref().unwrap().pat.notes.len(), 3, "Shift+drag still paints with icon hidden");
    // The emptied row keeps its height, so the right-click still has a target.
    v1120_toggle_visibility(&mut app, &ctx, row);
    let (icon, _, toggle, _) = v1120_paint_icon(&mut app, &ctx).unwrap();
    assert_eq!(toggle, Toggled::False, "reshowing does not re-arm");
    click_pt(&mut app, &ctx, icon.center());
    let idx = 4 + app.dyn_wins.iter().position(|w| w.kind == DynKind::Roll).expect("roll registered");
    dock_at(&mut app, idx, 2, egui::pos2(60.0, 800.0));
    app.dock_collapsed[idx] = true;
    frame(&mut app, &ctx, vec![]);
    assert!(v1120_paint_icon(&mut app, &ctx).is_none(), "a collapsed roll shows no toolbar");
    assert_ne!(app.piano_roll.as_ref().unwrap().tool, Some(RollTool::Paint), "and is not an armed paint target");
}
