// v1129 (card t_e061e025): opt-in "Unsolo all" square icon in the main toolbar.
// One App::unsolo_all seam serves the track-head menu item and the icon.
fn v1129_icon(app: &mut App, ctx: &egui::Context) -> Option<ToolbarIconProbe> {
    toolbar_icon_probe(app, ctx, 1440.0, "Unsolo all")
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
    assert_eq!(app.main_toolbar_visibility.get("unsolo_all"), Some(&true));
    let icon = v1129_icon(&mut app, &ctx).expect("shown after pick");
    assert!(icon.disabled, "nothing soloed disables (not hides) the icon");
    assert!((icon.rect.width() - icon.rect.height()).abs() < 0.1 && icon.vector, "square vector icon: {:?}", icon.rect);
    // Move after the tooltip's post-click suppression interval.
    for _ in 0..8 {
        frame(&mut app, &ctx, vec![]);
    }
    let tips = hover_until_tip(&mut app, &ctx, icon.rect.center(), &["No track is soloed."]);
    assert!(tips.iter().any(|s| s.contains("No track is soloed.")), "disabled reason on hover: {tips:?}");
    click_pt(&mut app, &ctx, icon.rect.center());
    assert_eq!(app.status, "Toolbar: Unsolo all shown", "disabled click runs nothing");

    let e = &app.backend.engine;
    e.set_track_solo(0, true);
    e.set_track_solo(MAX_LOOPS - 1, true); // Also clear a solo beyond the visible track count.
    e.set_track_on(2, false);
    e.set_loop_vol(3, 0.5);
    e.set_loop_gain(4, 0.25);
    frame(&mut app, &ctx, vec![]);
    let icon = v1129_icon(&mut app, &ctx).expect("still shown");
    assert!(!icon.disabled, "enabled while a track is soloed");
    click_pt(&mut app, &ctx, icon.rect.center());
    let e = &app.backend.engine;
    assert!((0..MAX_LOOPS).all(|k| !e.track_solo(k)), "every one of the 128 solos cleared");
    assert!(!e.solo_active());
    assert_eq!(app.status, "all solos cleared");
    assert!(!e.track_on(2) && e.track_on(0), "mutes untouched");
    assert_eq!((e.loop_vol(3), e.loop_gain(4)), (0.5, 0.25), "levels untouched");
    frame(&mut app, &ctx, vec![]);
    assert!(v1129_icon(&mut app, &ctx).expect("shown").disabled, "disabled again once cleared");
}

#[test]
fn v1129_toolbar_unsolo_all_visibility_is_independent_of_the_head_menu() {
    let (mut app, ctx) = v1101_toolbar_app("v1129-indep");
    app.backend.engine.set_track_solo(1, true);
    app.backend.engine.set_track_solo(7, true);
    v1129_toggle_pick(&mut app, &ctx);
    assert!(v1129_icon(&mut app, &ctx).is_some());
    v1129_toggle_pick(&mut app, &ctx);
    assert_eq!(app.status, "Toolbar: Unsolo all hidden");
    assert!(v1129_icon(&mut app, &ctx).is_none());
    assert!(v1101_split_icon(&mut app, &ctx, 1440.0).is_some(), "Split visibility is independent");
    assert!(app.backend.engine.track_solo(1) && app.backend.engine.track_solo(7),
        "showing or hiding the icon does not run the command");

    ctx.global_style_mut(|s| s.animation_time = 0.0);
    v335_float_columns(&mut app, [420.0, 180.0, 700.0, 420.0]);
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    let head = app.mix_geom.head[0];
    assert!(head.is_positive(), "mixer track head painted: {head:?}");
    rmb(&mut app, &ctx, head.center());
    let row = galley_at_last(&mut app, &ctx, "Unsolo all").expect("Unsolo all survives in the track-head menu");
    click_pt(&mut app, &ctx, row.center());
    assert!(!app.backend.engine.solo_active(), "head menu clears solos with the icon hidden");
    assert_eq!(app.status, "all solos cleared");
}

#[test]
fn v1129_toolbar_unsolo_all_shares_the_menu_command() {
    let srcs = include_str!("../ui.rs");
    let prod = &srcs[..srcs.find("\nmod tests").expect("mod tests anchor at col 0")];
    let menu = v86_fn_region(prod, "fn track_head_menu(");
    assert!(menu.lines().any(|line| line.trim() == concat!("app.unsolo", "_all();")), "head menu calls the shared seam");
    assert!(!menu.contains(concat!("engine.set_track", "_solo(")), "no second solo-clear loop in the menu");
    let toolbar = include_str!("main_toolbar.rs");
    assert_eq!(toolbar.lines().filter(|line| line.trim() == concat!("run: App::unsolo", "_all,")).count(), 1,
        "the toolbar action also calls the shared command");
}
