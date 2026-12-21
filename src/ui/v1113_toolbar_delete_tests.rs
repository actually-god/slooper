fn v1113_delete_rig(tag: &str) -> (App, egui::Context, std::path::PathBuf, [Clip; 3]) {
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    clear_canvas(&mut app);
    frame(&mut app, &ctx, vec![]);
    for w in 0..win_count(&app) {
        set_visible(&mut app, w, false);
    }
    let path = app.rack[0].files[0].path.clone();
    let asset = app.ensure_asset(&path).expect("fixture WAV loads") as u32;
    let clips = [0, 48_000, 96_000].map(|pos| {
        let mut clip = Clip::new(asset, pos);
        clip.play_len = Some(24_000);
        app.arr.insert(0, 0, clip);
        clip
    });
    frame_keys(&mut app, &ctx, vec![]);
    (app, ctx, path, clips)
}

// A vector icon has no galley; use the painted frame's accessible bounds.
fn v1113_delete_icon(app: &mut App, ctx: &egui::Context) -> Option<(egui::Rect, bool, Option<String>)> {
    let mut out = ctx.run_ui(egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    }, |ui| app.ui_root(ui));
    let tree = out.platform_output.accesskit_update.take().expect("accessibility enabled");
    let mut icons = tree.nodes.iter().filter(|(_, node)| {
        node.role() == egui::accesskit::Role::Button && node.label() == Some("Delete")
    });
    let result = icons.next().map(|(_, node)| {
        let b = node.bounds().expect("Delete button bounds");
        let rect = egui::Rect::from_min_max(
            egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32),
        );
        assert!((rect.width() - rect.height()).abs() < 0.1, "square bounds: {rect:?}");
        assert!(out.shapes.iter().any(|cs| {
            matches!(&cs.shape, egui::epaint::Shape::LineSegment { points, .. }
                     if points.iter().all(|p| rect.contains(*p) && cs.clip_rect.contains(*p)))
        }), "Delete glyph is painted with vector strokes");
        (rect, node.is_disabled(), node.keyboard_shortcut().map(str::to_owned))
    });
    assert!(icons.next().is_none(), "one accessible Delete button");
    out.textures_delta.clear();
    result
}

fn v1113_open_tools(app: &mut App, ctx: &egui::Context) {
    let tools = label_center(app, ctx, "Tools").expect("Tools button");
    v1101_toolbar_click(app, ctx, tools, egui::PointerButton::Primary);
    frame(app, ctx, vec![]);
}

fn v1113_toggle_delete(app: &mut App, ctx: &egui::Context) {
    let row = label_center(app, ctx, "Delete").expect("Delete has its own Tools checkbox");
    v1101_toolbar_click(app, ctx, row, egui::PointerButton::Primary);
}

#[test]
fn v1113_toolbar_delete_is_selection_only_and_undoable() {
    let (mut app, ctx, path, clips) = v1113_delete_rig("v1113-delete");
    let source = std::fs::read(&path).expect("source WAV");
    let asset_count = app.assets.len();
    v1113_open_tools(&mut app, &ctx);
    v1113_toggle_delete(&mut app, &ctx);
    v1113_open_tools(&mut app, &ctx); // Toggle Tools closed.

    let (icon, disabled, key) = v1113_delete_icon(&mut app, &ctx).expect("Delete is visible");
    assert!(disabled, "no selected clips");
    assert_eq!(key.as_deref(), Some("Delete"));
    let tips = hover_until_tip(&mut app, &ctx, icon.center(), &["Select arranger clips first"]);
    assert!(tips.iter().any(|tip| tip.contains("Select arranger clips first")), "disabled hover: {tips:?}");
    v1101_toolbar_click(&mut app, &ctx, icon.center(), egui::PointerButton::Primary);
    assert_eq!(app.arr.tracks[0].lanes[0].clips.as_slice(), &clips);
    assert!(app.sel_clips.is_empty());

    // The first placement of the same asset is unselected and is the last
    // clip hovered before the toolbar press. Only the other two may go.
    app.select_range(vec![(0, 0, 1), (0, 0, 2)]);
    let name = app.assets[clips[0].asset as usize].name.clone();
    let clip_label = label_center(&mut app, &ctx, &name).expect("first clip label");
    frame(&mut app, &ctx, vec![moved(clip_label)]);
    let (icon, disabled, _) = v1113_delete_icon(&mut app, &ctx).expect("Delete stays visible");
    assert!(!disabled, "selected clips enable Delete");
    v1101_toolbar_click(&mut app, &ctx, icon.center(), egui::PointerButton::Primary);
    assert_eq!(app.arr.tracks[0].lanes[0].clips.as_slice(), &clips[..1]);
    assert!(app.sel_clips.is_empty());
    assert_eq!(app.status, "2 clip(s) removed (assets stay in the rack)");
    assert_eq!(app.assets.len(), asset_count);
    assert!(app.rack[0].files.iter().any(|f| f.path == path));
    assert_eq!(std::fs::read(&path).expect("source WAV retained"), source);

    v377_combo(&mut app, &ctx, egui::Key::Z, false);
    assert_eq!(app.arr.tracks[0].lanes[0].clips.as_slice(), &clips, "undo restores both placements");
}

#[test]
fn v1113_toolbar_delete_visibility_is_independent() {
    let (mut app, ctx, _, clips) = v1113_delete_rig("v1113-delete-picker");
    app.select_one((0, 0, 0));
    assert!(v1113_delete_icon(&mut app, &ctx).is_none(), "Delete is opt-in");
    v1113_open_tools(&mut app, &ctx);
    for (visible, echo) in [(true, "shown"), (false, "hidden")] {
        v1113_toggle_delete(&mut app, &ctx);
        assert!(app.status.ends_with(&format!("Delete {echo}")), "visibility echo: {}", app.status);
        assert_eq!(v1113_delete_icon(&mut app, &ctx).is_some(), visible);
        assert!(v1101_split_icon(&mut app, &ctx, 1440.0).is_some(), "Split unaffected");
        assert_eq!(app.sel_clips, vec![(0, 0, 0)], "picker preserves selection");
        assert_eq!(app.arr.tracks[0].lanes[0].clips.as_slice(), &clips, "picker never deletes");
    }
    v1113_open_tools(&mut app, &ctx); // Close without clearing selection.
    v377_press(&mut app, &ctx, egui::Key::Delete);
    assert_eq!(app.arr.tracks[0].lanes[0].clips.as_slice(), &clips[1..], "keyboard route still works");
}
