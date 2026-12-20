// v1107 (card t_7c67b2ba): the Copy toolbar icon runs App::clipboard_copy.
fn v1107_icon(app: &mut App, ctx: &egui::Context, name: &str) -> Option<(egui::Rect, Option<String>, bool)> {
    let mut out = ctx.run_ui(egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    }, |ui| app.ui_root(ui));
    let tree = out.platform_output.accesskit_update.take().expect("accessibility enabled");
    let found = tree.nodes.iter().find(|(_, n)| {
        n.role() == egui::accesskit::Role::Button && n.label() == Some(name)
    }).map(|(_, node)| {
        let b = node.bounds().expect("icon bounds");
        let rect = egui::Rect::from_min_max(
            egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32),
        );
        let vector = out.shapes.iter().any(|cs| {
            matches!(&cs.shape, egui::epaint::Shape::Rect(r)
                     if rect.contains_rect(r.rect.expand(0.5)) && !r.stroke.is_empty())
        });
        (rect, node.keyboard_shortcut().map(str::to_owned), vector)
    });
    out.textures_delta.clear();
    found
}

fn v1107_app(tag: &str) -> (App, egui::Context) {
    let (mut app, ctx) = v1101_toolbar_app(tag);
    // Copy is opt-in: enable it the way the picker stores it.
    app.main_toolbar_visibility.insert("copy".to_owned(), true);
    // A second clip on track 1, 1000 samples right of the first.
    let a = app.arr.tracks[0].lanes[0].clips[0].asset;
    app.arr.insert(1, 0, Clip::new(a, 1_000));
    frame(&mut app, &ctx, vec![]);
    (app, ctx)
}

fn v1107_clip_snapshot(app: &App) -> Vec<Vec<(u32, u64, u64)>> {
    app.arr.tracks.iter().map(|t| {
        t.lanes.iter().flat_map(|l| l.clips.iter().map(|c| (c.asset, c.pos, c.cut))).collect()
    }).collect()
}

#[test]
fn v1107_toolbar_copy_icon_keeps_group_offsets_without_touching_clips() {
    let (mut app, ctx) = v1107_app("v1107-copy");
    let (r, key, vector) = v1107_icon(&mut app, &ctx, "Copy").expect("Copy icon shown once enabled");
    assert!((r.width() - r.height()).abs() < 0.1 && vector, "square vector icon: {r:?}");
    assert_eq!(key.as_deref(), Some("Ctrl+C"));
    let before = v1107_clip_snapshot(&app);
    app.sel_clips = vec![(1, 0, 0), (0, 0, 0)];
    let tips = hover_until_tip(&mut app, &ctx, r.center(), &["selected clip(s) as a group"]);
    assert!(tips.iter().any(|s| s.contains("Copy")), "hover names the action: {tips:?}");
    assert!(app.clipboard.is_none());
    v1101_toolbar_click(&mut app, &ctx, r.center(), egui::PointerButton::Primary);
    let items = app.clipboard.as_ref().expect("click fills the clipboard").items.clone();
    assert_eq!(items.len(), 2);
    assert_eq!((items[0].t_off, items[0].pos_off), (0, 0));
    assert_eq!((items[1].t_off, items[1].pos_off), (1, 1_000), "track + position offsets are the group's");
    assert_eq!(v1107_clip_snapshot(&app), before, "copy never changes clips");
}

#[test]
fn v1107_toolbar_copy_icon_falls_back_to_the_selected_asset_and_echoes_empty() {
    let (mut app, ctx) = v1107_app("v1107-fallback");
    let (r, _, _) = v1107_icon(&mut app, &ctx, "Copy").unwrap();
    app.sel_clips.clear();
    app.sel_asset = None;
    v1101_toolbar_click(&mut app, &ctx, r.center(), egui::PointerButton::Primary);
    assert!(app.clipboard.is_none());
    assert_eq!(app.status, "nothing to copy \u{b7} select a clip first");
    app.sel_asset = Some(app.arr.tracks[0].lanes[0].clips[0].asset as usize);
    v1101_toolbar_click(&mut app, &ctx, r.center(), egui::PointerButton::Primary);
    let items = &app.clipboard.as_ref().expect("asset fallback fills the clipboard").items;
    assert_eq!(items.len(), 1);
    assert!(app.status.starts_with("copied"), "echo: {:?}", app.status);
}

#[test]
fn v1107_toolbar_copy_hides_independently_and_keeps_the_original_command() {
    use egui::PointerButton::{Primary, Secondary};
    let (mut app, ctx) = v1107_app("v1107-hide");
    let (r, _, _) = v1107_icon(&mut app, &ctx, "Copy").unwrap();
    v1101_toolbar_click(&mut app, &ctx, r.center(), Secondary);
    frame(&mut app, &ctx, vec![]);
    let row = painted_text_rect(&ctx, &mut app, "Copy").expect("checklist row");
    v1101_toolbar_click(&mut app, &ctx, row.center(), Primary);
    assert!(v1107_icon(&mut app, &ctx, "Copy").is_none(), "Copy hidden");
    assert!(!app.main_toolbar_visibility.contains_key("copy"), "hiding returns to the opt-in default");
    assert!(v1107_icon(&mut app, &ctx, "Split").is_some(), "Split unaffected");
    assert!(app.clipboard.is_none(), "the checkbox does not copy");
    assert!(app.status.contains("Copy hidden"), "visibility echo: {:?}", app.status);
    // Original routes still work while hidden.
    app.sel_clips = vec![(0, 0, 0)];
    app.fire_midi_action(MidiAction::CopyClips);
    assert!(app.clipboard.is_some(), "MidiAction route lives on");
    app.clipboard = None;
    frame_keys(&mut app, &ctx, vec![egui::Event::Copy]);
    assert!(app.clipboard.is_some(), "Ctrl+C route lives on");
    // Show again (Escape closes the checklist, as in the v1101 pin).
    frame_keys(&mut app, &ctx, vec![key_ev(egui::Key::Escape, egui::Modifiers::NONE)]);
    frame_keys(&mut app, &ctx, vec![key_up(egui::Key::Escape, egui::Modifiers::NONE)]);
    let tools = painted_text_rect(&ctx, &mut app, "Tools").unwrap();
    v1101_toolbar_click(&mut app, &ctx, tools.center(), Primary);
    frame(&mut app, &ctx, vec![]);
    let row = painted_text_rect(&ctx, &mut app, "Copy").expect("reopened checklist");
    v1101_toolbar_click(&mut app, &ctx, row.center(), Primary);
    assert!(v1107_icon(&mut app, &ctx, "Copy").is_some());
    assert_eq!(app.main_toolbar_visibility.get("copy"), Some(&true));
}
