// v1131 (card t_624dfc7d): opt-in "Place asset" toolbar icon. Real frame()
// clicks on the accessible button; the picker row is clicked by painted text.
fn v1131_icon(app: &mut App, ctx: &egui::Context) -> Option<(egui::Rect, bool, bool, bool)> {
    let mut out = ctx.run_ui(egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    }, |ui| app.ui_root(ui));
    let tree = out.platform_output.accesskit_update.take().expect("accessibility enabled");
    let mut icons = tree.nodes.iter().filter(|(_, node)| {
        node.role() == egui::accesskit::Role::Button && node.label() == Some("Place asset")
    });
    let found = icons.next().map(|(_, node)| {
        let b = node.bounds().expect("Place asset bounds");
        let rect = egui::Rect::from_min_max(
            egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32),
        );
        let vector = out.shapes.iter().any(|cs| {
            matches!(&cs.shape, egui::epaint::Shape::LineSegment { points, .. }
                     if points.iter().all(|p| rect.contains(*p) && cs.clip_rect.contains(*p)))
        });
        let square = (rect.width() - rect.height()).abs() < 0.1;
        (rect, node.is_disabled(), vector, square)
    });
    assert!(icons.next().is_none(), "one accessible Place asset button");
    out.textures_delta.clear();
    found
}

fn v1131_toggle_picker(app: &mut App, ctx: &egui::Context) {
    let tools = painted_text_rect(ctx, app, "Tools").expect("Tools button");
    click_pt(app, ctx, tools.center());
    frame(app, ctx, vec![]);
    let row = painted_text_rect(ctx, app, "Place asset").expect("Tools has a Place asset row");
    click_pt(app, ctx, row.center());
    frame(app, ctx, vec![]);
    click_pt(app, ctx, tools.center()); // close without Escape
    frame(app, ctx, vec![]);
}

#[test]
fn v1131_toolbar_place_asset_places_at_playhead_keeps_clipboard_one_undo() {
    let (mut app, ctx) = v1101_toolbar_app("v1131-place");
    assert!(v1131_icon(&mut app, &ctx).is_none(), "Place asset starts hidden");
    v1131_toggle_picker(&mut app, &ctx);
    assert_eq!(app.status, "Toolbar: Place asset shown");
    let (icon, disabled, vector, square) = v1131_icon(&mut app, &ctx).expect("shown");
    assert!(disabled, "no rack selection disables, not hides");
    assert!(vector && square, "square vector icon: {icon:?}");
    click_pt(&mut app, &ctx, icon.center());
    assert_eq!(app.arr.tracks[0].lanes[0].clips.len(), 1, "disabled click places nothing");

    // Seed the clipboard with the original clip, then pick a different
    // asset by clicking the rack row. The still-selected clip must not win.
    let original = app.arr.tracks[0].lanes[0].clips[0];
    let baseline = app.arr.clone();
    frame_keys(&mut app, &ctx, vec![egui::Event::Copy]);
    assert_eq!(app.clipboard.as_ref().unwrap().items[0].asset, original.asset);
    app.show_rack = true;
    frame(&mut app, &ctx, vec![]);
    let kick = painted_text_rect(&ctx, &mut app, "kick").expect("rack row for kick");
    click_pt(&mut app, &ctx, kick.center());
    let asset = app.sel_asset.expect("click selects the rack asset");
    assert_eq!(app.assets[asset].name, "kick");
    assert_ne!(asset as u32, original.asset);
    app.last_click_track = Some(0);
    app.selected = 1; // last clicked track must take priority
    app.backend.engine.seek_to(48_000); // inside the occupied clip
    let (icon, disabled, _, _) = v1131_icon(&mut app, &ctx).expect("still shown");
    assert!(!disabled, "an audio asset enables the icon");
    click_pt(&mut app, &ctx, icon.center());

    let t0 = &app.arr.tracks[0];
    assert_eq!(t0.lanes[0].clips, [original], "original clip remains in place");
    assert_eq!(t0.lanes[1].clips, [app.new_clip(asset as u32, 48_000)]);
    assert_eq!(app.sel_clips, [(0, 1, 0)], "selection follows the new clip");
    assert_eq!(app.sel_anchor, Some((0, 1, 0)));
    assert_eq!(app.status, "placed \u{201c}kick\u{201d} at the playhead \u{b7} track 1");

    v377_combo(&mut app, &ctx, egui::Key::Z, false);
    assert_eq!(app.arr, baseline, "one Ctrl+Z removes the placement");
    app.backend.engine.seek_to(192_000);
    frame_keys(&mut app, &ctx, vec![egui::Event::Paste(String::new())]);
    assert_eq!(app.arr.tracks[0].lanes[0].clips[1], Clip { pos: 192_000, ..original },
               "paste still uses the original clipboard clip");

}

