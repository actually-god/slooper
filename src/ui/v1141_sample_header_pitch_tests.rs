// Pins drive the actual Sample checklist and pitch widgets through UI frames.
fn v1141_texts(app: &mut App, ctx: &egui::Context) -> Vec<(String, egui::Rect)> {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    let texts = out.shapes.iter().filter_map(|cs| {
        let egui::Shape::Text(text) = &cs.shape else { return None };
        let rect = text.galley.rect.translate(text.pos.to_vec2());
        cs.clip_rect.contains_rect(rect).then(|| (text.galley.text().to_owned(), rect))
    }).collect();
    drop(ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point));
    out.textures_delta.clear();
    texts
}

fn v1141_header_pt(app: &mut App, ctx: &egui::Context, label: &str) -> Option<egui::Pos2> {
    let texts = v1141_texts(app, ctx);
    let ruler = app.ruler_rect.expect("arranger ruler");
    texts.into_iter().find(|(text, r)| {
        text == label && r.max.y <= ruler.min.y
    }).map(|(_, r)| r.center())
}

fn v1141_popup_pt(app: &mut App, ctx: &egui::Context, label: &str) -> Option<egui::Pos2> {
    v1141_texts(app, ctx).into_iter().rev().find(|(text, r)| {
        text == label && ctx.layer_id_at(r.center()).is_some_and(|layer| layer.order == egui::Order::Foreground)
    }).map(|(_, r)| r.center())
}

fn v1141_picker_item(app: &mut App, ctx: &egui::Context, label: &str) {
    let p = v1141_popup_pt(app, ctx, label)
        .unwrap_or_else(|| panic!("Sample picker is missing {label:?}"));
    click_pt(app, ctx, p);
    frame(app, ctx, vec![]);
}

#[test]
fn v1141_pitch_tools_are_independent_opt_in_preferences() {
    let (mut app, ctx, asset, key) = v1105_selected_sample("v1141pitch-picker");
    let audio = app.assets[asset as usize].data.clone();
    assert!(v1141_header_pt(&mut app, &ctx, "pitch").is_none());
    assert!(v1141_header_pt(&mut app, &ctx, "Pitch bend").is_none());
    let anchor = v1105_sample_anchor(&mut app, &ctx);
    v1105_secondary_click(&mut app, &ctx, anchor);
    v1141_picker_item(&mut app, &ctx, "Pitch");
    assert!(v1141_header_pt(&mut app, &ctx, "pitch").is_some());
    assert!(app.status.ends_with("Pitch shown"));
    assert!(!sample_header_tools::is_enabled(&app, "pitch_bend"));
    v1141_picker_item(&mut app, &ctx, "Pitch bend");
    assert!(sample_header_tools::is_enabled(&app, "pitch_bend"));
    v1141_picker_item(&mut app, &ctx, "Pitch");
    assert_eq!(crate::config::Config::load().sample_header_tools, ["pitch_bend"]);
    assert!(v1141_header_pt(&mut app, &ctx, "pitch").is_none());
    assert!(app.status.ends_with("Pitch hidden"));
    v1141_picker_item(&mut app, &ctx, "Pitch");
    v1141_picker_item(&mut app, &ctx, "Pitch bend");
    assert_eq!(crate::config::Config::load().sample_header_tools, ["pitch"]);
    assert!(app.status.ends_with("Pitch bend hidden"));
    click_pt(&mut app, &ctx, anchor);
    assert!(v1141_header_pt(&mut app, &ctx, "pitch").is_some());
    assert!(v1141_header_pt(&mut app, &ctx, "Pitch bend").is_none());
    assert!(v1141_header_pt(&mut app, &ctx, "Edit sample").is_some());
    assert!(!app.sample_edits.contains_key(&key));
    assert!(Arc::ptr_eq(&app.assets[asset as usize].data, &audio));
}

fn v1141_click_header(app: &mut App, ctx: &egui::Context, label: &str) {
    let p = v1141_header_pt(app, ctx, label).unwrap_or_else(|| panic!("header lacks {label:?}"));
    click_pt(app, ctx, p);
    for _ in 0..3 {
        frame(app, ctx, vec![]);
    }
}

fn v1141_header_tools(app: &mut App) {
    app.sample_header_tools.extend(["pitch".to_owned(), "pitch_bend".to_owned()]);
}

