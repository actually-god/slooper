use super::tests::{frame, headless_app, test_time};
use super::*;

#[test]
fn v1161_sample_canvas_cursor_follows_grabbable_handles() {
    use egui::CursorIcon::{Default, ResizeHorizontal, ResizeVertical};

    let mut app = headless_app("v1161-grip-hover");
    let ctx = egui::Context::default();
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    app.sample_rate = 48_000;
    let path = app.record_dir().join("grip-hover.wav");
    let key = path.to_string_lossy().into_owned();
    app.assets.push(Asset::audio(0, "grip-hover".into(), path, Arc::from(vec![0.5; 4800]), false));
    app.sample_edit_win = Some(key.clone());
    let edit = SampleEdit {
        fade_in_ms: 20.0,
        fade_out_ms: 18.0,
        stretch: 0.75,
        preserve_pitch: false,
        ..SampleEdit::default()
    };
    app.se_commit(&key, edit.clone(), false);
    for _ in 0..4 {
        frame(&mut app, &ctx, vec![]);
    }

    // Read both the painted grip positions and the backend-facing cursor from
    // real App frames; the pin never calls the production hit-test.
    let paint = |app: &mut App, events| {
        let mut out = ctx.run_ui(egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
            time: Some(test_time()),
            events,
            ..egui::RawInput::default()
        }, |ui| app.ui_root(ui));
        out.textures_delta.clear();
        out
    };
    let settled = paint(&mut app, vec![]);
    let geom = app.se_geom.expect("sample editor paints");
    let pushes = app.backend.set_project_pushes.load(Ordering::Relaxed);
    for (name, band, fill, cursor, away) in [
        ("fade-in length", geom.rect, COL_SE_FI, ResizeHorizontal, egui::vec2(0.0, 15.0)),
        ("fade-out length", geom.rect, COL_SE_FO, ResizeHorizontal, egui::vec2(0.0, 15.0)),
        ("fade-in shape", geom.rect, COL_SE_FI.linear_multiply(0.9), ResizeVertical, egui::vec2(15.0, 0.0)),
        ("fade-out shape", geom.rect, COL_SE_FO.linear_multiply(0.9), ResizeVertical, egui::vec2(15.0, 0.0)),
        ("stretch", geom.strip, COL_SE_WAVE, ResizeHorizontal, egui::vec2(-15.0, 0.0)),
    ] {
        let grip = settled.shapes.iter().find_map(|cs| match &cs.shape {
            egui::Shape::Circle(c) if c.fill == fill && band.contains(c.center)
                && cs.clip_rect.contains(c.center) => Some(c.center),
            _ => None,
        }).unwrap_or_else(|| panic!("{name} grip must paint"));
        assert!(band.contains(grip + away), "{name} negative control must stay in the canvas response");
        for (pos, expected) in [(grip + away, Default), (grip, cursor), (grip + away, Default)] {
            let output = paint(&mut app, vec![egui::Event::PointerMoved(pos)]);
            assert_eq!(output.platform_output.cursor_icon, expected, "{name} at {pos:?}");
            assert!(app.se_drag.is_none(), "hover never arms capture");
            assert_eq!(app.sample_edits[&key], edit, "hover never changes the edit");
            assert_eq!(app.backend.set_project_pushes.load(Ordering::Relaxed), pushes, "hover never pushes an edit");
        }
    }
}
