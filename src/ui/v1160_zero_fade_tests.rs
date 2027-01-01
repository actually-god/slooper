use super::tests::{frame, headless_app, test_time};
use super::*;

fn paint(app: &mut App, ctx: &egui::Context) -> Vec<egui::epaint::ClippedShape> {
    let mut out = ctx.run_ui(egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    }, |ui| app.ui_root(ui));
    out.textures_delta.clear();
    out.shapes
}

fn drag(app: &mut App, ctx: &egui::Context, from: egui::Pos2, to: egui::Pos2) {
    let button = |pos, pressed| egui::Event::PointerButton {
        pos, pressed, button: egui::PointerButton::Primary, modifiers: egui::Modifiers::NONE,
    };
    frame(app, ctx, vec![egui::Event::PointerMoved(from)]);
    frame(app, ctx, vec![button(from, true)]);
    frame(app, ctx, vec![egui::Event::PointerMoved(from.lerp(to, 0.5))]);
    frame(app, ctx, vec![egui::Event::PointerMoved(to)]);
    frame(app, ctx, vec![button(to, false)]);
    frame(app, ctx, vec![]);
}

#[test]
fn v1160_sample_zero_fade_rings_remain_draggable() {
    let mut app = headless_app("v1160-zero-fades");
    let ctx = egui::Context::default();
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    app.sample_rate = 48_000;
    let path = app.record_dir().join("zero-fades.wav");
    let key = path.to_string_lossy().into_owned();
    app.assets.push(Asset::audio(0, "zero-fades".into(), path, Arc::from(vec![0.5; 4800]), false));
    app.sample_edit_win = Some(key.clone());
    // A shortened sample also distinguishes the edited end from the canvas edge.
    let mut expected = SampleEdit {
        fade_in_ms: 20.0, fade_out_ms: 20.0, stretch: 0.5, preserve_pitch: false, ..Default::default()
    };
    app.se_commit(&key, expected.clone(), false);
    assert_eq!(app.assets[0].data.len(), 2400);
    for _ in 0..4 {
        frame(&mut app, &ctx, vec![]);
    }

    for (is_in, color, name, direction) in [
        (true, COL_SE_FI, "fade in", 1.0), (false, COL_SE_FO, "fade out", -1.0),
    ] {
        let ring = |shapes: &[egui::epaint::ClippedShape], canvas: egui::Rect, length: &str| {
            let (center, bounds, clip) = shapes.iter().find_map(|cs| match &cs.shape {
                egui::Shape::Circle(c) if canvas.contains(c.center)
                    && c.stroke.color == color.linear_multiply(0.5) =>
                    Some((c.center, egui::Rect::from_center_size(c.center, egui::Vec2::splat(2.0 * c.radius)), cs.clip_rect)),
                _ => None,
            }).unwrap_or_else(|| panic!("{name} duration ring must still paint at {length}"));
            assert!(canvas.contains_rect(bounds) && clip.contains_rect(bounds),
                "{name} at {length}: ring {bounds:?} must fit the waveform {canvas:?} and clip {clip:?}");
            center
        };
        let shapes = paint(&mut app, &ctx);
        let g = app.se_geom.expect("waveform paints");
        let from = ring(&shapes, g.rect, "20 ms");
        let zero_x = if is_in { g.rect.min.x } else { g.stretch_x };
        // Pass the endpoint slightly to avoid floating-point rounding at 0 ms.
        drag(&mut app, &ctx, from, egui::pos2(zero_x - direction, from.y));
        if is_in { expected.fade_in_ms = 0.0; } else { expected.fade_out_ms = 0.0; }
        assert_eq!(app.sample_edits[&key], expected, "only {name} goes to zero");
        assert!(app.status.contains(&format!("{name} 0 % (0 ms)")), "{}", app.status);

        let shapes = paint(&mut app, &ctx);
        let canvas = app.se_geom.expect("waveform still paints").rect;
        let from = ring(&shapes, canvas, "0 ms");
        assert!((from.x - zero_x).abs() <= crate::kit::SAMPLE_FADE_RING_R + 0.1, "{name} stays at the sample endpoint");
        let fill = egui::Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 36);
        assert!(!shapes.iter().any(|cs| match &cs.shape {
            egui::Shape::Circle(c) => c.fill == color.linear_multiply(0.9) && canvas.contains(c.center),
            egui::Shape::LineSegment { points, stroke } =>
                stroke.color == color.linear_multiply(0.85) && canvas.contains(points[0]),
            egui::Shape::Mesh(m) => m.vertices.iter().any(|v| v.color == fill && canvas.contains(v.pos)),
            _ => false,
        }), "{name} at zero paints no shape dot, curve, or shaded region");

        drag(&mut app, &ctx, from, from + egui::vec2(direction * canvas.width() * 0.15, 0.0));
        let actual = &app.sample_edits[&key];
        let ms = if is_in { actual.fade_in_ms } else { actual.fade_out_ms };
        assert!((14.0..18.0).contains(&ms), "{name} must extend from its painted zero ring: {ms} ms");
        if is_in { expected.fade_in_ms = ms; } else { expected.fade_out_ms = ms; }
        assert_eq!(*actual, expected, "dragging the zero ring changes only {name}");
        let shown = format!(" % ({} ms)", (ms * 10.0).round() / 10.0);
        assert!(app.status.contains(&format!("{name} ")) && app.status.contains(&shown), "{}", app.status);
    }
}
