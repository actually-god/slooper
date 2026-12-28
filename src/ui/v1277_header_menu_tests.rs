// v1277 (card t_cabe3f85): the whole header bar of a docked, tabbed or floating
// subwindow opens its slot menu; header buttons keep their own click.
fn v1277_rclick(app: &mut App, ctx: &egui::Context, p: egui::Pos2) {
    frame(app, ctx, vec![moved(p)]);
    frame(app, ctx, vec![moved(p), btn(p, egui::PointerButton::Secondary, true)]);
    frame(app, ctx, vec![btn(p, egui::PointerButton::Secondary, false)]);
    frame(app, ctx, vec![]);
}

fn v1277_double_click(app: &mut App, ctx: &egui::Context, p: egui::Pos2) {
    for _ in 0..2 {
        frame(app, ctx, vec![moved(p), btn(p, egui::PointerButton::Primary, true)]);
        frame(app, ctx, vec![btn(p, egui::PointerButton::Primary, false)]);
    }
    v1277_settle(app, ctx);
}

fn v1277_settle(app: &mut App, ctx: &egui::Context) {
    for _ in 0..30 {
        frame(app, ctx, vec![]);
    }
}

fn v1277_menu_open(app: &mut App, ctx: &egui::Context) -> bool {
    galley_at(app, ctx, "close this window").is_some()
}

fn v1277_dismiss(app: &mut App, ctx: &egui::Context) {
    v377_press(app, ctx, egui::Key::Escape);
    v1277_settle(app, ctx);
    assert!(!v1277_menu_open(app, ctx), "Escape closed the slot menu");
}

fn v1277_buttons(app: &App, idx: usize) -> egui::Rect {
    app.head_btn_rects
        .iter()
        .find(|(m, _)| *m == idx)
        .expect("button cluster recorded")
        .1
}

/// Blank points across the docked header of `idx`: the frame margin, just
/// right of the title, the middle, just left of the buttons and the low edge.
fn v1277_blank(app: &App, idx: usize, after: f32) -> [egui::Pos2; 5] {
    let r = app.dock_rects[idx];
    let left = v1277_buttons(app, idx).left();
    assert!(left - after > 12.0, "a blank stretch exists: {after} vs {left}");
    let (y, mid) = (r[1] + 8.0, (after + left) * 0.5);
    [
        egui::pos2(r[0] - 2.0, y),
        egui::pos2(after + 4.0, y),
        egui::pos2(mid, y),
        egui::pos2(left - 4.0, y),
        egui::pos2(mid, r[1] + 21.0),
    ]
}

#[test]
fn v1277_docked_header_bar_opens_the_slot_menu() {
    let mut app = headless_app("v1277docked");
    let ctx = egui::Context::default();
    v1277_settle(&mut app, &ctx);
    for idx in [0, 3] {
        let name = win_title(&app, idx);
        let title = galley_at(&mut app, &ctx, &name).expect("title");
        for p in v1277_blank(&app, idx, title.right()).into_iter().chain([title.center()]) {
            v1277_rclick(&mut app, &ctx, p);
            assert!(v1277_menu_open(&mut app, &ctx), "window {idx}: no menu at {p:?}");
            v1277_dismiss(&mut app, &ctx);
        }
    }
    // Buttons keep their own click: collapse, not the menu.
    let dash = galley_at(&mut app, &ctx, "\u{2013}").expect("collapse button").center();
    v1277_rclick(&mut app, &ctx, dash);
    assert!(!v1277_menu_open(&mut app, &ctx), "a header button is not blank bar");
    click_pt(&mut app, &ctx, dash);
    frame(&mut app, &ctx, vec![]);
    assert!(app.dock_collapsed.iter().any(|c| *c), "collapse button still works");
    assert!(!v1277_menu_open(&mut app, &ctx));
}

#[test]
fn v1277_tabbed_header_bar_opens_the_shown_tabs_menu() {
    let mut app = headless_app("v1277tabbed");
    let ctx = egui::Context::default();
    v1277_settle(&mut app, &ctx);
    dock_tab_into(&mut app, 1, 0);
    set_group_active(&mut app, 0);
    v1277_settle(&mut app, &ctx);
    assert_eq!(app.tab_rects.len(), 2, "tab group painted");
    let tabs_right = app.tab_rects.iter().map(|(_, q)| q[0] + q[2]).fold(0.0f32, f32::max);
    let r = app.dock_rects[0];
    let left = v1277_buttons(&app, 0).left();
    // A narrow group leaves no blank beside the tabs: take the strip below.
    let beside = if left - tabs_right > 6.0 {
        egui::pos2((tabs_right + left) * 0.5, r[1] + 8.0)
    } else {
        egui::pos2(r[0] + 40.0, r[1] + 22.0)
    };
    for p in [egui::pos2(r[0] - 2.0, r[1] + 8.0), beside] {
        v1277_rclick(&mut app, &ctx, p);
        assert!(v1277_menu_open(&mut app, &ctx), "tabbed: no menu at {p:?}");
        assert!(
            galley_at(&mut app, &ctx, "detach into own slot").is_some(),
            "the group's menu"
        );
        v1277_dismiss(&mut app, &ctx);
    }
}

#[test]
fn v1277_floating_header_bar_menu_drag_and_double_click() {
    let mut app = headless_app("v1277float");
    let ctx = egui::Context::default();
    v1277_settle(&mut app, &ctx);
    undock_to(&mut app, 0, [500.0, 200.0]);
    v1277_settle(&mut app, &ctx);
    let r = win_rect(&app, 0);
    let dock = win_dock_btn_rect(&r);
    let title = galley_at(&mut app, &ctx, "ASSET RACK").expect("float title");
    let y = title.center().y;
    let points = [
        egui::pos2(r[0] + 3.0, y),
        egui::pos2(title.left() - 6.0, y),
        egui::pos2(title.right() + 6.0, y),
        egui::pos2(dock.left() - 6.0, y),
        egui::pos2(title.right() + 6.0, r[1] + 31.0),
        egui::pos2(dock.right() + 8.0, y),
    ];
    for p in points {
        v1277_rclick(&mut app, &ctx, p);
        assert!(matches!(app.win_menu, Some((0, _))), "floating: no menu at {p:?} rect {r:?}");
        v1277_dismiss(&mut app, &ctx);
    }
    // The lower blank strip also takes the double-click.
    v1277_double_click(&mut app, &ctx, points[4]);
    assert!(is_docked(&app, 0), "double-click on the blank float bar docked it");
    // ... and back out from the blank docked bar.
    let title = galley_at(&mut app, &ctx, "ASSET RACK").expect("docked title");
    let blank = v1277_blank(&app, 0, title.right())[3];
    v1277_double_click(&mut app, &ctx, blank);
    assert!(!is_docked(&app, 0), "double-click on the blank docked bar floated it");
    // Drag from the lower blank strip re-docks on an edge.
    let r = win_rect(&app, 0);
    let from = egui::pos2(r[0] + 60.0, r[1] + 31.0);
    let to = egui::pos2(1436.0, 420.0);
    frame(&mut app, &ctx, vec![moved(from)]);
    frame(&mut app, &ctx, vec![moved(from), btn(from, egui::PointerButton::Primary, true)]);
    frame(&mut app, &ctx, vec![moved(from.lerp(to, 0.5))]);
    frame(&mut app, &ctx, vec![moved(to)]);
    frame(&mut app, &ctx, vec![btn(to, egui::PointerButton::Primary, false)]);
    v1277_settle(&mut app, &ctx);
    assert!(is_docked(&app, 0) && dock_edge(&app, 0) == 1, "drag re-docked right");
}
