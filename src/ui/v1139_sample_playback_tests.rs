// v1139 (t_5719bb04): clicks go through frame(); a same-viewport paint
// probe associates visible galleys with their accessible widget states.
fn v1139_playback_widgets(
    app: &mut App, ctx: &egui::Context, label: &str, role: egui::accesskit::Role,
) -> Vec<(egui::Pos2, bool, bool)> {
    let mut out = ctx.run_ui(egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    }, |ui| app.ui_root(ui));
    let tree = out.platform_output.accesskit_update.take().expect("accessibility enabled");
    let mut found = Vec::new();
    for (_, n) in tree.nodes.iter().filter(|(_, n)| n.role() == role && n.label() == Some(label)) {
        let b = n.bounds().expect("playback widget bounds");
        let rect = egui::Rect::from_min_max(egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32));
        let galley = out.shapes.iter().find_map(|cs| {
            let egui::Shape::Text(t) = &cs.shape else { return None };
            let p = t.pos + t.galley.rect.center().to_vec2();
            (t.galley.text() == label && rect.contains(p) && cs.clip_rect.contains(p)).then_some(p)
        });
        if let Some(p) = galley {
            found.push((p, n.is_disabled(), n.toggled() == Some(egui::accesskit::Toggled::True)));
        }
    }
    out.textures_delta.clear();
    // The floating editor can rise above the header after gaining focus.
    // Layer, not y, identifies the surface (header first, editor second).
    found.sort_by_key(|w| ctx.layer_id_at(w.0).map(|layer| layer.order));
    found
}

fn v1139_picker(app: &mut App, ctx: &egui::Context) -> egui::Pos2 {
    let anchor = label_center(app, ctx, "sample").expect("Sample caption");
    v1105_secondary_click(app, ctx, anchor);
    anchor
}

fn v1139_pick(app: &mut App, ctx: &egui::Context, label: &str) {
    let row = label_center(app, ctx, label).unwrap_or_else(|| panic!("Sample checklist is missing {label}"));
    click_pt(app, ctx, row);
    frame(app, ctx, vec![]);
}

fn v1139_open_editor(app: &mut App, ctx: &egui::Context, key: &str) {
    let edit = label_center(app, ctx, "Edit sample").expect("Edit sample button");
    click_pt(app, ctx, edit);
    for _ in 0..4 { frame(app, ctx, vec![]); }
    assert_eq!(app.sample_edit_win.as_deref(), Some(key));
    // It opens over the strip, whose tools these pins click too.
    park_window(app, ctx, "Edit sample \u{2014}", egui::vec2(0.0, 140.0));
}

#[test]
fn v1139_sample_audition_shares_play_stop() {
    use egui::accesskit::Role::Button;
    let (mut app, ctx, _, key) = v1105_selected_sample("v1139-audition");
    ctx.enable_accesskit();
    app.sample_rate = 48_000;
    assert!(v1139_playback_widgets(&mut app, &ctx, "play", Button).is_empty(), "Audition is opt-in");
    let anchor = v1139_picker(&mut app, &ctx);
    v1139_pick(&mut app, &ctx, "Audition");
    assert_eq!(app.status, "Sample tools: Audition shown");
    assert!(app.preview_playing.is_none() && app.sample_edits.is_empty());
    assert_eq!(Config::load().sample_header_tools, ["audition"]);
    click_pt(&mut app, &ctx, anchor);
    v1139_open_editor(&mut app, &ctx, &key);

    // Each surface advertises the same enabled action, as well as the
    // disabled reasons covered in the other pin. Park after opening the
    // editor to allow Tooltips to re-arm after the click.
    let help = "audition this sample at the master output (click again to stop)";
    for index in [0, 1] {
        for _ in 0..8 { frame(&mut app, &ctx, vec![moved(egui::pos2(0.0, 0.0))]); }
        let plays = v1139_playback_widgets(&mut app, &ctx, "play", Button);
        assert_eq!(plays.len(), 2);
        let tips = hover_until_tip(&mut app, &ctx, plays[index].0, &[help]);
        assert!(tips.iter().any(|s| s == help), "surface {index} must explain audition");
    }

    // Start in either surface, stop in the other. The null backend does
    // not consume previews; the two widgets must read the same active key.
    for index in [0, 1] {
        let plays = v1139_playback_widgets(&mut app, &ctx, "play", Button);
        assert_eq!(plays.len(), 2, "both surfaces show Play: {plays:?}");
        assert!(plays.iter().all(|w| !w.1));
        click_pt(&mut app, &ctx, plays[index].0);
        assert_eq!(app.preview_playing.as_deref(), Some(key.as_str()));
        assert!(app.status.starts_with("previewing kick "), "{}", app.status);
        let stops = v1139_playback_widgets(&mut app, &ctx, "stop", Button);
        assert_eq!(stops.len(), 2, "both surfaces show Stop: {stops:?}");
        assert!(v1139_playback_widgets(&mut app, &ctx, "play", Button).is_empty());
        let stops = v1139_playback_widgets(&mut app, &ctx, "stop", Button);
        click_pt(&mut app, &ctx, stops[1 - index].0);
        assert!(app.preview_playing.is_none());
        assert_eq!(app.status, ECHO_PREVIEW_STOPPED);
        assert!(v1139_playback_widgets(&mut app, &ctx, "stop", Button).is_empty());
    }
}

