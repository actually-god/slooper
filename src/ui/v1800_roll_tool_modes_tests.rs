// v1800 (card t_2ed0aec5): Select, Erase and Pitch curve modes on the piano
// roll's toolbar. Rigs: v1750 (docked roll), v1120 (icon probe, picker),
// v1770/v1780 (clicks, history), v1320 (cursor), v377 (keys).

const V1800_MODES: [(&str, RollTool, ToolCursor); 4] = [
    ("Paint notes", RollTool::Paint, ToolCursor::RollPaint),
    ("Select", RollTool::Select, ToolCursor::RollSelect),
    ("Erase", RollTool::Erase, ToolCursor::RollErase),
    ("Pitch curve", RollTool::PitchCurve, ToolCursor::PitchCurve),
];

/// Docked roll on a sixteenth grid (120 ticks), scrolled so row 62 is
/// mid-canvas, holding `notes` (row, start tick, ticks long).
fn v1800_rig(tag: &str, notes: &[(u8, u32, u32)]) -> (App, egui::Context) {
    let (mut app, ctx) = v1750_docked_roll(tag);
    (app.snap_on, app.snap_sub, app.snap_custom) = (true, 3, None);
    let canvas = v1780_roll(&app).canvas_rect.unwrap();
    let r = app.piano_roll.as_mut().unwrap();
    r.vscroll_px = 62.5 * r.row_h - canvas.height() * 0.5;
    r.pat.notes = notes.iter().map(|&(n, start, len)| v386_note(n, start, len)).collect();
    r.sel_notes.clear();
    r.hist.reset();
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    (app, ctx)
}

/// Canvas point at `tick` in the middle of `row`.
fn v1800_at(app: &App, tick: f32, row: u8) -> egui::Pos2 {
    let r = v1780_roll(app);
    let c = r.canvas_rect.unwrap();
    let p = egui::pos2(
        c.min.x + 58.0 + tick / PPQ as f32 * r.px_per_beat,
        c.max.y - 10.0 + r.vscroll_px - r.row_h * (row as f32 + 0.5),
    );
    let floor = c.max.y - 10.0 - app.vel_lane_h - TRACK_SEP_HIT;
    assert!(p.x < c.max.x - 10.0 && p.y > c.min.y + ROLL_RULER_H && p.y < floor, "{p:?} on the note grid {c:?}");
    p
}

fn v1800_notes(app: &App) -> Vec<(u8, u32, u32)> {
    let mut notes: Vec<_> = v1780_roll(app).pat.notes.iter().map(|n| (n.note, n.start, n.len)).collect();
    notes.sort_unstable();
    notes
}

fn v1800_undo_len(app: &App) -> usize {
    v1780_roll(app).hist.undo_len()
}

/// Press at the first point, visit the rest, release at the last, then let the
/// roll record its undo step. Returns the status the release left.
fn v1800_stroke(app: &mut App, ctx: &egui::Context, button: egui::PointerButton, pts: &[egui::Pos2]) -> String {
    frame(app, ctx, vec![moved(pts[0]), btn(pts[0], button, true)]);
    for p in &pts[1..] {
        frame(app, ctx, vec![moved(*p)]);
    }
    frame(app, ctx, vec![btn(*pts.last().unwrap(), button, false)]);
    let status = app.status.clone();
    // Far enough apart that the next press is not a double-click.
    for _ in 0..25 {
        frame(app, ctx, vec![]);
    }
    status
}

/// Centre of the last text painted as exactly `text` ("Select" is also the
/// start of "Select all notes").
fn v1800_text_at(app: &mut App, ctx: &egui::Context, text: &str) -> egui::Pos2 {
    let mut out = ctx.run_ui(egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    }, |ui| app.ui_root(ui));
    out.textures_delta.clear();
    out.shapes.iter().rev().find_map(|cs| match &cs.shape {
        egui::Shape::Text(t) if t.galley.text() == text => Some(t.visual_bounding_rect().center()),
        _ => None,
    }).expect(text)
}

fn v1800_left(app: &mut App, ctx: &egui::Context, pts: &[egui::Pos2]) -> String {
    v1800_stroke(app, ctx, egui::PointerButton::Primary, pts)
}

