// v1253 (card t_fab837b1): "Quantize clips" toolbar icon. The picker row and
// the icon are clicked through real frames.
const V1253: &str = "Quantize clips";

fn v1253_app(tag: &str) -> (App, egui::Context) {
    let (mut app, ctx) = v1101_toolbar_app(tag);
    assert!(toolbar_icon_probe(&mut app, &ctx, 1440.0, V1253).is_none(), "starts hidden");
    open_arranger_tool_picker(&mut app, &ctx);
    let row = painted_text_rect(&ctx, &mut app, V1253).expect("picker row");
    click_pt(&mut app, &ctx, row.center());
    frame(&mut app, &ctx, vec![]);
    dismiss_arranger_tool_picker(&mut app, &ctx);
    app.backend.engine.set_sample_rate(48_000);
    app.sample_rate = 48_000;
    app.metro_bpm = "120".into();
    app.snap_on = true;
    app.snap_custom = Some(16); // 1/16 at 120 bpm = 6000 samples
    frame(&mut app, &ctx, vec![]);
    (app, ctx)
}

#[test]
fn v1253_quantize_clips_nearest_line_keeps_lengths_one_undo() {
    let (mut app, ctx) = v1253_app("v1253-snap");
    assert_eq!(app.snap_unit(), 6_000.0);
    let asset = app.arr.tracks[0].lanes[0].clips[0].asset;
    // Rounds down, rounds up, and an unselected bystander.
    let down = Clip { pos: 7_000, cut: 100, play_len: Some(5_000), ..Clip::new(asset, 0) };
    app.arr.tracks[0].lanes[0].clips[0] = down;
    app.arr.insert(1, 0, Clip::new(asset, 15_100));
    app.arr.insert(2, 0, Clip::new(asset, 7_000));
    app.sel_clips = vec![(0, 0, 0), (1, 0, 0)];
    // History is observed by the logic tick, which only frame_keys drives.
    frame_keys(&mut app, &ctx, vec![]);
    frame_keys(&mut app, &ctx, vec![]);
    let before = app.arr.clone();
    let steps = app.hist.undo_len();

    let icon = toolbar_icon_probe(&mut app, &ctx, 1440.0, V1253).expect("shown");
    assert!(!icon.disabled && icon.vector, "enabled vector icon");
    click_pt(&mut app, &ctx, icon.rect.center());
    frame_keys(&mut app, &ctx, vec![]);

    let mut want = before.clone();
    want.move_clip(0, 0, 0, 6_000);
    want.move_clip(1, 0, 0, 18_000);
    assert_eq!(app.arr, want, "only the selected starts move: {}", app.status);
    assert_eq!(app.sel_clips, [(0, 0, 0), (1, 0, 0)], "selection stays");
    assert_eq!(app.status, "quantized 2 clip(s) \u{b7} 1/16");
    assert_eq!(app.hist.undo_len(), steps + 1, "one history entry");

    click_pt(&mut app, &ctx, icon.rect.center());
    frame_keys(&mut app, &ctx, vec![]);
    assert_eq!(app.status, "quantize: already on the 1/16 grid");
    assert_eq!(app.hist.undo_len(), steps + 1, "no empty undo step");

    v377_combo(&mut app, &ctx, egui::Key::Z, false);
    assert_eq!(app.arr, before, "one Ctrl+Z restores both clips");
}

#[test]
fn v1253_quantize_clips_disabled_with_reason() {
    let (mut app, ctx) = v1253_app("v1253-gate");
    app.arr.tracks[0].lanes[0].clips[0].pos = 7_000;
    for (selected, snap_on, reason) in [
        (false, true, "Select clips first."),
        (true, false, "Turn snap on first."),
    ] {
        app.sel_clips = if selected { vec![(0, 0, 0)] } else { Vec::new() };
        app.snap_on = snap_on;
        frame(&mut app, &ctx, vec![]);
        let icon = toolbar_icon_probe(&mut app, &ctx, 1440.0, V1253).expect("shown, not hidden");
        assert!(icon.disabled, "{reason}");
        let tips = hover_until_tip(&mut app, &ctx, icon.rect.center(), &[reason]);
        assert!(tips.iter().any(|s| s.contains(reason)), "{tips:?}");
        click_pt(&mut app, &ctx, icon.rect.center());
        frame(&mut app, &ctx, vec![]);
        assert_eq!(app.arr.tracks[0].lanes[0].clips[0].pos, 7_000, "disabled click: {reason}");
    }
}
