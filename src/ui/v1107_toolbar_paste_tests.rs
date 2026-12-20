fn v1107_toolbar_paste_icon(app: &mut App, ctx: &egui::Context) -> Option<(egui::Rect, bool)> {
    // The glyph has no galley. Aim at the actual accessible button, as the
    // Split pin does, and read its enabled state from that same node.
    let mut out = ctx.run_ui(egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    }, |ui| app.ui_root(ui));
    let tree = out.platform_output.accesskit_update.take().expect("accessibility enabled");
    let mut icons = tree.nodes.iter().filter(|(_, node)| {
        node.role() == egui::accesskit::Role::Button && node.label() == Some("Paste")
    });
    let icon = icons.next().map(|(_, node)| {
        let b = node.bounds().expect("Paste button bounds");
        let r = egui::Rect::from_min_max(
            egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32),
        );
        assert!((r.width() - r.height()).abs() < 0.1, "square Paste icon: {r:?}");
        assert!(out.shapes.iter().any(|cs| {
            matches!(&cs.shape, egui::epaint::Shape::LineSegment { points, .. }
                     if points.iter().all(|p| r.contains(*p) && cs.clip_rect.contains(*p)))
        }), "Paste glyph must paint inside its button and clip rect");
        (r, node.is_disabled())
    });
    assert!(icons.next().is_none(), "at most one accessible toolbar Paste button");
    out.textures_delta.clear();
    icon
}

fn v1107_toolbar_paste_open_picker(app: &mut App, ctx: &egui::Context) {
    let tools = painted_text_rect(ctx, app, "Tools").expect("Tools button painted");
    v1101_toolbar_click(app, ctx, tools.center(), egui::PointerButton::Primary);
    frame(app, ctx, vec![]);
}

fn v1107_toolbar_paste_toggle(app: &mut App, ctx: &egui::Context) {
    let row = painted_text_rect(ctx, app, "Paste").expect("Tools offers an independent Paste checkbox");
    v1101_toolbar_click(app, ctx, row.center(), egui::PointerButton::Primary);
}

#[test]
fn v1107_toolbar_paste_preserves_group_offsets() {
    let (mut app, ctx) = v1101_toolbar_app("v1107-group-paste");
    let asset = app.arr.tracks[0].lanes[0].clips[0].asset;
    app.arr.insert(1, 0, Clip::new(asset, 12_000));
    app.sel_clips.push((1, 0, 0));
    frame_keys(&mut app, &ctx, vec![egui::Event::Copy]);
    assert!(app.status.starts_with("copied 2 clip(s)"), "{}", app.status);
    app.last_click_track = Some(2);
    app.backend.engine.seek_to(144_000);

    v1107_toolbar_paste_open_picker(&mut app, &ctx);
    v1107_toolbar_paste_toggle(&mut app, &ctx);
    v1107_toolbar_paste_open_picker(&mut app, &ctx); // same Tools anchor closes the checklist
    let (icon, disabled) = v1107_toolbar_paste_icon(&mut app, &ctx).expect("Paste icon shown");
    assert!(!disabled, "a copied group makes Paste available");
    v1101_toolbar_click(&mut app, &ctx, icon.center(), egui::PointerButton::Primary);

    assert_eq!(app.sel_clips, vec![(2, 0, 0), (3, 0, 0)]);
    let pasted: Vec<_> = app.sel_clips.iter().map(|&(t, l, c)| {
        let clip = &app.arr.tracks[t].lanes[l].clips[c];
        (clip.asset, clip.pos)
    }).collect();
    assert_eq!(pasted, [(asset, 144_000), (asset, 156_000)]);
    assert_eq!(app.status, "pasted 2 clip(s) at the playhead · track 3");
}

#[test]
fn v1107_toolbar_paste_explains_empty_clipboard() {
    let (mut app, ctx) = v1101_toolbar_app("v1107-empty-paste");
    v1107_toolbar_paste_open_picker(&mut app, &ctx);
    v1107_toolbar_paste_toggle(&mut app, &ctx);
    v1107_toolbar_paste_open_picker(&mut app, &ctx); // close checklist before interacting with icon
    let (icon, disabled) = v1107_toolbar_paste_icon(&mut app, &ctx).expect("disabled Paste icon shown");
    assert!(disabled, "empty clipboard must disable Paste");
    let tips = hover_until_tip(&mut app, &ctx, icon.center(), &["clipboard is empty"]);
    assert!(tips.iter().any(|s| s.contains("clipboard is empty") && s.contains("copy")), "{tips:?}");
    let status = app.status.clone();
    v1101_toolbar_click(&mut app, &ctx, icon.center(), egui::PointerButton::Primary);
    assert_eq!(app.status, status, "disabled Paste does not dispatch an edit");
    assert_eq!(app.sel_clips, [(0, 0, 0)]);
    assert_eq!(app.arr.tracks.iter().flat_map(|t| &t.lanes).map(|l| l.clips.len()).sum::<usize>(), 1);
}

#[test]
fn v1107_toolbar_paste_picker_only_changes_visibility() {
    let (mut app, ctx) = v1101_toolbar_app("v1107-hide-paste");
    frame_keys(&mut app, &ctx, vec![egui::Event::Copy]);
    assert!(app.clipboard.is_some());
    assert!(v1107_toolbar_paste_icon(&mut app, &ctx).is_none(), "Paste is opt-in");
    v1107_toolbar_paste_open_picker(&mut app, &ctx);
    v1107_toolbar_paste_toggle(&mut app, &ctx);
    assert!(v1107_toolbar_paste_icon(&mut app, &ctx).is_some());
    assert_eq!(app.status, "Toolbar: Paste shown");
    v1107_toolbar_paste_toggle(&mut app, &ctx);
    assert!(v1107_toolbar_paste_icon(&mut app, &ctx).is_none());
    assert_eq!(app.status, "Toolbar: Paste hidden");
    assert!(v1101_split_icon(&mut app, &ctx, 1440.0).is_some(), "Split was not toggled");
    assert_eq!(app.arr.tracks[0].lanes.len(), 1, "the checklist did not paste");
    assert_eq!(app.arr.tracks[0].lanes[0].clips.len(), 1);
    assert_eq!(app.sel_clips, [(0, 0, 0)]);

    v1107_toolbar_paste_open_picker(&mut app, &ctx); // dismiss popup, then use the real winit Paste event
    app.last_click_track = Some(2);
    frame_keys(&mut app, &ctx, vec![egui::Event::Paste(String::new())]);
    assert_eq!(app.sel_clips, [(2, 0, 0)]);
    assert_eq!(app.arr.tracks[2].lanes[0].clips[0].pos, 48_000);
    assert_eq!(app.status, "pasted 1 clip(s) at the playhead · track 3");
}