#[test]
fn v1800_docked_modes_sit_first_and_exclude_each_other() {
    use egui::accesskit::Toggled;
    let (mut app, ctx) = v1800_rig("v1800-order", &[(60, 240, 240)]);
    let row = ["Paint notes", "Select", "Erase", "Pitch curve", "Cut notes"];
    let icons = row.map(|l| v1120_roll_icon(&mut app, &ctx, l).expect("shown by default").0);
    assert!(icons.windows(2).all(|w| w[0].right() <= w[1].left() && w[0].top() == w[1].top()), "{icons:?}");

    v1770_click(&mut app, &ctx, "Velocity curve");
    let on_note = v1800_at(&app, 360.0, 60);
    for (label, tool, cursor) in V1800_MODES {
        let status = v1770_click(&mut app, &ctx, label);
        assert!(status.starts_with(&format!("{label} on: ")), "{status}");
        assert_eq!(v1780_roll(&app).tool, Some(tool));
        for (other, ..) in V1800_MODES {
            let (_, disabled, toggled, selected) = v1120_roll_icon(&mut app, &ctx, other).unwrap();
            assert!(!disabled);
            assert_eq!((toggled == Toggled::True, selected), (other == label, other == label), "{other} with {label} on");
        }
        // Select acts on empty grid; the note keeps its move pointer.
        let at = if tool == RollTool::Select { v1800_at(&app, 720.0, 62) } else { on_note };
        assert_eq!(v1320_hover(&mut app, &ctx, at).1, Some(cursor), "{label} pointer");
    }
    assert_eq!(app.vel_edit_mode, 1, "the velocity lane keeps its own mode");
    assert_eq!(v1770_click(&mut app, &ctx, "Pitch curve"), "Pitch curve off", "a second click turns it off");
    assert_eq!(v1780_roll(&app).tool, Some(RollTool::Draw));
    assert_eq!(v1320_hover(&mut app, &ctx, on_note).1, None);
}

#[test]
fn v1800_escape_and_hiding_the_icon_turn_each_mode_off() {
    let (mut app, ctx) = v1800_rig("v1800-off", &[(60, 240, 240)]);
    let last = v1120_roll_icon(&mut app, &ctx, "Velocity curve").unwrap().0;
    let tail = last.center() + egui::vec2(120.0, 0.0);
    for (label, id) in [("Select", "select_notes"), ("Erase", "erase_notes"), ("Pitch curve", "pitch_curve")] {
        app.piano_roll.as_mut().unwrap().sel_notes = vec![0];
        v1770_click(&mut app, &ctx, label);
        assert_eq!(v1780_key(&mut app, &ctx, egui::Key::Escape, Default::default()), format!("{label} off"));
        let r = v1780_roll(&app);
        assert_eq!((r.tool, &r.sel_notes[..]), (Some(RollTool::Draw), &[0][..]), "the mode goes before the selection");

        v1770_click(&mut app, &ctx, label);
        v1120_open_roll_picker(&mut app, &ctx, tail);
        let entry = v1800_text_at(&mut app, &ctx, label);
        click_pt(&mut app, &ctx, entry);
        assert_eq!(app.status, format!("Roll toolbar: {label} hidden (mode off)"));
        assert_eq!(v1780_roll(&app).tool, Some(RollTool::Draw));
        v377_press(&mut app, &ctx, egui::Key::Escape);
        frame(&mut app, &ctx, vec![]);
        assert!(v1120_roll_icon(&mut app, &ctx, label).is_none());
        assert_eq!(Config::load().roll_toolbar_visibility.get(id), Some(&false), "the choice is saved");
        app.roll_toolbar_visibility.clear();
    }
}

