//! v3640 (card t_19cbab97): the drum step grid, measured from real frames.
use super::v1093_native_synth_scroll_pins::{drag_thumb, extent, painted_thumb, probe, rig, run, Kind};
use super::*;
use egui::epaint::{ClippedShape, Shape};
use egui::{vec2, Rect};

fn cell(app: &App, pad: usize, step: usize) -> Rect {
    app.drum_probe.iter().find(|(p, s, _)| (*p, *s) == (pad, step)).expect("step cell").2
}

/// Every rect of colour `fill` whose centre lies in `within`.
fn filled(shapes: &[ClippedShape], fill: Color32, within: Rect) -> Vec<Rect> {
    shapes.iter().filter_map(|s| match &s.shape {
        Shape::Rect(r) if r.fill == fill && within.contains(r.rect.center()) => Some(r.rect),
        _ => None,
    }).collect()
}

/// The step cursor: rect outlines in the playhead colour.
fn cursors(shapes: &[ClippedShape]) -> Vec<Rect> {
    shapes.iter().filter_map(|s| match &s.shape {
        Shape::Rect(r) if r.stroke.color == COL_PLAYHEAD && r.stroke.width > 0.0 => Some(r.rect),
        _ => None,
    }).collect()
}

/// Where `text` shows inside both `view` and its own clip.
fn shown(shapes: &[ClippedShape], view: Rect, text: &str) -> Vec<Rect> {
    shapes.iter().filter_map(|s| match &s.shape {
        Shape::Text(t) if t.galley.text() == text => Some((t.galley.rect.translate(t.pos.to_vec2()), s.clip_rect)),
        _ => None,
    }).filter(|(r, clip)| view.intersect(*clip).expand(0.5).contains_rect(*r)).map(|(r, _)| r).collect()
}

fn view(ctx: &egui::Context) -> Rect {
    let size = ctx.data(|d| d.get_temp::<(egui::Vec2, egui::Vec2)>(egui::Id::new(DRUM_SCROLL_EXTENT))).unwrap().1;
    Rect::from_center_size(probe(ctx, Kind::Drums).0, size)
}

/// Dock the drum window on the left at `w` points.
fn dock_left(app: &mut App, ctx: &egui::Context, idx: usize, w: f32) {
    app.dyn_wins[idx - 4].dock = [1, 0, 0];
    *win_rect_mut(app, idx) = [0.0, 60.0, w, 0.0];
    for _ in 0..6 {
        run(app, ctx, vec![]);
    }
    assert!(is_docked(app, idx));
}

fn seed(app: &mut App) {
    for (step, vel) in [(0, 127), (1, 1), (5, 64), (10, 100)] {
        app.drum.grid[0][step] = vel;
    }
    app.drum.grid[3][6] = 30;
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.1
}

/// Docked or floating, at every subdivision: one column = one x and one width
/// on all rows, and the gap before a beat is the wider one, numbered on top.
#[test]
fn v3640_columns_align_and_beats_are_grouped() {
    for (tag, docked) in [("float", false), ("dock", true)] {
        let (mut app, ctx, idx) = rig(&format!("v3640-cols-{tag}"), Kind::Drums);
        if docked {
            dock_left(&mut app, &ctx, idx, 420.0);
        }
        for sub in [3usize, 4] {
            app.drum.sub = sub as u32;
            run(&mut app, &ctx, vec![]);
            seed(&mut app);
            let shapes = run(&mut app, &ctx, vec![]);
            let (pads, steps) = (app.kit(0).len(), app.drum.steps);
            assert_eq!(steps, 4 * sub);
            let cells: std::collections::BTreeSet<_> = app.drum_probe.iter().map(|(p, s, _)| (*p, *s)).collect();
            assert_eq!((cells.len(), app.drum_probe.len()), (pads * steps, pads * steps), "{tag}: one grid");
            for s in 0..steps {
                let top = cell(&app, 0, s);
                for p in 0..pads {
                    let c = cell(&app, p, s);
                    assert!(close(c.left(), top.left()) && close(c.width(), cell(&app, 0, 0).width()) && close(c.height(), INSTR_ROW_H),
                        "{tag} 1/{sub}: pad {p} step {s} {c:?} leaves its column {top:?}");
                }
            }
            let gap = |s: usize| cell(&app, 0, s).left() - cell(&app, 0, s - 1).right();
            for s in 1..steps {
                let beat = s % sub == 0;
                assert!(if beat { gap(s) >= 2.0 * gap(1) } else { close(gap(s), gap(1)) },
                    "{tag} 1/{sub}: gap before step {s} is {}, inside a beat {}", gap(s), gap(1));
            }
            let v = view(&ctx);
            assert!(cell(&app, 0, steps - 1).right() <= v.right(), "{tag} 1/{sub}: the whole bar fits {v:?}");
            for beat in 0..4 {
                let first = cell(&app, 0, beat * sub);
                assert!(shown(&shapes, v, &(beat + 1).to_string()).iter()
                    .any(|r| r.bottom() <= first.top() + 0.5 && close(r.left(), first.left())),
                    "{tag} 1/{sub}: beat {} is numbered over its first step {first:?}", beat + 1);
            }
        }
    }
}

