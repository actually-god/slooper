use super::tests::{headless_app, test_time};
use super::*;

#[test]
fn v1206_sample_ruler_stays_legible_over_full_scale_waveform() {
    let mut app = headless_app("v1206-sample-ruler");
    let ctx = egui::Context::default();
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    app.sample_rate = 48_000;
    let path = app.record_dir().join("loud-ruler.wav");
    app.sample_edit_win = Some(path.to_string_lossy().into_owned());
    // Every column in the first half gets both extrema, independent of
    // phase or window width. The quiet half is a negative control.
    let data: Vec<f32> = (0..24_000)
        .map(|i| if i >= 12_000 { 0.0 } else if i % 2 == 0 { 1.0 } else { -1.0 })
        .collect();
    app.assets.push(Asset::audio(0, "loud-ruler".into(), path, data.into(), false));
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(780.0, 480.0));
    let frame = |app: &mut App| {
        let mut out = ctx.run_ui(egui::RawInput {
            screen_rect: Some(screen),
            time: Some(test_time()),
            ..Default::default()
        }, |ui| app.ui_root(ui));
        out.textures_delta.clear();
        out.shapes
    };
    for _ in 0..4 {
        frame(&mut app);
    }
    let shapes = frame(&mut app);
    let canvas = app.se_geom.expect("sample editor paints at the app floor").rect;
    let title = shapes.iter().rposition(|cs| {
        matches!(&cs.shape, egui::Shape::Text(t) if t.galley.text() == "Edit sample — loud-ruler")
    }).expect("sample editor title");
    let shapes = &shapes[title..];
    let wave = egui::Stroke::new(1.0, COL_SE_WAVE.linear_multiply(0.9));
    for (i, timestamp) in ["0.06 s", "0.12 s", "0.19 s", "0.25 s", "0.31 s", "0.38 s", "0.44 s"].into_iter().enumerate() {
        let (text_index, bounds) = shapes.iter().enumerate().find_map(|(idx, cs)| match &cs.shape {
            egui::Shape::Text(t) if t.galley.text() == timestamp => {
                let bounds = t.galley.rect.translate(t.pos.to_vec2());
                assert!(screen.intersect(cs.clip_rect).contains_rect(bounds), "{timestamp} is clipped: {bounds:?}");
                Some((idx, bounds))
            }
            _ => None,
        }).unwrap_or_else(|| panic!("missing timestamp {timestamp}"));
        let tick_x = canvas.left() + canvas.width() * (i + 1) as f32 / 8.0;
        assert!((bounds.left() - (tick_x + 2.0)).abs() < 1.0, "{timestamp} keeps its horizontal anchor");
        assert!((bounds.center().y - (canvas.bottom() - 8.0)).abs() < 1.0, "{timestamp} keeps its vertical anchor");

        let crossing = shapes.iter().rposition(|cs| match &cs.shape {
            egui::Shape::LineSegment { points: [a, b], stroke } => {
                *stroke == wave && bounds.x_range().contains(a.x)
                    && (a.y - canvas.top() - 2.0).abs() < 0.5
                    && (b.y - canvas.bottom() + 2.0).abs() < 0.5
                    && cs.clip_rect.contains(egui::pos2(a.x, bounds.center().y))
            }
            _ => false,
        });
        if i >= 3 {
            assert!(crossing.is_none(), "{timestamp}: the quiet half has no full-height columns");
            continue;
        }
        let crossing = crossing.unwrap_or_else(|| panic!("{timestamp}: fixture must paint a full-height waveform through the label"));
        // Put the existing canvas tone between the waveform and the glyphs;
        // merely reversing their order leaves bright ink behind thin strokes.
        assert!((crossing + 1..text_index).any(|idx| {
            let cs = &shapes[idx];
            matches!(&cs.shape, egui::Shape::Rect(r)
                if r.fill == COL_SE_CANVAS && r.rect.intersect(cs.clip_rect).contains_rect(bounds))
        }), "{timestamp}: waveform crosses the ruler without a clear background behind its glyphs");
    }
}
