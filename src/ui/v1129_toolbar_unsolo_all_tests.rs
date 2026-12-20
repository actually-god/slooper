// v1129 (card t_e061e025): opt-in "Unsolo all" square icon in the main toolbar.
// One App::unsolo_all seam serves the track-head menu item and the icon.
fn v1129_icon(app: &mut App, ctx: &egui::Context) -> Option<(egui::Rect, bool, bool)> {
    let mut out = ctx.run_ui(egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    }, |ui| app.ui_root(ui));
    let tree = out.platform_output.accesskit_update.take().expect("accessibility enabled");
    let mut icons = tree.nodes.iter().filter(|(_, node)| {
        node.role() == egui::accesskit::Role::Button && node.label() == Some("Unsolo all")
    });
    let found = icons.next().map(|(_, node)| {
        let b = node.bounds().expect("Unsolo all button bounds");
        let rect = egui::Rect::from_min_max(
            egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32),
        );
        let vector = out.shapes.iter().any(|cs| {
            matches!(&cs.shape, egui::epaint::Shape::LineSegment { points, .. }
                     if points.iter().all(|p| rect.contains(*p) && cs.clip_rect.contains(*p)))
        });
        (rect, node.is_disabled(), vector)
    });
    assert!(icons.next().is_none(), "one accessible Unsolo all button");
    out.textures_delta.clear();
    found
}

fn v1129_toggle_pick(app: &mut App, ctx: &egui::Context) {
    let tools = painted_text_rect(ctx, app, "Tools").expect("Tools button");
    click_pt(app, ctx, tools.center());
    frame(app, ctx, vec![]);
    let row = painted_text_rect(ctx, app, "Unsolo all").expect("Tools has an Unsolo all row");
    click_pt(app, ctx, row.center());
    frame(app, ctx, vec![]);
    click_pt(app, ctx, tools.center());
    frame(app, ctx, vec![]);
}

#[test]
fn v1129_toolbar_unsolo_all_clears_every_solo_and_leaves_mutes_and_levels() {
    let (mut app, ctx) = v1101_toolbar_app("v1129-unsolo");
    assert!(v1129_icon(&mut app, &ctx).is_none(), "Unsolo all starts hidden (default-off)");
    v1129_toggle_pick(&mut app, &ctx);
    assert_eq!(app.status, "Toolbar: Unsolo all shown");
    let (icon, disabled, vector) = v1129_icon(&mut app, &ctx).expect("shown after pick");
    assert!(disabled, "nothing soloed disables (not hides) the icon");
    assert!((icon.width() - icon.height()).abs() < 0.1 && vector, "square vector icon: {icon:?}");
    let tips = hover_until_tip(&mut app, &ctx, icon.center(), &["No track is soloed"]);
    assert!(tips.iter().any(|s| s.contains("No track is soloed")), "disabled reason on hover: {tips:?}");
    click_pt(&mut app, &ctx, icon.center());
    assert_ne!(app.status, "all solos cleared", "disabled click runs nothing");

    let e = &app.backend.engine;
    e.set_track_solo(0, true);
    e.set_track_solo(5, true);
    e.set_track_on(2, false);
    e.set_loop_vol(3, 0.5);
    e.set_loop_gain(4, 0.25);
    frame(&mut app, &ctx, vec![]);
    let (icon, disabled, _) = v1129_icon(&mut app, &ctx).expect("still shown");
    assert!(!disabled, "enabled while a track is soloed");
    click_pt(&mut app, &ctx, icon.center());
    let e = &app.backend.engine;
    assert!((0..MAX_LOOPS).all(|k| !e.track_solo(k)), "every one of the 128 solos cleared");
    assert!(!e.solo_active());
    assert_eq!(app.status, "all solos cleared");
    assert!(!e.track_on(2) && e.track_on(0), "mutes untouched");
    assert_eq!((e.loop_vol(3), e.loop_gain(4)), (0.5, 0.25), "levels untouched");
    frame(&mut app, &ctx, vec![]);
    assert!(v1129_icon(&mut app, &ctx).expect("shown").1, "disabled again once cleared");
}

#[test]
fn v1129_toolbar_unsolo_all_visibility_is_independent_of_the_head_menu() {
    let (mut app, ctx) = v1101_toolbar_app("v1129-indep");
    v1129_toggle_pick(&mut app, &ctx);
    assert!(v1129_icon(&mut app, &ctx).is_some());
    v1129_toggle_pick(&mut app, &ctx);
    assert_eq!(app.status, "Toolbar: Unsolo all hidden");
    assert!(v1129_icon(&mut app, &ctx).is_none());
    assert!(v1101_split_icon(&mut app, &ctx, 1440.0).is_some(), "Split visibility is independent");
    // The seam the head menu calls works with the icon hidden.
    app.backend.engine.set_track_solo(1, true);
    app.backend.engine.set_track_solo(7, true);
    app.unsolo_all();
    assert!(!app.backend.engine.solo_active());
    assert_eq!(app.status, "all solos cleared");
    // And the menu item still routes through the one seam (source pin).
    let srcs = include_str!("../ui.rs");
    let prod = &srcs[..srcs.find("\nmod tests").expect("mod tests anchor at col 0")];
    let menu = v86_fn_region(prod, "fn track_head_menu(");
    assert!(menu.contains(concat!("app.unsolo", "_all();")), "head menu calls the shared seam");
    assert!(!menu.contains(concat!("engine.set_track", "_solo(")), "no second solo-clear loop in the menu");
}
