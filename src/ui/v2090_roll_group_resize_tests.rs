// v2090 (card t_643bc48b): dragging the edge of a selected note changes every
// selected note by the same number of ticks. Rig: v2000 (docked roll, snap is
// a sixteenth = 120 ticks, or off).

/// (row, start, length): three notes to select, and one to leave alone.
const V2090_NOTES: [(u8, u32, u32); 4] = [(64, 480, 240), (62, 600, 480), (60, 240, 360), (57, 480, 240)];

fn v2090_rig(tag: &str, snap: bool, notes: &[(u8, u32, u32)], sel: &[usize]) -> (App, egui::Context) {
    let (mut app, ctx) = v2000_rig(tag, snap, notes);
    app.roll_note_ticks = Some(60);
    app.piano_roll.as_mut().unwrap().sel_notes = sel.to_vec();
    (app, ctx)
}

/// (start, length) of every note, in pattern order.
fn v2090_spans(app: &App) -> Vec<(u32, u32)> {
    v1780_roll(app).pat.notes.iter().map(|n| (n.start, n.len)).collect()
}

/// [`V2090_NOTES`] with (start, length) of the first three changed.
fn v2090_want(start: i64, len: i64) -> Vec<(u32, u32)> {
    let add = |v: u32, d: i64| (v as i64 + d) as u32;
    let notes = V2090_NOTES.iter().enumerate();
    notes.map(|(i, &(_, s, l))| if i < 3 { (add(s, start), add(l, len)) } else { (s, l) }).collect()
}

/// Drag along `row` through the given ticks. Returns the status at release.
fn v2090_drag(app: &mut App, ctx: &egui::Context, row: u8, ticks: &[f32]) -> String {
    let pts: Vec<_> = ticks.iter().map(|&t| v1800_at(app, t, row)).collect();
    v1800_stroke(app, ctx, egui::PointerButton::Primary, &pts)
}

#[test]
fn v2090_an_edge_drag_changes_every_selected_note_equally_in_one_undo_step() {
    // The second note spans 600..1080. With snap on, an end goes to the grid
    // line at or after the pointer and a start to the one at or before it.
    for (tag, edge, to, start, len) in [
        ("longer", 1080.0, 1310.0, 0, 240),
        ("shorter", 1080.0, 950.0, 0, -120),
        ("earlier", 600.0, 490.0, -120, 120),
        ("later", 600.0, 730.0, 120, -120),
    ] {
        let (mut app, ctx) = v2090_rig(&format!("v2090-{tag}"), true, &V2090_NOTES, &[0, 1, 2]);
        let status = v2090_drag(&mut app, &ctx, 62, &[edge, (edge + to) * 0.5, to]);
        assert_eq!(v2090_spans(&app), v2090_want(start, len), "{tag}: {status}");
        assert!(status.starts_with("3 note lengths changed"), "{tag}: {status}");
        assert_eq!(v1780_roll(&app).sel_notes, [0, 1, 2], "{tag}");
        assert_eq!(app.roll_note_ticks, Some((480 + len) as u32), "{tag}: the grabbed note's length");
        assert_eq!(v1800_undo_len(&app), 1, "{tag}");
        v1780_key(&mut app, &ctx, egui::Key::Z, egui::Modifiers::COMMAND);
        assert_eq!(v2090_spans(&app), v2090_want(0, 0), "{tag}: one undo restores all");
    }
}

#[test]
fn v2090_with_snap_off_the_change_is_still_equal() {
    for (edge, to) in [(1080.0, 1203.0), (600.0, 517.0)] {
        let (mut app, ctx) = v2090_rig(&format!("v2090-free-{edge}"), false, &V2090_NOTES, &[0, 1, 2]);
        let status = v2090_drag(&mut app, &ctx, 62, &[edge, (edge + to) * 0.5, to]);
        let (s, l) = v2090_spans(&app)[1];
        let (start, len) = (s as i64 - 600, l as i64 - 480);
        assert!((len - (to - edge).abs() as i64).abs() <= 2, "the end follows the pointer: {len}");
        assert_eq!(v2090_spans(&app), v2090_want(start, len), "{status}");
    }
}

#[test]
fn v2090_the_group_stops_together_at_the_minimum_length_and_at_the_start() {
    // One rig per pass: an unoptimised build keeps a separate stack copy of
    // `App` for every rig in the function, and three overflow a test thread.
    for (tag, ticks, start, len) in [
        // The first note may lose 120 ticks, so none of them loses more.
        ("min-end", [1080.0, 900.0, 620.0], 0, -120),
        ("min-start", [600.0, 800.0, 1070.0], 120, -120),
        // The third note starts at 240, so none starts more than 240 earlier.
        ("zero", [600.0, 300.0, 10.0], -240, 240),
    ] {
        let (mut app, ctx) = v2090_rig(&format!("v2090-{tag}"), true, &V2090_NOTES, &[0, 1, 2]);
        let status = v2090_drag(&mut app, &ctx, 62, &ticks);
        assert_eq!(v2090_spans(&app), v2090_want(start, len), "{tag}: {status}");
    }
}

