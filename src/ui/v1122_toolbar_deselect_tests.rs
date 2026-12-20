// Square icons have no galley: aim at the accessible button bounds.
fn v1122_deselect_icon(app: &mut App, ctx: &egui::Context) -> Option<(egui::Rect, bool)> {
    let mut out = ctx.run_ui(egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    }, |ui| app.ui_root(ui));
    let tree = out.platform_output.accesskit_update.take().expect("accessibility enabled");
    let mut icons = tree.nodes.iter().filter(|(_, node)| {
        node.role() == egui::accesskit::Role::Button && node.label() == Some("Deselect")
    });
    let found = icons.next().map(|(_, node)| {
        let b = node.bounds().expect("Deselect button bounds");
        let rect = egui::Rect::from_min_max(
            egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32),
        );
        let vector = out.shapes.iter().any(|cs| {
            matches!(&cs.shape, egui::epaint::Shape::LineSegment { points, .. }
                     if points.iter().all(|p| rect.contains(*p) && cs.clip_rect.contains(*p)))
        });
        assert!(vector && (rect.width() - rect.height()).abs() < 0.1, "square vector icon: {rect:?}");
        assert_eq!(node.keyboard_shortcut(), Some("Esc"));
        (rect, node.is_disabled())
    });
    assert!(icons.next().is_none(), "one accessible Deselect button");
    out.textures_delta.clear();
    found
}

fn v1122_pick_deselect(app: &mut App, ctx: &egui::Context) {
    let row = painted_text_rect(ctx, app, "Deselect").expect("Tools has a Deselect checklist row");
    click_pt(app, ctx, row.center());
    frame(app, ctx, vec![]);
}

#[test]
fn v1122_toolbar_deselect_clears_only_clip_selection() {
    let (mut app, ctx) = v1101_toolbar_app("v1122-deselect");
    let asset = app.arr.tracks[0].lanes[0].clips[0].asset;
    app.arr.insert(0, 0, Clip { pos: 12_000, ..Clip::new(asset, 0) });
    app.sel_clips = vec![(0, 0, 0), (0, 0, 1)];
    app.sel_anchor = Some((0, 0, 0));
    app.track_sel = vec![0, 1];
    let rack_path = app.rack[0].files[0].path.clone();
    let rack_asset = app.ensure_asset(&rack_path).expect("separate rack asset");
    app.sel_asset = Some(rack_asset);
    app.roll_open_or_retarget(None);
    let roll_win = app.dyn_reg(DynKind::Roll, "Piano roll".into());
    app.request_float_rect(roll_win, [80.0, 350.0, 800.0, 440.0]);
    let roll = app.piano_roll.as_mut().unwrap();
    let note = crate::midipat::Note { ch: 0, note: 60, vel: 100, press: 0, start: 0, len: 480, bend: None };
    roll.pat.notes.push(note);
    roll.sel_notes = vec![0];
    frame(&mut app, &ctx, vec![]);

    let tools = painted_text_rect(&ctx, &mut app, "Tools").expect("Tools button");
    click_pt(&mut app, &ctx, tools.center());
    frame(&mut app, &ctx, vec![]);
    v1122_pick_deselect(&mut app, &ctx);
    assert_eq!(app.status, "Toolbar: Deselect shown");
    assert_eq!(app.main_toolbar_visibility.get("deselect"), Some(&true));
    assert_eq!(app.sel_clips, [(0, 0, 0), (0, 0, 1)], "Tools only changes visibility");
    assert_eq!(app.sel_anchor, Some((0, 0, 0)));
    click_pt(&mut app, &ctx, tools.center());
    frame(&mut app, &ctx, vec![]);
    let (icon, disabled) = v1122_deselect_icon(&mut app, &ctx).expect("Deselect shown");
    assert!(!disabled);
    let tips = hover_until_tip(&mut app, &ctx, icon.center(), &["Esc"]);
    assert!(tips.iter().any(|s| s.contains("key: Esc")), "hover names Esc: {tips:?}");
    click_pt(&mut app, &ctx, icon.center());
    assert!(app.sel_clips.is_empty() && app.sel_anchor.is_none());
    assert_eq!(app.status, "deselected 2 clip(s)");
    assert_eq!(app.track_sel, [0, 1]);
    assert_eq!(app.sel_asset, Some(rack_asset));
    assert_eq!(app.arr.tracks[0].lanes[0].clips.len(), 2);
    let roll = app.piano_roll.as_ref().expect("roll stays open");
    assert_eq!(roll.pat.notes, [note]);
    assert_eq!(roll.sel_notes, [0]);
    assert!(v1122_deselect_icon(&mut app, &ctx).expect("still visible").1, "disabled once empty");
}

#[test]
fn v1122_toolbar_deselect_visibility_is_independent_and_escape_unchanged() {
    let (mut app, ctx) = v1101_toolbar_app("v1122-picker");
    assert!(v1122_deselect_icon(&mut app, &ctx).is_none(), "Deselect starts hidden");
    let tools = painted_text_rect(&ctx, &mut app, "Tools").expect("Tools button");
    click_pt(&mut app, &ctx, tools.center());
    frame(&mut app, &ctx, vec![]);
    v1122_pick_deselect(&mut app, &ctx);
    v1122_pick_deselect(&mut app, &ctx);
    assert_eq!(app.status, "Toolbar: Deselect hidden");
    assert_eq!(app.sel_clips, [(0, 0, 0)]);
    click_pt(&mut app, &ctx, tools.center());
    assert!(v1122_deselect_icon(&mut app, &ctx).is_none());

    let grid = egui::pos2(700.0, app.grid_anchor - app.vscroll + app.track_h(0) * 0.25);
    v670_hover(&mut app, &ctx, grid);
    frame_keys(&mut app, &ctx, v670_key(egui::Key::Escape, egui::Modifiers::NONE));
    assert!(app.sel_clips.is_empty(), "Esc clears clips with the icon hidden");
    assert_eq!(app.status, "deselected 1 clip(s)");

    let tools = painted_text_rect(&ctx, &mut app, "Tools").expect("Tools button");
    click_pt(&mut app, &ctx, tools.center());
    frame(&mut app, &ctx, vec![]);
    v1122_pick_deselect(&mut app, &ctx);
    click_pt(&mut app, &ctx, tools.center());
    frame(&mut app, &ctx, vec![]);
    let (icon, disabled) = v1122_deselect_icon(&mut app, &ctx).expect("visible with no selection");
    assert!(disabled, "empty selection disables, not hides");
    let tips = hover_until_tip(&mut app, &ctx, icon.center(), &["No clips selected"]);
    assert!(tips.iter().any(|s| s.contains("No clips selected.")), "disabled reason: {tips:?}");
    app.status = "marker".into();
    click_pt(&mut app, &ctx, icon.center());
    assert_eq!(app.status, "marker", "disabled click does nothing");
    assert!(v1101_split_icon(&mut app, &ctx, 1440.0).is_some(), "Split visibility independent");
}
