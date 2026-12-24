//! Native instrument row geometry, measured from real app frames (t_93d0f95b).
use super::v1093_native_synth_scroll_pins::{drag_thumb, extent, painted_thumb, probe, rig, run, Kind};
use super::*;
use egui::epaint::{ClippedShape, Shape};

fn near(a: f32, b: f32, what: &str) {
    assert!((a - b).abs() <= 1.0, "{what}: {a:.2} vs {b:.2} (> 1 px)");
}

fn text(shapes: &[ClippedShape], view: egui::Rect, name: &str, y: Option<f32>) -> (egui::Rect, egui::Rect) {
    shapes.iter().find_map(|s| {
        let Shape::Text(t) = &s.shape else { return None };
        let r = t.galley.rect.translate(t.pos.to_vec2());
        let ink = t.galley.mesh_bounds.translate(t.pos.to_vec2());
        (t.galley.text() == name && view.contains(r.center()) && s.clip_rect.intersects(ink)
            && y.is_none_or(|y| (y - r.center().y).abs() <= 10.0))
            .then_some((r, ink))
    }).unwrap_or_else(|| panic!("missing {name:?} at {y:?} in {view:?}"))
}

fn chrome(shapes: &[ClippedShape], glyphs: egui::Rect, view: egui::Rect) -> egui::Rect {
    shapes.iter().filter_map(|s| match &s.shape {
        Shape::Rect(r) if r.rect.height() < 25.0 && r.rect.contains_rect(glyphs)
            && view.contains_rect(r.rect) && s.clip_rect.contains_rect(r.rect) => Some(r.rect),
        _ => None,
    }).min_by(|a, b| a.area().total_cmp(&b.area()))
        .unwrap_or_else(|| panic!("no fully visible control around {glyphs:?} in {view:?}"))
}

fn same_row(rects: &[egui::Rect]) {
    for pair in rects.windows(2) {
        near(pair[0].center().y, pair[1].center().y, "row centre");
        assert!(pair[0].right() <= pair[1].left(), "overlapping neighbours: {pair:?}");
    }
}

fn one_pitch(ys: &[f32]) {
    assert!(ys.len() >= 2 && ys[1] > ys[0], "row centres must advance: {ys:?}");
    for w in ys.windows(3) {
        near(w[1] - w[0], w[2] - w[1], "repeated row pitch");
    }
}

fn frames(app: &mut App, ctx: &egui::Context, idx: usize, kind: Kind, w: f32, h: f32) -> (Vec<ClippedShape>, egui::Rect) {
    let e = extent(app, ctx, idx, kind, [16.0, 16.0, w, h]);
    let actual = win_rect(app, idx);
    near(actual[2], w, "float width");
    near(actual[3], h, "float height");
    let shapes = run(app, ctx, vec![]);
    (shapes, egui::Rect::from_center_size(probe(ctx, kind).0, e.1))
}

fn rail(shapes: &[ClippedShape], view: egui::Rect, y: f32, before: f32) -> egui::Rect {
    shapes.iter().filter_map(|s| match &s.shape {
        Shape::Rect(r) if r.rect.height() <= 8.5 && r.rect.width() >= 40.0
            && r.rect.right() <= before && (r.rect.center().y - y).abs() <= 10.0
            && view.contains_rect(r.rect) && s.clip_rect.contains_rect(r.rect) => Some(r.rect),
        _ => None,
    }).max_by(|a, b| a.width().total_cmp(&b.width())).expect("visible slider rail")
}

#[test]
fn v1135_native_synth_presets_and_params_hold_their_columns() {
    let (mut app, ctx, idx) = rig("v1135-fm-params", Kind::Synth);
    let [_, _, w, h] = win_rect(&app, idx);
    for (w, h) in [(w, h), (853.0, 600.0 + crate::kit::FM_BLOCK_H)] {
        let (shapes, view) = frames(&mut app, &ctx, idx, Kind::Synth, w, h);
        let mut starts = vec![];
        for (caption, field, tail) in [
            ("user preset", "preset name", &["save", "load", "defaults"][..]),
            ("kit preset", "kit name", &["save kit", "load kit", "stock kit", "+ add pad"][..]),
        ] {
            let (label, ink) = text(&shapes, view, caption, None);
            let field = chrome(&shapes, text(&shapes, view, field, None).1, view);
            let mut row = vec![label, field];
            row.extend(tail.iter().map(|s| chrome(&shapes, text(&shapes, view, s, Some(label.center().y)).1, view)));
            same_row(&row);
            starts.push((ink.left(), field.left()));
        }
        near(starts[0].0, starts[1].0, "preset caption column");
        near(starts[0].1, starts[1].1, "preset field column");

        let mut ys = vec![];
        let mut starts = vec![];
        for (label, value) in [("gain", "0.80"), ("ratio x", "2.00"), ("mod index", "3.0")] {
            let (label, _) = text(&shapes, view, label, None);
            let y = label.center().y;
            let value = chrome(&shapes, text(&shapes, view, value, Some(y)).1, view);
            let slider = rail(&shapes, view, y, value.left());
            same_row(&[slider, value, label]);
            starts.push([slider.left(), value.left(), label.left()]);
            ys.push(y);
        }
        one_pitch(&ys);
        for cols in &starts[1..] {
            for (a, b) in cols.iter().zip(starts[0]) { near(*a, b, "synth parameter column"); }
        }
    }
}