#[test]
fn v1168_sample_audition_limit_matches_on_both_surfaces() {
    use egui::accesskit::Role::{Button, CheckBox};
    let (mut app, ctx, asset, key) = v1105_selected_sample("v1168-audition-limit");
    ctx.enable_accesskit();
    app.sample_rate = 48_000;
    app.preview_secs = "1.75".into();
    app.assets[asset as usize].data = vec![0.25; 48_000].into();
    let anchor = v1139_picker(&mut app, &ctx);
    v1139_pick(&mut app, &ctx, "Audition");
    click_pt(&mut app, &ctx, anchor);
    v1139_open_editor(&mut app, &ctx, &key);

    let assert_hover = |app: &mut App, label, expected, unexpected: &str| {
        let state = (app.preview_playing.clone(), app.status.clone());
        for (index, name) in ["header", "editor"].into_iter().enumerate() {
            for _ in 0..8 { frame(app, &ctx, vec![moved(egui::Pos2::ZERO)]); }
            let buttons = v1139_playback_widgets(app, &ctx, label, Button);
            assert_eq!(buttons.len(), 2, "both surfaces paint {label}: {buttons:?}");
            let tips = hover_until_tip(app, &ctx, buttons[index].0, &[expected]);
            assert!(tips.iter().any(|s| s.contains(expected)), "{name} hover must show {expected:?}");
            assert!(!tips.iter().any(|s| s.contains(unexpected)), "{name} hover must not show {unexpected:?}");
            assert_eq!((app.preview_playing.clone(), app.status.clone()), state, "hover must not act");
        }
    };
    let plain = "audition this sample at the master output (click again to stop)";
    let capped = "Plays the first 1.75 seconds";
    assert_hover(&mut app, "play", plain, "Plays the first");

    // Ping-pong doubles the rendered buffer to 2 s, while the source
    // remains 1 s. The tooltip must judge the buffer audition actually uses.
    let checks = v1139_playback_widgets(&mut app, &ctx, "ping-pong", CheckBox);
    assert_eq!(checks.len(), 1, "the editor's ping-pong checkbox is visible");
    click_pt(&mut app, &ctx, checks[0].0);
    assert_eq!(app.assets[asset as usize].data.len(), 96_000);
    assert_hover(&mut app, "play", capped, "Stop auditioning");

    // A cap exactly equal to the edited length still plays the full sample.
    app.preview_secs = "2".into();
    assert_hover(&mut app, "play", plain, "Plays the first");
    app.preview_secs = "NaN".into();
    assert_hover(&mut app, "play", "Plays only the first audio frame", "NaN seconds");
    app.preview_secs = "1.75".into();
    let plays = v1139_playback_widgets(&mut app, &ctx, "play", Button);
    click_pt(&mut app, &ctx, plays[0].0);
    assert_eq!(app.preview_playing.as_deref(), Some(key.as_str()));
    assert_eq!(app.status, "previewing kick (1.8 s)", "the existing rounded echo reflects the cap");
    assert_hover(&mut app, "stop", "Stop auditioning this sample", "Plays the first");
    let stops = v1139_playback_widgets(&mut app, &ctx, "stop", Button);
    click_pt(&mut app, &ctx, stops[1].0);
    assert!(app.preview_playing.is_none());
    assert_eq!(app.status, ECHO_PREVIEW_STOPPED);
}

