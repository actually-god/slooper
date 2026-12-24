// v1260 (card t_ce7e3db6): the velocity-curve mode is an icon on the piano
// roll's own toolbar; the config-row `vel curve` selector is gone. Helpers come
// from the v1120 Paint-notes pins.
#[test]
fn v1260_vel_curve_is_a_roll_toolbar_toggle_and_persists() {
    use egui::accesskit::Toggled;
    let (mut app, ctx) = v1101_toolbar_app("v1260-toggle");
    let (c, _) = v386_rig(&mut app, &ctx);
    assert!(painted_text_rect(&ctx, &mut app, "vel curve").is_none(), "the old selector is gone");
    let (paint, ..) = v1120_paint_icon(&mut app, &ctx).expect("Paint notes icon");
    let (icon, disabled, toggle, selected) =
        v1120_roll_icon(&mut app, &ctx, "Velocity curve").expect("icon on the roll toolbar");
    assert!(icon.bottom() <= c.top() && (icon.center().y - paint.center().y).abs() < 0.5
            && icon.left() >= paint.right(), "same row, after Paint notes: {icon:?} vs {paint:?}");
    assert!(!disabled && toggle == Toggled::False && !selected, "bars by default");

    click_pt(&mut app, &ctx, icon.center());
    assert_eq!(app.vel_edit_mode, 1);
    assert!(app.status.starts_with("velocity lane: curve"), "echo: {}", app.status);
    assert_eq!(Config::load().vel_edit_mode, 1, "preference saved");
    frame(&mut app, &ctx, vec![moved(c.center())]);
    let (.., toggle, selected) = v1120_roll_icon(&mut app, &ctx, "Velocity curve").unwrap();
    assert!(toggle == Toggled::True && selected, "active state shows after the pointer leaves");
    let (.., paint_on, _) = v1120_paint_icon(&mut app, &ctx).unwrap();
    assert_eq!(paint_on, Toggled::False, "the two modes are independent");

    click_pt(&mut app, &ctx, icon.center());
    assert_eq!(app.vel_edit_mode, 0);
    assert!(app.status.starts_with("velocity lane: bars"), "echo: {}", app.status);
    assert_eq!(Config::load().vel_edit_mode, 0);
    // A saved or live-reloaded preference lights the icon without a click.
    app.vel_edit_mode = 1;
    frame(&mut app, &ctx, vec![]);
    let (.., toggle, selected) = v1120_roll_icon(&mut app, &ctx, "Velocity curve").unwrap();
    assert!(toggle == Toggled::True && selected);
}

#[test]
fn v1260_hiding_the_vel_curve_icon_returns_the_lane_to_bars() {
    let (mut app, ctx) = v1101_toolbar_app("v1260-hide");
    let _ = v386_rig(&mut app, &ctx);
    let (icon, ..) = v1120_roll_icon(&mut app, &ctx, "Velocity curve").unwrap();
    click_pt(&mut app, &ctx, icon.center());
    let row = v1120_row_tail(&app, icon);
    for expected in ["Roll toolbar: Velocity curve hidden (mode off)", "Roll toolbar: Velocity curve shown"] {
        v1120_open_roll_picker(&mut app, &ctx, row);
        let entry = painted_text_rect(&ctx, &mut app, "Velocity curve").expect("checklist row");
        click_pt(&mut app, &ctx, entry.center());
        v377_press(&mut app, &ctx, egui::Key::Escape);
        frame(&mut app, &ctx, vec![]);
        assert_eq!(app.status, expected);
        assert_eq!(app.vel_edit_mode, 0);
        assert_eq!(Config::load().vel_edit_mode, 0);
    }
    assert!(Config::load().roll_toolbar_visibility.is_empty(), "default choice is not stored");
}
