// Find the millisecond field immediately to the right of its caption, in
// the click-sized frame. DragValue paints the number and unit separately.
fn v1147_loop_trim_field(app: &mut App, ctx: &egui::Context, caption: &str) -> (egui::Pos2, f32) {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    let labels: Vec<_> = out.shapes.iter().filter_map(|s| {
        let egui::epaint::Shape::Text(t) = &s.shape else { return None };
        let pos = t.pos + t.galley.rect.center().to_vec2();
        s.clip_rect.contains(pos).then_some((t.galley.text(), pos))
    }).collect();
    let i = labels.iter().rposition(|(text, _)| *text == caption);
    let field = i.and_then(|i| {
        let cap = labels[i].1;
        labels[i + 1..].windows(2).find_map(|pair| {
            let [(number, pos), (unit, _)] = [pair[0], pair[1]];
            if unit == " ms" && pos.x > cap.x && (pos.y - cap.y).abs() < 6.0 {
                Some((pos, number.parse::<f32>().ok()?))
            } else {
                None
            }
        })
    });
    drop(ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point));
    out.textures_delta.clear();
    field.unwrap_or_else(|| panic!("missing {caption} millisecond field"))
}

#[test]
fn v1147_sample_loop_tools_are_independent_shared_asset_edits() {
    let (mut app, ctx, asset, key) = v1105_selected_sample("v1147looptools");
    let tools = [
        ("Loop", "loop", "loop"),
        ("Seam curve", "loop-seam-curve", "seam curve \u{b7}"),
        ("Attack skip", "attack-skip", "attack skip"),
        ("Tail cut", "tail-cut", "tail cut"),
    ];
    let audio = app.assets[asset as usize].data.clone();
    let anchor = v1105_sample_anchor(&mut app, &ctx);
    v1105_secondary_click(&mut app, &ctx, anchor);
    // Completeness: all four choices are independently opt-in. Turning one
    // on must not enable any other control or change the asset.
    for (i, (name, _, _)) in tools.iter().enumerate() {
        assert!(app.sample_header_tools.len() == i, "enabled set before {name}");
        let row = label_center(&mut app, &ctx, name)
            .unwrap_or_else(|| panic!("missing {name} in the sample tools checklist"));
        click_pt(&mut app, &ctx, row);
        assert!(app.status.contains(&format!("{name} shown")), "{}", app.status);
        let expected: std::collections::BTreeSet<_> = tools[..=i].iter().map(|tool| tool.1.to_owned()).collect();
        assert_eq!(app.sample_header_tools, expected);
    }
    click_pt(&mut app, &ctx, anchor);
    frame(&mut app, &ctx, vec![]);
    assert!(!app.sample_edits.contains_key(&key));
    assert!(Arc::ptr_eq(&app.assets[asset as usize].data, &audio));

    // Trim and seam choices can be staged with Loop off, as in the editor.
    let (attack, value) = v1147_loop_trim_field(&mut app, &ctx, "attack skip");
    assert_eq!(value, 0.0);
    click_pt(&mut app, &ctx, attack);
    type_into_focused(&mut app, &ctx, "12");
    assert_eq!(app.sample_edits[&key].attack_offset_ms, 12.0);
    assert!(!app.sample_edits[&key].loop_on);
    assert!(app.status.contains("attack skip 12 ms"), "{}", app.status);
    v198_seam_pick(&mut app, &ctx, "sine", "exp in");
    assert_eq!(app.sample_edits[&key].loop_xf_curve, 3);
    assert!(app.status.contains("seam curve \u{b7} exp in"), "{}", app.status);
    let exp_in = v198_seam_mid_level(&mut app, &ctx);
    assert!(exp_in < 0.18, "header preview matches exp in: {exp_in}");

    let texts = v589_se_texts(&mut app, &ctx, egui::vec2(1440.0, 853.0));
    let sample = texts.iter().position(|(text, _)| text == "sample").expect("sample group");
    let toggle = texts[sample + 1..].iter().find(|(text, _)| text == "loop")
        .expect("header loop switch, not the transport loop").1.center();
    click_pt(&mut app, &ctx, toggle);
    assert!(app.sample_edits[&key].loop_on, "header loop at {toggle:?}: {}", app.status);
    assert!(app.status.contains("loop on"), "{}", app.status);
    // A sampler edit must not alter the arrangement clip's samples.
    assert_eq!(&*app.assets[asset as usize].data, &*audio);

    // Open the real editor for the same asset. It reads the header edits;
    // its own seam/tail/switch writes then feed the same record back.
    let edit = label_center(&mut app, &ctx, "Edit sample").expect("Edit sample next to tools");
    click_pt(&mut app, &ctx, edit);
    assert_eq!(app.sample_edit_win.as_deref(), Some(key.as_str()));
    for _ in 0..3 { frame(&mut app, &ctx, vec![]); }
    assert_eq!(v1147_loop_trim_field(&mut app, &ctx, "attack skip").1, 12.0);
    v198_seam_pick(&mut app, &ctx, "exp in", "exp out");
    assert_eq!(app.sample_edits[&key].loop_xf_curve, 4);
    let (tail, value) = v1147_loop_trim_field(&mut app, &ctx, "tail cut");
    assert_eq!(value, 0.0);
    click_pt(&mut app, &ctx, tail);
    // Release the first text edit's keys before repeating the gesture.
    for key in [egui::Key::Home, egui::Key::End, egui::Key::Enter] {
        frame(&mut app, &ctx, vec![key_up(key, egui::Modifiers::NONE)]);
    }
    type_into_focused(&mut app, &ctx, "8");
    assert_eq!(app.sample_edits[&key].tail_cut_ms, 8.0);
    assert!(app.status.contains("tail cut 8 ms"), "{}", app.status);
    let toggle = v589_se_texts(&mut app, &ctx, egui::vec2(1440.0, 853.0))
        .into_iter().rev().find(|(text, _)| text == "loop").expect("editor loop switch").1.center();
    click_pt(&mut app, &ctx, toggle);
    assert!(!app.sample_edits[&key].loop_on);
    assert!(app.status.contains("loop off"), "{}", app.status);
    app.sample_edit_win = None;
    frame(&mut app, &ctx, vec![]);
    assert_eq!(v1147_loop_trim_field(&mut app, &ctx, "tail cut").1, 8.0);
    let exp_out = v198_seam_mid_level(&mut app, &ctx);
    assert!(exp_out > 0.82, "header preview follows editor seam change: {exp_out}");

    let tail = v1147_loop_trim_field(&mut app, &ctx, "tail cut").0;
    v1105_secondary_click(&mut app, &ctx, tail);
    let row = label_center(&mut app, &ctx, "Tail cut").expect("RMB on value opens the toolbar picker");
    click_pt(&mut app, &ctx, row);
    assert!(label_center(&mut app, &ctx, "tail cut").is_none());
    assert_eq!(app.sample_edits[&key].tail_cut_ms, 8.0, "hiding a tool must not reset it");
    click_pt(&mut app, &ctx, anchor);
    app.sel_clips.clear();
    frame(&mut app, &ctx, vec![]);
    let texts = v589_se_texts(&mut app, &ctx, egui::vec2(1440.0, 853.0));
    assert!(!texts.iter().any(|(text, _)| text == "sample"), "sample group needs a selected audio clip");
    for (_, _, label) in &tools[1..] {
        assert!(!texts.iter().any(|(text, _)| text == label), "{label} needs a selected audio clip");
    }
}
