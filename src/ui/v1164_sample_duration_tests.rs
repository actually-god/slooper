use super::tests::{frame, headless_app, test_time};
use super::*;

// Inventory of the painted duration surfaces, in the normal input viewport.
fn capture(app: &mut App, ctx: &egui::Context) -> Vec<(String, egui::Rect)> {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    let texts = out.shapes.iter().filter_map(|cs| {
        let egui::Shape::Text(t) = &cs.shape else { return None };
        let rect = t.galley.rect.translate(t.pos.to_vec2());
        cs.clip_rect.contains_rect(rect).then(|| (t.galley.text().to_owned(), rect))
    }).collect();
    drop(ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point));
    out.textures_delta.clear();
    texts
}

#[test]
fn v1164_sample_duration_surfaces_agree() {
    let mut app = headless_app("v1164-duration");
    let ctx = egui::Context::default();
    app.sample_rate = 48_000;
    let path = crate::paths::data_dir().join("v1164.wav");
    app.sample_edit_win = Some(path.to_string_lossy().into_owned());
    let ai = app.assets.len();
    app.assets.push(Asset::audio(ai as u32, "v1164".into(), path, Arc::from(vec![0.1; 48_000]), false));
    for _ in 0..4 {
        frame(&mut app, &ctx, vec![]);
    }

    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let before = capture(&mut app, &ctx);
    let keep_pitch = before.iter().find(|(s, _)| s == "keep pitch").expect("keep-pitch toggle").1.center();
    frame(&mut app, &ctx, vec![egui::Event::PointerMoved(keep_pitch)]);
    frame(&mut app, &ctx, vec![button(keep_pitch, true)]);
    frame(&mut app, &ctx, vec![button(keep_pitch, false)]);
    frame(&mut app, &ctx, vec![]);

    let g = app.se_geom.expect("painted duration strip");
    let from = egui::pos2(g.stretch_x - 5.0, g.strip.center().y);
    // From unity, x1.60 is this fraction of the log travel to x4.00.
    let fraction = 1.6_f32.ln() / 4.0_f32.ln();
    let to = egui::pos2(egui::lerp(from.x..=(ctx.viewport_rect().right() - 1.0), fraction), from.y);
    frame(&mut app, &ctx, vec![egui::Event::PointerMoved(from)]);
    frame(&mut app, &ctx, vec![button(from, true)]);
    frame(&mut app, &ctx, vec![egui::Event::PointerMoved(to)]);
    frame(&mut app, &ctx, vec![button(to, false)]);
    let after = capture(&mut app, &ctx);
    let g = app.se_geom.expect("painted duration strip after commit");
    assert!(app.assets[ai].data.len().abs_diff(76_800) <= 1, "drag must commit x1.60");

    let title = after.iter().rposition(|(s, _)| s.starts_with("Edit sample \u{2014}"))
        .expect("sample editor title");
    let editor = &after[title..];
    let mut ticks: Vec<_> = editor.iter().filter(|(_, r)| g.rect.contains_rect(*r))
        .map(|(s, r)| (s.as_str(), r.left())).collect();
    ticks.sort_by(|a, b| a.1.total_cmp(&b.1));
    assert_eq!(ticks.iter().map(|(s, _)| *s).collect::<Vec<_>>(),
        ["0.20 s", "0.40 s", "0.60 s", "0.80 s", "1.00 s", "1.20 s", "1.40 s"], "ruler ticks");
    assert!(after.iter().any(|(s, r)| s == "source 1.00 s" && g.strip.contains_rect(*r)), "source strip");
    assert!(after.iter().any(|(s, r)| s == "edited 1.60 s \u{b7} stretch \u{d7}1.60" && g.strip.contains_rect(*r)), "edited strip");
    assert!(before.iter().any(|(s, _)| s.starts_with("source 1.00 s to 1.00 s \u{b7}")), "equal duration footer");
    assert!(after.iter().any(|(s, r)| s == "source 1.00 s to 1.60 s \u{b7} stretch \u{d7}1.60 \u{b7} +0 ct" && r.top() > g.strip.bottom()), "lengthened duration footer");
    let status = "sample edit: source 1.00 s to 1.60 s";
    assert_eq!(app.status, status);
    assert!(after.iter().any(|(s, _)| s == status), "painted commit status");
}
