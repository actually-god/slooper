// Included by ui::tests. Drive the real editor and inspect its painted curve.
fn v1103_bend_trace(app: &mut App, ctx: &egui::Context) -> Vec<egui::Pos2> {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    let strip = app.se_geom.expect("sample editor paints").strip;
    let tone = crate::kit::legible(&ctx.style_of(ctx.theme()).visuals, crate::kit::ACCENT);
    let path = out.shapes.iter().find_map(|cs| match &cs.shape {
        egui::Shape::Path(p) if p.points.len() >= 3 && p.points[0].y > strip.max.y
            && p.stroke.color == egui::epaint::ColorMode::Solid(tone)
            && p.points.iter().all(|pt| cs.clip_rect.contains(*pt)) => Some(p.points.clone()),
        _ => None,
    }).expect("a visible pitch-offset trace below the waveform");
    drop(ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point));
    out.textures_delta.clear();
    path
}

#[test]
fn v1103_legacy_bend_opens_unchanged_then_curve_and_endpoint_update_preview() {
    let mut app = headless_app("v1103bend");
    let ctx = egui::Context::default();
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    let key = v63_open_editor(&mut app, &ctx, "v1103bend");
    let pristine = app.assets[0].data.clone();
    let mut json = serde_json::to_value(SampleEdit::default()).unwrap();
    assert!(json.get("bend_shape").is_none(), "use a legacy record without a shape field");
    json["bend_start_cents"] = serde_json::json!(-1200);
    json["bend_end_cents"] = serde_json::json!(1200);
    let legacy: SampleEdit = serde_json::from_value(json).unwrap();
    app.sample_edit_win = None;
    frame(&mut app, &ctx, vec![]);
    app.restore_sample_edits(&[(key.clone(), legacy.clone())].into());
    let linear_audio = app.assets[0].data.clone();
    app.sample_edit_win = Some(key.clone());
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    let linear = v1103_bend_trace(&mut app, &ctx);
    assert_eq!(app.sample_edits[&key], legacy);
    assert!(Arc::ptr_eq(&app.assets[0].data, &linear_audio), "opening never rebakes a legacy edit");
    assert!(linear[0].y > linear.last().unwrap().y);
    let mid = |path: &[egui::Pos2]| path[path.len() / 2].y;
    assert!((mid(&linear) - 0.5 * (linear[0].y + linear.last().unwrap().y)).abs() < 0.1);

    let combo = se_value_pos(&mut app, &ctx, "curve", "linear");
    click_pt(&mut app, &ctx, combo);
    let exp = galley_at_last(&mut app, &ctx, "exp").expect("curve menu exposes exp").center();
    click_pt(&mut app, &ctx, exp);
    assert_eq!(app.sample_edits[&key].bend_shape, SeCurve::Exp);
    assert!(app.status.contains("bend shape \u{b7} exp"), "status: {}", app.status);
    let curved = v1103_bend_trace(&mut app, &ctx);
    let relative_mid = |path: &[egui::Pos2]| mid(path) - path[0].y;
    assert!((relative_mid(&curved) - relative_mid(&linear)).abs() > 3.0);
    assert!(((curved.last().unwrap().y - curved[0].y) - (linear.last().unwrap().y - linear[0].y)).abs() < 0.1);
    assert_ne!(app.assets[0].data, linear_audio);

    let from = se_value_pos(&mut app, &ctx, "end", "+1200");
    v63_drag(&mut app, &ctx, from, from + egui::vec2(110.0, 0.0));
    let changed = v1103_bend_trace(&mut app, &ctx);
    assert!(changed.last().unwrap().y - changed[0].y < curved.last().unwrap().y - curved[0].y - 1.0);
    let ed = &app.sample_edits[&key];
    assert_eq!(ed.bend_start_cents, -1200.0);
    assert!(ed.bend_end_cents > 1200.0);
    assert_eq!(ed.bend_shape, SeCurve::Exp);
    assert_eq!(app.assets.len(), 1);
    assert_eq!(app.assets[0].path, std::path::PathBuf::from(&key));
    assert!(Arc::ptr_eq(&app.se_source[&key], &pristine));
    assert_eq!(app.assets[0].data.as_ref(), crate::sample_edit::render(&pristine, 48_000, ed).as_slice());
    assert!(!app.assets[0].dirty);
}

#[test]
fn v1103_pitch_controls_explain_zero_and_leave_waveform_inert() {
    let mut app = headless_app("v1103zero");
    let ctx = egui::Context::default();
    let key = v63_open_editor(&mut app, &ctx, "v1103zero");
    let (texts, dots) = v592_items(&mut app, &ctx, egui::vec2(1440.0, 853.0));
    let g = app.se_geom.expect("sample editor paints");
    for label in ["pitch", "Pitch bend", "start", "end", "curve", "Pitch offset (ct) · No bend", "Time"] {
        assert!(texts.iter().any(|(t, r, clip)| t == label && r.min.y > g.strip.max.y && clip.contains_rect(*r)), "missing/clipped {label:?}");
    }
    let pitch = se_value_pos(&mut app, &ctx, "pitch", "+0");
    assert!(texts.iter().any(|(t, r, clip)| (t == "ct" || t == "+0 ct") && (r.center().y - pitch.y).abs() < 4.0 && clip.contains_rect(*r)), "pitch displays units");
    // v1160: duration rings now stay visible at zero. Only their top-edge
    // centers are allowed here; a pitch/bend dot anywhere else is still a regression.
    let ring_r = crate::kit::SAMPLE_FADE_RING_R;
    // A panel under the floating editor (v1370: the rack magnifier) is not on
    // the waveform: the editor's own paint clips to at least the whole canvas.
    assert!(dots.iter().filter(|(c, _, clip)| g.rect.contains(*c) && clip.contains_rect(g.rect)).all(|(c, r, _)| {
        (c.y - (g.rect.min.y + ring_r)).abs() < 0.1
            && (*r == 4.5 || *r == ring_r)
            && ((c.x - (g.rect.min.x + ring_r)).abs() < 0.1
                || (c.x - (g.rect.max.x - ring_r)).abs() < 0.1)
    }), "only zero-length fade rings may paint on an unfaded waveform");
    let flat = v1103_bend_trace(&mut app, &ctx);
    assert!(flat.iter().all(|p| p.y == flat[0].y));
    // Press/drag at the former pitch line and both former bend dots.
    for x in [g.rect.center().x, g.rect.min.x + 18.0, g.rect.max.x - 18.0] {
        let from = egui::pos2(x, g.rect.center().y);
        v63_drag(&mut app, &ctx, from, from - egui::vec2(0.0, 45.0));
    }
    assert!(app.sample_edits.get(&key).is_none_or(|e| *e == SampleEdit::default()));
    app.sample_edits.insert(key, SampleEdit { bend_start_cents: 300.0, bend_end_cents: 300.0, ..Default::default() });
    assert!(galley_at_last(&mut app, &ctx, "Flat +300 ct").is_some(), "nonzero constant offset is labeled Flat without hover");
}
