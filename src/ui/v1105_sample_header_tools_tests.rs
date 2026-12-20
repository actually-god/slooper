// Drive the sample header through the real strip, not direct widget calls.
fn v1105_selected_sample(tag: &str) -> (App, egui::Context, u32, String) {
    let (mut app, ctx, asset) = v1102_audio_clip_app(tag);
    app.select_one((0, 0, 0));
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    let key = app.assets[asset as usize].path.to_string_lossy().into_owned();
    (app, ctx, asset, key)
}

fn v1105_secondary_click(app: &mut App, ctx: &egui::Context, p: egui::Pos2) {
    use egui::PointerButton::Secondary;
    frame(app, ctx, vec![moved(p)]);
    frame(app, ctx, vec![btn(p, Secondary, true)]);
    frame(app, ctx, vec![btn(p, Secondary, false)]);
    frame(app, ctx, vec![]);
}

#[test]
fn v1105_sample_picker_stays_reachable_with_no_tools() {
    let (mut app, ctx, asset, key) = v1105_selected_sample("v1105-picker");
    let clip = app.arr.tracks[0].lanes[0].clips[0];
    let audio = app.assets[asset as usize].data.clone();
    assert!(galley_at(&mut app, &ctx, "reverse").is_none(), "Reverse is opt-in");
    let anchor = galley_at(&mut app, &ctx, "Sample").expect("Sample group even with nothing enabled");
    v1105_secondary_click(&mut app, &ctx, anchor.center());
    assert!(galley_at(&mut app, &ctx, "Sample tools").is_some(), "labeled picker");
    let item = galley_at_last(&mut app, &ctx, "Reverse").expect("registered Reverse checklist row");
    click_pt(&mut app, &ctx, item.center());
    assert!(galley_at(&mut app, &ctx, "reverse").is_some(), "Reverse shown in header");
    assert!(app.status.contains("Reverse shown"));
    let item = galley_at_last(&mut app, &ctx, "Reverse").expect("checklist stays open");
    click_pt(&mut app, &ctx, item.center());
    assert!(galley_at(&mut app, &ctx, "reverse").is_none(), "Reverse hidden from header");
    assert!(app.status.contains("Reverse hidden"));
    assert!(app.sample_edits.get(&key).is_none(), "membership is not an edit");
    assert!(std::sync::Arc::ptr_eq(&audio, &app.assets[asset as usize].data));
    let after = app.arr.tracks[0].lanes[0].clips[0];
    assert_eq!((clip.gain, clip.fade_in, clip.fade_out), (after.gain, after.fade_in, after.fade_out));
    assert_eq!(app.sel_clips, vec![(0, 0, 0)]);
    assert!(galley_at(&mut app, &ctx, "Edit sample").is_some());
    assert!(app.sample_edit_win.is_none());
}
