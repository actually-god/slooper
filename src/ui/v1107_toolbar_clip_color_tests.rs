fn v1107_clip_color_app(tag: &str, selected: bool) -> (App, egui::Context) {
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
        a, "color-test".into(), std::path::PathBuf::new(), vec![0.25; 96_000].into(), false,
    ));
    app.arr.insert(0, 0, Clip::new(a, 0));
    app.arr.insert(0, 0, Clip::new(a, 96_000));
    if selected {
        app.select_one((0, 0, 0));
    }
    frame(&mut app, &ctx, vec![]);
    (app, ctx)
}

// (screen-reader rect, disabled, a vector stroke inside that rect) for the
// toolbar icon with this accessible name.
fn v1107_clip_color_button(app: &mut App, ctx: &egui::Context, label: &str) -> Option<(egui::Rect, bool, bool)> {
    let mut out = ctx.run_ui(egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    }, |ui| app.ui_root(ui));
    let tree = out.platform_output.accesskit_update.take().expect("accessibility enabled");
    let mut icons = tree.nodes.iter().filter(|(_, node)| {
        node.role() == egui::accesskit::Role::Button && node.label() == Some(label)
    });
    let result = icons.next().map(|(_, node)| {
        let b = node.bounds().expect("icon bounds");
        let rect = egui::Rect::from_min_max(
            egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32),
        );
        let vector = out.shapes.iter().any(|cs| match &cs.shape {
            egui::epaint::Shape::Rect(r) => rect.shrink(1.0).contains_rect(r.rect) && r.stroke.width > 0.0,
            egui::epaint::Shape::LineSegment { points, .. } => points.iter().all(|p| rect.contains(*p)),
            _ => false,
        });
        (rect, node.is_disabled(), vector)
    });
    assert!(icons.next().is_none(), "one accessible {label} button");
    out.textures_delta.clear();
    result
}

// Exact-text galley rect (a hover tooltip also contains the icon's name).
fn v1107_exact(app: &mut App, ctx: &egui::Context, text: &str) -> Option<egui::Rect> {
    let mut out = ctx.run_ui(egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    }, |ui| app.ui_root(ui));
    let hit = out.shapes.iter().rev().find_map(|cs| match &cs.shape {
        egui::epaint::Shape::Text(t) if t.galley.text() == text => {
            Some(egui::Rect::from_min_size(t.pos + t.galley.rect.min.to_vec2(), t.galley.rect.size()))
        }
        _ => None,
    });
    out.textures_delta.clear();
    hit
}

fn v1107_click(app: &mut App, ctx: &egui::Context, p: egui::Pos2, b: egui::PointerButton) {
    frame(app, ctx, vec![moved(p)]);
    frame(app, ctx, vec![btn(p, b, true)]);
    frame(app, ctx, vec![btn(p, b, false)]);
    frame(app, ctx, vec![]);
}

#[test]
fn v1137_toolbar_paste_then_color_only_the_new_clip() {
    use egui::PointerButton::Primary;
    let (mut app, ctx) = v1101_toolbar_app("v1137-paste-color");
    frame_keys(&mut app, &ctx, vec![egui::Event::Copy]);
    app.last_click_track = Some(1);
    v1107_toolbar_paste_open_picker(&mut app, &ctx);
    v1107_toolbar_paste_toggle(&mut app, &ctx);
    v1107_toolbar_paste_open_picker(&mut app, &ctx); // dismiss Tools
    let (paste, disabled) = v1107_toolbar_paste_icon(&mut app, &ctx).expect("Paste shown");
    assert!(!disabled);
    v1107_click(&mut app, &ctx, paste.center(), Primary);
    assert_eq!(app.sel_clips, [(1, 0, 0)], "Paste selects its new clip");
    assert!(v1107_exact(&mut app, &ctx, "Track / default").is_none());

    let (color, _, _) = v1107_clip_color_button(&mut app, &ctx, "Clip color").expect("palette icon");
    v1107_click(&mut app, &ctx, color.center(), Primary);
    let amber = v1107_exact(&mut app, &ctx, "\u{25a0} amber").expect("palette opened");
    assert_eq!(app.arr.tracks[1].lanes[0].clips[0].color, None, "opening isn't a pick");
    v1107_click(&mut app, &ctx, amber.center(), Primary);
    assert_eq!(app.arr.tracks[1].lanes[0].clips[0].color, Some(1));
    assert_eq!(app.arr.tracks[0].lanes[0].clips[0].color, None, "original unchanged");
}

