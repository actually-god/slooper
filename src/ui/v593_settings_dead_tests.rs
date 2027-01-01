// v593 (card t_b4da1371, UI sweep settings-dead): the SETTINGS search row's
// conditional `clear` button duplicated the always-visible `all` chip (both
// emptied `App::sett_filter`), so it is retired; the chip stays the ONE
// clearing control. Every other control on SETTINGS / MIDI BINDINGS / MIDI
// MONITOR has a unique function (audit table on the card). Laws 6 + 10.
/// With a query typed the old `clear` button must NOT paint in the settings
/// band, and the surviving twin (`all` chip) empties the filter + restores
/// the sections.
#[test]
fn v593_settings_clear_button_retired_all_chip_clears() {
    let mut app = headless_app("v593sclr");
    let ctx = egui::Context::default();
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    super::tests::dock_settings(&mut app);
    frame(&mut app, &ctx, vec![]);
    let f = galley_at(&mut app, &ctx, "search settings").expect("filter box");
    click_pt(&mut app, &ctx, f.center());
    type_into_focused(&mut app, &ctx, "theme");
    frame(&mut app, &ctx, vec![]);
    assert_eq!(app.sett_filter, "theme", "query typed");
    assert!(
        galley_at(&mut app, &ctx, "MONITORING").is_none(),
        "filter active: MONITORING hidden"
    );
    let band: Vec<egui::Pos2> = galleys_all(&mut app, &ctx, "clear")
        .into_iter()
        .filter(|p| p.x < 410.0)
        .collect();
    assert!(
        band.is_empty(),
        "retired: no `clear` button in the settings band: {band:?}"
    );
    let all = galley_centers(&mut app, &ctx, "all", true);
    assert!(!all.is_empty(), "the `all` chip paints");
    click_pt(&mut app, &ctx, all[0]);
    for _ in 0..2 {
        frame(&mut app, &ctx, vec![]);
    }
    assert!(app.sett_filter.is_empty(), "`all` chip emptied the filter");
    assert!(
        !galley_centers(&mut app, &ctx, "MONITORING", false).is_empty(),
        "sections restored"
    );
}

/// Source pin: settings_panel no longer builds the `clear` small button; the
/// `all` chip still clears. Needles are concat-split so this file's own
/// literals never satisfy (or trip) the scan.
#[test]
fn v593_settings_panel_source_has_no_clear_button() {
    let src = crate::ui::ui_src();
    let prod = &src[..src.find("\nmod tests").expect("tests anchor")];
    let a = prod
        .find(concat!("fn settings_", "panel("))
        .expect("settings_panel");
    let b = prod
        .find(concat!("fn settings_", "sect("))
        .expect("settings_sect");
    let body = &prod[a..b];
    assert!(
        !body.contains(concat!("small_button(\"", "clear\")")),
        "the duplicate clear button must stay retired"
    );
    assert!(
        body.contains(concat!(
            "selectable_label(app.sett_filter.is_empty(), \"",
            "all\")"
        )),
        "the all chip (the surviving twin) stays"
    );
}
