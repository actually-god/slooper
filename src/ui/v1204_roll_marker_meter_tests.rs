use super::tests::{frame, headless_app, test_time};
use super::*;

fn fixture(tag: &str, num: u32, den: u32, start_in_second: bool) -> (App, egui::Context) {
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    app.show_master = false;
    app.snap_on = true;
    app.snap_custom = Some(8); // an eighth-note grid shows fractional bars too
    // 120 BPM in both sections: only the meter changes at sample 96,000.
    let boundary = 96_000;
    let mut map = crate::tempo::TempoMap::single(120, 4, 1);
    let section = map.insert(1).expect("second section");
    map.set(section, 120, num, den, 1).expect("second-section meter");
    app.set_tempo_map(map);
    let mut pattern = Pattern::new(120);
    pattern.notes.push(crate::midipat::Note {
        ch: 0, note: 60, vel: 100, press: 0, start: 2400, len: 480, bend: None,
    });
    pattern.len_ticks = 2880;
    let id = app.assets.len() as u32;
    let path = app.record_dir().join("marker-meter.mid");
    app.assets.push(Asset::midi(id, "marker meter".into(), path, pattern.into(), false));
    let pos = if start_in_second { boundary } else { 0 };
    app.arr.insert(0, 0, Clip { play_len: Some(4 * boundary), ..Clip::new(id, pos) });
    app.select_one((0, 0, 0));
    app.roll_open_or_retarget(Some(id));
    app.preview_tracks = vec![0];
    for _ in 0..8 {
        frame(&mut app, &ctx, vec![]);
    }
    (app, ctx)
}

fn painted_text(app: &mut App, ctx: &egui::Context, mut pick: impl FnMut(&egui::epaint::TextShape, egui::Rect) -> bool) -> Option<egui::Pos2> {
    let mut out = ctx.run_ui(egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    }, |ui| app.ui_root(ui));
    let canvas = app.piano_roll.as_ref().unwrap().canvas_rect.expect("roll canvas painted");
    let hit = out.shapes.iter().find_map(|s| match &s.shape {
        egui::Shape::Text(t) if pick(t, canvas) => Some(t.pos),
        _ => None,
    });
    drop(ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point));
    out.textures_delta.clear();
    hit
}

fn bar_two(app: &mut App, ctx: &egui::Context) -> egui::Pos2 {
    // The painted numeral starts slightly right of the bar line. Seek at
    // its x coordinate, inside the same snap cell (snap floors to the grid).
    let text = painted_text(app, ctx, |t, canvas| {
        t.galley.text() == "2" && (t.pos.y - canvas.min.y - 3.0).abs() < 0.6
            && t.pos.x > canvas.min.x + 58.0 && t.pos.x < canvas.max.x
    }).expect("bar 2 painted on the roll ruler");
    let ruler_y = app.piano_roll.as_ref().unwrap().canvas_rect.unwrap().min.y + 6.0;
    egui::pos2(text.x, ruler_y)
}

fn pointer(app: &mut App, ctx: &egui::Context, pos: egui::Pos2, pressed: bool) {
    frame(app, ctx, vec![egui::Event::PointerMoved(pos), egui::Event::PointerButton {
        pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
    }]);
}

fn assert_seek(app: &App, tick: u32, label: &str) {
    assert_eq!(app.piano_roll.as_ref().unwrap().start_tick, tick, "ruler seek tick");
    assert!(app.status.starts_with("start marker") && app.status.contains(label), "{}", app.status);
}

#[test]
fn v1204_ruler_click_uses_the_painted_three_four_bar() {
    let (mut app, ctx) = fixture("v1204-click", 3, 4, true);
    let at = bar_two(&mut app, &ctx);
    pointer(&mut app, &ctx, at, true);
    assert_seek(&app, 1440, "bar 2 beat 1");
    pointer(&mut app, &ctx, at, false);
    assert!(painted_text(&mut app, &ctx, |t, _| {
        t.galley.text() == "start marker · bar 2 beat 1 · click or drag = preview plays from here"
    }).is_some(), "hover names the seeked marker at bar 2 beat 1");

    app.piano_roll.as_mut().unwrap().focused = true;
    frame(&mut app, &ctx, vec![egui::Event::Key {
        key: egui::Key::Space, physical_key: None, pressed: true, repeat: false,
        modifiers: egui::Modifiers::NONE,
    }]);
    assert!(app.status.starts_with("preview playing") && app.status.ends_with("from bar 2 beat 1"), "{}", app.status);
}

#[test]
fn v1204_ruler_keeps_four_four_when_the_clip_straddles_three_four() {
    let (mut app, ctx) = fixture("v1204-straddle", 3, 4, false);
    let bar = bar_two(&mut app, &ctx);
    let beat_px = app.piano_roll.as_ref().unwrap().px_per_beat;
    let at = egui::pos2(bar.x + 2.0 * beat_px, bar.y);
    pointer(&mut app, &ctx, at, true);
    assert_seek(&app, 2880, "bar 2 beat 3");
    pointer(&mut app, &ctx, at, false);
}

#[test]
fn v1204_ruler_scrub_counts_eighth_notes_in_seven_eight() {
    let (mut app, ctx) = fixture("v1204-scrub", 7, 8, true);
    let bar = bar_two(&mut app, &ctx);
    let half_beat_px = app.piano_roll.as_ref().unwrap().px_per_beat * 0.5;
    let from = egui::pos2(bar.x - 2.0 * half_beat_px, bar.y);
    pointer(&mut app, &ctx, from, true);
    let to = egui::pos2(bar.x + half_beat_px, bar.y);
    frame(&mut app, &ctx, vec![egui::Event::PointerMoved(to)]);
    assert_seek(&app, 1920, "bar 2 beat 2");
    pointer(&mut app, &ctx, to, false);
}
