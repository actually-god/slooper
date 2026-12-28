/// Drive a resolved theme through App frames. The viewport variant anchors
/// to a jack so the attacking ink is *outside* the anchor's own rect.
fn v1208_mixer_canvas_protection(viewport_clip: bool) {
    let mut app = headless_app("v1208-canvas");
    let ctx = egui::Context::default();
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    clear_canvas(&mut app);
    app.show_master = false;
    v335_float_columns(&mut app, [700.0, 80.0, 700.0, 700.0]);
    for _ in 0..4 {
        frame(&mut app, &ctx, vec![]);
    }
    let base = v338_frame(&mut app, &ctx, vec![]);
    let control_rect = |out: &egui::FullOutput| {
        out.shapes.iter().find_map(|cs| {
            let egui::Shape::Text(t) = &cs.shape else { return None };
            let ink = t.visual_bounding_rect();
            (t.galley.text() == "Ch 2" && !t.galley.elided && cs.clip_rect.contains_rect(ink)).then_some(ink)
        }).expect("channel selector has visible ink")
    };
    let ink = control_rect(&base);
    let col = app.mix_geom.column[1];
    let gap = egui::pos2(col.right() - 6.0, app.mix_geom.head[1].bottom() + 10.0);
    let marker = egui::Rect::from_center_size(gap, egui::vec2(4.0, 4.0));
    let hit = egui::Rect::from_center_size(ink.center(), egui::vec2(4.0, 4.0));
    let band = egui::Rect::from_min_max(hit.min, marker.max);
    assert!(app.mix_geom.mixer_view.contains_rect(band) && col.contains_rect(band));
    let (anchor, clip) = if viewport_clip {
        assert!(!app.mix_geom.column_jack[1].intersects(hit));
        ("mixer.column_jack", r#""clip":"mixer.view","#)
    } else {
        ("mixer.column", "")
    };
    let src = format!(r##"{{ "slooper-theme":1, "overlay":{{"elements":[{{
        "id":"coverage", "layer":"canvas", {clip} "anchors":[{{"surface":"{anchor}","track":1}}],
        "primitives":[
            {{"kind":"rect", "x":{}, "y":{}, "w":{}, "h":{}, "fill":"#f80bee"}},
            {{"kind":"rect", "x":{}, "y":{}, "w":4, "h":4, "fill":"#10fa98"}}
        ]
    }}]}} }}"##, band.left(), band.top(), band.width(), band.height(), marker.left(), marker.top());
    let theme = crate::theme::resolve("coverage.theme.jsonc", "coverage", &src).unwrap();
    let doc = theme.overlay.expect("valid overlay");
    assert_eq!(doc.elements.len(), 1, "the canvas anchor is legal");
    crate::theme::set_active_theme(Some(crate::theme::ActiveTheme {
        id: theme.id,
        base: theme.base,
        surfaces: theme.surfaces,
        windows: theme.windows,
        scale_interactables: false,
        overlay: Some(std::sync::Arc::new(doc)),
        skins: None,
        track_tint_alpha: None,
    }));
    let out = v338_frame(&mut app, &ctx, vec![]);
    let actual_ink = control_rect(&out);
    let visible = |color: egui::Color32, at: egui::Rect| out.shapes.iter().any(|cs| {
        matches!(&cs.shape, egui::Shape::Rect(r) if r.fill == color
            && at.intersect(r.rect).intersect(cs.clip_rect).is_positive())
    });
    let decorations = (
        visible(egui::Color32::from_rgb(0xf8, 0x0b, 0xee), actual_ink),
        visible(egui::Color32::from_rgb(0xf8, 0x0b, 0xee), marker),
        visible(egui::Color32::from_rgb(0x10, 0xfa, 0x98), marker),
    );
    let at = actual_ink.center();
    frame(&mut app, &ctx, vec![moved(at)]);
    frame(&mut app, &ctx, vec![btn(at, egui::PointerButton::Primary, true)]);
    frame(&mut app, &ctx, vec![btn(at, egui::PointerButton::Primary, false)]);
    crate::theme::set_active_theme(None);
    assert_eq!(app.selected, 1, "the channel selector still receives the click");
    assert_eq!(decorations, (false, true, true), "covered ink, surviving band, separate marker; viewport={viewport_clip}, ink={actual_ink:?}, marker={marker:?}");
}

#[test]
fn v1208_canvas_anchor_clip_spares_the_channel_selector() {
    v1208_mixer_canvas_protection(false);
}

#[test]
fn v1208_canvas_mixer_view_clip_spares_the_channel_selector() {
    v1208_mixer_canvas_protection(true);
}
