// v2600 (card t_47d2e5d7): the dot on a sample fade bends the curve to any
// shape, and what is drawn is what plays. Rigs: v1105/v2290 (clip row and
// editor together), v377 (keys).

/// The clip row and the editor on screen together, on one second of 0.5, with
/// a 0.5 s fade in and a 0.25 s fade out.
fn v2600_rig(tag: &str) -> (App, egui::Context, usize, String) {
    let (mut app, ctx, asset, key) = v1105_selected_sample(tag);
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    app.sample_rate = 48_000;
    let engine = &app.backend.engine;
    engine.set_sample_rate(48_000);
    engine.set_loop_vol(0, 1.0);
    engine.set_loop_gain(0, 1.0);
    engine.set_loop_pan(0, 0.5);
    app.assets[asset as usize].data = vec![0.5; 48_000].into();
    app.se_commit(&key, SampleEdit { fade_in_ms: 500.0, fade_out_ms: 250.0, ..Default::default() }, false);
    app.sample_edit_win = Some(key.clone());
    for _ in 0..4 {
        frame(&mut app, &ctx, vec![]);
    }
    park_window(&mut app, &ctx, "Edit sample \u{2014}", egui::vec2(0.0, 140.0));
    app.hist.reset();
    v2560_rest(&mut app, &ctx);
    (app, ctx, asset as usize, key)
}

/// One app frame; returns the painted fade curve as (sample, gain) points and
/// its dot. The pictures beside the curve menus must show the same curve: the
/// clip row has one, and so has the editor's own fade row.
fn v2600_frame(
    app: &mut App, ctx: &egui::Context, fade_in: bool, events: Vec<egui::Event>,
) -> (Vec<(usize, f32)>, egui::Pos2) {
    // The canvas draws first, so it shows a pointer move one frame later.
    let settled = events.is_empty();
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        events,
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| {
        app.handle_shortcuts(ui.ctx());
        app.ui_root(ui);
    });
    out.textures_delta.clear();
    let color = if fade_in { COL_SE_FI } else { COL_SE_FO };
    let canvas = app.se_geom.expect("waveform drawn").rect;
    let curve: Vec<(usize, f32)> = out.shapes.iter().filter_map(|s| match &s.shape {
        egui::Shape::LineSegment { points, stroke } if stroke.color == color.linear_multiply(0.85) => Some(points[0]),
        _ => None,
    }).filter(|p| canvas.contains(*p)).map(|p| {
        let at = (p.x - canvas.min.x) / canvas.width() * 48_000.0;
        (at as usize, (canvas.max.y - 2.0 - p.y) / (canvas.height() - 4.0))
    }).collect();
    let ruler = app.ruler_rect.expect("ruler painted");
    let mut pictures = 0;
    for (rect, points) in v2600_pictures(&out, color, canvas) {
        pictures += usize::from(rect.max.y <= ruler.min.y);
        if settled {
            v2600_same_curve(&curve, rect, &points);
        }
    }
    assert_eq!(pictures, 1, "the clip row draws this fade once");
    let dot = out.shapes.iter().find_map(|s| match &s.shape {
        egui::Shape::Circle(c) if c.fill == color.linear_multiply(0.9) && canvas.contains(c.center) => Some(c.center),
        _ => None,
    }).expect("the dot");
    (curve, dot)
}

/// Every painted picture of the fade in `color`: its background, and its curve
/// as (0..1 across, gain) points.
fn v2600_pictures(out: &egui::FullOutput, color: egui::Color32, canvas: egui::Rect) -> Vec<(egui::Rect, Vec<(f32, f32)>)> {
    out.shapes.iter().filter_map(|s| match &s.shape {
        egui::Shape::Rect(r) if r.fill == COL_SE_CANVAS && r.rect.size() == egui::vec2(36.0, 18.0)
            && s.clip_rect.contains_rect(r.rect) && r.rect != canvas => Some(r.rect),
        _ => None,
    }).filter_map(|rect| {
        let points: Vec<_> = out.shapes.iter().filter_map(|s| match &s.shape {
            egui::Shape::LineSegment { points, stroke }
                if stroke.color == color.linear_multiply(0.85) && rect.contains(points[0]) => Some(points[0]),
            _ => None,
        }).map(|p| ((p.x - rect.min.x) / rect.width(), (rect.max.y - 2.0 - p.y) / (rect.height() - 4.0))).collect();
        (!points.is_empty()).then_some((rect, points))
    }).collect()
}

