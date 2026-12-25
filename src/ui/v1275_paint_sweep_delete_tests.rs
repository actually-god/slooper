// v1275 (card t_f916a0c2): with Paint on, a right drag deletes the clips it
// crosses. Driven through the real toolbar icon and real lane drags; reuses
// the v1252 app and lane coordinates.

/// Clips at 0.0, 1.5 and 3.0 s on track 0 and at 1.5 s on track 1.
fn v1275_app(tag: &str) -> (App, egui::Context, u64) {
    let (mut app, ctx, a, sr) = v1252_app(tag);
    for (t, pos) in [(0, 0), (0, sr * 3 / 2), (0, sr * 3), (1, sr * 3 / 2)] {
        app.arr.insert(t, 0, Clip::new(a as u32, pos));
    }
    for _ in 0..3 {
        frame_keys(&mut app, &ctx, vec![]);
    }
    (app, ctx, sr)
}

/// Right press at the first point, move through the rest, release, idle.
fn v1275_right_drag(app: &mut App, ctx: &egui::Context, pts: &[egui::Pos2]) -> egui::CursorIcon {
    frame_keys(app, ctx, vec![moved(pts[0]), btn(pts[0], egui::PointerButton::Secondary, true)]);
    for p in &pts[1..] {
        frame_keys(app, ctx, vec![moved(*p)]);
    }
    let last = *pts.last().unwrap();
    let cursor = v386_frame_cursor(app, ctx, vec![moved(last)]);
    frame_keys(app, ctx, vec![btn(last, egui::PointerButton::Secondary, false)]);
    frame_keys(app, ctx, vec![]);
    cursor
}

#[test]
fn v1275_right_drag_removes_crossed_clips_as_one_undo_step() {
    let (mut app, ctx, sr) = v1275_app("v1275-sweep");
    v1252_click_icon(&mut app, &ctx);
    app.sel_asset = None; // deleting needs no asset to paint
    let assets = app.assets.len();
    let steps = app.hist.undo_len();
    // Over the clip at 0 s, then down across track 1's clip at 1.5 s.
    let path = [v1252_at(&app, 0, 1.0), v1252_at(&app, 0, 0.3), v1252_at(&app, 1, 1.9)];
    let cursor = v1275_right_drag(&mut app, &ctx, &path);
    assert_eq!(cursor, ROLL_SWEEP_CURSOR, "the sweep shows its cursor");
    assert_eq!(v1252_starts(&app, 1, sr), Vec::<f64>::new(), "crosses tracks");
    assert_eq!(v1252_starts(&app, 0, sr), [1.5, 3.0], "clips off the path stay");
    assert_eq!(app.assets.len(), assets, "asset files stay");
    assert_eq!(app.hist.undo_len(), steps + 1, "the whole sweep commits once");
    assert!(
        galley_at_last(&mut app, &ctx, "Copy  (Ctrl+C)").is_none(),
        "a drag opens no clip menu"
    );
    v377_combo(&mut app, &ctx, egui::Key::Z, false);
    assert_eq!(v1252_starts(&app, 0, sr), [0.0, 1.5, 3.0]);
    assert_eq!(v1252_starts(&app, 1, sr), [1.5], "one undo brings all back");
}

#[test]
fn v1275_fast_flick_counts_the_release_frame() {
    let (mut app, ctx, sr) = v1275_app("v1275-flick");
    v1252_click_icon(&mut app, &ctx);
    let (from, to) = (v1252_at(&app, 0, 1.0), v1252_at(&app, 0, 3.4));
    let steps = app.hist.undo_len();
    frame_keys(&mut app, &ctx, vec![moved(from), btn(from, egui::PointerButton::Secondary, true)]);
    frame_keys(&mut app, &ctx, vec![moved(to), btn(to, egui::PointerButton::Secondary, false)]);
    frame_keys(&mut app, &ctx, vec![]);
    assert_eq!(v1252_starts(&app, 0, sr), [0.0], "both clips on the segment go");
    assert_eq!(app.hist.undo_len(), steps + 1);
}

#[test]
fn v1275_right_click_without_drag_keeps_the_clip_menu() {
    let (mut app, ctx, sr) = v1275_app("v1275-click");
    v1252_click_icon(&mut app, &ctx);
    let p = v1252_at(&app, 0, 1.8);
    // A hand tremor inside the click radius is still a click.
    v1275_right_drag(&mut app, &ctx, &[p, p + egui::vec2(3.0, 0.0)]);
    assert_eq!(v1252_starts(&app, 0, sr), [0.0, 1.5, 3.0], "nothing removed");
    assert!(
        galley_at_last(&mut app, &ctx, "Copy  (Ctrl+C)").is_some(),
        "the clip menu opens"
    );
}

#[test]
fn v1275_right_drag_with_paint_off_or_alt_removes_nothing() {
    let (mut app, ctx, sr) = v1275_app("v1275-off");
    let path = [v1252_at(&app, 0, 1.0), v1252_at(&app, 0, 3.4)];
    v1275_right_drag(&mut app, &ctx, &path);
    assert_eq!(v1252_starts(&app, 0, sr), [0.0, 1.5, 3.0], "Paint off");
    v1252_click_icon(&mut app, &ctx);
    // Shift is its own sweep since v1311.
    let alt = egui::Modifiers::ALT;
    let mut raw_press = btn(path[0], egui::PointerButton::Secondary, true);
    if let egui::Event::PointerButton { modifiers, .. } = &mut raw_press {
        *modifiers = alt;
    }
    frame_keys(&mut app, &ctx, vec![egui::Event::ModifiersChanged(alt), moved(path[0]), raw_press]);
    frame_keys(&mut app, &ctx, vec![moved(path[1])]);
    frame_keys(&mut app, &ctx, vec![btn(path[1], egui::PointerButton::Secondary, false)]);
    assert_eq!(v1252_starts(&app, 0, sr), [0.0, 1.5, 3.0], "Alt held");
}
