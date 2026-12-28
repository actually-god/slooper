// v1136 (t_43a46464): Mixer controls window visibility, not the MIX layout.
fn v1136_mixer_icon(app: &mut App, ctx: &egui::Context) -> Option<V1121Icon> {
    v1121_toggle_widget(app, ctx, egui::accesskit::Role::Button, "Mixer")
}

fn v1136_click_label(app: &mut App, ctx: &egui::Context, label: &str) {
    let p = label_center(app, ctx, label).unwrap_or_else(|| panic!("missing {label} row"));
    click_pt(app, ctx, p);
    frame(app, ctx, vec![]);
}

#[test]
fn v1136_toolbar_mixer_is_an_independent_opt_in_fader_icon() {
    let (mut app, ctx) = v1101_toolbar_app("v1136-picker");
    assert!(v1136_mixer_icon(&mut app, &ctx).is_none());
    open_arranger_tool_picker(&mut app, &ctx);
    v1136_click_label(&mut app, &ctx, "Mixer");
    assert!(!app.show_mixer && !app.show_rack);
    assert_eq!(app.status, "Toolbar: Mixer shown");
    assert_eq!(Config::load().main_toolbar_visibility.get("mixer"), Some(&true));
    v1121_pick_rack(&mut app, &ctx);
    dismiss_arranger_tool_picker(&mut app, &ctx);
    let mixer = v1136_mixer_icon(&mut app, &ctx).expect("accessible Mixer button");
    let rack = v1121_rack_icon(&mut app, &ctx).expect("accessible Rack button");
    assert!((mixer.rect.width() - mixer.rect.height()).abs() < 0.1);
    assert!(!mixer.strokes.is_empty() && mixer.strokes != rack.strokes);
    assert!(!mixer.selected && !mixer.disabled);
}

#[test]
fn v1136_toolbar_mixer_tracks_the_windows_checkbox_without_flipping_mix() {
    let (mut app, ctx) = v1101_toolbar_app("v1136-toggle");
    app.sel_clips.clear();
    let layout = app.mixer_view;
    open_arranger_tool_picker(&mut app, &ctx);
    v1136_click_label(&mut app, &ctx, "Mixer");
    dismiss_arranger_tool_picker(&mut app, &ctx);
    let off = v1136_mixer_icon(&mut app, &ctx).expect("Mixer button");
    let tips = hover_until_tip(&mut app, &ctx, off.rect.center(), &["Show the mixer"]);
    assert!(tips.iter().any(|s| s.contains("Show the mixer") && s.contains("MIX")));
    assert!(!app.side_dirty);
    click_pt(&mut app, &ctx, off.rect.center());
    // Check before the next idle frame flushes side_dirty.
    assert!(app.show_mixer && app.side_dirty && Config::load().show_mixer);
    assert_eq!(app.status, "Mixer shown");
    frame(&mut app, &ctx, vec![]);
    let on = v1136_mixer_icon(&mut app, &ctx).unwrap();
    assert!(on.selected && !on.disabled && on.fill != off.fill);
    let tips = hover_until_tip(&mut app, &ctx, on.rect.center(), &["Hide the mixer"]);
    assert!(tips.iter().any(|s| s.contains("Hide the mixer") && s.contains("MIX")));
    v1136_click_label(&mut app, &ctx, "Windows");
    let tick = v1121_toggle_widget(&mut app, &ctx, egui::accesskit::Role::CheckBox, "mixer dock").unwrap();
    assert!(tick.selected, "Windows tick follows the icon");
    v1136_click_label(&mut app, &ctx, "mixer dock");
    v1136_click_label(&mut app, &ctx, "Windows");
    assert!(!app.show_mixer && !v1136_mixer_icon(&mut app, &ctx).unwrap().selected);
    let icon = v1136_mixer_icon(&mut app, &ctx).unwrap();
    click_pt(&mut app, &ctx, icon.rect.center());
    frame(&mut app, &ctx, vec![]);
    let icon = v1136_mixer_icon(&mut app, &ctx).unwrap();
    assert!(icon.selected && win_visible(&app, 3));
    click_pt(&mut app, &ctx, icon.rect.center());
    assert!(!app.show_mixer && app.side_dirty && !Config::load().show_mixer);
    assert_eq!(app.status, "Mixer hidden");
    assert_eq!(app.mixer_view, layout);
}

#[test]
fn v1136_toolbar_hidden_mixer_leaves_windows_palette_and_mix_live() {
    let (mut app, ctx) = v1101_toolbar_app("v1136-hidden");
    v1136_click_label(&mut app, &ctx, "Windows");
    v1136_click_label(&mut app, &ctx, "mixer dock");
    v1136_click_label(&mut app, &ctx, "Windows");
    assert!(app.show_mixer);
    open_arranger_tool_picker(&mut app, &ctx);
    v1136_click_label(&mut app, &ctx, "Mixer");
    assert!(app.show_mixer);
    v1136_click_label(&mut app, &ctx, "Mixer");
    assert_eq!(app.status, "Toolbar: Mixer hidden");
    dismiss_arranger_tool_picker(&mut app, &ctx);
    assert!(app.show_mixer && v1136_mixer_icon(&mut app, &ctx).is_none());

    let cmd = egui::Modifiers::COMMAND;
    frame_keys(&mut app, &ctx, vec![egui::Event::ModifiersChanged(cmd),
        key_ev(egui::Key::K, cmd), key_up(egui::Key::K, cmd)]);
    frame_keys(&mut app, &ctx, vec![egui::Event::ModifiersChanged(egui::Modifiers::NONE)]);
    click_last(&mut app, &ctx, "hide window MIXER");
    assert!(app.palette.is_none() && !app.show_mixer);
    let layout = app.mixer_view;
    v1136_click_label(&mut app, &ctx, "MIX");
    assert!(app.show_mixer && app.mixer_view != layout, "MIX opens and flips the layout");
    assert!(v1136_mixer_icon(&mut app, &ctx).is_none());
}
