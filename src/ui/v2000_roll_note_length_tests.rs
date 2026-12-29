// v2000 (card t_421b9efa): a click in the piano roll places a note as long as
// the last one the user drew or resized. Rig: v1800 (docked roll).

/// [`v1800_rig`] with nothing remembered; snap is a sixteenth (120 ticks) or off.
fn v2000_rig(tag: &str, snap: bool, notes: &[(u8, u32, u32)]) -> (App, egui::Context) {
    let (mut app, ctx) = v1800_rig(tag, notes);
    app.snap_on = snap;
    app.roll_note_ticks = None;
    (app, ctx)
}

/// Press at the first point, visit the rest, release. `hold` keeps the button
/// down past egui's click time, which turns a still press into a drag.
fn v2000_draw(app: &mut App, ctx: &egui::Context, pts: &[egui::Pos2], hold: bool) {
    let last = *pts.last().unwrap();
    frame(app, ctx, vec![moved(pts[0]), btn(pts[0], egui::PointerButton::Primary, true)]);
    for p in &pts[1..] {
        frame(app, ctx, vec![moved(*p)]);
    }
    for _ in 0..if hold { 80 } else { 0 } {
        frame(app, ctx, vec![]);
    }
    if hold {
        assert!(ctx.dragged_id().is_some(), "the held press is a drag");
    }
    frame(app, ctx, vec![btn(last, egui::PointerButton::Primary, false)]);
    for _ in 0..25 {
        frame(app, ctx, vec![]);
    }
}

/// Length of the newest note.
fn v2000_len(app: &App) -> u32 {
    v1780_roll(app).pat.notes.last().expect("a note").len
}

/// A new app loading what this one saved.
fn v2000_restart(app: App) -> Option<u32> {
    drop(app);
    App::new(Backend::start()).roll_note_ticks
}

#[test]
fn v2000_click_slow_click_and_vertical_drag_place_the_remembered_length() {
    for snap in [false, true] {
        let (mut app, ctx) = v2000_rig(&format!("v2000-click-{snap}"), snap, &[]);
        app.roll_note_ticks = Some(300);
        let at = |app: &App, tick, row| v1800_at(app, tick, row);

        let p = at(&app, 480.0, 64);
        v2000_draw(&mut app, &ctx, &[p], false);
        assert_eq!(v2000_len(&app), 300, "click, snap {snap}");
        let p = at(&app, 480.0, 62);
        v2000_draw(&mut app, &ctx, &[p, p + egui::vec2(3.0, 0.0)], true);
        assert_eq!(v2000_len(&app), 300, "slow click, snap {snap}");
        let (a, b) = (at(&app, 960.0, 64), at(&app, 960.0, 60));
        v2000_draw(&mut app, &ctx, &[a, a.lerp(b, 0.5), b], false);
        let n = *v1780_roll(&app).pat.notes.last().unwrap();
        assert_eq!((n.note, n.len), (60, 300), "vertical drag, snap {snap}");
        assert_eq!((v1780_roll(&app).pat.notes.len(), app.roll_note_ticks), (3, Some(300)));
    }
}

#[test]
fn v2000_first_note_is_a_snap_step_or_a_quarter_and_is_remembered() {
    for (snap, want) in [(true, 120), (false, PPQ as u32)] {
        for hold in [false, true] {
            let (mut app, ctx) = v2000_rig(&format!("v2000-first-{snap}-{hold}"), snap, &[]);
            let p = v1800_at(&app, 480.0, 62);
            v2000_draw(&mut app, &ctx, &[p], hold);
            assert_eq!(v2000_len(&app), want, "snap {snap}, hold {hold}");
            // The first length stays when snap changes.
            app.snap_on = !snap;
            let p = v1800_at(&app, 480.0, 64);
            v2000_draw(&mut app, &ctx, &[p], hold);
            assert_eq!(v2000_len(&app), want, "then snap {}, hold {hold}", !snap);
            assert_eq!(v2000_restart(app), Some(want));
        }
    }
}

