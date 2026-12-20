fn v1101_toolbar_app(tag: &str) -> (App, egui::Context) {
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    clear_canvas(&mut app);
    frame(&mut app, &ctx, vec![]);
    for w in 0..win_count(&app) {
        set_visible(&mut app, w, false);
    }
    let a = app.assets.len() as u32;
    app.assets.push(crate::assets::Asset::audio(
        a, "split-test".into(), std::path::PathBuf::new(), vec![0.25; 96_000].into(), false,
    ));
    app.arr.insert(0, 0, Clip::new(a, 0));
    app.select_one((0, 0, 0));
    app.backend.engine.seek_to(48_000);
    frame(&mut app, &ctx, vec![]);
    (app, ctx)
}

// The icon has no galley. Read its actual screen-reader bounds (not a guessed
// toolbar cell), and check that the button really paints vector strokes there.
fn v1101_split_icon(
    app: &mut App, ctx: &egui::Context, width: f32,
) -> Option<(egui::Rect, Option<String>, bool)> {
    let mut out = ctx.run_ui(egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    }, |ui| app.ui_root(ui));
    let tree = out.platform_output.accesskit_update.take().expect("accessibility enabled");
    let mut icons = tree.nodes.iter().filter(|(_, node)| {
        node.role() == egui::accesskit::Role::Button && node.label() == Some("Split")
    });
    let result = icons.next().map(|(_, node)| {
        let b = node.bounds().expect("Split button bounds");
        let rect = egui::Rect::from_min_max(
            egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32),
        );
        let vector = out.shapes.iter().any(|cs| {
            matches!(&cs.shape, egui::epaint::Shape::LineSegment { points, .. }
                     if points.iter().all(|p| rect.contains(*p) && cs.clip_rect.contains(*p)))
        });
        (rect, node.keyboard_shortcut().map(str::to_owned), vector)
    });
    assert!(icons.next().is_none(), "one accessible Split button");
    out.textures_delta.clear();
    result
}

fn v1101_toolbar_click(app: &mut App, ctx: &egui::Context, p: egui::Pos2, button: egui::PointerButton) {
    frame(app, ctx, vec![moved(p), btn(p, button, true)]);
    frame(app, ctx, vec![btn(p, button, false)]);
}

#[test]
fn v1101_toolbar_split_icon_runs_the_live_command() {
    let (mut app, ctx) = v1101_toolbar_app("v1101-split");
    let (r, key, vector) = v1101_split_icon(&mut app, &ctx, 1440.0).expect("Split icon visible by default");
    assert!((r.width() - r.height()).abs() < 0.1 && vector, "square vector icon: {r:?}");
    assert_eq!(key.as_deref(), Some("S"));
    assert!(!painted_texts(&mut app, &ctx).iter().any(|s| s == "split"), "old text button retired");
    app.short_keys[MidiAction::idx(MidiAction::SplitSelection)] = Some(egui::Key::F6);
    let (_, key, _) = v1101_split_icon(&mut app, &ctx, 1440.0).unwrap();
    assert_eq!(key.as_deref(), Some("F6"), "hint follows the active binding");
    let tips = hover_until_tip(&mut app, &ctx, r.center(), &["keep playing seamlessly"]);
    assert!(tips.iter().any(|s| s.contains("key: F6")), "live shortcut in hover: {tips:?}");
    v1101_toolbar_click(&mut app, &ctx, r.center(), egui::PointerButton::Primary);
    let clips = &app.arr.tracks[0].lanes[0].clips;
    assert_eq!(clips.len(), 2);
    assert_eq!((clips[0].span(96_000), clips[1].pos, clips[1].cut), (48_000, 48_000, 48_000));
    assert_eq!(app.sel_clips, vec![(0, 0, 1)]);
    assert_eq!(app.status, "split 1 clip(s) at the playhead");
}

#[test]
fn v1101_toolbar_picker_toggles_visibility_only() {
    use egui::PointerButton::{Primary, Secondary};
    let (mut app, ctx) = v1101_toolbar_app("v1101-picker");
    let (r, _, _) = v1101_split_icon(&mut app, &ctx, 1440.0).expect("Split icon visible by default");
    v1101_toolbar_click(&mut app, &ctx, r.center(), Secondary);
    frame(&mut app, &ctx, vec![]);
    let row = painted_text_rect(&ctx, &mut app, "Split").expect("right-click opens the Split checklist row");
    v1101_toolbar_click(&mut app, &ctx, row.center(), Primary);
    assert!(v1101_split_icon(&mut app, &ctx, 1440.0).is_none(), "Split is hidden");
    assert_eq!(app.arr.tracks[0].lanes[0].clips.len(), 1, "neither RMB nor the checkbox splits");
    assert_eq!(app.sel_clips, vec![(0, 0, 0)], "the checklist does not change selection");
    assert!(app.status.contains("Split hidden"), "visibility echo: {:?}", app.status);

    frame_keys(&mut app, &ctx, vec![key_ev(egui::Key::Escape, egui::Modifiers::NONE)]);
    frame_keys(&mut app, &ctx, vec![key_up(egui::Key::Escape, egui::Modifiers::NONE)]);
    let tools = painted_text_rect(&ctx, &mut app, "Tools").expect("Tools remains with zero icons");
    v1101_toolbar_click(&mut app, &ctx, tools.center(), Primary);
    frame(&mut app, &ctx, vec![]);
    let row = painted_text_rect(&ctx, &mut app, "Split").expect("Tools reopens the checklist");
    v1101_toolbar_click(&mut app, &ctx, row.center(), Primary);
    assert_eq!(app.arr.tracks[0].lanes[0].clips.len(), 1, "showing the icon is not Split either");
    assert!(v1101_split_icon(&mut app, &ctx, 1440.0).is_some(), "checkbox shows Split again");
    let row = painted_text_rect(&ctx, &mut app, "Split").expect("checklist stays open after toggling");
    v1101_toolbar_click(&mut app, &ctx, row.center(), Primary);
    assert!(v1101_split_icon(&mut app, &ctx, 1440.0).is_none());
    // A fresh context discards transient popup/focus state, not the App's
    // visibility choice. Exercise the independent keyboard route there.
    let ctx = egui::Context::default();
    // Escape (used above to close the popup) also clears the selection by
    // design, so re-select the clip for the keyboard route.
    app.select_one((0, 0, 0));
    frame_keys(&mut app, &ctx, vec![]);
    assert_eq!(app.sel_clips, vec![(0, 0, 0)]);
    frame_keys(&mut app, &ctx, vec![key_ev(egui::Key::S, egui::Modifiers::NONE)]);
    assert_eq!(app.arr.tracks[0].lanes[0].clips.len(), 2,
               "the original shortcut still works when hidden: {}", app.status);
}

#[test]
fn v1101_toolbar_narrow_action_strip_stays_above_the_grid() {
    let (mut app, ctx) = v1101_toolbar_app("v1101-narrow");
    let wide = v1101_split_icon(&mut app, &ctx, 1440.0).expect("wide icon").0;
    for width in [1310.0, 1280.0, 780.0] {
        let (r, _, vector) = v1101_split_icon(&mut app, &ctx, width).expect("icon at reduced width");
        assert!(vector && r.right() < width && r.bottom() < app.grid_anchor,
                "{width}: icon stays visible above the grid: {r:?}");
        if width == 780.0 {
            assert!(r.top() > wide.top(), "strip wraps below the scrolling value row: {r:?}");
        }
    }
}
