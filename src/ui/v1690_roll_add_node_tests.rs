// v1690 (card t_3da04092): double-clicking a note in the piano roll adds one
// point to its pitch curve. Real clicks on the v105 rig: note 60 at tick 0,
// 160 px long, on an 11 px row, so 100 cents = 11 px.

/// Rig with `pts` as the note's curve (empty = no curve), nothing selected.
/// Returns the point on the note's own row at its left edge.
fn v1690_rig(tag: &str, pts: &[(f32, f32)]) -> (App, egui::Context, egui::Pos2) {
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    let c = v105_curve_rig(&mut app, &ctx);
    let r = app.piano_roll.as_mut().unwrap();
    r.sel_notes.clear();
    if pts.is_empty() {
        r.pat.note_bends.clear();
        r.pat.notes[0].bend = None;
    } else {
        r.pat.note_bends[0] = crate::midipat::NoteBend::new(pts.iter().copied());
    }
    r.hist = Default::default();
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    let at = egui::pos2(c.min.x + 58.0, v386_row_y(c, 60));
    (app, ctx, at)
}

fn v1690_press(app: &mut App, ctx: &egui::Context, p: egui::Pos2, down: bool) {
    frame(app, ctx, vec![moved(p), btn(p, egui::PointerButton::Primary, down)]);
}

fn v1690_double(app: &mut App, ctx: &egui::Context, p: egui::Pos2) {
    for down in [true, false, true, false] {
        v1690_press(app, ctx, p, down);
    }
}

fn v1690_roll(app: &App) -> &PianoRoll {
    app.piano_roll.as_ref().unwrap()
}

/// The one curve's points as (t, cents).
fn v1690_pts(app: &App) -> Vec<(f32, f32)> {
    let pat = &v1690_roll(app).pat;
    assert_eq!(pat.note_bends.len(), 1, "one curve");
    assert_eq!(pat.notes[0].bend, Some(0), "owned by the note");
    pat.note_bends[0].pts.iter().map(|p| (p.t, p.cents)).collect()
}

#[test]
fn v1690_double_click_adds_a_selected_draggable_point_on_the_curve() {
    let (mut app, ctx, o) = v1690_rig("v1690-curve", &[(0.0, 0.0), (1.0, 300.0)]);
    let note = v1690_roll(&app).pat.notes[0];
    // 40% along, on the painted curve: 120 cents = 13.2 px above the row.
    let p = o + egui::vec2(64.0, -13.2);
    v1690_double(&mut app, &ctx, p);
    let pts = v1690_pts(&app);
    assert_eq!(pts.len(), 3, "one point added: {pts:?} ({})", app.status);
    assert_eq!((pts[0], pts[2]), ((0.0, 0.0), (1.0, 300.0)), "the others stay");
    assert!((pts[1].0 - 0.4).abs() < 0.01, "under the pointer: {pts:?}");
    assert!((pts[1].1 - 300.0 * pts[1].0).abs() < 0.01, "at the curve's pitch: {pts:?}");
    assert_eq!(v1690_roll(&app).pat.notes, [note], "the note stays");
    assert_eq!(v1690_roll(&app).sel_nb_pt, Some((0, 1)), "the new point is selected");
    assert!(app.status.contains("added a curve point on C4"), "{}", app.status);
    // The very next press grabs it.
    v1690_press(&mut app, &ctx, p, true);
    assert!(matches!(v1690_roll(&app).gesture, RollGesture::NbPt { idx: 0, pi: 1 }));
    let up = p - egui::vec2(0.0, 33.0);
    frame(&mut app, &ctx, vec![moved(up)]);
    v1690_press(&mut app, &ctx, up, false);
    let pts = v1690_pts(&app);
    assert_eq!(pts.len(), 3);
    assert!((pts[1].1 - 420.0).abs() < 15.0, "dragged three rows up: {pts:?}");
}

#[test]
fn v1690_double_click_gives_a_plain_note_a_flat_curve_and_one_undo_removes_it() {
    let (mut app, ctx, o) = v1690_rig("v1690-plain", &[]);
    let before = v1690_roll(&app).pat.clone();
    let steps = v1690_roll(&app).hist.undo_len();
    v1690_double(&mut app, &ctx, o + egui::vec2(80.0, 0.0));
    let pts = v1690_pts(&app);
    assert_eq!(pts.len(), 3, "end points plus the new one: {pts:?} ({})", app.status);
    assert!(pts.iter().all(|p| p.1 == 0.0), "flat: {pts:?}");
    assert!((pts[1].0 - 0.5).abs() < 0.01, "{pts:?}");
    frame(&mut app, &ctx, vec![]);
    assert_eq!(v1690_roll(&app).hist.undo_len(), steps + 1, "one history step");
    v377_combo(&mut app, &ctx, egui::Key::Z, false);
    let r = v1690_roll(&app);
    assert_eq!(r.pat.notes, before.notes, "{}", app.status);
    assert!(r.pat.note_bends.is_empty(), "the curve is gone");
}

#[test]
fn v1690_undo_restores_the_curve_without_the_point() {
    let (mut app, ctx, o) = v1690_rig("v1690-undo", &[(0.0, 0.0), (1.0, 300.0)]);
    v1690_double(&mut app, &ctx, o + egui::vec2(64.0, -13.2));
    assert_eq!(v1690_pts(&app).len(), 3);
    v377_combo(&mut app, &ctx, egui::Key::Z, false);
    assert_eq!(v1690_pts(&app), [(0.0, 0.0), (1.0, 300.0)]);
}

