// Accessible-bounds probe for the square "Nudge earlier" icon (no galley).
fn v1124_icon(app: &mut App, ctx: &egui::Context) -> Option<(egui::Rect, bool, bool, Option<String>)> {
    let mut out = ctx.run_ui(egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    }, |ui| app.ui_root(ui));
    let tree = out.platform_output.accesskit_update.take().expect("accessibility enabled");
    let mut icons = tree.nodes.iter().filter(|(_, node)| {
        node.role() == egui::accesskit::Role::Button && node.label() == Some("Nudge earlier")
    });
    let found = icons.next().map(|(_, node)| {
        let b = node.bounds().expect("Nudge earlier bounds");
        let rect = egui::Rect::from_min_max(
            egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32),
        );
        // The shaft and both diagonals meet at the left-hand tip.
        let mut strokes = [false; 3];
        for cs in &out.shapes {
            let egui::epaint::Shape::LineSegment { points, .. } = &cs.shape else { continue };
            if !points.iter().all(|p| rect.contains(*p) && cs.clip_rect.contains(*p)) { continue; }
            let [a, b] = *points;
            let (tip, tail) = if a.x < b.x { (a, b) } else { (b, a) };
            if tip.x < rect.center().x && (tip.y - rect.center().y).abs() < 0.1 {
                strokes[0] |= tail.x > rect.center().x && tail.y == tip.y;
                strokes[1] |= tail.x > tip.x && tail.y < tip.y;
                strokes[2] |= tail.x > tip.x && tail.y > tip.y;
            }
        }
        (rect, node.is_disabled(), strokes == [true; 3], node.keyboard_shortcut().map(str::to_owned))
    });
    assert!(icons.next().is_none(), "one accessible Nudge earlier button");
    out.textures_delta.clear();
    found
}

fn v1124_toggle(app: &mut App, ctx: &egui::Context) {
    let tools = painted_text_rect(ctx, app, "Tools").expect("Tools button");
    click_pt(app, ctx, tools.center());
    frame(app, ctx, vec![]);
    let row = painted_text_rect(ctx, app, "Nudge earlier").expect("Tools has a Nudge earlier row");
    click_pt(app, ctx, row.center());
    frame(app, ctx, vec![]);
    click_pt(app, ctx, tools.center()); // close the checklist without Escape
    frame(app, ctx, vec![]);
}

fn v1124_grid(tag: &str) -> (App, egui::Context) {
    let (mut app, ctx) = v1101_toolbar_app(tag);
    app.sample_rate = 48_000;
    app.metro_bpm = "120".into();
    app.snap_on = true;
    app.snap_sub = 0; // quarter note = 24_000 samples
    app.arr.tracks[0].lanes[0].clips[0].pos = 96_000;
    (app, ctx)
}

