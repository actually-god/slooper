// Square icons have no text galley: aim at the accessible button bounds.
fn v1125_icon(app: &mut App, ctx: &egui::Context) -> Option<(egui::Rect, bool, bool, Option<String>)> {
    let mut out = ctx.run_ui(egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    }, |ui| app.ui_root(ui));
    let tree = out.platform_output.accesskit_update.take().expect("accessibility enabled");
    let mut icons = tree.nodes.iter().filter(|(_, node)| {
        node.role() == egui::accesskit::Role::Button && node.label() == Some("Nudge later")
    });
    let found = icons.next().map(|(_, node)| {
        let b = node.bounds().expect("Nudge later bounds");
        let rect = egui::Rect::from_min_max(
            egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32),
        );
        // The shaft and both diagonals meet at the right-hand tip.
        let mut strokes = [false; 3];
        for cs in &out.shapes {
            let egui::epaint::Shape::LineSegment { points, .. } = &cs.shape else { continue };
            if !points.iter().all(|p| rect.contains(*p) && cs.clip_rect.contains(*p)) { continue; }
            let [a, b] = *points;
            let (tail, tip) = if a.x < b.x { (a, b) } else { (b, a) };
            if tip.x > rect.center().x && (tip.y - rect.center().y).abs() < 0.1 {
                strokes[0] |= tail.x < rect.center().x && tail.y == tip.y;
                strokes[1] |= tail.x < tip.x && tail.y < tip.y;
                strokes[2] |= tail.x < tip.x && tail.y > tip.y;
            }
        }
        (rect, node.is_disabled(), strokes == [true; 3], node.keyboard_shortcut().map(str::to_owned))
    });
    assert!(icons.next().is_none(), "one accessible Nudge later button");
    out.textures_delta.clear();
    found
}

fn v1125_toggle_picker(app: &mut App, ctx: &egui::Context, expect_status: &str) {
    let tools = painted_text_rect(ctx, app, "Tools").expect("Tools button");
    click_pt(app, ctx, tools.center());
    frame(app, ctx, vec![]);
    let row = painted_text_rect(ctx, app, "Nudge later").expect("Tools has a Nudge later row");
    click_pt(app, ctx, row.center());
    frame(app, ctx, vec![]);
    assert_eq!(app.status, expect_status);
    // Close the checklist without Escape (which deliberately clears selection).
    click_pt(app, ctx, tools.center());
    frame(app, ctx, vec![]);
}

fn v1125_pos(app: &App) -> u64 {
    app.arr.tracks[0].lanes[0].clips[0].pos
}

#[test]
fn v1125_toolbar_nudge_later_moves_clips_not_focused_roll_notes() {
    let (mut app, ctx) = v1101_toolbar_app("v1125-nudge");
    app.sample_rate = 48_000;
    app.metro_bpm = "120".into();
    app.snap_on = true;
    app.snap_sub = 0; // quarter = 24_000 samples
    assert!(v1125_icon(&mut app, &ctx).is_none(), "Nudge later starts hidden");
    v1125_toggle_picker(&mut app, &ctx, "Toolbar: Nudge later shown");
    let (icon, disabled, vector, key) = v1125_icon(&mut app, &ctx).expect("shown");
    assert!(!disabled && vector && (icon.width() - icon.height()).abs() < 0.1, "enabled square vector icon: {icon:?}");
    assert_eq!(key.as_deref(), Some(key_display(egui::Key::ArrowRight).as_str()));
    app.short_keys[MidiAction::idx(MidiAction::NudgeRight)] = Some(egui::Key::F7);
    assert_eq!(v1125_icon(&mut app, &ctx).unwrap().3.as_deref(), Some("F7"), "hint follows the binding");
    let tips = hover_until_tip(&mut app, &ctx, icon.center(), &["one snap step later"]);
    assert!(tips.iter().any(|s| s.contains("key: F7")), "live key in hover: {tips:?}");
    app.short_keys[MidiAction::idx(MidiAction::NudgeRight)] = Some(egui::Key::ArrowRight);

    // Focused piano roll: the icon is the ARRANGER seam, notes stay put.
    let canvas = open_roll_headless(&mut app, &ctx);
    assert!(canvas.width() > 300.0);
    {
        let r = app.piano_roll.as_mut().unwrap();
        r.pat.notes.clear();
        r.pat.notes.push(crate::midipat::Note { ch: 0, note: 60, vel: 100, press: 0, start: 240, len: 120, bend: None });
        r.sel_notes = vec![0];
        r.focused = true;
    }
    app.select_one((0, 0, 0));
    frame(&mut app, &ctx, vec![]);
    frame_keys(&mut app, &ctx, vec![]); // seed the history base before the edit
    let before = v1125_pos(&app);
    let (icon, disabled, _, _) = v1125_icon(&mut app, &ctx).expect("still shown with the roll open");
    assert!(!disabled);
    let roll = app.piano_roll.as_ref().unwrap();
    assert!(roll.focused && roll.sel_notes == [0], "the roll owns note nudges before this click");
    let notes = roll.pat.notes.clone();
    v1101_toolbar_click(&mut app, &ctx, icon.center(), egui::PointerButton::Primary);
    assert_eq!(v1125_pos(&app), before + 24_000, "clip moved one snap unit later: {}", app.status);
    assert!(app.status.contains("nudged 1 clip"), "echo: {}", app.status);
    assert_eq!(app.piano_roll.as_ref().unwrap().pat.notes, notes, "roll notes untouched");
    v377_combo(&mut app, &ctx, egui::Key::Z, false);
    assert_eq!(v1125_pos(&app), before, "one undo restores: {}", app.status);
}

