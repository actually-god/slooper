// v1254 (card t_45346c2d): the piano roll owns an icon toolbar for its own
// tools. Helpers come from the v1120 Paint-notes pins above.
#[test]
fn v1254_docked_roll_toolbar_paints_notes() {
    use egui::accesskit::Toggled;
    let (mut app, ctx) = v1101_toolbar_app("v1254-docked");
    let _ = v386_rig(&mut app, &ctx);
    let idx = 4 + app.dyn_wins.iter().position(|w| w.kind == DynKind::Roll).expect("roll registered");
    dock_at(&mut app, idx, 2, egui::pos2(60.0, 800.0));
    for _ in 0..4 {
        frame(&mut app, &ctx, vec![]);
    }
    assert!(is_docked(&app, idx));
    let c = painted_rect(&mut app, &ctx, (22, 22, 26)).expect("docked roll canvas");
    let (icon, disabled, toggle, _) = v1120_paint_icon(&mut app, &ctx).expect("icon on the docked roll toolbar");
    assert!(icon.bottom() <= c.top() && icon.left() >= c.left() - 8.0,
            "docked roll: icon {icon:?} above canvas {c:?}");
    assert!(!disabled && toggle == Toggled::False);
    click_pt(&mut app, &ctx, icon.center());
    assert!(app.status.contains("Paint notes on"), "toggle echo: {}", app.status);
    let (.., selected) = v1120_paint_icon(&mut app, &ctx).unwrap();
    assert!(selected, "armed tool wears the selected chrome");
    let a = egui::pos2(c.min.x + 58.0 + 10.0, c.center().y);
    drag_pt(&mut app, &ctx, a, a + egui::vec2(3.0 * 40.0, 0.0));
    frame(&mut app, &ctx, vec![]);
    assert_eq!(app.piano_roll.as_ref().unwrap().pat.notes.len(), 4, "painted in the docked roll");
}

#[test]
fn v1254_paint_notes_left_the_arranger_toolbar() {
    let (mut app, ctx) = v1101_toolbar_app("v1254-main");
    let labels = main_toolbar::show_all_for_layout_test(&mut app);
    assert!(!labels.contains(&"Paint notes"), "{labels:?}");
    assert!(v1120_paint_icon(&mut app, &ctx).is_none(), "no roll open: no Paint notes button anywhere");
    open_arranger_tool_picker(&mut app, &ctx);
    assert!(painted_text_rect(&ctx, &mut app, "Clip color").is_some(), "arranger checklist is up");
    assert!(painted_text_rect(&ctx, &mut app, "Paint notes").is_none(), "and doesn't list the roll tool");
    // A choice saved while the tool lived in the header is dropped, not revived.
    let old = std::collections::BTreeMap::from([("paint_notes".to_owned(), true)]);
    assert!(main_toolbar::sanitize(&old).is_empty());
}

#[test]
fn v1254_roll_toolbar_picker_lists_roll_tools_and_persists_apart() {
    let (mut app, ctx) = v1101_toolbar_app("v1254-persist");
    let _ = v386_rig(&mut app, &ctx);
    let (icon, ..) = v1120_paint_icon(&mut app, &ctx).expect("shown by default");
    let row = v1120_row_tail(&app, icon);
    let tips = hover_until_tip(&mut app, &ctx, row, &["Right-click the toolbar to choose visible tools."]);
    assert!(tips.iter().any(|s| s.contains("Right-click the toolbar")), "blank-row hint: {tips:?}");
    click_pt(&mut app, &ctx, row);
    assert!(!egui::Popup::is_any_open(&ctx), "primary click on the blank row opens nothing");
    v1120_open_roll_picker(&mut app, &ctx, row);
    assert!(!egui::Popup::is_id_open(&ctx, egui::Id::new("main_toolbar_tool_picker")));
    assert!(painted_text_rect(&ctx, &mut app, "Clip color").is_none(), "no arranger tools in the roll checklist");
    v377_press(&mut app, &ctx, egui::Key::Escape);
    frame(&mut app, &ctx, vec![]);
    v1120_toggle_visibility(&mut app, &ctx, row);
    assert_eq!(app.status, "Roll toolbar: Paint notes hidden");
    let saved = Config::load();
    assert_eq!(saved.roll_toolbar_visibility.get("paint_notes"), Some(&false));
    assert!(saved.main_toolbar_visibility.is_empty(), "arranger choices untouched");
    // The live config-reload path reads the same key.
    app.roll_toolbar_visibility.clear();
    app.mcp_apply_setting("roll_toolbar_visibility", &saved).expect("live key");
    assert_eq!(app.roll_toolbar_visibility.get("paint_notes"), Some(&false));
    v1120_toggle_visibility(&mut app, &ctx, row);
    assert!(Config::load().roll_toolbar_visibility.is_empty(), "default choice is not stored");
    assert!(v1120_paint_icon(&mut app, &ctx).is_some());
}