/// The picture and the editor's canvas draw one curve.
#[track_caller]
fn v2600_same_curve(canvas: &[(usize, f32)], rect: egui::Rect, picture: &[(f32, f32)]) {
    let (first, last) = (canvas[0].0 as f32, canvas[canvas.len() - 1].0 as f32);
    assert!(picture.len() >= 16, "{rect:?}: {picture:?}");
    for &(u, gain) in picture {
        let at = first + u * (last - first);
        let step = (last - first) / (canvas.len() - 1) as f32;
        let near = canvas.iter().filter(|(x, _)| (*x as f32 - at).abs() <= 2.0 * step);
        let (lo, hi) = near.fold((f32::MAX, f32::MIN), |(lo, hi), (_, g)| (lo.min(*g), hi.max(*g)));
        assert!(lo - 0.02 <= gain && gain <= hi + 0.02, "{rect:?} at {u}: picture {gain}, editor {lo}..{hi}");
    }
}

#[test]
fn v2600_the_curve_follows_the_pointer_and_plays_as_drawn() {
    let (mut app, ctx, _, key) = v2600_rig("v2600-drag");
    let primary = egui::PointerButton::Primary;
    for (fade_in, label, other) in [(true, "fade in", "fade out"), (false, "fade out", "fade in")] {
        let start = app.sample_edits[&key].clone();
        let other_shown = v2290_shown(&mut app, &ctx, other, true);
        let steps = app.hist.undo_len();
        let from = v2600_frame(&mut app, &ctx, fade_in, vec![]).1;
        v2600_frame(&mut app, &ctx, fade_in, vec![moved(from)]);
        v2600_frame(&mut app, &ctx, fade_in, vec![btn(from, primary, true)]);
        let canvas = app.se_geom.unwrap().rect;
        // Below, between and above every preset, in small steps near the middle.
        for t in [0.03, 0.08, 0.2, 0.4, 0.42, 0.44, 0.46, 0.5, 0.65, 0.8, 0.95, 0.97, 0.3] {
            let to = egui::pos2(from.x, egui::lerp(canvas.y_range(), t));
            v2600_frame(&mut app, &ctx, fade_in, vec![moved(to)]);
            let (curve, dot) = v2600_frame(&mut app, &ctx, fade_in, vec![]);
            assert!((dot.y - to.y).abs() < 0.6, "{label} at {t}: the dot is under the pointer: {dot:?}, {to:?}");
            let heard = v2290_heard(&mut app);
            assert!(curve.len() > 40, "{label}: the curve is drawn: {}", curve.len());
            for &(at, gain) in &curve {
                // A drawn point sits between two samples.
                let near = &heard[at.saturating_sub(2)..(at + 3).min(heard.len())];
                let (lo, hi) = near.iter().fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(v / 0.5), hi.max(v / 0.5)));
                assert!(lo - 0.02 <= gain && gain <= hi + 0.02, "{label} at {t}, sample {at}: drawn {gain}, heard {lo}..{hi}");
            }
            for strip in [true, false] {
                assert_eq!(v2290_shown(&mut app, &ctx, label, strip).1, "custom", "{label}, strip={strip}, mid-drag");
            }
        }
        let to = egui::pos2(from.x, egui::lerp(canvas.y_range(), 0.3));
        v2600_frame(&mut app, &ctx, fade_in, vec![btn(to, primary, false)]);
        v2560_rest(&mut app, &ctx);
        assert!(app.status.contains(&format!("{label} ")) && app.status.contains("custom +"), "{}", app.status);
        assert_eq!(v2290_shown(&mut app, &ctx, other, true), other_shown, "the other fade is untouched");
        let bent = app.sample_edits[&key].clone();
        assert_eq!(app.hist.undo_len(), steps + 1, "one drag, one step");
        v2560_undo(&mut app, &ctx);
        assert_eq!(app.sample_edits[&key], start, "{}", app.status);
        v2560_redo(&mut app, &ctx);
        assert_eq!(app.sample_edits[&key], bent, "{}", app.status);
    }
}

