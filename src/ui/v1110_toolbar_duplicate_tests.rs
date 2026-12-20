// Square icons have no text galley. Aim at the accessible button bounds;
// the Tools picker below uses painted text for its click targets.
fn v1110_duplicate_icon(app: &mut App, ctx: &egui::Context) -> Option<(egui::Rect, bool, bool, Option<String>)> {
    let mut out = ctx.run_ui(egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    }, |ui| app.ui_root(ui));
    let tree = out.platform_output.accesskit_update.take().expect("accessibility enabled");
    let mut icons = tree.nodes.iter().filter(|(_, node)| {
        node.role() == egui::accesskit::Role::Button && node.label() == Some("Duplicate")
    });
    let found = icons.next().map(|(_, node)| {
        let b = node.bounds().expect("Duplicate button bounds");
        let rect = egui::Rect::from_min_max(
            egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32),
        );
        let vector = out.shapes.iter().any(|cs| {
            matches!(&cs.shape, egui::epaint::Shape::LineSegment { points, .. }
                     if points.iter().all(|p| rect.contains(*p) && cs.clip_rect.contains(*p)))
        });
        (rect, node.is_disabled(), vector, node.keyboard_shortcut().map(str::to_owned))
    });
    assert!(icons.next().is_none(), "one accessible Duplicate button");
    out.textures_delta.clear();
    found
}

fn v1110_pick_duplicate(app: &mut App, ctx: &egui::Context) {
    let row = painted_text_rect(ctx, app, "Duplicate").expect("Tools has a Duplicate checklist row");
    click_pt(app, ctx, row.center());
    frame(app, ctx, vec![]);
}

#[test]
fn v1110_toolbar_duplicate_preserves_originals_properties_and_clipboard() {
    let (mut app, ctx) = v1101_toolbar_app("v1110-duplicate");
    let (t, lane) = (0, 0);
    let asset = app.arr.tracks[t].lanes[lane].clips[0].asset;
    let first = Clip {
        cut: 133, pre_pad: 91, play_len: Some(4_000), gain: 0.6, fade_in: 61,
        fade_out: 71, color: Some(2), follow: crate::tempo::Follow::Rhythm,
        ..Clip::new(asset, 0)
    };
    let second = Clip { pos: 12_000, gain: 0.8, color: Some(3), ..first };
    app.arr.tracks[t].lanes[lane].clips[0] = first;
    app.arr.insert(t, lane, second);
    app.sel_clips = vec![(t, lane, 0), (t, lane, 1)];
    app.last_click_track = Some(1);
    let n_assets = app.assets.len();

    let tools = painted_text_rect(&ctx, &mut app, "Tools").expect("Tools button");
    click_pt(&mut app, &ctx, tools.center());
    frame(&mut app, &ctx, vec![]);
    v1110_pick_duplicate(&mut app, &ctx);
    // Close the checklist without Escape (which deliberately clears selection).
    click_pt(&mut app, &ctx, tools.center());
    frame(&mut app, &ctx, vec![]);
    let (icon, disabled, vector, key) = v1110_duplicate_icon(&mut app, &ctx).expect("Duplicate shown");
    assert!(!disabled && vector && (icon.width() - icon.height()).abs() < 0.1, "enabled square vector icon: {icon:?}");
    assert_eq!(key.as_deref(), Some("Ctrl+D"));
    click_pt(&mut app, &ctx, icon.center());

    let placed = [Clip { pos: 48_000, ..first }, Clip { pos: 60_000, ..second }];
    assert_eq!(app.arr.tracks[t].lanes[lane].clips, [first, second]);
    assert_eq!(app.arr.tracks[1].lanes[0].clips, placed);
    assert_eq!(app.sel_clips, [(1, 0, 0), (1, 0, 1)]);
    assert_eq!(app.assets.len(), n_assets, "no new source assets");
    assert_eq!(app.status, "pasted 2 clip(s) at the playhead · track 2");

    app.backend.engine.seek_to(96_000);
    frame_keys(&mut app, &ctx, vec![egui::Event::Paste(String::new())]);
    assert_eq!(app.arr.tracks[1].lanes[0].clips[2..], [
        Clip { pos: 96_000, ..first }, Clip { pos: 108_000, ..second },
    ], "Duplicate leaves the copied group available to the ordinary Paste route");
}

#[test]
fn v1110_toolbar_duplicate_visibility_is_independent_of_command_availability() {
    let (mut app, ctx) = v1101_toolbar_app("v1110-picker");
    app.sel_clips.clear();
    assert!(v1110_duplicate_icon(&mut app, &ctx).is_none(), "Duplicate starts hidden");
    let tools = painted_text_rect(&ctx, &mut app, "Tools").expect("Tools button");
    click_pt(&mut app, &ctx, tools.center());
    frame(&mut app, &ctx, vec![]);
    v1110_pick_duplicate(&mut app, &ctx);
    assert_eq!(app.status, "Toolbar: Duplicate shown");
    click_pt(&mut app, &ctx, tools.center());
    frame(&mut app, &ctx, vec![]);
    let (icon, disabled, _, _) = v1110_duplicate_icon(&mut app, &ctx).expect("visible with no selection");
    assert!(disabled, "no selection disables the button, not the picker");
    let tips = hover_until_tip(&mut app, &ctx, icon.center(), &["Select clips first"]);
    assert!(tips.iter().any(|s| s.contains("Select clips first")), "disabled hover gives a reason: {tips:?}");
    click_pt(&mut app, &ctx, icon.center());
    assert_eq!(app.status, "Toolbar: Duplicate shown", "disabled click does not run Duplicate");

    v1101_toolbar_click(&mut app, &ctx, icon.center(), egui::PointerButton::Secondary);
    frame(&mut app, &ctx, vec![]);
    assert!(painted_text_rect(&ctx, &mut app, "Duplicate").is_some(), "disabled icon still opens Tools");
    app.select_one((0, 0, 0));
    assert!(!v1110_duplicate_icon(&mut app, &ctx).expect("still visible").1);
    v1110_pick_duplicate(&mut app, &ctx);
    assert_eq!(app.status, "Toolbar: Duplicate hidden");
    assert!(v1110_duplicate_icon(&mut app, &ctx).is_none());
    assert!(v1101_split_icon(&mut app, &ctx, 1440.0).is_some(), "Split visibility is independent");
    assert_eq!(app.arr.tracks[0].lanes[0].clips.len(), 1);
    assert_eq!(app.sel_clips, [(0, 0, 0)]);
    assert!(app.clipboard.is_none(), "show/hide does not run Duplicate");

    let ctx = egui::Context::default(); // clear only the temporary picker focus
    v630_combo(&mut app, &ctx, egui::Key::D, None);
    assert_eq!(app.arr.tracks[0].lanes[1].clips[0].pos, 48_000,
               "Ctrl+D still places an overlapping copy on a free lane: {}", app.status);
}
