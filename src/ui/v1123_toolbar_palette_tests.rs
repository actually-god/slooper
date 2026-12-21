// Command palette toolbar icon (v1123). The icon has no galley: aim at the
// accessible button bounds, like the Duplicate pin.
fn v1123_palette_icon(app: &mut App, ctx: &egui::Context) -> Option<(egui::Rect, bool, bool, Option<String>)> {
    let mut out = ctx.run_ui(egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    }, |ui| app.ui_root(ui));
    let tree = out.platform_output.accesskit_update.take().expect("accessibility enabled");
    let mut icons = tree.nodes.iter().filter(|(_, node)| {
        node.role() == egui::accesskit::Role::Button && node.label() == Some("Command palette")
    });
    let found = icons.next().map(|(_, node)| {
        let b = node.bounds().expect("palette button bounds");
        let rect = egui::Rect::from_min_max(
            egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32),
        );
        let lens = out.shapes.iter().any(|cs| {
            matches!(&cs.shape, egui::epaint::Shape::Circle(circle)
                     if rect.contains_rect(circle.visual_bounding_rect())
                         && cs.clip_rect.contains_rect(circle.visual_bounding_rect()))
        });
        let handle = out.shapes.iter().any(|cs| {
            matches!(&cs.shape, egui::epaint::Shape::LineSegment { points, .. }
                     if points.iter().all(|p| rect.contains(*p) && cs.clip_rect.contains(*p)))
        });
        assert_eq!(node.toggled() == Some(egui::accesskit::Toggled::True), app.palette.is_some(),
                   "the icon reflects whether the palette is open");
        (rect, node.is_disabled(), lens && handle, node.keyboard_shortcut().map(str::to_owned))
    });
    assert!(icons.next().is_none(), "one accessible Command palette button");
    out.textures_delta.clear();
    found
}

fn v1123_pick_palette(app: &mut App, ctx: &egui::Context) {
    let tools = painted_text_rect(ctx, app, "Tools").expect("Tools button");
    click_pt(app, ctx, tools.center());
    frame(app, ctx, vec![]);
    let row = painted_text_rect(ctx, app, "Command palette").expect("Tools has a Command palette row");
    click_pt(app, ctx, row.center());
    frame(app, ctx, vec![]);
    click_pt(app, ctx, tools.center());
    frame(app, ctx, vec![]);
}

#[test]
fn v1123_toolbar_palette_icon_toggles_the_palette() {
    let (mut app, ctx) = v1101_toolbar_app("v1123-palette");
    assert!(v1123_palette_icon(&mut app, &ctx).is_none(), "Command palette starts hidden");
    v1123_pick_palette(&mut app, &ctx);
    assert_eq!(app.status, "Toolbar: Command palette shown");
    assert_eq!(app.main_toolbar_visibility.get("palette"), Some(&true));
    let (icon, disabled, vector, key) = v1123_palette_icon(&mut app, &ctx).expect("palette icon shown");
    assert!(!disabled && vector && (icon.width() - icon.height()).abs() < 0.1, "enabled square vector icon: {icon:?}");
    assert_eq!(key.as_deref(), Some("Ctrl+K"));
    let tips = hover_until_tip(&mut app, &ctx, icon.center(), &["Search windows"]);
    assert!(tips.iter().any(|s| s.contains("key: Ctrl+K")), "live Ctrl+K hint: {tips:?}");

    assert!(app.palette.is_none());
    app.palette_armed = true; // a stale arm must be cleared exactly like the Ctrl+K toggle
    click_pt(&mut app, &ctx, icon.center());
    assert!(app.palette.is_some(), "first click opens the palette");
    for _ in 0..3 { frame(&mut app, &ctx, vec![]); }
    assert!(app.palette.is_some() && app.palette_armed, "opening click is ignored, later outside clicks are armed");
    let (icon, ..) = v1123_palette_icon(&mut app, &ctx).expect("icon still painted");
    click_pt(&mut app, &ctx, icon.center());
    assert!(app.palette.is_none(), "second click closes the palette: {}", app.status);
    for _ in 0..3 { frame(&mut app, &ctx, vec![]); }
    assert!(app.palette.is_none() && !app.palette_armed, "stays closed and disarmed");
}

#[test]
fn v1123_toolbar_palette_visibility_is_independent_of_the_command() {
    let (mut app, ctx) = v1101_toolbar_app("v1123-independent");
    assert!(v1123_palette_icon(&mut app, &ctx).is_none());
    // Hidden icon: Ctrl+K still works.
    v630_combo(&mut app, &ctx, egui::Key::K, None);
    assert!(app.palette.is_some(), "Ctrl+K opens with the icon hidden");
    v630_combo(&mut app, &ctx, egui::Key::K, None);
    assert!(app.palette.is_none(), "Ctrl+K closes");
    // Showing and hiding the icon never runs the command.
    v1123_pick_palette(&mut app, &ctx);
    assert!(app.palette.is_none(), "show does not open the palette");
    app.short_keys[MidiAction::idx(MidiAction::CommandPalette)] = Some(egui::Key::F6);
    let (icon, _, _, key) = v1123_palette_icon(&mut app, &ctx).expect("palette icon");
    assert_eq!(key.as_deref(), Some("Ctrl+K / F6"), "fixed and bound keys are both announced");
    let tips = hover_until_tip(&mut app, &ctx, icon.center(), &["key: Ctrl+K"]);
    assert!(tips.iter().any(|s| s.contains("Ctrl+K / F6")), "rebound key in hover: {tips:?}");
    assert!(v1101_split_icon(&mut app, &ctx, 1440.0).is_some(), "Split visibility is independent");
    v1123_pick_palette(&mut app, &ctx);
    assert_eq!(app.status, "Toolbar: Command palette hidden");
    assert!(v1123_palette_icon(&mut app, &ctx).is_none());
    assert!(app.palette.is_none());
    v630_combo(&mut app, &ctx, egui::Key::K, None);
    assert!(app.palette.is_some(), "Ctrl+K still opens with the icon hidden again");
    v630_combo(&mut app, &ctx, egui::Key::K, None);
    assert!(app.palette.is_none());

    v930_open_windows_menu(&mut app, &ctx);
    let search = painted_text_rect(&ctx, &mut app, "search commands (Ctrl+K)\u{2026}")
        .expect("Windows menu has a command search button");
    click_pt(&mut app, &ctx, search.center());
    assert!(app.palette.is_some(), "Windows menu opens the palette with the icon hidden");
    assert!(!egui::Popup::is_any_open(&ctx), "Windows menu closes after the action");
    assert!(v1123_palette_icon(&mut app, &ctx).is_none(), "neither alternate entry point changes visibility");
}