#[test]
fn v1139_sample_audition_disabled_reason_matches() {
    use egui::accesskit::Role::Button;
    let (mut app, ctx, _, key) = v1105_selected_sample("v1139-unavailable");
    ctx.enable_accesskit();
    let anchor = v1139_picker(&mut app, &ctx);
    v1139_pick(&mut app, &ctx, "Audition");
    click_pt(&mut app, &ctx, anchor);
    v1139_open_editor(&mut app, &ctx, &key);

    for (rate, enabled, reason) in [
        (0, true, "Audio engine is not ready to audition this sample"),
        (48_000, false, "Asset preview is disabled in Settings"),
    ] {
        app.sample_rate = rate;
        app.preview_enabled = enabled;
        for index in [0, 1] {
            let park = egui::pos2(0.0, 0.0);
            for _ in 0..8 { frame(&mut app, &ctx, vec![moved(park)]); }
            let plays = v1139_playback_widgets(&mut app, &ctx, "play", Button);
            assert_eq!(plays.len(), 2, "both unavailable Play buttons paint: {plays:?}");
            assert!(plays.iter().all(|w| w.1), "both buttons are disabled: {plays:?}");
            let p = plays[index].0;
            let tip = hover_until_tip(&mut app, &ctx, p, &[reason]);
            assert!(tip.iter().any(|s| s == reason), "surface {index} must explain {reason:?}");
            click_pt(&mut app, &ctx, p);
            assert!(app.preview_playing.is_none());
        }
    }
    // The disabled action still belongs to the right-click toolbar group.
    let plays = v1139_playback_widgets(&mut app, &ctx, "play", Button);
    v1105_secondary_click(&mut app, &ctx, plays[0].0);
    assert!(label_center(&mut app, &ctx, "sample tools").is_some());
    assert!(app.preview_playing.is_none());
}

#[test]
fn v1139_sample_pingpong_shares_one_checkbox_state() {
    use egui::accesskit::Role::CheckBox;
    let (mut app, ctx, asset, key) = v1105_selected_sample("v1139-pingpong");
    ctx.enable_accesskit();
    let pristine = app.assets[asset as usize].data.clone();
    assert!(v1139_playback_widgets(&mut app, &ctx, "ping-pong", CheckBox).is_empty(), "Ping-pong is opt-in");
    let anchor = v1139_picker(&mut app, &ctx);
    v1139_pick(&mut app, &ctx, "Ping-pong");
    assert_eq!(app.status, "Sample tools: Ping-pong shown");
    assert_eq!(Config::load().sample_header_tools, ["ping-pong"]);
    assert!(app.sample_edits.is_empty());
    assert!(std::sync::Arc::ptr_eq(&pristine, &app.assets[asset as usize].data));
    click_pt(&mut app, &ctx, anchor);
    v1139_open_editor(&mut app, &ctx, &key);

    for (index, on) in [(0, true), (1, false)] {
        let before = v1139_playback_widgets(&mut app, &ctx, "ping-pong", CheckBox);
        assert_eq!(before.len(), 2, "both surfaces paint the checkbox: {before:?}");
        assert!(before.iter().all(|w| !w.1 && w.2 != on), "same prior value: {before:?}");
        click_pt(&mut app, &ctx, before[index].0);
        assert_eq!(app.sample_edits.get(&key).is_some_and(|e| e.pingpong), on);
        assert!(app.status.ends_with(if on { "ping-pong on" } else { "ping-pong off" }), "{}", app.status);
        let after = v1139_playback_widgets(&mut app, &ctx, "ping-pong", CheckBox);
        assert_eq!(after.len(), 2);
        assert!(after.iter().all(|w| w.2 == on), "both surfaces show the committed value: {after:?}");
        let data = &app.assets[asset as usize].data;
        assert_eq!(data.len(), pristine.len() * if on { 2 } else { 1 });
        if on {
            assert!(data[pristine.len()..].iter().eq(pristine.iter().rev()));
        } else {
            assert!(std::sync::Arc::ptr_eq(&pristine, data));
        }
    }
    let checks = v1139_playback_widgets(&mut app, &ctx, "ping-pong", CheckBox);
    v1105_secondary_click(&mut app, &ctx, checks[0].0);
    v1139_pick(&mut app, &ctx, "Ping-pong");
    assert_eq!(app.status, "Sample tools: Ping-pong hidden");
    assert!(Config::load().sample_header_tools.is_empty());
    assert_eq!(v1139_playback_widgets(&mut app, &ctx, "ping-pong", CheckBox).len(), 1, "only the editor keeps its control");
    assert!(app.sample_edits.is_empty());
}