#[test]
fn v1131_toolbar_place_asset_gating_and_hidden_keys_still_work() {
    let (mut app, ctx) = v1101_toolbar_app("v1131-gate");
    v1131_toggle_picker(&mut app, &ctx);
    app.sel_clips.clear();
    // Automation selection is not placeable.
    let id = app.assets.len() as u32;
    app.assets.push(crate::assets::Asset::automation_asset(
        id, "auto-x".into(), std::path::PathBuf::new(),
        std::sync::Arc::new(crate::automation::Automation {
            target: "t1.vol".into(), len_samples: 48_000, nodes: Vec::new(),
        }), false,
    ));
    app.sel_asset = Some(id as usize);
    let (icon, disabled, _, _) = v1131_icon(&mut app, &ctx).expect("shown");
    assert!(disabled, "automation asset disables the icon");
    let tips = hover_until_tip(&mut app, &ctx, icon.center(), &["Select an asset in the rack first"]);
    assert!(tips.iter().any(|s| s.contains("Select an asset in the rack first")), "{tips:?}");
    click_pt(&mut app, &ctx, icon.center());
    assert_eq!(n_clips(&app), 1, "automation click places nothing");
    app.sel_asset = Some(9_999);
    assert!(v1131_icon(&mut app, &ctx).expect("shown").1, "stale rack index");
    let id = app.assets.len() as u32;
    app.assets.push(crate::assets::Asset::audio(id, "empty".into(), Default::default(), Arc::from([]), false));
    app.sel_asset = Some(id as usize);
    assert!(v1131_icon(&mut app, &ctx).expect("shown").1, "zero-length audio");
    let id = app.assets.len() as u32;
    app.assets.push(crate::assets::Asset::midi(id, "midi".into(), Default::default(), Arc::new(Pattern::new(120)), false));
    app.sel_asset = Some(id as usize);
    assert!(!v1131_icon(&mut app, &ctx).expect("shown").1, "valid MIDI");

    // Hide the icon: Ctrl+C (asset fallback) / Ctrl+V still place.
    v1131_toggle_picker(&mut app, &ctx);
    assert_eq!(app.status, "Toolbar: Place asset hidden");
    assert!(v1131_icon(&mut app, &ctx).is_none());
    assert!(v1101_split_icon(&mut app, &ctx, 1440.0).is_some(), "Split stays visible");
    let asset = app.arr.tracks[0].lanes[0].clips[0].asset;
    app.sel_asset = Some(asset as usize);
    app.last_click_track = Some(1);
    let ctx2 = egui::Context::default();
    frame_keys(&mut app, &ctx2, vec![egui::Event::Copy]);
    assert!(app.clipboard.is_some(), "Ctrl+C asset fallback still fills the clipboard");
    app.backend.engine.seek_to(24_000);
    frame_keys(&mut app, &ctx2, vec![egui::Event::Paste(String::new())]);
    assert_eq!(app.arr.tracks[1].lanes[0].clips[0].pos, 24_000, "{}", app.status);
    // The real rack drag gesture remains available after hiding Place asset.
    app.show_rack = true;
    frame(&mut app, &ctx2, vec![]);
    let kick = painted_text_rect(&ctx2, &mut app, "kick").expect("rack row for kick").center();
    let lane = v330_lane_rect(&app, 2, 0).center();
    frame(&mut app, &ctx2, vec![moved(kick), btn(kick, egui::PointerButton::Primary, true)]);
    frame(&mut app, &ctx2, vec![moved(kick + egui::vec2(10.0, 0.0))]);
    frame(&mut app, &ctx2, vec![moved(lane)]);
    assert!(egui::DragAndDrop::has_payload_of_type::<usize>(&ctx2), "drag carries rack asset");
    frame(&mut app, &ctx2, vec![btn(lane, egui::PointerButton::Primary, false)]);
    assert_eq!(app.arr.tracks[2].lanes[0].clips.len(), 1, "hidden icon does not affect rack drag");
}