#[test]
fn v1690_refusals_change_nothing_and_say_why() {
    // Dots 600 cents up, so the note's own row is free of them.
    let full: Vec<_> = (0..16).map(|i| (i as f32 / 15.0, 600.0)).collect();
    let three = [(0.0, 600.0), (0.5, 600.0), (1.0, 600.0)];
    for (tag, pts, x, why) in [
        ("full", &full[..], 69.0, "maximum of 16 points"),
        ("near-point", &three[..], 84.0, "too close"),
        ("near-end", &three[..], 157.0, "too close"),
    ] {
        let (mut app, ctx, o) = v1690_rig(&format!("v1690-{tag}"), pts);
        let before = v1690_roll(&app).pat.clone();
        v1690_double(&mut app, &ctx, o + egui::vec2(x, 0.0));
        frame(&mut app, &ctx, vec![]);
        assert_eq!(v1690_pts(&app), pts, "{tag}");
        assert_eq!(v1690_roll(&app).pat.notes, before.notes, "{tag}");
        assert_eq!(v1690_roll(&app).sel_nb_pt, None, "{tag}");
        assert!(
            app.status.starts_with("no curve point added") && app.status.contains(why),
            "{tag}: {}",
            app.status
        );
    }
}

#[test]
fn v1690_other_double_clicks_keep_their_meaning() {
    // Empty grid: the first click places a note, the second adds no point.
    let (mut app, ctx, o) = v1690_rig("v1690-empty", &[]);
    v1690_double(&mut app, &ctx, o + egui::vec2(330.0, 0.0));
    let pat = &v1690_roll(&app).pat;
    assert_eq!(pat.notes.len(), 2, "one note placed: {}", app.status);
    assert!(pat.note_bends.is_empty(), "no curve: {}", app.status);

    // Two clicks on different notes a few pixels apart.
    let (mut app, ctx, o) = v1690_rig("v1690-two", &[]);
    app.piano_roll.as_mut().unwrap().pat.notes.push(v386_note(61, 0, 480));
    frame(&mut app, &ctx, vec![]);
    let edge = o + egui::vec2(80.0, -5.5);
    for (p, down) in [(2.0, true), (2.0, false), (-2.0, true), (-2.0, false)] {
        v1690_press(&mut app, &ctx, edge + egui::vec2(0.0, p), down);
    }
    assert!(v1690_roll(&app).pat.note_bends.is_empty(), "two notes: {}", app.status);

    // Ctrl toggles the selection, Shift paints.
    for (tag, m) in [("ctrl", egui::Modifiers::COMMAND), ("shift", egui::Modifiers::SHIFT)] {
        let (mut app, ctx, o) = v1690_rig(&format!("v1690-{tag}"), &[]);
        frame(&mut app, &ctx, vec![egui::Event::ModifiersChanged(m)]);
        v1690_double(&mut app, &ctx, o + egui::vec2(80.0, 0.0));
        assert!(v1690_roll(&app).pat.note_bends.is_empty(), "{tag}: {}", app.status);
    }

    // Dragging on the second press moves the note.
    let (mut app, ctx, o) = v1690_rig("v1690-drag", &[]);
    let p = o + egui::vec2(80.0, 0.0);
    for down in [true, false, true] {
        v1690_press(&mut app, &ctx, p, down);
    }
    let up = p - egui::vec2(0.0, 22.0);
    frame(&mut app, &ctx, vec![moved(up)]);
    v1690_press(&mut app, &ctx, up, false);
    let pat = &v1690_roll(&app).pat;
    assert_eq!(pat.notes[0].note, 62, "moved two rows up");
    assert!(pat.note_bends.is_empty(), "no curve: {}", app.status);
}

#[test]
fn v1690_double_click_works_right_after_a_slower_click() {
    let (mut app, ctx, o) = v1690_rig("v1690-triple", &[]);
    let p = o + egui::vec2(80.0, 0.0);
    v1690_press(&mut app, &ctx, p, true);
    v1690_press(&mut app, &ctx, p, false);
    // 0.4 s: too slow for a double with the next click, and egui then
    // reports the real double as a triple.
    for _ in 0..24 {
        frame(&mut app, &ctx, vec![]);
    }
    v1690_press(&mut app, &ctx, p, true);
    v1690_press(&mut app, &ctx, p, false);
    assert!(v1690_roll(&app).pat.note_bends.is_empty(), "two slow clicks add nothing");
    v1690_press(&mut app, &ctx, p, true);
    v1690_press(&mut app, &ctx, p, false);
    assert_eq!(v1690_pts(&app).len(), 3, "{}", app.status);
}

#[test]
fn v1690_clicks_that_fit_in_one_frame_still_add_and_echo() {
    let (mut app, ctx, o) = v1690_rig("v1690-fast", &[]);
    let p = o + egui::vec2(80.0, 0.0);
    let b = |down| btn(p, egui::PointerButton::Primary, down);
    frame(&mut app, &ctx, vec![moved(p)]);
    for _ in 0..2 {
        frame(&mut app, &ctx, vec![b(true), b(false)]);
    }
    assert_eq!(v1690_pts(&app).len(), 3, "{}", app.status);
    assert!(app.status.contains("added a curve point"), "{}", app.status);
}
