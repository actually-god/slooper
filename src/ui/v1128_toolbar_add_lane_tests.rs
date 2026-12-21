// v1128: Add child lane toolbar icon (card t_74f09b9f). Shares the
// `App::add_child_lane` seam with the mixer strip `+`.
fn v1128_icon(app: &mut App, ctx: &egui::Context) -> Option<(egui::Rect, bool, bool)> {
    let mut out = ctx.run_ui(egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    }, |ui| app.ui_root(ui));
    let tree = out.platform_output.accesskit_update.take().expect("accessibility enabled");
    let mut icons = tree.nodes.iter().filter(|(_, node)| {
        node.role() == egui::accesskit::Role::Button && node.label() == Some("Add child lane")
    });
    let found = icons.next().map(|(_, node)| {
        let b = node.bounds().expect("Add child lane bounds");
        let rect = egui::Rect::from_min_max(
            egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32),
        );
        let vector = out.shapes.iter().any(|cs| {
            matches!(&cs.shape, egui::epaint::Shape::LineSegment { points, .. }
                     if points.iter().all(|p| rect.contains(*p) && cs.clip_rect.contains(*p)))
        });
        (rect, node.is_disabled(), vector)
    });
    assert!(icons.next().is_none(), "one accessible Add child lane button");
    out.textures_delta.clear();
    found
}

fn v1128_toggle_pick(app: &mut App, ctx: &egui::Context) {
    let tools = painted_text_rect(ctx, app, "Tools").expect("Tools button");
    click_pt(app, ctx, tools.center());
    frame(app, ctx, vec![]);
    let row = painted_text_rect(ctx, app, "Add child lane").expect("Tools has an Add child lane row");
    click_pt(app, ctx, row.center());
    frame(app, ctx, vec![]);
    click_pt(app, ctx, tools.center());
    frame(app, ctx, vec![]);
}

#[test]
fn v1128_toolbar_add_lane_adds_child_lanes_to_selected_track() {
    let (mut app, ctx) = v1101_toolbar_app("v1128-add-lane");
    assert!(v1128_icon(&mut app, &ctx).is_none(), "Add child lane starts hidden");
    v1128_toggle_pick(&mut app, &ctx);
    assert_eq!(app.status, "Toolbar: Add child lane shown");
    assert_eq!(app.main_toolbar_visibility.get("add_lane"), Some(&true));
    let (icon, disabled, vector) = v1128_icon(&mut app, &ctx).expect("shown");
    assert!(!disabled && vector && (icon.width() - icon.height()).abs() < 0.1, "enabled square vector icon: {icon:?}");
    for _ in 0..10 {
        frame(&mut app, &ctx, vec![]);
    }
    let tips = hover_until_tip(&mut app, &ctx, icon.center(), &["selected track"]);
    assert!(tips.iter().any(|s| s.contains("selected track")), "hover names the target: {tips:?}");

    let t = 1;
    app.select_track_plain(t);
    app.last_click_track = Some(0);
    let before = app.arr.tracks[t].lanes.len();
    let other = app.arr.tracks[0].lanes.len();
    frame_keys(&mut app, &ctx, vec![]); // seed the project edit detector
    assert!(!app.hist_dirty());
    click_pt(&mut app, &ctx, icon.center());
    assert!(app.hist_dirty(), "the lane is an undoable project edit");
    assert_eq!(app.arr.tracks[t].lanes.len(), before + 1);
    assert_eq!(app.status, format!("track {}: child lane added ({} lanes)", t + 1, before + 1));
    assert_eq!(app.arr.tracks[0].lanes.len(), other, "only the selected track grows");
    let (icon, _, _) = v1128_icon(&mut app, &ctx).expect("still shown");
    click_pt(&mut app, &ctx, icon.center());
    assert_eq!(app.arr.tracks[t].lanes.len(), before + 2, "a second click adds another");
    assert_eq!(app.status, format!("track {}: child lane added ({} lanes)", t + 1, before + 2));
}

#[test]
fn v1128_toolbar_add_lane_hide_leaves_strip_plus_working() {
    let (mut app, ctx) = v1101_toolbar_app("v1128-hide");
    v1128_toggle_pick(&mut app, &ctx);
    assert!(v1128_icon(&mut app, &ctx).is_some());
    v1128_toggle_pick(&mut app, &ctx);
    assert_eq!(app.status, "Toolbar: Add child lane hidden");
    assert!(v1128_icon(&mut app, &ctx).is_none());
    assert!(v1101_split_icon(&mut app, &ctx, 1440.0).is_some(), "Split visibility is independent");
    set_visible(&mut app, 3, true);
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    // Same painted right-dock target as v174: the top strip is track 1.
    let plus = galleys_all(&mut app, &ctx, "+")
        .into_iter()
        .find(|p| p.x > 1000.0)
        .expect("the mixer strip still paints + with the toolbar icon hidden");
    let before = app.arr.tracks[0].lanes.len();
    click_pt(&mut app, &ctx, plus);
    assert_eq!(app.arr.tracks[0].lanes.len(), before + 1);
    assert_eq!(app.status, format!("track 1: child lane added ({} lanes)", before + 1));
}

#[test]
fn v1128_strip_plus_routes_through_the_shared_seam() {
    let src = include_str!("../ui.rs");
    let prod = &src[..src.find("\nmod tests").expect("production boundary")];
    let strip = v86_fn_region(prod, "fn mixer_strip(");
    let seam = v86_fn_region(prod, "fn add_child_lane(");
    assert_eq!(strip.lines().filter(|line| line.trim() == "app.add_child_lane(t);").count(), 1);
    assert!(!strip.contains(".arr.add_lane("), "mixer strip must not bypass the seam");
    let toolbar = include_str!("main_toolbar.rs");
    assert!(toolbar.lines().any(|line| line.trim() == "run: |app| app.add_child_lane(app.selected),"));
    assert!(!toolbar.contains(".arr.add_lane("), "toolbar must not bypass the seam");
    for statement in ["self.arr.add_lane(t);", "self.push_project();"] {
        assert!(seam.lines().any(|line| line.trim() == statement), "shared command must invoke {statement}");
    }
}
