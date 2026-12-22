fn v1217_reset_widget(app: &mut App, ctx: &egui::Context, label: &str) -> (egui::Pos2, bool) {
    // The floating editor paints after the separate clip Reset, which has
    // the same lowercase label. Match the painted target to its own node.
    let pos = v170_click_target(app, ctx, label);
    let widgets = v1139_playback_widgets(app, ctx, label, egui::accesskit::Role::Button);
    let (target, disabled, _) = widgets.into_iter().find(|w| w.0.distance(pos) < 1.0)
        .unwrap_or_else(|| panic!("no visible button node for {label:?} at {pos:?}"));
    (target, disabled)
}

fn v1217_verify_reset_availability(tag: &str, header: bool) {
    let (mut app, ctx, asset, key) = v1105_selected_sample(tag);
    ctx.enable_accesskit();
    let label = if header {
        app.sample_header_tools.extend(["reset".into(), "reverse".into()]);
        "Reset sample"
    } else {
        v1139_open_editor(&mut app, &ctx, &key);
        "reset"
    };
    assert!(!app.sample_edits.contains_key(&key));
    let pristine = app.assets[asset as usize].data.clone();
    for _ in 0..8 { frame(&mut app, &ctx, vec![moved(egui::Pos2::ZERO)]); }
    let (reset, disabled) = v1217_reset_widget(&mut app, &ctx, label);
    assert!(disabled, "pristine {label} must be disabled ({tag})");
    let reason = "Already at defaults.";
    let tips = hover_until_tip(&mut app, &ctx, reset, &[reason]);
    assert!(tips.iter().any(|text| text == reason), "{label} must explain why it is disabled ({tag})");
    let status = app.status.clone();
    click_pt(&mut app, &ctx, reset);
    assert_eq!(app.status, status, "disabled Reset must not echo an action");
    assert!(app.pending_confirm.is_none() && !app.sample_edits.contains_key(&key));
    assert!(Arc::ptr_eq(&pristine, &app.assets[asset as usize].data));

    app.sample_edits.insert(key.clone(), SampleEdit::default());
    let (reset, disabled) = v1217_reset_widget(&mut app, &ctx, label);
    assert!(disabled, "a default-valued record is also pristine ({tag})");
    if header {
        v1105_secondary_click(&mut app, &ctx, reset);
        assert!(label_center(&mut app, &ctx, "sample tools").is_some(), "disabled Reset still opens the checklist on RMB");
        let anchor = label_center(&mut app, &ctx, "sample").expect("Sample caption");
        click_pt(&mut app, &ctx, anchor);
    }

    let reverse = v170_click_target(&mut app, &ctx, "reverse");
    click_pt(&mut app, &ctx, reverse);
    assert!(app.sample_edits.get(&key).is_some_and(|edit| edit.reverse));
    let (reset, disabled) = v1217_reset_widget(&mut app, &ctx, label);
    assert!(!disabled, "editing enables {label} ({tag})");
    click_pt(&mut app, &ctx, reset);
    assert!(app.pending_confirm.is_none() && !app.sample_edits.contains_key(&key));
    assert!(Arc::ptr_eq(&pristine, &app.assets[asset as usize].data));
    assert!(app.status.contains("reset to the source sound"));
    assert!(v1217_reset_widget(&mut app, &ctx, label).1, "successful reset disables the button again ({tag})");
}

#[test]
fn v1217_header_sample_reset_only_acts_on_edits() {
    v1217_verify_reset_availability("v1217-header", true);
}

#[test]
fn v1217_editor_sample_reset_only_acts_on_edits() {
    v1217_verify_reset_availability("v1217-editor", false);
}