#[test]
fn v1800_select_boxes_and_clears_and_still_edits_notes() {
    let start = [(60, 240, 240), (62, 480, 240), (64, 1200, 240)];
    let (mut app, ctx) = v1800_rig("v1800-select", &start);
    v1770_click(&mut app, &ctx, "Select");
    let at = |app: &App, tick, row| v1800_at(app, tick, row);
    let undo = v1800_undo_len(&app);

    let (a, b) = (at(&app, 120.0, 63), at(&app, 840.0, 59));
    frame(&mut app, &ctx, vec![moved(a), btn(a, egui::PointerButton::Primary, true)]);
    assert!(matches!(v1780_roll(&app).gesture, RollGesture::Marquee { .. }));
    for p in [a.lerp(b, 0.5), b] {
        frame(&mut app, &ctx, vec![moved(p)]);
    }
    frame(&mut app, &ctx, vec![btn(b, egui::PointerButton::Primary, false)]);
    assert_eq!(app.status, "selected 2 note(s) by box");
    assert_eq!(v1780_roll(&app).sel_notes, [0, 1]);

    let empty = at(&app, 960.0, 60);
    assert_eq!(v1800_left(&mut app, &ctx, &[empty]), "deselected 2 note(s)");
    assert!(v1780_roll(&app).sel_notes.is_empty());
    v1800_left(&mut app, &ctx, &[empty]);
    assert_eq!((v1800_notes(&app), v1800_undo_len(&app)), (start.to_vec(), undo), "nothing drawn, no undo step");

    // One step right, then the tail one step longer.
    let pts = [360.0, 420.0, 480.0].map(|t| at(&app, t, 60));
    v1800_left(&mut app, &ctx, &pts);
    assert_eq!(v1800_notes(&app)[0], (60, 360, 240), "a note still moves");
    let pts = [598.0, 660.0, 720.0].map(|t| at(&app, t, 60));
    v1800_left(&mut app, &ctx, &pts);
    assert_eq!(v1800_notes(&app)[0], (60, 360, 360), "and resizes");
    assert_eq!(v1800_undo_len(&app), undo + 2);

    // Off again: the same empty press draws a note.
    v1770_click(&mut app, &ctx, "Select");
    v1800_left(&mut app, &ctx, &[empty]);
    assert_eq!(v1800_notes(&app).len(), 4, "unarmed click draws");
}

#[test]
fn v1800_erase_click_and_drag_are_one_undo_step_each() {
    let start = [(60, 0, 100), (60, 240, 100), (60, 480, 100), (60, 720, 100), (62, 240, 100)];
    let (mut app, ctx) = v1800_rig("v1800-erase", &start);
    app.piano_roll.as_mut().unwrap().sel_notes = vec![0, 4];
    v1770_click(&mut app, &ctx, "Erase");
    let undo = v1800_undo_len(&app);

    let p = v1800_at(&app, 50.0, 60);
    let status = v1800_left(&mut app, &ctx, &[p]);
    assert_eq!(status, "deleted 1 note(s) \u{b7} Ctrl+Z undoes the sweep");
    assert_eq!((v1800_notes(&app).len(), v1800_undo_len(&app)), (4, undo + 1));
    assert_eq!(v1780_roll(&app).sel_notes, [3], "the selection follows its note");

    // One fast jump from inside the first note across the other two.
    let pts = [v1800_at(&app, 290.0, 60), v1800_at(&app, 900.0, 60)];
    let status = v1800_left(&mut app, &ctx, &pts);
    assert_eq!(status, "deleted 3 note(s) \u{b7} Ctrl+Z undoes the sweep");
    assert_eq!((v1800_notes(&app), v1800_undo_len(&app)), (vec![(62, 240, 100)], undo + 2));
    v377_combo(&mut app, &ctx, egui::Key::Z, false);
    assert_eq!((v1800_notes(&app).len(), v1800_undo_len(&app)), (4, undo + 1), "one Ctrl+Z restores the stroke");

    let empty = v1800_at(&app, 1200.0, 62);
    assert_eq!(v1800_left(&mut app, &ctx, &[empty]), "deleted 0 note(s) \u{b7} Ctrl+Z undoes the sweep");
    assert_eq!((v1800_notes(&app).len(), v1800_undo_len(&app)), (4, undo + 1), "a miss draws nothing");

    // Off again: a click selects, and Shift+right-drag still sweeps.
    v1770_click(&mut app, &ctx, "Erase");
    let p = v1800_at(&app, 290.0, 62);
    v1800_left(&mut app, &ctx, &[p]);
    assert_eq!((v1800_notes(&app).len(), v1780_roll(&app).sel_notes.len()), (4, 1), "unarmed click keeps the note");
    frame(&mut app, &ctx, vec![v386_shift(true)]);
    let pts = [v1800_at(&app, 200.0, 60), v1800_at(&app, 900.0, 60)];
    let status = v1800_stroke(&mut app, &ctx, egui::PointerButton::Secondary, &pts);
    frame(&mut app, &ctx, vec![v386_shift(false)]);
    assert_eq!(status, "deleted 3 note(s) \u{b7} Ctrl+Z undoes the sweep");
    assert_eq!(v1800_notes(&app), [(62, 240, 100)]);
}