#[test]
fn v2000_sideways_draw_sets_the_length_for_the_next_click_and_a_restart() {
    for snap in [false, true] {
        let (mut app, ctx) = v2000_rig(&format!("v2000-draw-{snap}"), snap, &[]);
        app.roll_note_ticks = Some(60);
        let (a, b) = (v1800_at(&app, 480.0, 62), v1800_at(&app, 830.0, 62));
        v2000_draw(&mut app, &ctx, &[a, a.lerp(b, 0.5), b], false);
        let drawn = v2000_len(&app);
        if snap {
            assert_eq!(drawn, 360, "up to the next grid line");
        } else {
            assert!(drawn.abs_diff(350) <= 2, "up to the pointer: {drawn}");
        }
        let p = v1800_at(&app, 960.0, 64);
        v2000_draw(&mut app, &ctx, &[p], false);
        assert_eq!(v2000_len(&app), drawn, "snap {snap}");
        // Left of its start a note has no length to take from the pointer.
        let (a, b) = (v1800_at(&app, 960.0, 60), v1800_at(&app, 600.0, 60));
        v2000_draw(&mut app, &ctx, &[a, a.lerp(b, 0.5), b], false);
        assert_eq!(v2000_len(&app), drawn, "dragged left, snap {snap}");
        // Out and back to the press is a click again.
        let (a, b) = (v1800_at(&app, 1440.0, 62), v1800_at(&app, 1700.0, 62));
        v2000_draw(&mut app, &ctx, &[a, b, a], false);
        assert_eq!(v2000_len(&app), drawn, "out and back, snap {snap}");
        assert_eq!(v2000_restart(app), Some(drawn), "snap {snap}");
    }
}

#[test]
fn v2000_dragging_an_edge_sets_the_length_for_the_next_click_and_a_restart() {
    for (edge, to) in [(480.0, 720.0), (240.0, 0.0)] {
        let (mut app, ctx) = v2000_rig(&format!("v2000-edge-{edge}"), true, &[(62, 240, 240)]);
        app.roll_note_ticks = Some(60);
        let (a, b) = (v1800_at(&app, edge, 62), v1800_at(&app, to, 62));
        // Holding an edge still changes no length, so nothing is remembered.
        v2000_draw(&mut app, &ctx, &[a], true);
        assert_eq!((v2000_len(&app), app.roll_note_ticks), (240, Some(60)), "{}", app.status);
        v2000_draw(&mut app, &ctx, &[a, a.lerp(b, 0.5), b], false);
        assert_eq!(v2000_len(&app), 480, "{}", app.status);
        let p = v1800_at(&app, 960.0, 64);
        v2000_draw(&mut app, &ctx, &[p], false);
        assert_eq!(v2000_len(&app), 480, "edge {edge}");
        assert_eq!(v2000_restart(app), Some(480));
    }
}

#[test]
fn v2000_a_clicked_note_stops_at_the_next_one_on_its_pitch() {
    for hold in [false, true] {
        let start = [(60, 720, 120), (62, 720, 120)];
        let (mut app, ctx) = v2000_rig(&format!("v2000-next-{hold}"), true, &start);
        app.roll_note_ticks = Some(480);
        let p = v1800_at(&app, 500.0, 62);
        v2000_draw(&mut app, &ctx, &[p], hold);
        assert_eq!(v1800_notes(&app), [(60, 720, 120), (62, 480, 240), (62, 720, 120)], "hold {hold}");
        assert_eq!(app.roll_note_ticks, Some(480), "the shortening is not remembered");
    }
}

#[test]
fn v2000_paint_keeps_one_note_per_snap_step() {
    let (mut app, ctx) = v2000_rig("v2000-paint", true, &[]);
    app.roll_note_ticks = Some(480);
    v1770_click(&mut app, &ctx, "Paint notes");
    let (a, b) = (v1800_at(&app, 500.0, 62), v1800_at(&app, 740.0, 62));
    v2000_draw(&mut app, &ctx, &[a, a.lerp(b, 0.5), b], false);
    assert_eq!(v1800_notes(&app), [(62, 480, 120), (62, 600, 120), (62, 720, 120)]);
    assert_eq!(app.roll_note_ticks, Some(480));
}

#[test]
fn v2000_a_bad_saved_length_is_clamped() {
    let (app, _ctx) = v2000_rig("v2000-clamp", true, &[]);
    drop(app);
    for (saved, want) in [(0, 1), (u32::MAX, crate::midipat::MAX_NOTE_TICKS)] {
        let cfg = Config { roll_note_ticks: Some(saved), ..Config::load() };
        cfg.save().unwrap();
        assert_eq!(App::new(Backend::start()).roll_note_ticks, Some(want));
    }
}
