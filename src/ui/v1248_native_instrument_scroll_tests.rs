use super::v1093_native_synth_scroll_pins::{drag_thumb, extent, painted_thumb, probe, rig, run, Kind};
use super::*;

fn move_to(pt: egui::Pos2) -> Vec<egui::Event> {
    vec![egui::Event::PointerMoved(pt)]
}

fn settle_idle(app: &mut App, ctx: &egui::Context) -> Vec<egui::epaint::ClippedShape> {
    // Run pointer_gone and the next hover in separate frames, like a real pointer.
    run(app, ctx, vec![egui::Event::PointerGone]);
    run(app, ctx, vec![]);
    run(app, ctx, move_to(egui::Pos2::ZERO));
    run(app, ctx, vec![])
}

fn wheel_down() -> egui::Event {
    egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -7.0),
        phase: egui::TouchPhase::Move,
        modifiers: egui::Modifiers::NONE,
    }
}

fn wheel_up() -> egui::Event {
    egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, 7.0),
        phase: egui::TouchPhase::Move,
        modifiers: egui::Modifiers::NONE,
    }
}

fn seed_rows(app: &mut App, kind: Kind) -> Vec<String> {
    if kind == Kind::Sampler {
        let slots = (0..30).map(|i| crate::config::SamplerSlotSave {
            asset: format!("layer{i:02}.wav"), root: 48 + i, vel: 127,
        }).collect();
        app.sampler_maps[0] = Some(crate::config::SamplerMapSave {
            slots, mode: 0, xf_curve: 0, xf_custom_name: String::new(), xf_curves: Vec::new(),
        });
        app.push_sampler_map(0);
        return (0..30).map(|i| format!("#{} layer{i:02}", i + 1)).collect();
    }
    let names: Vec<_> = (0..DRUM_MAX_PADS).map(|i| format!("Pad{i:02}")).collect();
    *app.kit_mut(0) = names.iter().map(|name| DrumPad {
        name: name.clone(), asset_path: String::new(), asset: None, vel: 100, muted: false,
    }).collect();
    names
}

fn visible_rows(
    shapes: &[egui::epaint::ClippedShape], view: egui::Rect, names: &[String],
    seen: &mut std::collections::BTreeSet<usize>,
) {
    let gutter = egui::Rect::from_min_max(view.right_top(), view.right_bottom() + egui::vec2(crate::kit::SCROLLBAR_W, 0.0));
    for shape in shapes {
        let egui::Shape::Text(text) = &shape.shape else { continue };
        let Some(i) = names.iter().position(|s| s == text.galley.text()) else { continue };
        let galley = text.galley.rect.translate(text.pos.to_vec2());
        let visible = galley.intersect(shape.clip_rect);
        assert!(visible.intersect(gutter).is_negative() || visible.intersect(gutter).width() == 0.0,
            "{} text overlaps the vertical scrollbar: {galley:?}", names[i]);
        if shape.clip_rect.intersect(view).expand(0.25).contains_rect(galley) && !text.galley.elided {
            seen.insert(i);
        }
    }
}

/// Recognize the kit's track/thumb paint pair anywhere in the window, not
/// just at the expected outer edge (which would miss a nested track).
fn vertical_tracks(shapes: &[egui::epaint::ClippedShape], window: egui::Rect) -> Vec<egui::Rect> {
    shapes.windows(2).filter_map(|pair| {
        let (egui::Shape::Rect(track), egui::Shape::Rect(thumb)) = (&pair[0].shape, &pair[1].shape) else { return None };
        let t = track.rect;
        let h = thumb.rect;
        ((crate::kit::SCROLLBAR_IDLE_W - 0.5..=crate::kit::SCROLLBAR_W + 0.5).contains(&t.width())
            && (t.left() - h.left()).abs() <= 0.5 && (t.right() - h.right()).abs() <= 0.5
            && t.contains_rect(h) && t.height() > h.height() + 1.0
            && window.contains_rect(t) && pair[0].clip_rect.intersect(t).is_positive()
            && thumb.fill.a() > 0 && thumb.fill != track.fill).then_some(t)
    }).collect()
}

