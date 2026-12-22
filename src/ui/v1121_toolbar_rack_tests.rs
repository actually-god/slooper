// v1121 (card t_b24fe7bb): Rack toggle icon in the main toolbar. Square icons
// have no galley: read the accessible button bounds; Tools rows are painted text.
struct V1121Icon {
    rect: egui::Rect,
    selected: bool,
    disabled: bool,
    strokes: Vec<[egui::Vec2; 2]>,
    fill: Option<egui::Color32>,
}

fn v1121_rack_icon(app: &mut App, ctx: &egui::Context) -> Option<V1121Icon> {
    v1121_toggle_widget(app, ctx, egui::accesskit::Role::Button, "Rack")
}

fn v1121_toggle_widget(
    app: &mut App, ctx: &egui::Context, role: egui::accesskit::Role, label: &str,
) -> Option<V1121Icon> {
    let mut out = ctx.run_ui(egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    }, |ui| app.ui_root(ui));
    let tree = out.platform_output.accesskit_update.take().expect("accessibility enabled");
    let mut icons = tree.nodes.iter().filter(|(_, node)| {
        node.role() == role && node.label() == Some(label)
    });
    let found = icons.next().map(|(_, node)| {
        let b = node.bounds().expect("toggle bounds");
        let rect = egui::Rect::from_min_max(
            egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32),
        );
        // Compare glyphs independently of their positions in the strip.
        let strokes = out.shapes.iter().filter_map(|cs| match &cs.shape {
            egui::epaint::Shape::LineSegment { points, .. }
                if points.iter().all(|p| rect.contains(*p) && cs.clip_rect.contains(*p)) =>
                Some(points.map(|p| p - rect.center())),
            _ => None,
        }).collect();
        let fill = out.shapes.iter().find_map(|cs| match &cs.shape {
            egui::epaint::Shape::Rect(r) if (r.rect.center() - rect.center()).length() < 1.0
                && (r.rect.width() - rect.width()).abs() < 2.5 => Some(r.fill),
            _ => None,
        });
        V1121Icon {
            rect, selected: node.toggled() == Some(egui::accesskit::Toggled::True),
            disabled: node.is_disabled(), strokes, fill,
        }
    });
    assert!(icons.next().is_none(), "one accessible {label} toggle");
    out.textures_delta.clear();
    found
}

fn v1121_open_tools(app: &mut App, ctx: &egui::Context) -> egui::Rect {
    let tools = painted_text_rect(ctx, app, "Tools").expect("Tools button");
    click_pt(app, ctx, tools.center());
    frame(app, ctx, vec![]);
    tools
}

fn v1121_pick_rack(app: &mut App, ctx: &egui::Context) {
    let row = painted_text_rect(ctx, app, "Rack").expect("Tools has a Rack checklist row");
    click_pt(app, ctx, row.center());
    frame(app, ctx, vec![]);
}