#[test]
fn v1800_erase_leaves_the_ruler_and_the_velocity_lane_alone() {
    let (mut app, ctx) = v1800_rig("v1800-lanes", &[(60, 240, 240)]);
    v1770_click(&mut app, &ctx, "Erase");
    let c = v1780_roll(&app).canvas_rect.unwrap();
    let x = v1800_at(&app, 360.0, 60).x;
    let vel = egui::pos2(x, c.max.y - 10.0 - app.vel_lane_h * 0.5);
    assert_eq!(v1320_hover(&mut app, &ctx, vel).1, None);
    v1800_left(&mut app, &ctx, &[vel]);
    let n = v1780_roll(&app).pat.notes[0];
    assert!((55..=75).contains(&n.vel), "the bar went to half height: {}", n.vel);
    v1800_left(&mut app, &ctx, &[egui::pos2(x, c.min.y + ROLL_RULER_H * 0.5)]);
    assert_eq!((v1800_notes(&app).len(), v1780_roll(&app).start_tick), (1, 360), "the ruler still seeks");
}

/// Draw the same stroke over the note with Z held (mode off) or with the mode
/// on, from a fresh note. Returns the pattern and the status.
fn v1800_curve(app: &mut App, ctx: &egui::Context, by_key: bool) -> (Pattern, String) {
    {
        let r = app.piano_roll.as_mut().unwrap();
        r.pat.notes = vec![v386_note(60, 0, 960)];
        r.pat.note_bends.clear();
        r.pat.bake_bends();
        r.sel_notes.clear();
        r.hist.reset();
    }
    frame(app, ctx, vec![]);
    let want = if by_key { RollTool::Draw } else { RollTool::PitchCurve };
    if v1780_roll(app).tool != Some(want) {
        v1770_click(app, ctx, "Pitch curve");
    }
    let undo = v1800_undo_len(app);
    let pts = [(60.0, 60), (240.0, 62), (480.0, 61), (720.0, 63), (900.0, 62)].map(|(t, row)| v1800_at(app, t, row));
    if by_key {
        frame(app, ctx, vec![key_ev(egui::Key::Z, Default::default())]);
    }
    let status = v1800_left(app, ctx, &pts);
    if by_key {
        frame(app, ctx, vec![key_up(egui::Key::Z, Default::default())]);
    }
    assert_eq!(v1800_undo_len(app), undo + 1, "one undo step");
    (v1780_roll(app).pat.clone(), status)
}

#[test]
fn v1800_pitch_curve_matches_z_drag_in_both_draw_modes() {
    let (mut app, ctx) = v1800_rig("v1800-pitch", &[]);
    for (mode, simple) in [(0, false), (1, true)] {
        app.nb_draw_mode = mode;
        let by_key = v1800_curve(&mut app, &ctx, true);
        let by_mode = v1800_curve(&mut app, &ctx, false);
        assert_eq!(by_mode, by_key, "draw mode {mode}");
        let pts = &by_mode.0.note_bends[by_mode.0.notes[0].bend.unwrap() as usize].pts;
        assert_eq!(pts.len() == 2, simple, "draw mode {mode}: {pts:?}");
        assert!((pts.last().unwrap().cents - 200.0).abs() < 1.0, "{pts:?}");
        assert_eq!(v1800_notes(&app), [(60, 0, 960)], "the note itself stays");
    }
}

#[test]
fn v1800_pitch_curve_leaves_the_velocity_lane_in_bars() {
    let (mut app, ctx) = v1800_rig("v1800-pitch-vel", &[(60, 0, 480), (62, 480, 480)]);
    v1770_click(&mut app, &ctx, "Pitch curve");
    let c = v1780_roll(&app).canvas_rect.unwrap();
    let (x0, x1) = (v1800_at(&app, 240.0, 60).x, v1800_at(&app, 720.0, 60).x);
    let y = c.max.y - 10.0 - app.vel_lane_h * 0.5;
    v1800_left(&mut app, &ctx, &[egui::pos2(x0, y), egui::pos2(x1, y)]);
    let r = v1780_roll(&app);
    let vels: Vec<_> = r.pat.notes.iter().map(|n| n.vel).collect();
    assert!(vels[0] < 90 && vels[1] == 100, "only the dragged bar moved: {vels:?}");
    assert!(r.pat.note_bends.is_empty() && app.vel_edit_mode == 0);
}
