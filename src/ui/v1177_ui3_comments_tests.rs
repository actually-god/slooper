use super::tests::{frame, headless_app, test_time};
use super::*;

#[test]
fn v1177_roll_uses_start_meter_past_the_next_section_boundary() {
    let mut app = headless_app("v1177-roll-axis");
    let ctx = egui::Context::default();
    ctx.global_style_mut(|style| style.animation_time = 0.0);
    app.sample_rate = 48_000;
    app.show_master = false;
    // Keep tempo equal across the boundary so only the meter can change the
    // painted bar spacing. Bar 1 starts at sample 96,000 (4 beats at 120 BPM).
    let boundary = 96_000;
    let mut map = crate::tempo::TempoMap::single(120, 4, 1);
    let section = map.insert(1).expect("second section");
    map.set(section, 120, 3, 4, 1).expect("3/4 section");
    app.set_tempo_map(map);
    let mut pattern = Pattern::new(120);
    pattern.len_ticks = 16 * PPQ as u32;
    let id = app.assets.len() as u32;
    let path = app.record_dir().join("v1177-meter.mid");
    app.assets.push(Asset::midi(id, "v1177 meter".into(), path, pattern.into(), false));
    let first = Clip { play_len: Some(4 * boundary), ..Clip::new(id, 0) };
    app.arr.insert(0, 0, first);
    app.select_one((0, 0, 0));
    app.roll_open_or_retarget(Some(id));
    for _ in 0..8 {
        frame(&mut app, &ctx, vec![]);
    }

    let bar_xs = |app: &mut App| {
        let mut out = ctx.run_ui(egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
            time: Some(test_time()),
            ..Default::default()
        }, |ui| app.ui_root(ui));
        let canvas = app.piano_roll.as_ref().unwrap().canvas_rect.expect("roll canvas painted");
        let mut xs: Vec<_> = out.shapes.iter().filter_map(|shape| match &shape.shape {
            egui::Shape::LineSegment { points: [a, b], stroke }
                if stroke.color == COL_ROLL_BAR_LINE && (a.x - b.x).abs() < 0.01
                    && (a.y - canvas.min.y).abs() < 0.6 => Some(a.x),
            _ => None,
        }).collect();
        out.textures_delta.clear();
        xs.sort_by(f32::total_cmp);
        xs.dedup_by(|a, b| (*a - *b).abs() < 0.3);
        xs
    };
    let before = bar_xs(&mut app);
    assert!(before.len() >= 3, "need intervals past the section boundary: {before:?}");
    assert!(before.windows(2).all(|w| (w[1] - w[0] - 360.0).abs() < 0.8),
        "the straddling clip's roll keeps 4 × 90 px beyond bar 1: {before:?}");

    // Same asset, same roll window: starting its clip in section 1 must use
    // 3/4 instead. This rules out a renderer that always paints 4/4.
    app.arr.tracks[0].lanes[0].clips[0].pos = boundary;
    let after = bar_xs(&mut app);
    assert!(after.len() >= 3, "3/4 control must paint bar lines: {after:?}");
    assert!(after.windows(2).all(|w| (w[1] - w[0] - 270.0).abs() < 0.8),
        "the section-1 clip's roll uses 3 × 90 px: {after:?}");
    eprintln!("v1177 measured x coordinates: straddling {before:?}; starts in 3/4 {after:?}");
}
