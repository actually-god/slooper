use super::tests::{frame, headless_app};

fn draw_pitch_curve_to(tag: &str, release_row: f32) -> f32 {
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    ctx.global_style_mut(|style| style.animation_time = 0.0);
    app.sample_rate = 48_000;
    app.show_master = false;
    app.roll_open_or_retarget(None);
    let note = |note, start| crate::midipat::Note {
        ch: 0, note, vel: 100, press: 0, start, len: 480, bend: None,
    };
    let roll = app.piano_roll.as_mut().unwrap();
    roll.px_per_beat = 160.0;
    roll.vscroll_px = 500.0;
    roll.pat.notes = vec![note(60, 0), note(63, 2400), note(66, 2400)];
    roll.pat.len_ticks = 2880;
    for _ in 0..8 {
        frame(&mut app, &ctx, vec![]);
    }

    let roll = app.piano_roll.as_ref().unwrap();
    let canvas = roll.canvas_rect.expect("roll canvas painted");
    let grid_x = canvas.min.x + 58.0;
    let row_y = |row: f32| canvas.max.y - 10.0 + roll.vscroll_px - (row + 0.5) * roll.row_h;
    let from = egui::pos2(grid_x + 80.0, row_y(60.0));
    let to = egui::pos2(grid_x + 820.0, row_y(release_row));
    assert!(canvas.contains(from) && canvas.contains(to));
    let z = |pressed| egui::Event::Key {
        key: egui::Key::Z, physical_key: None, pressed, repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    let button = |pos, pressed| egui::Event::PointerButton {
        pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
    };
    frame(&mut app, &ctx, vec![egui::Event::PointerMoved(from)]);
    frame(&mut app, &ctx, vec![z(true), button(from, true)]);
    frame(&mut app, &ctx, vec![egui::Event::PointerMoved(to)]);
    frame(&mut app, &ctx, vec![button(to, false), z(false)]);

    let pat = &app.piano_roll.as_ref().unwrap().pat;
    let source = pat.notes.iter().find(|n| n.note == 60).unwrap();
    let bend = source.bend.expect("the source received the drawn pitch curve");
    pat.note_bends[bend as usize].pts.last().unwrap().cents
}

#[test]
fn v1203_roll_pitch_landing_keeps_empty_row_pointer_pitch() {
    let cents = draw_pitch_curve_to("v1203-empty-row", 70.0);
    assert!((cents - 1000.0).abs() < 0.1, "empty row 70 should land at +1000¢, got {cents:+.1}¢");
}

#[test]
fn v1203_roll_pitch_landing_snaps_to_hit_note() {
    // A quarter row off center distinguishes an actual snap from the raw
    // pointer (+625¢); note 63 starts at the same x but must not win.
    let cents = draw_pitch_curve_to("v1203-hit-note", 66.25);
    assert_eq!(cents, 600.0, "note 66 should snap to +600¢, got {cents:+.1}¢");
}