#[test]
fn v1141_pitch_values_and_curve_round_trip_between_surfaces() {
    let (mut app, ctx, _, key) = v1105_selected_sample("v1141pitch-parity");
    v1141_header_tools(&mut app);
    v1141_click_header(&mut app, &ctx, "Edit sample");
    assert_eq!(app.sample_edit_win.as_deref(), Some(key.as_str()));
    // Leave the editor open but away from the header and its popup.
    park_window(&mut app, &ctx, "Edit sample \u{2014}", egui::vec2(530.0, 145.0));
    let pitch = v1141_header_pt(&mut app, &ctx, "+0").expect("signed pitch value in header");
    v63_drag(&mut app, &ctx, pitch, pitch + egui::vec2(54.0, 0.0));
    let offset = app.sample_edits[&key].pitch_cents;
    assert!(offset > 0.0 && app.status.contains("pitch +"));
    let editor_pitch = se_value_pos(&mut app, &ctx, "pitch", &format!("{offset:+.0}"));
    v63_drag(&mut app, &ctx, editor_pitch, editor_pitch + egui::vec2(41.0, 0.0));
    let updated = app.sample_edits[&key].pitch_cents;
    assert!(updated > offset);
    assert!(v1141_header_pt(&mut app, &ctx, &format!("{updated:+.0}")).is_some());

    v1141_click_header(&mut app, &ctx, "Pitch bend");
    for label in ["start", "end", "curve", "linear", "Pitch offset (ct) · No bend", "Time"] {
        assert!(v1141_popup_pt(&mut app, &ctx, label).is_some(), "missing/clipped bend popup {label:?}");
    }
    let caption = v1141_popup_pt(&mut app, &ctx, "start").expect("bend start caption");
    let start = v1141_texts(&mut app, &ctx).into_iter()
        .filter(|(t, r)| t == "+0" && (r.center().y - caption.y).abs() < 4.0 && r.min.x > caption.x)
        .min_by(|a, b| a.1.min.x.total_cmp(&b.1.min.x))
        .expect("first zero to the right of the start caption").1.center();
    v63_drag(&mut app, &ctx, start, start - egui::vec2(48.0, 0.0));
    let start = app.sample_edits[&key].bend_start_cents;
    assert!(start < 0.0 && app.status.contains("bend -"), "start {start}; echo {:?}", app.status);
    let end = v1141_popup_pt(&mut app, &ctx, "+0").expect("bend end remains at zero");
    v63_drag(&mut app, &ctx, end, end + egui::vec2(65.0, 0.0));
    let end = app.sample_edits[&key].bend_end_cents;
    assert!(end > 0.0);
    let combo = v1141_popup_pt(&mut app, &ctx, "linear").expect("shared curve picker");
    click_pt(&mut app, &ctx, combo);
    frame(&mut app, &ctx, vec![]);
    let exp = v1141_popup_pt(&mut app, &ctx, "exp").expect("nested curve menu stays reachable");
    click_pt(&mut app, &ctx, exp);
    assert_eq!(app.sample_edits[&key].bend_shape, SeCurve::Exp);
    assert!(app.status.contains("bend shape \u{b7} exp"));
    assert!(v1141_popup_pt(&mut app, &ctx, "exp").is_some(), "bend popup stays open after choosing a curve");
    v1141_click_header(&mut app, &ctx, "Pitch bend");
    assert!(v1141_popup_pt(&mut app, &ctx, "start").is_none());
    se_value_pos(&mut app, &ctx, "start", &format!("{start:+.0}"));
    se_value_pos(&mut app, &ctx, "end", &format!("{end:+.0}"));
    let combo = se_value_pos(&mut app, &ctx, "curve", "exp");
    click_pt(&mut app, &ctx, combo);
    frame(&mut app, &ctx, vec![]);
    let linear = v1141_popup_pt(&mut app, &ctx, "linear").expect("editor offers Linear");
    click_pt(&mut app, &ctx, linear);
    assert_eq!(app.sample_edits[&key].bend_shape, SeCurve::Linear);
    let editor_end = se_value_pos(&mut app, &ctx, "end", &format!("{end:+.0}"));
    v63_drag(&mut app, &ctx, editor_end, editor_end + egui::vec2(48.0, 0.0));
    let updated_end = app.sample_edits[&key].bend_end_cents;
    assert!(updated_end > end);
    v1141_click_header(&mut app, &ctx, "Pitch bend");
    assert!(v1141_popup_pt(&mut app, &ctx, "linear").is_some());
    assert!(v1141_popup_pt(&mut app, &ctx, &format!("{updated_end:+.0}")).is_some());
}

#[test]
fn v1141_header_pitch_controls_retarget_without_carrying_popup_state() {
    let (mut app, ctx, _, first) = v1105_selected_sample("v1141pitch-retarget");
    v1141_header_tools(&mut app);
    let dir = std::path::Path::new(&first).parent().unwrap();
    v28_wav(dir, "v1141-second.wav");
    let other_path = dir.join("v1141-second.wav");
    let asset = app.ensure_asset(&other_path).expect("second recording") as u32;
    let second = other_path.to_string_lossy().into_owned();
    app.arr.insert(0, 0, Clip::new(asset, 16_000));
    let a = SampleEdit { pitch_cents: 100.0, bend_start_cents: 200.0, bend_end_cents: 300.0, bend_shape: SeCurve::Log, ..Default::default() };
    let b = SampleEdit { pitch_cents: -100.0, bend_start_cents: -200.0, bend_end_cents: -300.0, ..Default::default() };
    app.restore_sample_edits(&[(first.clone(), a.clone()), (second.clone(), b.clone())].into());
    assert!(v1141_header_pt(&mut app, &ctx, "+100").is_some());
    v1141_click_header(&mut app, &ctx, "Pitch bend");
    for label in ["+200", "+300", "log"] {
        assert!(v1141_popup_pt(&mut app, &ctx, label).is_some());
    }
    // Simulate selection changing while the popup has focus, rather than
    // relying on an outside click to close it before the target changes.
    app.select_one((0, 0, 1));
    assert!(v1141_header_pt(&mut app, &ctx, "-100").is_some());
    assert!(v1141_popup_pt(&mut app, &ctx, "start").is_none());
    v1141_click_header(&mut app, &ctx, "Pitch bend");
    for label in ["-200", "-300", "linear"] {
        assert!(v1141_popup_pt(&mut app, &ctx, label).is_some(), "second sample has {label}");
    }
    let end = v1141_popup_pt(&mut app, &ctx, "-300").unwrap();
    v63_drag(&mut app, &ctx, end, end - egui::vec2(40.0, 0.0));
    assert!(app.sample_edits[&second].bend_end_cents < b.bend_end_cents);
    assert_eq!(app.sample_edits[&first], a);
    app.select_one((0, 0, 0));
    assert!(v1141_header_pt(&mut app, &ctx, "+100").is_some());
    assert!(v1141_popup_pt(&mut app, &ctx, "start").is_none(), "returning does not resurrect the old popup");
}
