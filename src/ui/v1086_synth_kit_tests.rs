//! The kit add action must stay in the preset row, outside the list's clip.
use super::tests::{headless_app, test_time};
use super::v1093_native_synth_scroll_pins::{painted_thumb, probe, Kind};
use super::*;

fn frame(
    app: &mut App,
    ctx: &egui::Context,
    screen: egui::Vec2,
    events: Vec<egui::Event>,
) -> Vec<egui::epaint::ClippedShape> {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen)),
        time: Some(test_time()),
        events,
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    let shapes = std::mem::take(&mut out.shapes);
    let _ = ctx.tessellate(shapes.clone(), out.pixels_per_point);
    out.textures_delta.clear();
    shapes
}

fn toolbar_target(
    shapes: &[egui::epaint::ClippedShape],
    outer: egui::Rect,
    case: &str,
) -> egui::Pos2 {
    let mut previous: Option<egui::Rect> = None;
    for name in ["kit preset", "kit name", "save kit", "load kit", "stock kit", "+ add pad"] {
        let (ink, clip, center) = shapes.iter().rev().find_map(|s| {
            let egui::epaint::Shape::Text(t) = &s.shape else { return None };
            (t.galley.text() == name && outer.contains(t.pos)).then(|| {
                (t.galley.mesh_bounds.translate(t.pos.to_vec2()), s.clip_rect, t.pos + t.galley.rect.center().to_vec2())
            })
        }).unwrap_or_else(|| panic!("{case}: {name} did not paint in {outer:?}"));
        assert!(clip.contains_rect(ink) && outer.contains_rect(ink), "{case}: {name} ink {ink:?} clipped by {clip:?} or {outer:?}");
        eprintln!("{case}: {name} ink {ink:?}, clip {clip:?}");
        if let Some(prev) = previous {
            assert!(prev.max.x <= ink.min.x && prev.y_range().intersects(ink.y_range()),
                "{case}: {name} must be to the right on the same row: {prev:?} vs {ink:?}");
        }
        previous = Some(ink);
        if name == "+ add pad" {
            // Match the painted button chrome as well as its label. Pick
            // the tightest single rect enclosing the label in its layer.
            let button = shapes.iter().filter_map(|s| match &s.shape {
                egui::epaint::Shape::Rect(r) if s.clip_rect == clip && r.rect.contains_rect(ink) => Some(r.rect),
                _ => None,
            }).min_by(|a, b| a.area().total_cmp(&b.area())).expect("button chrome");
            assert!(clip.contains_rect(button) && outer.contains_rect(button),
                "{case}: button chrome {button:?} clipped by {clip:?} or {outer:?}");
            eprintln!("{case}: {name} chrome {button:?}");
            return center;
        }
    }
    unreachable!()
}

#[test]
fn v1086_add_pad_fits_and_works_in_kit_toolbar() {
    for (case, screen, fitted) in [
        ("default", egui::vec2(1440.0, 853.0), false),
        ("fold853", egui::vec2(853.0, 600.0), true),
        ("min", egui::vec2(560.0, 380.0), true),
    ] {
        let mut app = headless_app(case);
        let ctx = egui::Context::default();
        ctx.global_style_mut(|s| s.animation_time = 0.0);
        app.show_rack = false;
        app.show_mixer = false;
        app.show_master = false;
        app.set_track_synth_stem(0, "fm");
        assert!(app.track_synth_inst[0].is_some(), "FM fixture must be bound");
        app.open_synth_window(0);
        for _ in 0..3 { frame(&mut app, &ctx, screen, vec![]); }
        let idx = 4 + app.dyn_wins.iter().position(|w| w.kind == DynKind::Synth(0)).expect("synth slot");
        let expected = if fitted {
            let r = [0.0, 0.0, screen.x, screen.y];
            *win_rect_mut(&mut app, idx) = r;
            app.request_float_rect(idx, r);
            screen
        } else {
            egui::vec2(SYNTH_WIN_DEF_W, SYNTH_WIN_DEF_H + crate::kit::FM_BLOCK_H) // v1284: FM
        };
        for _ in 0..3 { frame(&mut app, &ctx, screen, vec![]); }
        let [x, y, w, h] = win_rect(&app, idx);
        let outer = egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h));
        assert!((outer.size() - expected).length() < 2.0,
            "{case}: fixture must actually exercise {expected:?}: {outer:?}");
        let mut shapes = frame(&mut app, &ctx, screen, vec![]);
        if case == "min" {
            // The new plots take vertical space, not room out of the kit
            // toolbar itself. At this height reach it through the real bar.
            let (center, _) = probe(&ctx, Kind::Synth);
            let (_, size) = ctx.data(|d| d.get_temp::<(egui::Vec2, egui::Vec2)>(egui::Id::new(SYNTH_SCROLL_EXTENT)))
                .expect("minimum window scroll extent");
            let view = egui::Rect::from_center_size(center, size);
            shapes = frame(&mut app, &ctx, screen, vec![egui::Event::PointerMoved(center)]);
            let start = painted_thumb(&shapes, view, 1).expect("overflow has a vertical thumb").center();
            let end = egui::pos2(start.x, view.bottom() + 10.0);
            let primary = |pos, pressed| egui::Event::PointerButton {
                pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
            };
            frame(&mut app, &ctx, screen, vec![egui::Event::PointerMoved(start)]);
            frame(&mut app, &ctx, screen, vec![primary(start, true)]);
            frame(&mut app, &ctx, screen, vec![egui::Event::PointerMoved(end)]);
            shapes = frame(&mut app, &ctx, screen, vec![primary(end, false)]);
            assert!(probe(&ctx, Kind::Synth).1.y > 0.0, "scroll reached the kit row");
        }
        let point = toolbar_target(&shapes, outer, case);
        let before = app.kit(0).len();
        frame(&mut app, &ctx, screen, vec![egui::Event::PointerMoved(point)]);
        for pressed in [true, false] {
            frame(&mut app, &ctx, screen, vec![egui::Event::PointerButton {
                pos: point, button: egui::PointerButton::Primary, pressed,
                modifiers: egui::Modifiers::NONE,
            }]);
        }
        assert_eq!(app.kit(0).len(), before + 1, "{case}: painted button must accept a click");
        assert!(app.status.starts_with("drum kit: added a pad"), "{case}: {}", app.status);
    }
}