#[test]
fn v1135_kit_pad_controls_share_a_center_line() {
    let (mut app, ctx, idx) = rig("v1135-kit-rows", Kind::Synth);
    let [_, _, w, h] = win_rect(&app, idx);
    for (i, sound) in ["kick-sound.wav", "snare-sound.wav", "hat-sound.wav"].into_iter().enumerate() {
        app.kit_mut(0)[i].asset_path = sound.into();
    }
    // v1284: the FM diagram sits above the kit; same kit viewport.
    for (w, h, count) in [(w, h, 2), (853.0, 600.0 + crate::kit::FM_BLOCK_H, 3)] {
        let (shapes, view) = frames(&mut app, &ctx, idx, Kind::Synth, w, h);
        let mut ys = vec![];
        let mut starts: Vec<Vec<f32>> = vec![];
        for (name, sound) in [("Kick", "kick-sound"), ("Snare", "snare-sound"), ("Hat", "hat-sound")].into_iter().take(count) {
            let (label, ink) = text(&shapes, view, name, None);
            let y = label.center().y;
            let (edit, play, combo, value, mute, remove) = (chrome(&shapes, ink, view),
                chrome(&shapes, text(&shapes, view, "♪", Some(y)).1, view),
                chrome(&shapes, text(&shapes, view, sound, Some(y)).1, view),
                chrome(&shapes, text(&shapes, view, "100", Some(y)).1, view),
                chrome(&shapes, text(&shapes, view, "·", Some(y)).1, view),
                chrome(&shapes, text(&shapes, view, "×", Some(y)).1, view));
            let slider = rail(&shapes, view, y, value.left());
            let row = [edit, play, combo, slider, value, mute, remove];
            same_row(&row);
            ys.push(y);
            starts.push(row.iter().map(|r| r.left()).collect());
        }
        one_pitch(&ys);
        for cols in &starts[1..] {
            for (a, b) in cols.iter().zip(&starts[0]) { near(*a, *b, "kit pad column"); }
        }
    }
}

#[test]
fn v1135_sampler_config_and_layer_rows_align() {
    let (mut app, ctx, idx) = rig("v1135-sampler-rows", Kind::Sampler);
    let [_, _, w, h] = win_rect(&app, idx);
    let mut map = crate::config::SamplerMapSave {
        slots: vec![
            crate::config::SamplerSlotSave { asset: "fixture.wav".into(), root: 60, vel: 64 },
            crate::config::SamplerSlotSave { asset: "second.wav".into(), root: 65, vel: 88 },
        ],
        ..Default::default()
    };
    for (w, h, saved_xf) in [(w, h, false), (853.0, 600.0, true)] {
        if saved_xf {
            map.add_xf_curve("soft hold", vec![]);
        }
        app.sampler_maps[0] = Some(map.clone());
        let (shapes, view) = frames(&mut app, &ctx, idx, Kind::Sampler, w, h);
        let mut starts = vec![];
        for (label, control) in [
            ("sample:", "#0  — no sample —"), ("mode ·", "hard cutoff"), ("xf curve ·", "linear"),
            ("xf preset ·", if saved_xf { "soft hold" } else { "no crossfade presets — save one first" }),
        ] {
            let (caption, cap_ink) = text(&shapes, view, label, None);
            let (bounds, ink) = text(&shapes, view, control, Some(caption.center().y));
            let control = if label == "xf preset ·" && !saved_xf {
                // A wrapped egui row encodes leading space in the galley.
                egui::Rect::from_min_max(egui::pos2(ink.left(), bounds.top()), bounds.max)
            } else {
                chrome(&shapes, ink, view)
            };
            same_row(&[caption, control]);
            starts.push((cap_ink.left(), control.left()));
        }
        for (x, c) in &starts[1..] {
            near(*x, starts[0].0, "sampler caption column");
            near(*c, starts[0].1, "sampler first control column");
        }
        let mut starts = vec![];
        for (asset, velocity) in [("#1 fixture", "64"), ("#2 second", "88")] {
            let (label, ink) = text(&shapes, view, asset, None);
            let y = label.center().y;
            let pick = chrome(&shapes, ink, view);
            let value = chrome(&shapes, text(&shapes, view, velocity, Some(y)).1, view);
            let remove = chrome(&shapes, text(&shapes, view, "×", Some(y)).1, view);
            same_row(&[pick, value, remove]);
            starts.push([pick.left(), value.left(), remove.left()]);
        }
        for (a, b) in starts[0].into_iter().zip(starts[1]) { near(a, b, "sampler layer column"); }
    }
}