/// The bar stands on the cell's floor and its height is the velocity.
#[test]
fn v3640_bar_height_is_the_velocity() {
    let (mut app, ctx, _) = rig("v3640-vel", Kind::Drums);
    seed(&mut app);
    let shapes = run(&mut app, &ctx, vec![]);
    let bar = |p, s| {
        let c = cell(&app, p, s);
        let bars = filled(&shapes, COL_VEL_BAR, c);
        assert_eq!(bars.len(), 1, "pad {p} step {s}: {bars:?}");
        assert!(c.contains_rect(bars[0]) && bars[0].bottom() > c.bottom() - 2.0, "{:?} in {c:?}", bars[0]);
        bars[0].height()
    };
    let full = bar(0, 0);
    assert!(full >= INSTR_ROW_H - 2.5, "127 fills the cell: {full}");
    for (p, s, vel) in [(0, 10, 100.0), (0, 5, 64.0), (3, 6, 30.0)] {
        assert!((bar(p, s) - full * vel / 127.0).abs() < 0.6, "velocity {vel}: {} of {full}", bar(p, s));
    }
    assert!(bar(0, 1) >= 1.5, "the softest hit still shows: {}", bar(0, 1));
    assert!(filled(&shapes, COL_VEL_BAR, cell(&app, 0, 2)).is_empty(), "an empty step has no bar");
    assert!(crate::kit::contrast_ratio(COL_VEL_BAR, COL_VEL_LANE) >= 3.0);
}

/// Playing outlines the current column from the first row to the last.
#[test]
fn v3640_one_step_cursor_spans_the_column() {
    let (mut app, ctx, _) = rig("v3640-cursor", Kind::Drums);
    seed(&mut app);
    assert!(cursors(&run(&mut app, &ctx, vec![])).is_empty(), "stopped: no cursor");
    app.drum.playing = true;
    let step = app.drum.step_samples(app.bar_samples(), app.beats());
    assert!(step > 0);
    let pos = app.backend.engine.pos();
    for at in [0u64, 5, 15] {
        app.backend.engine.seek_to(pos + at * step);
        app.drum.step_start = pos;
        let shapes = run(&mut app, &ctx, vec![]);
        let found = cursors(&shapes);
        assert_eq!(found.len(), 1, "step {at}: {found:?}");
        let (top, last) = (cell(&app, 0, at as usize), cell(&app, app.kit(0).len() - 1, at as usize));
        let want = top.union(last);
        assert!(found[0].contains_rect(want) && found[0].width() < want.width() + 5.0, "{:?} around {want:?}", found[0]);
        let visuals = ctx.global_style().visuals.clone();
        assert!(crate::kit::contrast_ratio(COL_PLAYHEAD, visuals.window_fill) >= 3.0);
    }
}