#[test]
fn v1107_clip_color_icon_opens_the_palette_and_colors_only_the_selection() {
    let (mut app, ctx) = v1107_clip_color_app("v1107-pick", true);
    let (r, disabled, vector) = v1107_clip_color_button(&mut app, &ctx, "Clip color").expect("Clip color icon visible by default");
    assert!((r.width() - r.height()).abs() < 0.1 && vector && !disabled, "square vector enabled icon: {r:?}");
    assert!(v1107_exact(&mut app, &ctx, "\u{25a0} amber").is_none(), "palette closed until clicked");
    v1107_click(&mut app, &ctx, r.center(), egui::PointerButton::Primary);
    for nm in CLIP_PALETTE_NAMES {
        assert!(v1107_exact(&mut app, &ctx, &format!("\u{25a0} {nm}")).is_some(), "swatch {nm} offered");
    }
    assert!(v1107_exact(&mut app, &ctx, "Track / default").is_some(), "reset row offered");
    let amber = v1107_exact(&mut app, &ctx, "\u{25a0} amber").unwrap();
    v1107_click(&mut app, &ctx, amber.center(), egui::PointerButton::Primary);
    let clips = &app.arr.tracks[0].lanes[0].clips;
    assert_eq!((clips[0].color, clips[1].color), (Some(1), None), "only the selected clip is colored");
    assert_eq!(app.status, "1 clip(s) colored amber", "existing edit path echo");
    assert!(v1107_exact(&mut app, &ctx, "\u{25a0} amber").is_none(), "pick closes the palette");
}

#[test]
fn v1107_clip_color_icon_track_default_clears_only_the_selection() {
    let (mut app, ctx) = v1107_clip_color_app("v1107-reset", true);
    for c in app.arr.tracks[0].lanes[0].clips.iter_mut() {
        c.color = Some(4);
    }
    let (r, _, _) = v1107_clip_color_button(&mut app, &ctx, "Clip color").unwrap();
    v1107_click(&mut app, &ctx, r.center(), egui::PointerButton::Primary);
    let td = v1107_exact(&mut app, &ctx, "Track / default").expect("reset row");
    v1107_click(&mut app, &ctx, td.center(), egui::PointerButton::Primary);
    let clips = &app.arr.tracks[0].lanes[0].clips;
    assert_eq!((clips[0].color, clips[1].color), (None, Some(4)));
    assert_eq!(app.status, "1 clip(s) reset to the track color");
}

#[test]
fn v1107_clip_color_icon_is_disabled_without_a_selection() {
    let (mut app, ctx) = v1107_clip_color_app("v1107-disabled", false);
    let (r, disabled, vector) = v1107_clip_color_button(&mut app, &ctx, "Clip color").expect("still shown while unavailable");
    assert!(disabled && vector, "unavailable is a disabled state, not hidden");
    let before = app.status.clone();
    v1107_click(&mut app, &ctx, r.center(), egui::PointerButton::Primary);
    assert!(v1107_exact(&mut app, &ctx, "\u{25a0} amber").is_none(), "disabled icon opens nothing");
    assert!(app.arr.tracks[0].lanes[0].clips.iter().all(|c| c.color.is_none()));
    assert_eq!(app.status, before);
    // egui hides a tooltip while the last click is newer than the last pointer
    // movement: leave the icon (and let time pass) before hovering it again.
    for _ in 0..30 {
        frame(&mut app, &ctx, vec![moved(egui::pos2(700.0, 700.0))]);
    }
    let tips = hover_until_tip(&mut app, &ctx, r.center(), &["Select one or more clips first."]);
    assert!(tips.iter().any(|s| s.contains("Select one or more clips first.")), "disabled hover explains why: {tips:?}");
    app.select_one((0, 0, 1));
    frame(&mut app, &ctx, vec![]);
    let (_, disabled, _) = v1107_clip_color_button(&mut app, &ctx, "Clip color").unwrap();
    assert!(!disabled, "selecting a clip enables it");
}

#[test]
fn v1107_clip_color_visibility_is_independent_and_keeps_the_context_menu() {
    use egui::PointerButton::{Primary, Secondary};
    let (mut app, ctx) = v1107_clip_color_app("v1107-hide", true);
    let (r, _, _) = v1107_clip_color_button(&mut app, &ctx, "Clip color").unwrap();
    v1107_click(&mut app, &ctx, r.center(), Secondary);
    let row = v1107_exact(&mut app, &ctx, "Clip color").expect("checklist row");
    v1107_click(&mut app, &ctx, row.center(), Primary);
    assert!(v1107_clip_color_button(&mut app, &ctx, "Clip color").is_none(), "Clip color hidden");
    assert!(v1107_clip_color_button(&mut app, &ctx, "Split").is_some(), "Split unaffected by hiding Clip color");
    assert_eq!(app.status, "Toolbar: Clip color hidden");
    assert!(app.arr.tracks[0].lanes[0].clips.iter().all(|c| c.color.is_none()), "visibility toggle recolors nothing");
    // The original command (the grid's right-click Color menu rides the same
    // palette body + `color_selection`) is untouched while the icon is hidden.
    app.color_selection(Some(2));
    assert_eq!(app.arr.tracks[0].lanes[0].clips[0].color, Some(2));
    // Rows are independent: hide Split too, then show Clip color alone.
    let split_row = v1107_exact(&mut app, &ctx, "Split").expect("checklist stays open");
    v1107_click(&mut app, &ctx, split_row.center(), Primary);
    assert!(v1107_clip_color_button(&mut app, &ctx, "Split").is_none() && v1107_clip_color_button(&mut app, &ctx, "Clip color").is_none());
    let row = v1107_exact(&mut app, &ctx, "Clip color").unwrap();
    v1107_click(&mut app, &ctx, row.center(), Primary);
    assert!(v1107_clip_color_button(&mut app, &ctx, "Clip color").is_some() && v1107_clip_color_button(&mut app, &ctx, "Split").is_none());
}
