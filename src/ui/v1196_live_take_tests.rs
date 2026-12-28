use super::*;
use super::tests::{frame, test_time};

#[test]
fn v1196_live_take_peaks_follow_timeline_when_panning() {
    let mut app = headless_app("v1196-live-take");
    app.sample_rate = 48_000;
    app.px_per_sec = 160.0;
    let ctx = egui::Context::default();
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }

    let peaks = |app: &mut App| {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
            time: Some(test_time()),
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
        let columns: Vec<(f32, f32)> = out.shapes.iter().filter_map(|shape| {
            match &shape.shape {
                egui::epaint::Shape::LineSegment { points, stroke }
                    if stroke.color == COL_LIVE_TAKE_PEAK =>
                {
                    Some((points[0].x, (points[1].y - points[0].y).abs()))
                }
                _ => None,
            }
        }).collect();
        drop(ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point));
        out.textures_delta.clear();
        let (_, lane) = app.lane_rects.iter().find(|(id, _)| *id == (0, 0))
            .expect("base lane is laid out");
        let budget = ((lane.width() / 2.0).floor() as usize).clamp(1, 4096);
        assert!(columns.len() <= budget,
            "{} peaks for {}pt (budget {budget})", columns.len(), lane.width());
        (*lane, columns)
    };
    assert!(peaks(&mut app).1.is_empty(), "no live take, no peaks");

    let at = u64::from(app.sample_rate) / 2;
    let half = 30 * app.sample_rate as usize;
    let append = |app: &mut App, sample| app.handle_evt(crate::audio::Evt::TakeProgress {
        track: 0,
        at,
        frames: Arc::from(vec![sample; half]),
    });
    append(&mut app, 0.0);
    let (lane, before) = peaks(&mut app);
    assert!(!before.is_empty(), "a running take paints peaks");
    let quiet_height = before.iter().map(|&(_, h)| h).fold(0.0_f32, f32::max);
    append(&mut app, 1.0);
    let (_, origin) = peaks(&mut app);
    assert_eq!(app.hscroll, 0.0);
    assert_eq!(origin.len(), before.len(), "extending a clipped take changes no visible columns");
    let origin_height = origin.iter().map(|&(_, h)| h).fold(0.0_f32, f32::max);
    assert!(origin_height <= quiet_height + 0.01,
        "offscreen loud tail raised a visible peak from {quiet_height:.2} to {origin_height:.2}pt");

    let onset = 30.5 * app.px_per_sec;
    // Put the onset off-center so stretching both halves to fit cannot
    // accidentally paint a transition at the expected position.
    app.hscroll = onset - lane.width() / 3.0;
    let (lane, panned) = peaks(&mut app);
    assert!(panned.len() > before.len(), "panning should fill the whole lane with take columns");
    let onset_x = lane.left() + onset - app.hscroll;
    let mut quiet = 0;
    let mut loud = 0;
    for (x, h) in panned {
        // A column straddling the transition samples both sides.
        if x < onset_x - 4.0 {
            assert!(h <= quiet_height + 0.01, "peak at {x:.1} before onset {onset_x:.1}: {h:.2}pt");
            quiet += 1;
        } else if x > onset_x + 4.0 {
            assert!(h > quiet_height * 2.0, "peak at {x:.1} after onset {onset_x:.1}: {h:.2}pt");
            loud += 1;
        }
    }
    assert!(quiet > 1 && loud > 1, "pan must show both sides of the onset ({quiet} quiet, {loud} loud columns)");
}