fn scroll_contract(kind: Kind) {
    let (mut app, ctx, idx) = rig(&format!("v1248-{kind:?}"), kind);
    let names = seed_rows(&mut app, kind);
    let [min_w, min_h] = win_min_size(&app, idx);
    for [w, h] in [[min_w, min_h], [1310.0, 475.0], [1310.0, min_h]] {
        let (content, viewport) = extent(&mut app, &ctx, idx, kind, [20.0, 20.0, w, h]);
        let [x, y, ww, wh] = app.dyn_rect(idx).expect("float window rect");
        let window = egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(ww, wh));
        let view = egui::Rect::from_center_size(probe(&ctx, kind).0, viewport);
        let dormant = settle_idle(&mut app, &ctx);
        assert!(vertical_tracks(&dormant, window).is_empty(), "{kind:?} {w}x{h}: idle thumb");
        let shapes = run(&mut app, &ctx, move_to(view.center()));
        let thumb = painted_thumb(&shapes, view, 1);
        let tracks = vertical_tracks(&shapes, window);
        assert_eq!(tracks.len(), usize::from(thumb.is_some()),
            "{kind:?} {w}x{h}: only the outer track may paint: {tracks:?}");
        if content.y <= viewport.y + 0.5 {
            assert_eq!(h, 475.0, "a minimum-height body must overflow");
            assert!(thumb.is_none(), "{kind:?}: fitted body has no vertical scrollbar");
            let mut seen = Default::default();
            visible_rows(&shapes, view, &names, &mut seen);
            assert_eq!(seen.len(), names.len(), "{kind:?}: fitted window shows every row");
            continue;
        }
        let thumb = thumb.unwrap_or_else(|| panic!("{kind:?} {w}x{h}: must reveal the outer thumb"));
        assert!((thumb.width() - crate::kit::SCROLLBAR_IDLE_W).abs() <= 0.5, "thin thumb: {thumb:?}");
        let from = thumb.center();
        let expanded = run(&mut app, &ctx, move_to(from));
        let expanded_thumb = painted_thumb(&expanded, view, 1).expect("thumb hovered in its gutter");
        assert!((expanded_thumb.width() - crate::kit::SCROLLBAR_W).abs() <= 0.5, "expanded thumb: {expanded_thumb:?}");
        drag_thumb(&mut app, &ctx, from, egui::pos2(from.x, view.bottom() + 16.0));
        let end = content.y - viewport.y;
        assert!((probe(&ctx, kind).1.y - end).abs() <= 1.0,
            "{kind:?} {w}x{h}: a drag on the only thumb reaches the end ({end})");
        // Horizontal reachability is measured on the full MIDI range, not
        // the narrow 80 px synthetic minimum.
        if kind != Kind::Sampler && w == min_w { continue; }
        let mut shapes = run(&mut app, &ctx, move_to(view.center()));
        let mut seen = Default::default();
        visible_rows(&shapes, view, &names, &mut seen);
        // DECISION (v1248): the sampler key map's tail is the v56 piano
        // strip, not the last lane row — at the ~30 px minimum-height
        // viewport the end of the drag shows the strip with the last row
        // just above it. A bounded wheel-up from the drag end must still
        // reveal the row: the tail stays navigable, nothing is stranded.
        if kind == Kind::Sampler && !seen.contains(&(names.len() - 1)) {
            run(&mut app, &ctx, move_to(egui::pos2(view.left() + 5.0, view.center().y)));
            for _ in 0..10 {
                let up = run(&mut app, &ctx, vec![wheel_up()]);
                visible_rows(&up, view, &names, &mut seen);
                if seen.contains(&(names.len() - 1)) { break; }
            }
            shapes = run(&mut app, &ctx, move_to(view.center()));
        }
        assert!(seen.contains(&(names.len() - 1)),
            "{kind:?} {w}x{h}: last row reachable from the drag end: {seen:?}");

        let from = painted_thumb(&shapes, view, 1).expect("thumb at end").center();
        drag_thumb(&mut app, &ctx, from, egui::pos2(from.x, view.top() - 16.0));
        assert!(probe(&ctx, kind).1.y <= 1.0, "{kind:?} {w}x{h}: thumb returns to start");
        // The name column leaves the existing drum-step velocity-wheel gesture alone.
        run(&mut app, &ctx, move_to(egui::pos2(view.left() + 5.0, view.center().y)));
        let mut seen = Default::default();
        for _ in 0..=(end / 7.0).ceil() as usize + 3 {
            let shapes = run(&mut app, &ctx, vec![wheel_down()]);
            visible_rows(&shapes, view, &names, &mut seen);
            if seen.len() == names.len() { break; }
        }
        let missing: Vec<_> = names.iter().enumerate().filter_map(|(i, name)| (!seen.contains(&i)).then_some(name)).collect();
        assert!(missing.is_empty(), "{kind:?} {w}x{h}: wheel must expose every row; missing {missing:?}");
    }
}

#[test]
fn v1248_synth_kit_has_one_scroll_owner() { scroll_contract(Kind::Synth); }

#[test]
fn v1248_sampler_map_has_one_scroll_owner() { scroll_contract(Kind::Sampler); }

#[test]
fn v1248_drum_grid_has_one_scroll_owner() { scroll_contract(Kind::Drums); }

#[test]
fn v1248_native_instrument_scroll_completeness_audit() {
    let src = include_str!("../ui.rs");
    for (start, end) in [
        (concat!("fn drum_win_", "body("), concat!("fn drum_step_", "off(")),
        (concat!("fn sampler_map_", "inline("), concat!("fn audio_assets_", "snapshot(")),
        (concat!("fn smap_", "body("), concat!("fn synth_sliders_", "window(")),
        (concat!("fn synth_sliders_", "body("), concat!("fn auto_open_synth_", "gui(")),
    ] {
        let body = src.split_once(start).unwrap().1.split_once(end).unwrap().0;
        for line in body.lines().filter(|l| !l.trim_start().starts_with("//")) {
            assert!(!line.contains(concat!("floating_", "scroll(")) && !line.contains(concat!("Scroll", "Area::")),
                "{start} must leave scrolling to the shared body wrapper, not {line:?}");
        }
    }
}