#[test]
fn v1124_nudge_earlier_icon_moves_clip_not_focused_roll_notes_and_undoes() {
    let (mut app, ctx) = v1124_grid("v1124-nudge");
    app.sel_clips = vec![(0, 0, 0)];
    assert!(v1124_icon(&mut app, &ctx).is_none(), "Nudge earlier starts hidden");
    v1124_toggle(&mut app, &ctx);
    assert_eq!(app.status, "Toolbar: Nudge earlier shown");

    // Bring up the roll through the real UI and let its canvas paint before
    // seeding keyboard focus; the frame clears focus on unpainted rolls.
    assert!(open_roll_headless(&mut app, &ctx).width() > 300.0);
    {
        let roll = app.piano_roll.as_mut().unwrap();
        roll.pat.notes.clear();
        roll.pat.notes.push(crate::midipat::Note { ch: 0, note: 60, vel: 100, press: 0, start: 480, len: 240, bend: None });
        roll.sel_notes = vec![0];
        roll.focused = true;
    }
    app.select_one((0, 0, 0));
    frame(&mut app, &ctx, vec![]);
    frame_keys(&mut app, &ctx, vec![]); // seed the pre-nudge undo base
    let before = app.piano_roll.as_ref().unwrap().pat.notes.clone();

    app.short_keys[MidiAction::idx(MidiAction::NudgeLeft)] = Some(egui::Key::F8);
    let (icon, disabled, vector, key) = v1124_icon(&mut app, &ctx).expect("icon visible");
    assert!(!disabled && vector && (icon.width() - icon.height()).abs() < 0.1, "enabled square vector icon: {icon:?}");
    assert_eq!(key.as_deref(), Some("F8"), "live key from short_keys");
    let tips = hover_until_tip(&mut app, &ctx, icon.center(), &["one snap step earlier"]);
    assert!(tips.iter().any(|s| s.contains("Nudge earlier (key: F8)") && s.contains("Shift+key moves one bar")), "hover shows the current binding and coarse-key behavior: {tips:?}");

    let roll = app.piano_roll.as_ref().unwrap();
    assert!(roll.focused && roll.sel_notes == [0], "the roll owns keyboard note nudges before this click");
    click_pt(&mut app, &ctx, icon.center());
    assert_eq!(app.arr.tracks[0].lanes[0].clips[0].pos, 96_000 - 24_000, "moved by the snap unit");
    assert_eq!(app.piano_roll.as_ref().unwrap().pat.notes, before, "roll notes untouched");
    assert!(app.status.contains("nudged 1 clip(s) earlier"), "echo: {}", app.status);

    v377_combo(&mut app, &ctx, egui::Key::Z, false);
    assert_eq!(app.arr.tracks[0].lanes[0].clips[0].pos, 96_000, "one undo restores the position");

    app.snap_on = false;
    app.select_one((0, 0, 0)); // undo cleared the selection
    let (icon, ..) = v1124_icon(&mut app, &ctx).expect("icon still visible after undo");
    click_pt(&mut app, &ctx, icon.center());
    assert_eq!(app.arr.tracks[0].lanes[0].clips[0].pos, 96_000 - 1, "snap off moves one sample");

    app.snap_on = true;
    app.arr.tracks[0].lanes[0].clips[0].pos = 0;
    frame(&mut app, &ctx, vec![]);
    let (icon, ..) = v1124_icon(&mut app, &ctx).expect("icon visible");
    click_pt(&mut app, &ctx, icon.center());
    assert_eq!(app.arr.tracks[0].lanes[0].clips[0].pos, 0);
    assert_eq!(app.status, "nudge: already at the timeline start");
}

#[test]
fn v1124_nudge_earlier_disabled_without_selection_and_key_works_when_hidden() {
    let (mut app, ctx) = v1124_grid("v1124-disabled");
    app.sel_clips.clear();
    v1124_toggle(&mut app, &ctx);
    let (icon, disabled, _, _) = v1124_icon(&mut app, &ctx).expect("disabled, not hidden");
    assert!(disabled, "empty selection disables the icon");
    let tips = hover_until_tip(&mut app, &ctx, icon.center(), &["Select clips first"]);
    assert!(tips.iter().any(|s| s.contains("Select clips first")), "disabled reason: {tips:?}");
    let status = app.status.clone();
    click_pt(&mut app, &ctx, icon.center());
    assert_eq!(app.arr.tracks[0].lanes[0].clips[0].pos, 96_000, "disabled click runs nothing");
    assert_eq!(app.status, status);

    // Hide it again: visibility is independent of the Left-arrow command.
    v1124_toggle(&mut app, &ctx);
    assert_eq!(app.status, "Toolbar: Nudge earlier hidden");
    assert!(v1124_icon(&mut app, &ctx).is_none());
    assert!(v1101_split_icon(&mut app, &ctx, 1440.0).is_some(), "Split visibility is independent");
    app.select_one((0, 0, 0));
    let ctx = egui::Context::default();
    v363_key(&mut app, &ctx, egui::Key::ArrowLeft, egui::Modifiers::NONE);
    assert_eq!(app.arr.tracks[0].lanes[0].clips[0].pos, 96_000 - 24_000, "Left arrow still nudges with the icon hidden");
}
