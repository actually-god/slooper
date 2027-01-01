use super::*;
use super::tests::{frame, headless_app, test_time};

#[test]
fn v1165_clip_property_value_boxes_show_units_at_minimum_width() {
    let mut app = headless_app("v1165-clip-units");
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, vec![]);
    for i in 0..win_count(&app) {
        set_visible(&mut app, i, i == 3);
    }
    assert!(win_visible(&app, 3) && is_docked(&app, 3) && dock_edge(&app, 3) == 1);
    // v2290: only MIDI clips keep their own fade sliders in the strip.
    let asset = app.assets.len() as u32;
    // 128 s, long enough for the widest percentage.
    let mut pattern = crate::midipat::Pattern::new(120);
    pattern.len_ticks = 256 * u32::from(crate::midipat::PPQ);
    let pattern = std::sync::Arc::new(pattern);
    app.assets.push(crate::assets::Asset::midi(asset, "riff".into(), std::path::PathBuf::new(), pattern, false));
    let mut clip = Clip::new(asset, 0);
    app.sample_rate = 48_000;
    clip.gain = 10.0_f32.powf(-59.5 / 20.0);
    // v3400: 99.995 % and 100 % of the clip.
    clip.fade_in = 6_143_693;
    clip.fade_out = 6_144_000;
    app.arr.insert(0, 0, clip);
    app.select_one((0, 0, 0));

    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(780.0, 480.0));
    let mut paint = || {
        ctx.run_ui(egui::RawInput {
            screen_rect: Some(screen),
            time: Some(test_time()),
            ..Default::default()
        }, |ui| app.ui_root(ui))
    };
    for _ in 0..3 {
        let mut out = paint();
        out.textures_delta.clear();
    }
    let mut out = paint();
    let ruler = app.ruler_rect.expect("ruler painted");
    let dock_left = app.dock_rects[3][0];
    assert!(dock_left > 0.0 && dock_left < screen.max.x, "right dock must reserve width");
    let header: Vec<_> = out.shapes.iter().filter_map(|shape| {
        let egui::epaint::Shape::Text(t) = &shape.shape else { return None };
        let rect = t.galley.rect.translate(t.pos.to_vec2());
        (rect.min.x >= ruler.min.x - 0.5 && rect.min.x < dock_left && rect.max.y <= ruler.min.y)
            .then(|| (t.galley.text().to_owned(), rect, shape.clip_rect))
    }).collect();
    let boxes: Vec<_> = out.shapes.iter().filter_map(|shape| match &shape.shape {
        egui::epaint::Shape::Rect(r) => Some((r.rect, shape.clip_rect)),
        _ => None,
    }).collect();
    drop(ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point));
    out.textures_delta.clear();

    for (label, value, unit) in [("gain", -59.5, "dB"), ("fade in", 99.995, "%"), ("fade out", 100.0, "%")] {
        let (_, caption, _) = header.iter().find(|(text, _, _)| text == label)
            .unwrap_or_else(|| panic!("missing clip property {label:?}: {header:?}"));
        // egui paints the numeric box just left of its label, with its
        // number and suffix as separate atoms inside the same frame.
        let on_value_row = |rect: egui::Rect| {
            rect.max.x <= caption.min.x && (rect.center().y - caption.center().y).abs() <= 1.0
        };
        let (_, number, number_clip) = header.iter().find(|(text, rect, _)| {
            on_value_row(*rect) && text.parse::<f64>() == Ok(value)
        }).unwrap_or_else(|| panic!("{label}: missing {value}; header: {header:?}"));
        let (_, suffix, suffix_clip) = header.iter().find(|(text, rect, _)| {
            on_value_row(*rect) && text.trim() == unit && (rect.min.x - number.max.x).abs() <= 2.0
        }).unwrap_or_else(|| panic!("{label}: {value} must have {unit} in its value box; header: {header:?}"));
        let text_bounds = number.union(*suffix);
        let (value_box, box_clip) = boxes.iter().find(|(rect, _)| {
            rect.max.x <= caption.min.x && rect.contains_rect(text_bounds)
                && (rect.center().y - text_bounds.center().y).abs() <= 1.0
        }).unwrap_or_else(|| panic!("{label}: no value box contains {value} {unit} at {text_bounds:?}"));
        for (rect, clip) in [(number, number_clip), (suffix, suffix_clip), (value_box, box_clip)] {
            assert!(clip.expand(0.5).contains_rect(*rect) && rect.max.x <= dock_left + 0.5,
                "{label} {rect:?} clipped by {clip:?} or right dock at {dock_left}");
        }
    }
}
