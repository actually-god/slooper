// Remove child lane toolbar icon (card t_99231318). Square icons have no
// galley: aim at the accessible bounds, as the Duplicate pins do.
fn v1130_icon(app: &mut App, ctx: &egui::Context) -> Option<(egui::Rect, bool, bool)> {
    let mut out = ctx.run_ui(egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    }, |ui| app.ui_root(ui));
    let tree = out.platform_output.accesskit_update.take().expect("accessibility enabled");
    let mut icons = tree.nodes.iter().filter(|(_, node)| {
        node.role() == egui::accesskit::Role::Button && node.label() == Some("Remove child lane")
    });
    let found = icons.next().map(|(_, node)| {
        let b = node.bounds().expect("Remove child lane bounds");
        let rect = egui::Rect::from_min_max(
            egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32),
        );
        let center = rect.center();
        let outlines = out.shapes.iter().filter(|cs| {
            matches!(&cs.shape, egui::epaint::Shape::Rect(bar)
                     if rect.contains_rect(bar.rect) && cs.clip_rect.contains_rect(bar.rect)
                         && !bar.rect.contains(center) && !bar.stroke.is_empty())
        }).count();
        let marks: Vec<_> = out.shapes.iter().filter_map(|cs| match &cs.shape {
            egui::epaint::Shape::LineSegment { points, .. }
                if points.iter().all(|p| p.y > center.y && p.x > center.x
                    && rect.contains(*p) && cs.clip_rect.contains(*p)) => Some(points),
            _ => None,
        }).collect();
        let vector = outlines == 2 && matches!(marks.as_slice(), [line] if line[0].y == line[1].y);
        (rect, node.is_disabled(), vector)
    });
    assert!(icons.next().is_none(), "one accessible Remove child lane button");
    out.textures_delta.clear();
    found
}

fn v1130_toggle_picker(app: &mut App, ctx: &egui::Context) {
    let tools = painted_text_rect(ctx, app, "Tools").expect("Tools button");
    click_pt(app, ctx, tools.center());
    frame(app, ctx, vec![]);
    let row = painted_text_rect(ctx, app, "Remove child lane").expect("Tools row for Remove child lane");
    click_pt(app, ctx, row.center());
    frame(app, ctx, vec![]);
    click_pt(app, ctx, tools.center());
    frame(app, ctx, vec![]);
}

#[test]
fn v1130_toolbar_remove_lane_runs_the_gated_command() {
    let (mut app, ctx) = v1101_toolbar_app("v1130-run");
    assert!(v1130_icon(&mut app, &ctx).is_none(), "Remove child lane starts hidden");
    v1130_toggle_picker(&mut app, &ctx);
    assert_eq!(app.status, "Toolbar: Remove child lane shown");
    assert_eq!(app.main_toolbar_visibility.get("remove_lane"), Some(&true));
    let target = 1;
    app.selected = target;
    app.arr.add_lane(0); // A child on the other track does not enable the icon.
    let (icon, disabled, _) = v1130_icon(&mut app, &ctx).expect("shown");
    assert!(disabled, "single-lane track disables the icon");
    let tips = hover_until_tip(&mut app, &ctx, icon.center(), &["Track has no child lane."]);
    assert!(tips.iter().any(|s| s.contains("Track has no child lane.")), "reason on hover: {tips:?}");
    click_pt(&mut app, &ctx, icon.center());
    assert_eq!(app.arr.tracks[target].lanes.len(), 1);
    assert_eq!(app.arr.tracks[0].lanes.len(), 2);
    assert!(app.pending_confirm.is_none());

    // Child lane holding a clip: the icon asks first (same gate as the strip -).
    let a = app.arr.tracks[0].lanes[0].clips[0].asset;
    app.arr.add_lane(target);
    app.arr.insert(target, 1, Clip::new(a, 0));
    let (icon, disabled, vector) = v1130_icon(&mut app, &ctx).expect("shown");
    assert!(!disabled && vector && (icon.width() - icon.height()).abs() < 0.1, "enabled square vector icon: {icon:?}");
    click_pt(&mut app, &ctx, icon.center());
    assert_eq!(app.pending_confirm.as_ref().map(|p| p.ask.kind), Some("lane_rm"));
    assert_eq!(app.arr.tracks[target].lanes[1].clips.len(), 1, "the lane waits while asked");
    assert_eq!(app.arr.tracks[target].lanes.len(), 2);
    let cancel = v170_click_target(&mut app, &ctx, "Cancel");
    click_pt(&mut app, &ctx, cancel);
    assert!(app.pending_confirm.is_none());

    // Empty last lane: removed directly with the strip's echo.
    app.arr.add_lane(target);
    let (icon, _, _) = v1130_icon(&mut app, &ctx).expect("shown");
    click_pt(&mut app, &ctx, icon.center());
    assert!(app.pending_confirm.is_none());
    assert_eq!(app.arr.tracks[target].lanes.len(), 2, "only the empty last lane was removed");
    assert_eq!(app.arr.tracks[target].lanes[1].clips.len(), 1, "earlier child lane kept its clip");
    assert_eq!(app.arr.tracks[0].lanes.len(), 2, "other track was not changed");
    assert_eq!(app.status, "child lane removed on Track 2 \u{2014} its clips are gone; the assets stay in the rack");
}

#[test]
fn v1130_toolbar_remove_lane_visibility_is_independent_of_the_strip_button() {
    let mut app = headless_app("v1130-vis"); // Keep the default mixer strip visible.
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    frame(&mut app, &ctx, vec![]);
    app.arr.add_lane(0);
    v1130_toggle_picker(&mut app, &ctx);
    assert!(v1130_icon(&mut app, &ctx).is_some());
    v1130_toggle_picker(&mut app, &ctx);
    assert_eq!(app.status, "Toolbar: Remove child lane hidden");
    assert!(v1130_icon(&mut app, &ctx).is_none());
    assert!(v1101_split_icon(&mut app, &ctx, 1440.0).is_some(), "Split visibility is independent");
    assert_eq!(app.arr.tracks[0].lanes.len(), 2, "picker did not remove the lane");

    let minus = v170_click_target(&mut app, &ctx, "-");
    click_pt(&mut app, &ctx, minus);
    assert_eq!(app.arr.tracks[0].lanes.len(), 1, "strip - works independently of the hidden icon");
    assert_eq!(app.status, "child lane removed on Track 1 \u{2014} its clips are gone; the assets stay in the rack");
}
