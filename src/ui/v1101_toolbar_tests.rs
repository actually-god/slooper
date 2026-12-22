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
    toolbar_icon_probe(app, ctx, width, "Split").map(|icon| (icon.rect, icon.key, icon.vector))
}

struct ToolbarIconProbe {
    rect: egui::Rect,
    key: Option<String>,
    vector: bool,
    disabled: bool,
}

fn toolbar_icon_probe(
    app: &mut App, ctx: &egui::Context, width: f32, label: &str,
) -> Option<ToolbarIconProbe> {
    let mut out = ctx.run_ui(egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    }, |ui| app.ui_root(ui));
    let tree = out.platform_output.accesskit_update.take().expect("accessibility enabled");
    let mut icons = tree.nodes.iter().filter(|(_, node)| {
        node.role() == egui::accesskit::Role::Button && node.label() == Some(label)
    });
    let result = icons.next().map(|(_, node)| {
        let b = node.bounds().expect("toolbar icon bounds");
        let rect = egui::Rect::from_min_max(
            egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32),
        );
        let vector = out.shapes.iter().any(|cs| {
            matches!(&cs.shape, egui::epaint::Shape::LineSegment { points, .. }
                     if points.iter().all(|p| rect.contains(*p) && cs.clip_rect.contains(*p)))
        });
        ToolbarIconProbe { rect, key: node.keyboard_shortcut().map(str::to_owned), vector, disabled: node.is_disabled() }
    });
    assert!(icons.next().is_none(), "one accessible {label} button");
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
fn v1112_toolbar_cut_preserves_sources_and_undoes() {
    let (mut app, ctx) = v1101_toolbar_app("v1112-cut");
    let kick = app.rack[0].files[0].path.clone();
    let before = std::fs::read(&kick).unwrap();
    let asset = app.ensure_asset(std::path::Path::new(&kick)).unwrap() as u32;
    let mut first = Clip::new(asset, 0);
    first.cut = 400;
    let second = Clip::new(asset, 24_000);
    let untouched = Clip::new(asset, 48_000);
    app.arr.tracks[0].lanes[0].clips[0] = first;
    app.arr.insert(1, 0, second);
    app.arr.insert(2, 0, untouched);
    app.sel_clips = vec![(0, 0, 0), (1, 0, 0)];
    frame_keys(&mut app, &ctx, vec![]);

    v1112_show_cut(&mut app, &ctx);
    let icon = toolbar_icon_probe(&mut app, &ctx, 1440.0, "Cut").expect("Cut enabled via Tools");
    assert!(!icon.disabled && icon.vector && (icon.rect.width() - icon.rect.height()).abs() < 0.1);
    assert_eq!(icon.key.as_deref(), Some("Ctrl+X"));
    click_pt(&mut app, &ctx, icon.rect.center());

    assert!(app.arr.tracks[0].lanes[0].clips.is_empty() && app.arr.tracks[1].lanes[0].clips.is_empty());
    assert_eq!(app.arr.tracks[2].lanes[0].clips, vec![untouched]);
    assert!(app.sel_clips.is_empty());
    let items = &app.clipboard.as_ref().expect("Cut filled the clip clipboard").items;
    assert_eq!(items.iter().map(|i| (i.asset, i.t_off, i.pos_off, i.cut)).collect::<Vec<_>>(),
               vec![(asset, 0, 0, 400), (asset, 1, 24_000, 0)]);
    assert!(app.assets.get(asset as usize).is_some());
    assert_eq!(std::fs::read(&kick).expect("source WAV still exists"), before);
    assert!(app.status.contains("2 clip(s) removed"), "status: {}", app.status);

    v377_combo(&mut app, &ctx, egui::Key::Z, false);
    assert_eq!(app.arr.tracks[0].lanes[0].clips, vec![first]);
    assert_eq!(app.arr.tracks[1].lanes[0].clips, vec![second]);
    assert_eq!(app.arr.tracks[2].lanes[0].clips, vec![untouched]);
}

