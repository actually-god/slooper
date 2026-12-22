// A vector-only button has no galley. Use its painted strokes and real
// accessibility node, not a guessed position or production-only hook.
fn v1111_merge_icon(
    app: &mut App, ctx: &egui::Context, width: f32,
) -> Option<(egui::Rect, bool)> {
    let mut out = ctx.run_ui(egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    }, |ui| app.ui_root(ui));
    let tree = out.platform_output.accesskit_update.take().expect("accessibility enabled");
    let mut icons = tree.nodes.iter().filter(|(_, node)| {
        node.role() == egui::accesskit::Role::Button && node.label() == Some("Merge")
    });
    let result = icons.next().map(|(_, node)| {
        let b = node.bounds().expect("Merge button bounds");
        let rect = egui::Rect::from_min_max(
            egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32),
        );
        assert!((rect.width() - rect.height()).abs() < 0.1 && rect.right() < width
            && rect.bottom() <= app.grid_anchor, "square Merge stays above the grid: {rect:?}");
        assert!(out.shapes.iter().any(|cs| {
            matches!(&cs.shape, egui::epaint::Shape::LineSegment { points, .. }
                     if points.iter().all(|p| rect.contains(*p) && cs.clip_rect.contains(*p)))
        }), "Merge paints a visible vector glyph");
        assert_eq!(node.keyboard_shortcut(), Some("Ctrl+M"));
        (rect, node.is_disabled())
    });
    assert!(icons.next().is_none(), "one accessible Merge button");
    out.textures_delta.clear();
    result
}

fn v1111_toggle_merge(app: &mut App, ctx: &egui::Context) {
    let row = painted_text_rect(ctx, app, "Merge").expect("Tools has a Merge checklist item");
    click_pt(app, ctx, row.center());
}

fn v1111_open_tools(app: &mut App, ctx: &egui::Context) -> egui::Pos2 {
    let p = painted_text_rect(ctx, app, "Tools").expect("Tools trigger").center();
    click_pt(app, ctx, p);
    frame(app, ctx, vec![]);
    p
}

fn v1111_add_audio_clip(app: &mut App) {
    let id = app.assets.len() as u32;
    app.assets.push(crate::assets::Asset::audio(
        id, "merge-tail".into(), std::path::PathBuf::new(), vec![0.5; 48_000].into(), false,
    ));
    app.arr.insert(0, 0, Clip::new(id, 120_000));
    app.sel_clips = vec![(0, 0, 0), (0, 0, 1)];
}

#[test]
fn v1111_toolbar_merge_matches_the_clip_context_action() {
    let mut menu_result = None;
    for use_toolbar in [false, true] {
        let (mut app, ctx) = v1101_toolbar_app("v1111-merge-route");
        v1111_add_audio_clip(&mut app);
        let before = app.assets.len();
        if use_toolbar {
            let tools = v1111_open_tools(&mut app, &ctx);
            v1111_toggle_merge(&mut app, &ctx);
            click_pt(&mut app, &ctx, tools);
            let (rect, disabled) = v1111_merge_icon(&mut app, &ctx, 1440.0).expect("Merge icon shown");
            assert!(!disabled, "two audio clips can merge");
            click_pt(&mut app, &ctx, rect.center());
        } else {
            let clip = painted_text_rect(&ctx, &mut app, "split-test").expect("first clip galley");
            v1101_toolbar_click(&mut app, &ctx, clip.center(), egui::PointerButton::Secondary);
            let merge = painted_text_rect(&ctx, &mut app, "Merge into one asset").expect("clip context entry");
            click_pt(&mut app, &ctx, merge.center());
        }
        assert_eq!(app.assets.len(), before + 1, "merge creates one asset: {}", app.status);
        let clips = &app.arr.tracks[0].lanes[0].clips;
        assert_eq!(clips.len(), 1, "both originals are replaced");
        assert_eq!((clips[0].asset as usize, clips[0].pos), (before, 0));
        assert_eq!(app.sel_clips, vec![(0, 0, 0)]);
        let merged = &app.assets[before];
        assert!(merged.pattern.is_none());
        assert_eq!(merged.data.len(), 168_000);
        assert_eq!((merged.data[1], merged.data[100_000], merged.data[120_001]), (0.25, 0.0, 0.5));
        assert!(app.status.starts_with("merged 2 clips"), "{}", app.status);
        let result = (merged.name.clone(), merged.data.clone(), app.status.clone());
        if use_toolbar {
            assert_eq!(Some(result), menu_result, "toolbar and context menu create the same asset and status");
        } else {
            menu_result = Some(result);
        }
    }
}

