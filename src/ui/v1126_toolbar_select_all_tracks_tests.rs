// Vector-only button: read its AccessKit bounds for real pointer events.
fn v1126_icon(app: &mut App, ctx: &egui::Context) -> Option<(egui::Rect, bool, bool)> {
    let mut out = ctx.run_ui(egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    }, |ui| app.ui_root(ui));
    let tree = out.platform_output.accesskit_update.take().expect("accessibility enabled");
    let mut icons = tree.nodes.iter().filter(|(_, node)| {
        node.role() == egui::accesskit::Role::Button && node.label() == Some("Select all tracks")
    });
    let found = icons.next().map(|(_, node)| {
        let b = node.bounds().expect("button bounds");
        let rect = egui::Rect::from_min_max(
            egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32),
        );
        let rows = out.shapes.iter().filter(|cs| {
            let egui::epaint::Shape::Rect(shape) = &cs.shape else { return false; };
            rect.shrink(1.0).contains_rect(shape.rect) && cs.clip_rect.contains_rect(shape.rect)
                && shape.rect.width() > 2.0 * shape.rect.height() && shape.stroke.width > 0.0
        }).count();
        (rect, node.is_disabled(), rows == 3)
    });
    assert!(icons.next().is_none(), "one accessible Select all tracks button");
    out.textures_delta.clear();
    found
}

fn v1126_toggle_pick(app: &mut App, ctx: &egui::Context, echo: &str) {
    let tools = label_center(app, ctx, "Tools").expect("Tools picker");
    click_pt(app, ctx, tools);
    let row = label_center(app, ctx, "Select all tracks").expect("Tools has a Select all tracks row");
    click_pt(app, ctx, row);
    assert_eq!(app.status, echo);
    click_pt(app, ctx, tools); // close the checklist (Escape would clear selection)
}

#[test]
fn v1126_toolbar_select_all_tracks_selects_tracks_only_and_hides_independently() {
    let (mut app, ctx) = v1101_toolbar_app("v1126-select-tracks");
    assert!(app.n_tracks >= 2, "fixture has several tracks");
    assert!(v1126_icon(&mut app, &ctx).is_none(), "starts hidden");
    v1126_toggle_pick(&mut app, &ctx, "Toolbar: Select all tracks shown");
    let n = app.n_tracks;
    assert_eq!(app.track_sel, [0], "showing never runs the command");
    let clips_before = app.sel_clips.clone();
    assert!(!clips_before.is_empty());

    let (icon, disabled, vector) = v1126_icon(&mut app, &ctx).expect("visible");
    assert!(!disabled && vector && (icon.width() - icon.height()).abs() < 0.1, "enabled square vector icon: {icon:?}");
    click_pt(&mut app, &ctx, icon.center());
    assert_eq!(app.track_sel, (0..n).collect::<Vec<_>>());
    assert_eq!(app.status, format!("selected all {n} track(s)"));
    assert_eq!(app.sel_clips, clips_before, "clip selection untouched");

    // Fully covered: disabled with a reason.
    let (icon, disabled, _) = v1126_icon(&mut app, &ctx).expect("still visible");
    assert!(disabled, "all tracks already selected disables the icon");
    // egui requires a new pointer approach >100 ms after the click for tooltips.
    frame(&mut app, &ctx, vec![moved(egui::pos2(2.0, 2.0))]);
    for _ in 0..10 { frame(&mut app, &ctx, vec![]); }
    let tips = hover_until_tip(&mut app, &ctx, icon.center(), &["All tracks already selected."]);
    assert!(tips.iter().any(|s| s.contains("All tracks already selected.")), "reason on hover: {tips:?}");
    app.status = "disabled-click sentinel".into();
    click_pt(&mut app, &ctx, icon.center());
    assert_eq!(app.status, "disabled-click sentinel");

    v1126_toggle_pick(&mut app, &ctx, "Toolbar: Select all tracks hidden");
    assert!(v1126_icon(&mut app, &ctx).is_none());
    assert!(v1101_split_icon(&mut app, &ctx, 1440.0).is_some(), "Split visibility is independent");
    assert_eq!(app.track_sel, (0..n).collect::<Vec<_>>(), "hiding doesn't clear tracks");

    app.track_sel.truncate(1);
    v335_float_columns(&mut app, [700.0, 240.0, 300.0, 260.0]);
    for _ in 0..3 { frame(&mut app, &ctx, vec![]); }
    assert!(!app.mix_panel_rect.is_negative(), "mixer panel published");
    let mix = app.mix_panel_rect.center();
    v670_hover(&mut app, &ctx, mix);
    frame_keys(&mut app, &ctx, v670_key(egui::Key::A, egui::Modifiers::COMMAND));
    assert_eq!(app.track_sel, (0..n).collect::<Vec<_>>(), "Ctrl+A works without the icon");
    assert_eq!(app.status, format!("selected all {n} track(s)"));
    assert_eq!(app.sel_clips, clips_before, "mixer shortcut leaves clips alone too");
}