fn v1112_tools(app: &mut App, ctx: &egui::Context) {
    let tools = painted_text_rect(ctx, app, "Tools").expect("Tools is reachable");
    click_pt(app, ctx, tools.center());
    frame(app, ctx, vec![]);
}

fn v1112_toggle_cut(app: &mut App, ctx: &egui::Context) {
    let row = painted_text_rect(ctx, app, "Cut").expect("Cut checklist row");
    click_pt(app, ctx, row.center());
}

fn v1112_show_cut(app: &mut App, ctx: &egui::Context) {
    v1112_tools(app, ctx);
    v1112_toggle_cut(app, ctx);
    v1112_tools(app, ctx);
}

#[test]
fn v1112_toolbar_cut_visibility_is_independent_of_commands() {
    let (mut app, ctx) = v1101_toolbar_app("v1112-cut-picker");
    assert!(toolbar_icon_probe(&mut app, &ctx, 1440.0, "Cut").is_none(), "Cut is opt-in");
    v1112_tools(&mut app, &ctx);
    v1112_toggle_cut(&mut app, &ctx);
    assert_eq!(app.status, "Toolbar: Cut shown");
    assert!(toolbar_icon_probe(&mut app, &ctx, 1440.0, "Cut").is_some());
    v1112_toggle_cut(&mut app, &ctx);
    assert_eq!(app.status, "Toolbar: Cut hidden");
    assert!(toolbar_icon_probe(&mut app, &ctx, 1440.0, "Cut").is_none());
    assert!(v1101_split_icon(&mut app, &ctx, 1440.0).is_some(), "Cut does not toggle Split");
    assert_eq!(app.sel_clips, vec![(0, 0, 0)]);
    assert_eq!(app.arr.tracks[0].lanes[0].clips.len(), 1);
    assert!(app.clipboard.is_none(), "picker is visibility only");
    v1112_tools(&mut app, &ctx);

    // The event egui-winit emits for the original Ctrl+X shortcut.
    frame_keys(&mut app, &ctx, vec![egui::Event::Cut]);
    assert!(app.arr.tracks[0].lanes[0].clips.is_empty(), "hidden Cut still works by keyboard");
    assert_eq!(app.clipboard.as_ref().map(|c| c.items.len()), Some(1));
    v377_combo(&mut app, &ctx, egui::Key::Z, false);
    let body = COL_CLIP.linear_multiply(0.45).to_tuple();
    let clip = painted_rects(&mut app, &ctx, (body.0, body.1, body.2)).first().copied().expect("restored clip body");
    rmb(&mut app, &ctx, clip.center());
    let menu = galley_at(&mut app, &ctx, "Cut  (Ctrl+X)").expect("clip menu still offers Cut");
    click_pt(&mut app, &ctx, menu.center());
    assert!(app.arr.tracks[0].lanes[0].clips.is_empty(), "hidden Cut still works in the clip menu");
    assert_eq!(app.clipboard.as_ref().map(|c| c.items.len()), Some(1));
}

#[test]
fn v1112_toolbar_cut_explains_empty_selection() {
    let (mut app, ctx) = v1101_toolbar_app("v1112-cut-disabled");
    app.sel_clips.clear();
    v1112_show_cut(&mut app, &ctx);
    let icon = toolbar_icon_probe(&mut app, &ctx, 1440.0, "Cut").expect("disabled Cut is still visible");
    assert!(icon.disabled, "no clip selection disables Cut");
    let tips = hover_until_tip(&mut app, &ctx, icon.rect.center(), &["Select clips to cut first."]);
    assert!(tips.iter().any(|s| s.contains("Select clips to cut first.")), "disabled hover: {tips:?}");
    click_pt(&mut app, &ctx, icon.rect.center());
    assert_eq!(app.arr.tracks[0].lanes[0].clips.len(), 1);
    assert!(app.clipboard.is_none());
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