#[test]
fn v2600_a_preset_ends_a_custom_shape_exactly() {
    let (mut app, ctx, k, key) = v2600_rig("v2600-preset");
    let source = app.se_source[&key].clone();
    let bend = |app: &mut App, fade_in| {
        let from = v2600_frame(app, &ctx, fade_in, vec![]).1;
        v2560_drag(app, &ctx, from, from + egui::vec2(0.0, 40.0));
        v2560_rest(app, &ctx);
    };
    for (fade_in, label) in [(true, "fade in"), (false, "fade out")] {
        // The second one is the preset the drag started from.
        for (name, preset) in [("exp", SeCurve::Exp), ("exp", SeCurve::Exp), ("log", SeCurve::Log)] {
            bend(&mut app, fade_in);
            let ed = app.sample_edits[&key].clone();
            assert_eq!((if fade_in { ed.fade_in_shape() } else { ed.fade_out_shape() }).name(), "custom");
            // The clip row and the editor share the picker; use one each.
            v2290_pick(&mut app, &ctx, label, fade_in, name);
            let mut want = ed;
            if fade_in {
                (want.fade_in, want.fade_in_curvature) = (preset, None);
            } else {
                (want.fade_out, want.fade_out_curvature) = (preset, None);
            }
            assert_eq!(app.sample_edits[&key], want, "{label}: back on {name}");
            assert_eq!(v2290_shown(&mut app, &ctx, label, !fade_in).1, name);
            let presets = SampleEdit {
                fade_in_ms: 500.0, fade_out_ms: 250.0, fade_in: want.fade_in, fade_out: want.fade_out,
                ..Default::default()
            };
            assert_eq!(app.assets[k].data.as_ref(), crate::sample_edit::render(&source, 48_000, &presets).as_slice());
        }
    }
}

#[test]
fn v2600_a_custom_shape_is_saved_with_the_project() {
    let (mut app, ctx, asset, key) = v1105_selected_sample("v2600-save");
    // A window fading in would tint the colors the frames look for.
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    let k = asset as usize;
    let len_ms = app.se_len_ms(app.assets[k].data.len());
    app.se_commit(&key, SampleEdit { fade_in_ms: len_ms * 0.4, fade_out_ms: len_ms * 0.4, ..Default::default() }, false);
    app.sample_edit_win = Some(key.clone());
    for _ in 0..4 {
        frame(&mut app, &ctx, vec![]);
    }
    park_window(&mut app, &ctx, "Edit sample \u{2014}", egui::vec2(0.0, 140.0));
    for (fade_in, dy) in [(true, 60.0), (false, 25.0)] {
        let from = v2600_frame(&mut app, &ctx, fade_in, vec![]).1;
        v2560_drag(&mut app, &ctx, from, from + egui::vec2(0.0, dy));
    }
    let (edit, heard) = (app.sample_edits[&key].clone(), app.assets[k].data.clone());
    assert!(edit.fade_in_curvature.is_some() && edit.fade_out_curvature.is_some());
    assert_ne!(edit.fade_in_curvature, edit.fade_out_curvature);
    app.do_save_now("v2600-save");
    let path = crate::project::project_path(&app.projects_dir(), "v2600-save");
    app.test_load_all(&path);
    assert_eq!(app.sample_edits[&key], edit, "{}", app.status);
    let k = app.se_asset(&key).expect("reloaded");
    assert_eq!(app.assets[k].data, heard, "and sounds the same");
}
