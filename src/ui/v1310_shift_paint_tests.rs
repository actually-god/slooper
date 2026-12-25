// v1310 (card t_609c44bf): Shift+left-drag paints arranger clips with the
// toolbar Paint tool off. Reuses the v1252 app and lane coordinates: 0.5 s
// grid, 0.75 s asset, so copies step 1.0 s.

/// Shift down, press, move through each point, release, Shift up.
fn v1310_drag(app: &mut App, ctx: &egui::Context, secs: &[f32]) -> egui::CursorIcon {
    frame_keys(app, ctx, vec![v386_shift(true)]);
    let cursor = v1252_drag(app, ctx, 0, secs);
    frame_keys(app, ctx, vec![v386_shift(false)]);
    cursor
}

#[test]
fn v1310_shift_drag_paints_with_the_tool_off_as_one_undo_step() {
    let (mut app, ctx, a, sr) = v1252_app("v1310-drag");
    assert!(!app.asset_paint);
    let steps = app.hist.undo_len();
    let cursor = v1310_drag(&mut app, &ctx, &[0.2, 0.9, 2.1, 3.4]);
    assert_eq!(cursor, ROLL_PAINT_CURSOR);
    assert_eq!(v1252_starts(&app, 0, sr), [0.0, 1.0, 2.0, 3.0]);
    assert!(app.arr.tracks[0].lanes[0].clips.iter().all(|c| c.asset == a as u32));
    assert!(!app.asset_paint, "Shift does not arm the toolbar tool");
    assert_eq!(app.hist.undo_len(), steps + 1, "one stroke, one undo step");
    v377_combo(&mut app, &ctx, egui::Key::Z, false);
    assert!(v1252_starts(&app, 0, sr).is_empty());
}

#[test]
fn v1310_shift_hover_shows_the_paint_cursor_only_when_it_would_paint() {
    let (mut app, ctx, _, _) = v1252_app("v1310-hover");
    let p = v1252_at(&app, 0, 1.0);
    let hover = |app: &mut App, m: egui::Modifiers| {
        frame_keys(app, &ctx, vec![egui::Event::ModifiersChanged(m), moved(p)]);
        v386_frame_cursor(app, &ctx, vec![moved(p)])
    };
    assert_eq!(hover(&mut app, egui::Modifiers::SHIFT), ROLL_PAINT_CURSOR);
    assert_ne!(hover(&mut app, egui::Modifiers::NONE), ROLL_PAINT_CURSOR);
    let ctrl_shift = egui::Modifiers { ctrl: true, command: true, ..egui::Modifiers::SHIFT };
    assert_ne!(hover(&mut app, ctrl_shift), ROLL_PAINT_CURSOR, "Ctrl keeps its meaning");
    app.sel_asset = None;
    assert_ne!(hover(&mut app, egui::Modifiers::SHIFT), ROLL_PAINT_CURSOR, "nothing to paint");
}

/// The roll's v860 rule: Shift up pauses the stroke, Shift down resumes it
/// from the pointer without filling what was crossed in between.
#[test]
fn v1310_releasing_shift_pauses_and_resuming_does_not_backfill() {
    let (mut app, ctx, _, sr) = v1252_app("v1310-pause");
    let steps = app.hist.undo_len();
    let at: Vec<egui::Pos2> = [0.2, 1.2, 3.4, 5.2].iter().map(|s| v1252_at(&app, 0, *s)).collect();
    frame_keys(&mut app, &ctx, vec![v386_shift(true), moved(at[0])]);
    frame_keys(&mut app, &ctx, vec![btn(at[0], egui::PointerButton::Primary, true)]);
    frame_keys(&mut app, &ctx, vec![moved(at[1])]);
    frame_keys(&mut app, &ctx, vec![v386_shift(false)]);
    let paused = v386_frame_cursor(&mut app, &ctx, vec![moved(at[2])]);
    assert_eq!(paused, ROLL_PAINT_CURSOR, "the live stroke keeps its cursor");
    assert_eq!(v1252_starts(&app, 0, sr), [0.0, 1.0], "paused: nothing placed");
    frame_keys(&mut app, &ctx, vec![v386_shift(true), moved(at[2])]);
    assert_eq!(v1252_starts(&app, 0, sr), [0.0, 1.0], "resume in place adds nothing");
    frame_keys(&mut app, &ctx, vec![moved(at[3])]);
    frame_keys(&mut app, &ctx, vec![btn(at[3], egui::PointerButton::Primary, false)]);
    frame_keys(&mut app, &ctx, vec![v386_shift(false)]);
    assert_eq!(v1252_starts(&app, 0, sr), [0.0, 1.0, 4.0, 5.0]);
    assert_eq!(app.hist.undo_len(), steps + 1, "still one stroke");
}

/// With the toolbar tool on, letting go of Shift does not pause the stroke.
#[test]
fn v1310_armed_paint_keeps_the_stroke_after_shift_is_released() {
    let (mut app, ctx, _, sr) = v1252_app("v1310-armed");
    v1252_click_icon(&mut app, &ctx);
    let (from, to) = (v1252_at(&app, 0, 0.2), v1252_at(&app, 0, 3.4));
    frame_keys(&mut app, &ctx, vec![v386_shift(true), moved(from)]);
    frame_keys(&mut app, &ctx, vec![btn(from, egui::PointerButton::Primary, true)]);
    frame_keys(&mut app, &ctx, vec![v386_shift(false), moved(to)]);
    frame_keys(&mut app, &ctx, vec![btn(to, egui::PointerButton::Primary, false)]);
    assert_eq!(v1252_starts(&app, 0, sr), [0.0, 1.0, 2.0, 3.0]);
}

#[test]
fn v1310_shift_press_on_a_clip_neither_range_selects_nor_edits() {
    let (mut app, ctx, a, sr) = v1252_app("v1310-onclip");
    for s in [0, 2, 4] {
        app.arr.insert(0, 0, Clip::new(a as u32, s * sr));
    }
    frame_keys(&mut app, &ctx, vec![]);
    let before = app.arr.tracks[0].lanes[0].clips.clone();
    app.select_one((0, 0, 0));
    v1310_drag(&mut app, &ctx, &[4.3]);
    assert_eq!(app.arr.tracks[0].lanes[0].clips, before, "occupied press changes nothing");
    assert!(app.sel_clips.len() < 2, "no range select: {:?}", app.sel_clips);
}