#[test]
fn v2090_out_and_back_restores_every_length() {
    // The last two cases press just inside an edge that is off the grid.
    let off = [(64, 480, 250), (62, 610, 480), (60, 240, 367)];
    for snap in [true, false] {
        for (notes, edge) in [(&V2090_NOTES[..3], 1080.0), (&V2090_NOTES[..3], 600.0), (&off[..], 1086.0), (&off[..], 614.0)] {
            let (mut app, ctx) = v2090_rig(&format!("v2090-back-{snap}-{edge}"), snap, notes, &[0, 1, 2]);
            let was = v2090_spans(&app);
            for far in [edge + 300.0, edge - 420.0] {
                let status = v2090_drag(&mut app, &ctx, 62, &[edge, far, edge]);
                assert_eq!(v2090_spans(&app), was, "snap {snap}, {edge} to {far}: {status}");
                assert!(status.starts_with("note length unchanged"), "{status}");
            }
            assert_eq!((v1800_undo_len(&app), app.roll_note_ticks), (0, Some(60)), "nothing happened");
        }
    }
}

#[test]
fn v2090_an_unselected_note_is_resized_alone() {
    let (mut app, ctx) = v2090_rig("v2090-alone", true, &V2090_NOTES, &[0, 1, 2]);
    let status = v2090_drag(&mut app, &ctx, 57, &[720.0, 800.0, 950.0]);
    let mut want = v2090_want(0, 0);
    want[3] = (480, 480);
    assert_eq!(v2090_spans(&app), want, "{status}");
    assert!(status.starts_with("note length changed"), "{status}");
    assert_eq!(v1780_roll(&app).sel_notes, [3], "the grabbed note becomes the selection");
}

#[test]
fn v2090_pitch_curves_stretch_with_their_notes_like_a_lone_resize() {
    // The last point sits 1.5 rows below its note: a press on the note's end
    // must grab the edge, not that point.
    let curve = || crate::midipat::NoteBend::new([(0.0, 0.0), (0.4, 150.0), (1.0, -150.0)]);
    let run = |tag: &str, sel: &[usize], row: u8, edge: f32| {
        let (mut app, ctx) = v2090_rig(tag, true, &V2090_NOTES, sel);
        let pat = &mut app.piano_roll.as_mut().unwrap().pat;
        pat.note_bends = vec![curve()];
        pat.notes[0].bend = Some(0);
        v2090_drag(&mut app, &ctx, row, &[edge, edge + 60.0, edge + 230.0]);
        let pat = &v1780_roll(&app).pat;
        (pat.notes[0], pat.note_bends.clone())
    };
    let group = run("v2090-curve-group", &[0, 1, 2], 62, 1080.0);
    assert_eq!((group.0.len, group.0.bend, &group.1), (480, Some(0), &vec![curve()]));
    assert_eq!(group, run("v2090-curve-alone", &[], 64, 720.0));
}

#[test]
fn v2090_deleting_a_note_during_the_drag_changes_no_other_note() {
    let (mut app, ctx) = v2090_rig("v2090-delete", true, &V2090_NOTES, &[0, 1, 2]);
    let (edge, mid) = (v1800_at(&app, 1080.0, 62), v1800_at(&app, 1310.0, 62));
    frame(&mut app, &ctx, vec![moved(edge), btn(edge, egui::PointerButton::Primary, true)]);
    frame(&mut app, &ctx, vec![moved(mid)]);
    assert_eq!(v2090_spans(&app), v2090_want(0, 240));
    // Shift+right-click deletes the first note while the left button is held.
    let del = v1800_at(&app, 600.0, 64);
    let shift = egui::Modifiers::SHIFT;
    let rmb = |pressed| egui::Event::PointerButton {
        pos: del,
        button: egui::PointerButton::Secondary,
        pressed,
        modifiers: shift,
    };
    frame(&mut app, &ctx, vec![egui::Event::ModifiersChanged(shift), moved(del), rmb(true)]);
    let before = v2090_spans(&app);
    frame(&mut app, &ctx, vec![rmb(false)]);
    let after = v2090_spans(&app);
    assert_eq!(after, before[1..], "{}", app.status);
    frame(&mut app, &ctx, vec![egui::Event::ModifiersChanged(egui::Modifiers::NONE), moved(mid)]);
    frame(&mut app, &ctx, vec![btn(mid, egui::PointerButton::Primary, false)]);
    assert_eq!(v2090_spans(&app), after, "the stale drag wrote to other notes");
}
