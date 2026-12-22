// The button is vector-only; use its AccessKit bounds for real pointer events.
fn v1108_select_icon(app: &mut App, ctx: &egui::Context) -> Option<(egui::Rect, bool)> {
    let mut out = ctx.run_ui(egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    }, |ui| app.ui_root(ui));
    let tree = out.platform_output.accesskit_update.take().expect("accessibility enabled");
    let mut matches = tree.nodes.iter().map(|(_, node)| node).filter(|node| {
        node.role() == egui::accesskit::Role::Button && node.label() == Some("Select all clips")
    });
    let node = matches.next();
    assert!(matches.next().is_none(), "one toolbar action with the accessible name");
    out.textures_delta.clear();
    node.map(|node| {
        let b = node.bounds().expect("toolbar button bounds");
        let r = egui::Rect::from_min_max(
            egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32),
        );
        assert!((r.width() - r.height()).abs() < 0.1 && r.width() > 0.0, "square button: {r:?}");
        assert!(out.shapes.iter().any(|s| {
            matches!(&s.shape, egui::epaint::Shape::LineSegment { points, .. }
                if points.iter().all(|p| r.shrink(1.0).contains(*p) && s.clip_rect.contains(*p)))
        }), "the icon paints a vector glyph inside the square");
        assert_eq!(node.keyboard_shortcut(), Some("Ctrl+A"));
        (r, node.is_disabled())
    })
}

fn v1108_pick_select_icon(app: &mut App, ctx: &egui::Context, echo: &str) {
    let row = label_center(app, ctx, "Select all clips").expect("Select all clips row in Tools");
    click_pt(app, ctx, row);
    assert_eq!(app.status, echo);
}

#[test]
fn v1108_toolbar_select_all_matches_menu_and_keeps_other_selections() {
    let (mut app, ctx) = v1101_toolbar_app("v1108-select-all");
    let a = app.arr.tracks[0].lanes[0].clips[0].asset;
    app.arr.insert(0, 1, Clip::new(a, 0));
    app.arr.insert(1, 0, Clip::new(a, 0));
    let k = app.rack[0].files[0].path.clone();
    let rack_asset = app.ensure_asset(&k).expect("rack-only asset");
    app.sel_asset = Some(rack_asset);
    app.roll_open_or_retarget(None);
    let roll_win = app.dyn_reg(DynKind::Roll, "Piano roll".into());
    app.request_float_rect(roll_win, [80.0, 350.0, 800.0, 440.0]);
    let roll = app.piano_roll.as_mut().unwrap();
    for note in [60, 64] {
        roll.pat.notes.push(crate::midipat::Note {
            ch: 0, note, vel: 100, press: 0, start: 0, len: 480, bend: None,
        });
    }
    roll.sel_notes = vec![1];
    frame(&mut app, &ctx, vec![]);

    assert!(v1108_select_icon(&mut app, &ctx).is_none(), "new shortcut starts hidden");
    let tools = label_center(&mut app, &ctx, "Tools").expect("Tools picker");
    click_pt(&mut app, &ctx, tools);
    v1108_pick_select_icon(&mut app, &ctx, "Toolbar: Select all clips shown");
    assert_eq!(app.sel_clips, [(0, 0, 0)], "showing a shortcut never runs it");
    assert!(v1101_split_icon(&mut app, &ctx, 1440.0).is_some(), "Split stayed visible");
    click_pt(&mut app, &ctx, tools); // toggle the picker closed
    app.sel_clips.clear();
    app.sel_anchor = None;
    let (icon, disabled) = v1108_select_icon(&mut app, &ctx).expect("enabled icon is visible");
    assert!(!disabled, "placed clips suffice, even with no selection");
    click_pt(&mut app, &ctx, icon.center());
    let icon_selection = app.sel_clips.clone();
    let icon_anchor = app.sel_anchor;
    let icon_echo = app.status.clone();
    assert_eq!(icon_selection, [(0, 0, 0), (0, 1, 0), (1, 0, 0)]);
    assert_eq!(icon_echo, "selected 3 clip(s)");
    assert_eq!(app.sel_asset, Some(rack_asset), "rack selection is untouched");
    assert_eq!(app.piano_roll.as_ref().unwrap().sel_notes, [1], "note selection is untouched");

    let tools = label_center(&mut app, &ctx, "Tools").expect("Tools picker");
    click_pt(&mut app, &ctx, tools);
    v1108_pick_select_icon(&mut app, &ctx, "Toolbar: Select all clips hidden");
    assert!(v1108_select_icon(&mut app, &ctx).is_none());
    assert!(v1101_split_icon(&mut app, &ctx, 1440.0).is_some(), "hiding Select All does not hide Split");
    assert_eq!(app.sel_clips, icon_selection, "hiding the icon leaves selection alone");
    click_pt(&mut app, &ctx, tools);
    app.piano_roll = None;

    app.sel_clips.clear();
    app.sel_anchor = None;
    frame(&mut app, &ctx, vec![]);
    // Open the arranger menu on empty lane space, using the live lane band.
    let p = egui::pos2(1250.0, app.grid_anchor - app.vscroll + app.track_h(0) * 0.25);
    rmb(&mut app, &ctx, p);
    let item = label_center(&mut app, &ctx, "Select all clips").expect("original context menu item");
    click_pt(&mut app, &ctx, item);
    assert_eq!(app.sel_clips, icon_selection, "the hidden icon's command still works via the menu");
    assert_eq!(app.sel_anchor, icon_anchor);
    assert_eq!(app.status, icon_echo);

    app.sel_clips.clear();
    app.sel_anchor = None;
    frame_keys(&mut app, &ctx, v670_key(egui::Key::A, egui::Modifiers::COMMAND));
    assert_eq!(app.sel_clips, icon_selection, "Ctrl+A still works with the icon hidden");
    assert_eq!(app.sel_anchor, icon_anchor);
    assert_eq!(app.status, icon_echo);
}

#[test]
fn v1108_toolbar_select_all_explains_disabled_state() {
    let (mut app, ctx) = v1101_toolbar_app("v1108-select-all-empty");
    // Simulate a project whose only clip is on a track hidden by Settings.
    app.arr.tracks[0].lanes[0].clips.clear();
    app.arr.insert(app.n_tracks, 0, Clip::new(0, 0));
    app.sel_clips.clear();
    app.sel_anchor = None;
    let tools = label_center(&mut app, &ctx, "Tools").expect("Tools picker");
    click_pt(&mut app, &ctx, tools);
    v1108_pick_select_icon(&mut app, &ctx, "Toolbar: Select all clips shown");
    click_pt(&mut app, &ctx, tools);

    let (r, disabled) = v1108_select_icon(&mut app, &ctx).expect("shown even without placed clips");
    assert!(disabled, "no clips on configured tracks to select");
    let tip = hover_until_tip(&mut app, &ctx, r.center(), &["No clips to select"]);
    assert!(tip.iter().any(|s| s.contains("No clips to select")), "disabled hover: {tip:?}");
    click_pt(&mut app, &ctx, r.center());
    assert!(app.sel_clips.is_empty());
    assert_eq!(app.status, "Toolbar: Select all clips shown", "disabled icon did not invoke the action");
}