#[test]
fn v1135_drum_grid_names_align_without_moving_step_columns() {
    let (mut app, ctx, idx) = rig("v1135-drums-rows", Kind::Drums);
    let [_, _, w, h] = win_rect(&app, idx);
    let long = "A percussion pad with a long name";
    app.kit_mut(0)[2].name = long.into();
    for (w, h) in [(w, h), (853.0, 600.0)] {
        let (shapes, view) = frames(&mut app, &ctx, idx, Kind::Drums, w, h);
        let mut starts = vec![];
        let mut ys = vec![];
        for (pad, name) in ["Kick", "Snare", long].into_iter().enumerate() {
            let (label, _) = text(&shapes, view, name, None);
            let y = label.center().y;
            let play = chrome(&shapes, text(&shapes, view, "♪", Some(y)).1, view);
            let clear = chrome(&shapes, text(&shapes, view, "x", Some(y)).1, view);
            let step = app.drum_probe.iter().find(|(p, s, _)| (*p, *s) == (pad, 0)).unwrap().2;
            same_row(&[label, play, clear, step]);
            assert!(label.width() <= INSTR_NAME_W + 1.0, "name cannot widen the grid: {label:?}");
            starts.push([label.left(), play.left(), clear.left(), step.left()]);
            ys.push(y);
        }
        one_pitch(&ys);
        for cols in &starts[1..] {
            for (a, b) in cols.iter().zip(starts[0]) { near(*a, b, "drum grid column"); }
        }
    }
}

#[test]
fn v1135_minimum_instrument_windows_keep_the_scroll_path() {
    // At the real minimum, the viewport is narrower than a single pad row.
    // Do not assert invisible galleys are visible: exercise the outer bars
    // and check their tracks don't overlap the content or one another.
    for kind in [Kind::Synth, Kind::Sampler, Kind::Drums] {
        let (mut app, ctx, idx) = rig(&format!("v1135-floor-{kind:?}"), kind);
        let [w, h] = win_min_size(&app, idx);
        let extent = extent(&mut app, &ctx, idx, kind, [16.0, 16.0, w, h]);
        let outer = win_rect(&app, idx);
        let outer = egui::Rect::from_min_size(egui::pos2(outer[0], outer[1]), egui::vec2(outer[2], outer[3]));
        let view = egui::Rect::from_center_size(probe(&ctx, kind).0, extent.1);
        let shapes = run(&mut app, &ctx, vec![egui::Event::PointerMoved(view.center())]);
        let bars = [0, 1].map(|axis| painted_thumb(&shapes, view, axis).expect("visible minimum-size scrollbar"));
        assert!(outer.contains_rect(view) && bars.iter().all(|r| outer.contains_rect(*r) && !view.intersects(*r))
            && !bars[0].intersects(bars[1]), "{kind:?}: viewport {view:?}, bars {bars:?}, outer {outer:?}");
        for (axis, bar) in bars.into_iter().enumerate() {
            let mut end = bar.center();
            end[axis] = view.max[axis] + 12.0;
            drag_thumb(&mut app, &ctx, bar.center(), end);
            near(probe(&ctx, kind).1[axis], extent.0[axis] - extent.1[axis], "minimum-size scroll reaches end");
        }
    }
}

#[test]
fn v1135_alignment_inventory_uses_the_shared_layouts() {
    let prod = include_str!("../ui.rs").split("\nmod tests").next().unwrap();
    let between = |from, to| prod.split_once(from).unwrap().1.split_once(to).unwrap().0;
    let synth = between("fn synth_sliders_body(", "fn auto_open_synth_gui(");
    let sampler = between("fn sampler_map_inline(", "fn synth_sliders_window(");
    let drums = between("fn drum_win_body(", "fn drum_step_off(");
    assert_eq!(synth.matches("PresetLabelLayout::Left(crate::presetbar::LABEL_COL)").count(), 2);
    assert_eq!(synth.matches("kit::dialog_label(").count(), 1, "asset picker caption");
    assert_eq!(sampler.matches("kit::dialog_label(").count(), 3, "xf preset, mode, xf curve captions");
    assert!(synth.contains("egui::vec2(combo_w, INSTR_ROW_H)"), "kit picker uses the shared instrument row height");
    assert!(drums.contains("egui::vec2(INSTR_NAME_W, INSTR_ROW_H)"), "drum grid keeps its shared cell size");
}
