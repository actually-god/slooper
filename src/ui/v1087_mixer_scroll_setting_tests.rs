// The mixer-scroll setting is a GUI preference, not an input binding.
#[test]
fn v1087_mixer_scroll_setting_gui_placement() {
    let mut app = headless_app("v1087-mixer-scroll");
    let ctx = egui::Context::default();
    clear_canvas(&mut app);
    app.show_settings = true;
    let screen = egui::vec2(1440.0, 853.0);
    let label = "mixer scroll: all strips together";

    // The full Settings view has one mirror, between its GUI neighbors in
    // reading order (the existing wrapped row may break at a narrower width).
    frame(&mut app, &ctx, vec![]);
    let (texts, _) = v1028_frame(&mut app, &ctx, screen, vec![]);
    let visible = |want: &str| {
        let mut hits = texts.iter().filter(|(text, _, _)| text == want);
        let (_, r, clip) = hits.next().unwrap_or_else(|| panic!("missing {want:?}"));
        assert!(hits.next().is_none(), "duplicate {want:?}");
        assert!(clip.contains_rect(*r), "clipped {want:?}: {r:?} vs {clip:?}");
        r.center()
    };
    let before = |a: egui::Pos2, b: egui::Pos2| {
        a.y + 1.0 < b.y || ((a.y - b.y).abs() <= 1.0 && a.x < b.x)
    };
    let follow = visible("mixer follows tracks");
    let scroll = visible(label);
    let monitor = visible("MIDI monitor");
    assert!(before(follow, scroll) && before(scroll, monitor),
        "GUI reading order: follows {follow:?}, scroll {scroll:?}, monitor {monitor:?}");

    // A binding-only search must not show the mirror; searching for the
    // setting itself must take us to GUI, not to the bindings Reset button.
    app.sett_filter = "keyboard".into();
    assert!(label_center(&mut app, &ctx, "Reset to Defaults").is_some());
    assert!(label_center(&mut app, &ctx, label).is_none());
    app.sett_filter = "mixer scroll".into();
    assert!(label_center(&mut app, &ctx, "mixer follows tracks").is_some());
    assert!(label_center(&mut app, &ctx, "Reset to Defaults").is_none());
    let p = label_center(&mut app, &ctx, label).expect("search finds the GUI checkbox");
    let tips = hover_until_tip(&mut app, &ctx, p, &["moves every strip/column together"]);
    assert!(tips.iter().any(|t| t.contains("scroll ONLY the strip under")),
        "the moved checkbox explains per-strip scrolling on hover");
    let p = label_center(&mut app, &ctx, label).expect("GUI checkbox after hover");
    assert!(app.mixer_scroll_linked);
    click_pt(&mut app, &ctx, p);
    assert!(!app.mixer_scroll_linked, "the settings checkbox flips the shared bit");
    assert!(!crate::config::Config::load().mixer_scroll_linked, "the flip persisted");
    assert_eq!(app.status, "mixer scroll: per-strip \u{b7} only the strip under the cursor moves");
}

#[test]
fn v1087_mixer_scroll_setting_preserves_bindings_reset_fold() {
    let mut app = headless_app("v1087-reset-fold");
    let ctx = egui::Context::default();
    clear_canvas(&mut app);
    super::tests::dock_settings(&mut app);
    assert!(app.sett_filter.is_empty());
    frame(&mut app, &ctx, vec![]);
    let (texts, _) = v1028_frame(&mut app, &ctx, egui::vec2(1440.0, 853.0), vec![]);
    let (_, r, clip) = texts.iter().find(|(t, _, _)| t == "Reset to Defaults")
        .unwrap_or_else(|| panic!("Reset must paint without scrolling at 853 px; bindings heading: {:?}",
            texts.iter().find(|(t, _, _)| t == "MIDI + KEYBOARD BINDINGS")));
    eprintln!("Reset to Defaults: y={:.1}..{:.1}, clip bottom={:.1}", r.top(), r.bottom(), clip.bottom());
    assert!(r.bottom() < 853.0 && clip.contains_rect(*r), "Reset clipped: {r:?} vs {clip:?}");
    click_pt(&mut app, &ctx, r.center());
    assert!(app.pending_confirm.as_ref().is_some_and(|c| c.ask.kind == "bindings_reset"),
        "Reset at {:?} must click without scrolling", r.center());
}