#[test]
fn v1121_toolbar_rack_toggles_and_agrees_with_the_windows_checkbox() {
    let (mut app, ctx) = v1101_toolbar_app("v1121-rack");
    assert!(!app.show_rack, "v1101_toolbar_app starts with every window hidden");
    assert!(v1121_rack_icon(&mut app, &ctx).is_none(), "Rack icon is opt-in (default off)");

    let tools = v1121_open_tools(&mut app, &ctx);
    v1121_pick_rack(&mut app, &ctx);
    assert_eq!(app.status, "Toolbar: Rack shown");
    assert!(!app.show_rack, "showing the icon never toggles the rack");
    click_pt(&mut app, &ctx, tools.center());
    frame(&mut app, &ctx, vec![]);

    let off = v1121_rack_icon(&mut app, &ctx).expect("Rack icon shown");
    assert!(!off.selected && !off.disabled && !off.strokes.is_empty(), "enabled, unselected vector icon");
    assert!((off.rect.width() - off.rect.height()).abs() < 0.1, "square: {:?}", off.rect);
    let tips = hover_until_tip(&mut app, &ctx, off.rect.center(), &["asset rack"]);
    assert!(tips.iter().any(|s| s.contains("Show the asset rack")), "hover names the effect: {tips:?}");

    click_pt(&mut app, &ctx, off.rect.center());
    assert!(app.show_rack && win_visible(&app, 0), "click shows the rack");
    assert_eq!(app.status, "Rack shown");
    frame(&mut app, &ctx, vec![]);
    let cfg = std::fs::read_to_string(Config::path()).unwrap();
    assert!(cfg.contains("\"show_rack\": true"), "persisted via the checkbox's save path: {cfg}");
    let on = v1121_rack_icon(&mut app, &ctx).expect("still shown");
    assert!(on.selected, "selected mirrors win_visible");
    assert_ne!(on.fill, off.fill, "selected paints a distinct fill from idle: {:?} vs {:?}", on.fill, off.fill);
    let tips = hover_until_tip(&mut app, &ctx, on.rect.center(), &["asset rack"]);
    assert!(tips.iter().any(|s| s.contains("Hide the asset rack")), "hover names the next state: {tips:?}");

    // The Windows-popup / settings checkbox flips the SAME flag; the icon follows.
    app.show_settings = true;
    let p = label_center(&mut app, &ctx, "asset rack").expect("rack checkbox");
    click_pt(&mut app, &ctx, p);
    frame(&mut app, &ctx, vec![]);
    assert!(!app.show_rack, "checkbox hides the rack");
    assert!(!v1121_rack_icon(&mut app, &ctx).expect("icon stays").selected, "icon follows the checkbox");
    app.show_settings = false;
    frame(&mut app, &ctx, vec![]);

    let icon = v1121_rack_icon(&mut app, &ctx).expect("icon");
    click_pt(&mut app, &ctx, icon.rect.center());
    assert!(app.show_rack, "icon click shows it again");
    for _ in 0..30 { frame(&mut app, &ctx, vec![]); } // pace clicks: no double-click merge
    // The docked rack reflows the header: re-read the icon where it now sits.
    let icon = v1121_rack_icon(&mut app, &ctx).expect("icon after reflow");
    assert!(icon.selected, "selected after the second show");
    click_pt(&mut app, &ctx, icon.rect.center());
    assert!(!app.show_rack, "second click hides it");
    assert_eq!(app.status, "Rack hidden");
}

#[test]
fn v1121_toolbar_rack_icon_visibility_is_independent_of_the_rack() {
    let (mut app, ctx) = v1101_toolbar_app("v1121-indep");
    app.show_rack = true;
    let tools = v1121_open_tools(&mut app, &ctx);
    v1121_pick_rack(&mut app, &ctx);
    assert!(app.show_rack, "showing the icon leaves the rack as it was");
    v1121_pick_rack(&mut app, &ctx);
    assert_eq!(app.status, "Toolbar: Rack hidden");
    assert!(app.show_rack, "hiding the icon never toggles the rack");
    click_pt(&mut app, &ctx, tools.center());
    frame(&mut app, &ctx, vec![]);
    assert!(v1121_rack_icon(&mut app, &ctx).is_none());

    // Zero icons shown: the picker still opens from Tools.
    app.main_toolbar_visibility.insert("split".into(), false);
    frame(&mut app, &ctx, vec![]);
    assert!(v1101_split_icon(&mut app, &ctx, 1440.0).is_none(), "no icons left");
    v1121_open_tools(&mut app, &ctx);
    assert!(painted_text_rect(&ctx, &mut app, "Rack").is_some(), "picker opens with zero icons");

    // Checkbox + palette route still reach the rack with the icon hidden.
    set_visible(&mut app, 0, false);
    assert!(!win_visible(&app, 0));
    app.show_settings = true;
    let p = label_center(&mut app, &ctx, "asset rack").expect("rack checkbox");
    click_pt(&mut app, &ctx, p);
    assert!(app.show_rack, "checkbox works with the icon hidden");
}

#[test]
fn v1121_toolbar_rack_is_appended_with_stable_id_and_toggle_state() {
    let src = include_str!("main_toolbar.rs");
    assert!(src.contains(concat!("id: \"", "rack\",\n        label: \"Rack\",")), "stable id + label");
    let (split, dup, rack) = (
        src.find(concat!("id: \"", "split\"")).unwrap(),
        src.find(concat!("id: \"", "duplicate\"")).unwrap(),
        src.find(concat!("id: \"", "rack\",\n        label")).unwrap(),
    );
    assert!(split < dup && dup < rack, "existing ids keep their order; rack appended");
}
