use super::*;
use super::tests::{frame, test_time};

#[test]
fn v1180_live_take_peak_columns_follow_visible_width() {
    let mut app = headless_app("v1180-live-take");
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
        let mut count = 0;
        let mut tallest = 0.0_f32;
        for shape in &out.shapes {
            match &shape.shape {
                egui::epaint::Shape::LineSegment { points, stroke }
                    if stroke.color == COL_LIVE_TAKE_PEAK =>
                {
                    count += 1;
                    tallest = tallest.max((points[1].y - points[0].y).abs());
                }
                _ => {}
            }
        }
        drop(ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point));
        out.textures_delta.clear();
        // The take starts at zero and fills the lane with no horizontal pan.
        assert_eq!(app.hscroll, 0.0);
        let (_, lane) = app.lane_rects.iter().find(|(id, _)| *id == (0, 0))
            .expect("the first track's base lane is laid out");
        (lane.width(), count, tallest)
    };
    assert_eq!(peaks(&mut app).1, 0, "negative control: no live take");

    let half = 30 * app.sample_rate as usize;
    let mut stats = Vec::new();
    for sample in [0.0, 1.0] {
        app.handle_evt(crate::audio::Evt::TakeProgress {
            track: 0,
            at: 0,
            frames: Arc::from(vec![sample; half]),
        });
        let (width, count, tallest) = peaks(&mut app);
        let max_columns = ((width / 2.0).floor() as usize).clamp(1, 4096);
        assert!(count > 0 && count <= max_columns, "{count} peaks for {width}px (budget {max_columns})");
        stats.push((width, count, tallest));
    }
    eprintln!("live take 30s / 60s: (visible width, peak columns, tallest peak) {stats:?}");
    assert_eq!(stats[0].0, stats[1].0, "both takes extend beyond the viewport");
    assert!(stats[0].1.abs_diff(stats[1].1) <= 1, "longer capture must not grow the visible column budget: {stats:?}");
}