#[test]
fn v1111_toolbar_merge_explains_invalid_selections() {
    let (mut app, ctx) = v1101_toolbar_app("v1111-merge-disabled");
    let tools = v1111_open_tools(&mut app, &ctx);
    v1111_toggle_merge(&mut app, &ctx);
    click_pt(&mut app, &ctx, tools);
    let a = app.arr.tracks[0].lanes[0].clips[0].asset;
    let midi = app.assets.len() as u32;
    app.assets.push(crate::assets::Asset::midi(
        midi, "merge-midi".into(), std::path::PathBuf::new(), Arc::new(crate::midipat::Pattern::new(120)), false,
    ));
    let auto = app.assets.len() as u32;
    app.assets.push(crate::assets::Asset::automation_asset(
        auto, "merge-automation".into(), std::path::PathBuf::new(),
        Arc::new(crate::automation::Automation { target: "vol".into(), len_samples: 48_000, nodes: vec![] }), false,
    ));
    let before = app.assets.len();
    for (case, expected) in [
        "select two or more clips",
        "clips must all be audio or all MIDI",
        "automation clips cannot be merged",
        "the selection is empty or absurdly long",
    ].into_iter().enumerate() {
        match case {
            1 => {
                app.arr.insert(0, 0, Clip::new(midi, 120_000));
                app.sel_clips.push((0, 0, 1));
            }
            2 => app.arr.tracks[0].lanes[0].clips[1].asset = auto,
            3 => {
                let tail = &mut app.arr.tracks[0].lanes[0].clips[1];
                tail.asset = a;
                tail.play_len = Some(1 << 31);
            }
            _ => {}
        }
        let (rect, disabled) = v1111_merge_icon(&mut app, &ctx, 1440.0).expect("Merge shown even when disabled");
        assert!(disabled, "Merge unavailable: {expected}");
        // egui suppresses tooltips until pointer movement is at least 100 ms
        // newer than the previous click. Move away, then approach again.
        frame(&mut app, &ctx, vec![moved(egui::pos2(20.0, 18.0))]);
        for _ in 0..10 {
            frame(&mut app, &ctx, vec![]);
        }
        let tips = hover_until_tip(&mut app, &ctx, rect.center(), &[expected]);
        assert!(tips.iter().any(|s| s.contains(expected)), "hover explains {expected}: {tips:?}");
        let selection = app.sel_clips.clone();
        let status = app.status.clone();
        click_pt(&mut app, &ctx, rect.center());
        assert_eq!(app.assets.len(), before);
        assert_eq!(app.arr.tracks[0].lanes[0].clips.len(), selection.len());
        assert_eq!(app.sel_clips, selection);
        assert_eq!(app.status, status, "disabled click does not dispatch the handler");
    }
    let (disabled, _) = v1111_merge_icon(&mut app, &ctx, 1440.0).unwrap();
    v1101_toolbar_click(&mut app, &ctx, disabled.center(), egui::PointerButton::Secondary);
    assert!(painted_text_rect(&ctx, &mut app, "Merge").is_some(), "disabled icon can still open Tools");
    click_pt(&mut app, &ctx, tools);
    app.arr.tracks[0].lanes[0].clips[1].play_len = None;
    assert!(!v1111_merge_icon(&mut app, &ctx, 1440.0).unwrap().1, "eligibility follows the live selection");
}

#[test]
fn v1111_toolbar_merge_picker_only_changes_visibility() {
    let (mut app, ctx) = v1101_toolbar_app("v1111-merge-picker");
    v1111_add_audio_clip(&mut app);
    let before = app.assets.len();
    let selection = app.sel_clips.clone();
    assert!(v1111_merge_icon(&mut app, &ctx, 1440.0).is_none(), "Merge starts hidden");
    let tools = v1111_open_tools(&mut app, &ctx);
    v1111_toggle_merge(&mut app, &ctx);
    assert_eq!(app.status, "Toolbar: Merge shown");
    assert!(v1111_merge_icon(&mut app, &ctx, 1440.0).is_some());
    assert!(v1101_split_icon(&mut app, &ctx, 1440.0).is_some(), "showing Merge leaves Split visible");
    v1111_toggle_merge(&mut app, &ctx);
    assert_eq!(app.status, "Toolbar: Merge hidden");
    assert!(v1111_merge_icon(&mut app, &ctx, 1440.0).is_none());
    assert!(v1101_split_icon(&mut app, &ctx, 1440.0).is_some(), "hiding Merge leaves Split visible");
    assert_eq!(app.assets.len(), before);
    assert_eq!(app.sel_clips, selection);
    assert_eq!(app.arr.tracks[0].lanes[0].clips.len(), 2);
    click_pt(&mut app, &ctx, tools);
    let mods = egui::Modifiers::COMMAND;
    frame_keys(&mut app, &ctx, vec![
        egui::Event::ModifiersChanged(mods), key_ev(egui::Key::M, mods), key_up(egui::Key::M, mods),
    ]);
    assert_eq!(app.assets.len(), before + 1, "Ctrl+M still merges when hidden: {}", app.status);
    assert_eq!(app.arr.tracks[0].lanes[0].clips.len(), 1);
}

#[test]
fn v1111_toolbar_merge_stays_reachable_at_narrow_width() {
    let (mut app, ctx) = v1101_toolbar_app("v1111-merge-narrow");
    let tools = v1111_open_tools(&mut app, &ctx);
    v1111_toggle_merge(&mut app, &ctx);
    click_pt(&mut app, &ctx, tools);
    for width in [1440.0, 1310.0, 1280.0, 780.0] {
        let (rect, _) = v1111_merge_icon(&mut app, &ctx, width).expect("Merge stays visible");
        let (split, _, _) = v1101_split_icon(&mut app, &ctx, width).expect("Split stays visible");
        assert!(!rect.intersects(split), "Merge and Split do not overlap at {width} px");
    }
}