#[test]
fn v1125_toolbar_nudge_later_waits_for_clip_drag_or_resize_to_finish() {
    let (mut app, ctx) = v1101_toolbar_app("v1125-drag");
    app.sample_rate = 48_000;
    v1125_toggle_picker(&mut app, &ctx, "Toolbar: Nudge later shown");
    for edge in [false, true] {
        let clip = first_clip_rect(&mut app, &ctx);
        let p = if edge { clip.right_center() - egui::vec2(2.0, 0.0) } else { clip.center() };
        frame(&mut app, &ctx, vec![moved(p), btn(p, egui::PointerButton::Primary, true)]);
        assert_eq!((app.drag_clip.is_some(), app.clip_resize.is_some()), (!edge, edge));
        assert!(!app.sel_clips.is_empty());
        assert!(v1125_icon(&mut app, &ctx).unwrap().1, "disabled during clip gesture");
        frame(&mut app, &ctx, vec![btn(p, egui::PointerButton::Primary, false)]);
        assert!(!v1125_icon(&mut app, &ctx).unwrap().1, "available again on release");
    }
}

#[test]
fn v1125_toolbar_nudge_later_is_disabled_not_hidden_and_key_works_when_hidden() {
    let (mut app, ctx) = v1101_toolbar_app("v1125-vis");
    app.sample_rate = 48_000;
    app.metro_bpm = "120".into();
    app.snap_on = true;
    app.snap_sub = 0;
    app.sel_clips.clear();
    v1125_toggle_picker(&mut app, &ctx, "Toolbar: Nudge later shown");
    let (icon, disabled, _, _) = v1125_icon(&mut app, &ctx).expect("visible with no selection");
    assert!(disabled, "empty selection disables, never hides");
    let tips = hover_until_tip(&mut app, &ctx, icon.center(), &["Select clips first"]);
    assert!(tips.iter().any(|s| s.contains("Select clips first")), "reason in hover: {tips:?}");
    let before = v1125_pos(&app);
    click_pt(&mut app, &ctx, icon.center());
    assert_eq!(v1125_pos(&app), before, "disabled click runs nothing");
    app.select_one((0, 0, 0));
    assert_eq!(app.main_toolbar_visibility.get("nudge_later"), Some(&true));
    app.snap_on = false;
    let (icon, disabled, ..) = v1125_icon(&mut app, &ctx).unwrap();
    assert!(!disabled, "selection enables it");
    click_pt(&mut app, &ctx, icon.center());
    assert_eq!(v1125_pos(&app), before + 1, "snap off moves one sample");
    app.snap_on = true;
    let before = v1125_pos(&app);
    v1125_toggle_picker(&mut app, &ctx, "Toolbar: Nudge later hidden");
    assert_eq!(v1125_pos(&app), before, "the Tools row changes visibility only");
    assert!(v1125_icon(&mut app, &ctx).is_none());
    assert!(v1101_split_icon(&mut app, &ctx, 1440.0).is_some(), "Split visibility independent");
    frame_keys(&mut app, &ctx, vec![key_ev(egui::Key::ArrowRight, egui::Modifiers::NONE), key_up(egui::Key::ArrowRight, egui::Modifiers::NONE)]);
    assert_eq!(v1125_pos(&app), before + 24_000, "Right arrow still nudges with the icon hidden: {}", app.status);
}
