// v1256 (card t_5f574bb6): quantize is an icon on the piano roll's own toolbar.
fn v1256_quantize_icons(app: &mut App, ctx: &egui::Context) -> Vec<egui::Rect> {
    ctx.enable_accesskit();
    let mut out = ctx.run_ui(egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    }, |ui| app.ui_root(ui));
    let tree = out.platform_output.accesskit_update.take().expect("accessibility enabled");
    out.textures_delta.clear();
    tree.nodes
        .iter()
        .filter(|(_, n)| n.role() == egui::accesskit::Role::Button && n.label() == Some("Quantize notes"))
        .map(|(_, n)| {
            let b = n.bounds().expect("Quantize notes bounds");
            egui::Rect::from_min_max(egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32))
        })
        .collect()
}

fn v1256_quantize_icon(app: &mut App, ctx: &egui::Context) -> egui::Rect {
    let icons = v1256_quantize_icons(app, ctx);
    assert_eq!(icons.len(), 1, "one Quantize notes icon: {icons:?}");
    icons[0]
}

#[test]
fn v1256_quantize_is_a_roll_toolbar_icon_and_the_text_button_is_gone() {
    let (mut app, ctx) = v1101_toolbar_app("v1256-quantize");
    assert!(v1256_quantize_icons(&mut app, &ctx).is_empty(), "no roll: no roll tool");
    let (c, _) = v386_rig(&mut app, &ctx);
    let icon = v1256_quantize_icon(&mut app, &ctx);
    let (paint, ..) = v1120_paint_icon(&mut app, &ctx).expect("Paint notes shares the row");
    assert!((icon.center().y - paint.center().y).abs() < 1.0 && icon.left() >= paint.right(),
            "quantize {icon:?} follows paint {paint:?}");
    assert!(icon.bottom() <= c.top(), "above the canvas");
    // The arranger header keeps its own "quantize" grid caption; no text
    // inside the roll window may say it.
    let roll = app.piano_roll.as_ref().unwrap().win_rect.unwrap();
    assert!(galley_at_last(&mut app, &ctx, "quantize").is_none_or(|r| !roll.contains(r.center())),
            "old text button is gone");
    app.piano_roll.as_mut().unwrap().pat.notes = vec![crate::midipat::Note {
        ch: 0, note: 60, vel: 100, press: 0, start: 7, len: 100, bend: None,
    }];
    click_pt(&mut app, &ctx, icon.center());
    assert_eq!(app.status, format!("quantized 1 note(s) to {}", app.q_label()));
    let pat = &app.piano_roll.as_ref().unwrap().pat;
    assert_eq!(pat.notes[0].start, 0);
    assert_eq!(pat.len_ticks, pat.notes[0].len.max(PPQ as u32 / 4), "edit registered");
}

#[test]
fn v1256_quantize_is_listed_in_the_roll_picker_only() {
    let (mut app, ctx) = v1101_toolbar_app("v1256-picker");
    open_arranger_tool_picker(&mut app, &ctx);
    assert!(painted_text_rect(&ctx, &mut app, "Quantize notes").is_none(), "not an arranger tool");
    v377_press(&mut app, &ctx, egui::Key::Escape);
    let _ = v386_rig(&mut app, &ctx);
    let icon = v1256_quantize_icon(&mut app, &ctx);
    let row = v1120_row_tail(&app, icon);
    let toggle = |app: &mut App, ctx: &egui::Context| {
        v1120_open_roll_picker(app, ctx, row);
        let entry = painted_text_rect(ctx, app, "Quantize notes").expect("Quantize notes checklist row");
        click_pt(app, ctx, entry.center());
        v377_press(app, ctx, egui::Key::Escape);
        frame(app, ctx, vec![]);
    };
    toggle(&mut app, &ctx);
    assert_eq!(app.status, "Roll toolbar: Quantize notes hidden");
    assert!(v1256_quantize_icons(&mut app, &ctx).is_empty());
    assert_eq!(Config::load().roll_toolbar_visibility.get("quantize_notes"), Some(&false));
    toggle(&mut app, &ctx);
    assert_eq!(app.status, "Roll toolbar: Quantize notes shown");
    v1256_quantize_icon(&mut app, &ctx);
    assert!(Config::load().roll_toolbar_visibility.is_empty(), "default choice is not stored");
}