/// Narrow dock: the last step is reachable, and the channel names stay in
/// view beside it without covering or catching clicks for a step.
#[test]
fn v3640_narrow_dock_keeps_names_beside_scrolled_steps() {
    let (mut app, ctx, idx) = rig("v3640-narrow", Kind::Drums);
    dock_left(&mut app, &ctx, idx, 260.0);
    let v = view(&ctx);
    assert!(v.width() < 270.0 && cell(&app, 0, 15).right() > v.right(), "the steps overflow {v:?}");
    let shapes = run(&mut app, &ctx, vec![egui::Event::PointerMoved(v.center())]);
    let bar = painted_thumb(&shapes, v, 0).expect("horizontal bar").center();
    // The toolbar is wider still: stop where the last step shows.
    let (content, _) = ctx.data(|d| d.get_temp::<(egui::Vec2, egui::Vec2)>(egui::Id::new(DRUM_SCROLL_EXTENT))).unwrap();
    let travel = (cell(&app, 0, 15).right() - v.right() + 4.0) * v.width() / content.x;
    drag_thumb(&mut app, &ctx, bar, bar + vec2(travel, 0.0));
    let shapes = run(&mut app, &ctx, vec![]);
    let last = cell(&app, 0, 15);
    assert!(v.expand(0.5).contains_rect(last), "the last step scrolls into view: {last:?} in {v:?}");
    let names = shown(&shapes, v, "Kick");
    assert_eq!(names.len(), 1, "the name stays in view");
    assert!((names[0].center().y - last.center().y).abs() < 1.0, "on its own row");

    let click = |app: &mut App, at| {
        for pressed in [true, false] {
            run(app, &ctx, vec![egui::Event::PointerMoved(at), egui::Event::PointerButton {
                pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
            }]);
        }
    };
    click(&mut app, last.center());
    assert!(app.drum.grid[0][15] > 0, "the step under the pointer turns on");
    // A step scrolled under the names must not take the click.
    let before = app.drum.grid.clone();
    let hidden = (0..16).map(|s| cell(&app, 0, s)).find(|c| (names[0].left()..names[0].left() + INSTR_NAME_W).contains(&c.center().x)).expect("a step under the name");
    click(&mut app, hidden.center());
    assert_eq!(app.drum.grid, before, "a hidden step is not clickable");
}

/// At the minimum size the names scroll away, so the steps stay reachable.
#[test]
fn v3640_minimum_window_still_reaches_the_steps() {
    let (mut app, ctx, idx) = rig("v3640-min", Kind::Drums);
    let [w, h] = win_min_size(&app, idx);
    extent(&mut app, &ctx, idx, Kind::Drums, [20.0, 20.0, w, h]);
    let v = view(&ctx);
    let shapes = run(&mut app, &ctx, vec![egui::Event::PointerMoved(v.center())]);
    let bar = painted_thumb(&shapes, v, 0).expect("horizontal bar").center();
    drag_thumb(&mut app, &ctx, bar, bar + vec2(v.width() * 0.4, 0.0));
    let shapes = run(&mut app, &ctx, vec![]);
    let seen = app.drum_probe.iter().filter(|(_, _, r)| shapes.iter().any(|s| {
        matches!(&s.shape, Shape::Rect(q) if q.rect == *r) && s.clip_rect.x_range().contains(r.center().x)
    })).count();
    assert!(seen > 0, "no step column shows in {v:?}");
}

/// A kit and pattern saved before this version reopen and commit the same
/// clips: lane = pad, position = step, gain = (velocity / 127)^2.
#[test]
fn v3640_reopened_kit_commits_the_same_hits() {
    let (mut app, ctx, _) = rig("v3640-reopen", Kind::Drums);
    let path = std::env::temp_dir().join(format!("sl-v3640-{}.wav", std::process::id()));
    crate::audio_io::export(&path, 48_000, &[0.4; 2_400], crate::audio_io::ExportFormat::Wav).unwrap();
    for p in [0, 3] {
        app.kit_mut(0)[p].asset_path = path.to_string_lossy().into_owned();
    }
    seed(&mut app);
    app.save_config();

    let mut reopened = App::new(Backend::start());
    let app = &mut reopened;
    app.sample_rate = 48_000;
    assert!(app.show_drums);
    app.ensure_asset(&path).expect("kit sound");
    for _ in 0..4 {
        run(app, &ctx, vec![]);
    }
    let base = app.snap_to(app.backend.engine.pos());
    let step = app.drum.step_samples(app.bar_samples(), app.beats());
    app.drum_commit();
    let hits: Vec<_> = app.arr.tracks[0].lanes.iter().enumerate()
        .flat_map(|(l, lane)| lane.clips.iter().map(move |c| (l, (c.pos - base) / step, c.gain)))
        .collect();
    let gain = |v: f32| (v / 127.0).powi(2).max(0.01);
    assert_eq!(hits, [(0, 0, 1.0), (0, 1, 0.01), (0, 5, gain(64.0)), (0, 10, gain(100.0)), (3, 6, gain(30.0))]);
}
