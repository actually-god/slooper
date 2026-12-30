// v2490 (card t_ee60a424): automation curve edits live in the app's one undo
// history. Rigs: v406 (the open manager), v377 (keys), v2240 (steps).

use crate::automation::{Automation, Node, TARGET_MASTER_TEMPO, TARGET_TRACK_VOL};

fn v2490_ed(app: &App) -> &AutoEdit {
    app.auto_edit.as_deref().expect("the automation editor is open")
}

fn v2490_steps(app: &App) -> (usize, usize) {
    (app.hist.undo_len(), app.hist.redo_len())
}

fn v2490_undo(app: &mut App, ctx: &egui::Context) {
    v377_combo(app, ctx, egui::Key::Z, false);
}

fn v2490_redo(app: &mut App, ctx: &egui::Context) {
    v377_combo(app, ctx, egui::Key::Z, true);
}

/// Press, move and release over canvas fractions (y from the bottom), with the
/// shortcuts running as in the app.
fn v2490_drag(app: &mut App, ctx: &egui::Context, z: bool, pts: &[(f32, f32)]) {
    let r = app.auto_canvas_rect.expect("canvas");
    let at = |p: &(f32, f32)| egui::pos2(r.min.x + p.0 * r.width(), r.max.y - p.1 * r.height());
    let (first, last) = (at(&pts[0]), at(&pts[pts.len() - 1]));
    let keys = |down: bool| if z { vec![v406_z(down)] } else { vec![] };
    frame_keys(app, ctx, vec![moved(first)]);
    frame_keys(app, ctx, [keys(true), vec![btn(first, egui::PointerButton::Primary, true)]].concat());
    for p in &pts[1..] {
        frame_keys(app, ctx, vec![moved(at(p))]);
    }
    frame_keys(app, ctx, [vec![btn(last, egui::PointerButton::Primary, false)], keys(false)].concat());
    frame_keys(app, ctx, vec![]);
}

const V2490_STROKE: [(f32, f32); 5] = [(0.2, 0.3), (0.3, 0.6), (0.4, 0.8), (0.5, 0.5), (0.6, 0.2)];

fn v2490_click(app: &mut App, ctx: &egui::Context, text: &str) {
    let p = galley_at_last(app, ctx, text).unwrap_or_else(|| panic!("no \u{201c}{text}\u{201d}")).center();
    click_pt(app, ctx, p);
    frame_keys(app, ctx, vec![]);
}

/// Close the editor as its window's X does.
fn v2490_close(app: &mut App, ctx: &egui::Context) {
    dyn_set(app, DynKind::Auto, false);
    frame_keys(app, ctx, vec![]);
    assert!(app.auto_edit.is_none());
}

/// The curve in asset `k`, checked against its file.
fn v2490_saved(app: &App, k: usize) -> Automation {
    let now = (**app.assets[k].automation.as_ref().expect("a curve")).clone();
    let file = std::fs::read_to_string(&app.assets[k].path).expect("its file");
    assert_eq!(Automation::from_json(&file).unwrap(), now, "file and memory agree");
    now
}

/// The editor open on a saved asset with a flat curve; no steps yet.
fn v2490_saved_rig(tag: &str) -> (App, egui::Context, usize) {
    let (mut app, ctx, _) = v406_rig(tag, false, TARGET_TRACK_VOL);
    v2490_click(&mut app, &ctx, "Save as new asset + clip");
    let k = app.assets.len() - 1;
    assert!(app.assets[k].automation.is_some(), "{}", app.status);
    app.open_auto_editor(Some(k));
    app.hist.reset();
    for _ in 0..3 {
        frame_keys(&mut app, &ctx, vec![]);
    }
    assert_eq!((v2490_steps(&app), v2490_ed(&app).asset), ((0, 0), Some(k)));
    (app, ctx, k)
}

fn v2490_clip_gain(app: &mut App) -> &mut f32 {
    let mut clips = app.arr.tracks.iter_mut().flat_map(|t| &mut t.lanes).flat_map(|l| &mut l.clips);
    &mut clips.next().expect("a clip").gain
}

#[test]
fn v2490_ctrl_z_walks_curves_and_clips_in_time_order_wherever_the_pointer_is() {
    for (place, roll) in [("canvas", false), ("grid", false), ("grid", true)] {
        let (mut app, ctx, canvas) = v406_rig(&format!("v2490-order-{place}-{roll}"), false, TARGET_TRACK_VOL);
        let kick = app.rack[0].files[0].path.clone();
        let a = app.ensure_asset(std::path::Path::new(&kick)).unwrap() as u32;
        app.arr.insert(0, 0, Clip::new(a, 48_000));
        app.hist.reset();
        frame_keys(&mut app, &ctx, vec![]);
        frame_keys(&mut app, &ctx, vec![]);
        let now = |app: &mut App| (v2490_ed(app).nodes.clone(), *v2490_clip_gain(app));
        let mut seen = vec![now(&mut app)];
        v2490_drag(&mut app, &ctx, true, &V2490_STROKE);
        seen.push(now(&mut app));
        *v2490_clip_gain(&mut app) = 0.25;
        frame_keys(&mut app, &ctx, vec![]);
        seen.push(now(&mut app));
        v2490_drag(&mut app, &ctx, false, &[(0.8, 0.9)]);
        seen.push(now(&mut app));
        assert_eq!(v2490_steps(&app), (3, 0), "stroke, clip, node: {}", app.status);
        assert!(seen.windows(2).all(|w| w[0] != w[1]));
        if roll {
            app.piano_roll = Some(Box::new(v166_roll_rig()));
        }
        let p = if place == "canvas" { canvas.center() } else { egui::pos2(4.0, 4.0) };
        frame_keys(&mut app, &ctx, vec![moved(p)]);
        assert_eq!(app.auto_canvas_has(p), place == "canvas");
        for (redo, wants) in [(false, [2, 1, 0]), (true, [1, 2, 3])] {
            for want in wants {
                if let Some(r) = app.piano_roll.as_mut() {
                    r.focused = true;
                }
                v377_combo(&mut app, &ctx, egui::Key::Z, redo);
                assert_eq!(now(&mut app), seen[want], "{place}, roll {roll}, redo {redo}: {}", app.status);
            }
        }
        assert_eq!(v2490_steps(&app), (3, 0));
    }
}

#[test]
fn v2490_a_freehand_stroke_is_one_step() {
    let (mut app, ctx, _) = v406_rig("v2490-stroke", false, TARGET_TRACK_VOL);
    frame_keys(&mut app, &ctx, vec![]);
    let flat = v2490_ed(&app).nodes.clone();
    v2490_drag(&mut app, &ctx, true, &V2490_STROKE);
    let drawn = v2490_ed(&app).nodes.clone();
    assert!(drawn.len() > 3, "{drawn:?}");
    assert_eq!(v2490_steps(&app), (1, 0));
    v2490_undo(&mut app, &ctx);
    assert_eq!((v2490_ed(&app).nodes.clone(), v2490_steps(&app)), (flat, (0, 1)), "{}", app.status);
    assert!(app.status.contains("automation curve"), "{}", app.status);
    v2490_redo(&mut app, &ctx);
    assert_eq!((v2490_ed(&app).nodes.clone(), v2490_steps(&app)), (drawn, (1, 0)), "{}", app.status);
}

#[test]
fn v2490_a_drag_a_typed_value_and_a_wheel_run_are_one_step_each() {
    let (mut app, ctx, _) = v406_rig("v2490-gestures", false, TARGET_TRACK_VOL);
    frame_keys(&mut app, &ctx, vec![]);
    let mut seen = vec![v2490_ed(&app).nodes.clone()];
    // The first node sits at a quarter of the 0..2 range.
    v2490_drag(&mut app, &ctx, false, &[(0.002, 0.25), (0.0, 0.4), (0.0, 0.6), (0.0, 0.75)]);
    seen.push(v2490_ed(&app).nodes.clone());
    assert_eq!((v2490_steps(&app), seen[1].len()), ((1, 0), 2), "a node drag: {}", app.status);
    assert!((seen[1][0].v - 1.5).abs() < 0.02, "{:?}", seen[1]);
    // Its value box, key by key: the second number in the node row.
    let row = galley_at_last(&mut app, &ctx, "node 1").expect("node row");
    let shown = v135_frame_texts(&mut app, &ctx, vec![]);
    let mut cells: Vec<_> = shown
        .iter()
        .filter(|(t, p)| (p.y - row.center().y).abs() < 6.0 && p.x > row.max.x && t.parse::<f32>().is_ok())
        .collect();
    cells.sort_by(|a, b| a.1.x.total_cmp(&b.1.x));
    let at = cells.get(1).unwrap_or_else(|| panic!("value box in {shown:?}")).1;
    click_pt(&mut app, &ctx, at);
    frame_keys(&mut app, &ctx, vec![key_ev(egui::Key::A, v377_cmd(false))]);
    for c in ["1", ".", "2", "5"] {
        frame_keys(&mut app, &ctx, vec![egui::Event::Text(c.into())]);
    }
    assert_eq!(app.hist.undo_len(), 1, "not a step per key");
    v377_press(&mut app, &ctx, egui::Key::Enter);
    frame_keys(&mut app, &ctx, vec![]);
    seen.push(v2490_ed(&app).nodes.clone());
    assert_eq!((v2490_steps(&app), seen[2][0].v), ((2, 0), 1.25), "typing: {}", app.status);
    // Three notches over the last node.
    let dot = app.auto_edit_pts.iter().find(|(i, _)| *i == 1).expect("dot").1;
    frame_keys(&mut app, &ctx, vec![moved(dot)]);
    for _ in 0..3 {
        frame_keys(&mut app, &ctx, vec![v385_wheel(1.0, egui::Modifiers::NONE)]);
    }
    for _ in 0..60 {
        frame_keys(&mut app, &ctx, vec![]);
    }
    seen.push(v2490_ed(&app).nodes.clone());
    assert!((seen[3][1].c - 0.3).abs() < 1e-5, "{:?}", seen[3]);
    assert_eq!(v2490_steps(&app), (3, 0), "a wheel run: {}", app.status);
    for want in [2, 1, 0] {
        v2490_undo(&mut app, &ctx);
        assert_eq!(v2490_ed(&app).nodes, seen[want], "{}", app.status);
    }
}

#[test]
fn v2490_closing_without_saving_leaves_no_dead_entries() {
    for other in [false, true] {
        let (mut app, ctx, k) = v2490_saved_rig(&format!("v2490-discard-{other}"));
        let flat = v2490_saved(&app, k);
        v2490_drag(&mut app, &ctx, true, &V2490_STROKE);
        v2490_click(&mut app, &ctx, "Save (overwrite asset)");
        let kept = v2490_saved(&app, k);
        assert_ne!(kept, flat, "{}", app.status);
        *v2490_clip_gain(&mut app) = 0.25;
        frame_keys(&mut app, &ctx, vec![]);
        v2490_drag(&mut app, &ctx, false, &[(0.7, 0.9)]);
        v2490_drag(&mut app, &ctx, false, &[(0.9, 0.9)]);
        v2490_undo(&mut app, &ctx);
        assert_eq!(v2490_steps(&app), (3, 1), "one unsaved edit on each side");
        if other {
            // Opening another curve discards this one just the same.
            app.open_auto_editor(None);
            frame_keys(&mut app, &ctx, vec![]);
        } else {
            v2490_close(&mut app, &ctx);
        }
        assert_eq!(v2490_steps(&app), (2, 0), "both are gone, the rest stays");
        assert_eq!(v2490_saved(&app, k), kept, "the discarded edits never reached the asset");
        v2490_undo(&mut app, &ctx);
        let gain = *v2490_clip_gain(&mut app);
        assert_eq!(gain, 1.0, "the next press does something: {}", app.status);
        v2490_undo(&mut app, &ctx);
        assert_eq!(v2490_saved(&app, k), flat, "the saved edit is still there: {}", app.status);
        assert_eq!(v2490_steps(&app), (0, 2));
    }
}

#[test]
fn v2490_saved_edits_undo_with_the_editor_open_closed_and_reopened() {
    let (mut app, ctx, k) = v2490_saved_rig("v2490-saved");
    let flat = v2490_saved(&app, k);
    v2490_drag(&mut app, &ctx, true, &V2490_STROKE);
    v2490_click(&mut app, &ctx, "Save (overwrite asset)");
    let drawn = v2490_saved(&app, k);
    assert_eq!(v2490_steps(&app), (1, 0), "saving is not a step");
    // Open: the editor and the asset move together, so nothing is unsaved.
    for (redo, want) in [(false, &flat), (true, &drawn)] {
        v377_combo(&mut app, &ctx, egui::Key::Z, redo);
        assert_eq!((&v2490_ed(&app).curve(), &v2490_saved(&app, k)), (want, want), "{}", app.status);
        assert!(!v2490_ed(&app).changed);
    }
    // Closed: the asset moves on its own, and the status line names it.
    v2490_close(&mut app, &ctx);
    v2490_undo(&mut app, &ctx);
    assert_eq!(v2490_saved(&app, k), flat, "{}", app.status);
    let name = app.assets[k].name.clone();
    assert!(app.status.contains(&format!("automation \u{201c}{name}\u{201d}")), "{}", app.status);
    // Reopened: a new editor on the same curve follows too.
    app.open_auto_editor(Some(k));
    frame_keys(&mut app, &ctx, vec![]);
    v2490_redo(&mut app, &ctx);
    assert_eq!((v2490_ed(&app).curve(), v2490_saved(&app, k)), (drawn.clone(), drawn), "{}", app.status);
}

#[test]
fn v2490_a_new_curve_undoes_after_its_first_save() {
    let (mut app, ctx, _) = v406_rig("v2490-fresh", false, TARGET_TRACK_VOL);
    frame_keys(&mut app, &ctx, vec![]);
    let flat = v2490_ed(&app).curve();
    v2490_drag(&mut app, &ctx, true, &V2490_STROKE);
    let clips = n_clips(&app);
    v2490_click(&mut app, &ctx, "Save as new asset + clip");
    let k = app.assets.len() - 1;
    let drawn = v2490_saved(&app, k);
    assert_eq!((n_clips(&app), v2490_steps(&app)), (clips + 1, (2, 0)), "{}", app.status);
    v2490_undo(&mut app, &ctx);
    assert_eq!((n_clips(&app), v2490_saved(&app, k)), (clips, drawn), "the clip the save placed: {}", app.status);
    v2490_undo(&mut app, &ctx);
    assert_eq!((v2490_ed(&app).curve(), v2490_saved(&app, k)), (flat.clone(), flat), "{}", app.status);
}

#[test]
fn v2490_target_and_length_undo_with_the_nodes() {
    let (mut app, ctx, _) = v406_rig("v2490-target", false, TARGET_TRACK_VOL);
    frame_keys(&mut app, &ctx, vec![]);
    let old = v2490_ed(&app).curve();
    app.auto_pick_open = true;
    frame_keys(&mut app, &ctx, vec![]);
    v2490_click(&mut app, &ctx, "tempo");
    assert_eq!((v2490_ed(&app).target.as_str(), v2490_steps(&app)), (TARGET_MASTER_TEMPO, (1, 0)), "{}", app.status);
    v2490_undo(&mut app, &ctx);
    assert_eq!(v2490_ed(&app).curve(), old, "{}", app.status);
    // Outside what the length and value boxes can show: painting them must not
    // cut the curve, or that would be a step of its own and drop redo.
    let ed = app.auto_edit.as_mut().unwrap();
    ed.len_samples = 48_000 * 700;
    ed.nodes = vec![Node { t: 0, v: 9.0, c: 0.0 }, Node { t: 48_000 * 700, v: 1.0, c: 0.0 }];
    let long = ed.curve();
    for _ in 0..3 {
        frame_keys(&mut app, &ctx, vec![]);
    }
    assert_eq!((v2490_ed(&app).curve(), v2490_steps(&app)), (long.clone(), (1, 0)));
    v2490_undo(&mut app, &ctx);
    assert_eq!(v2490_ed(&app).curve(), old, "{}", app.status);
    v2490_redo(&mut app, &ctx);
    assert_eq!((v2490_ed(&app).curve(), v2490_steps(&app)), (long, (1, 0)), "{}", app.status);
}

#[test]
fn v2490_the_wheel_on_an_arranger_curve_and_mcp_writes_are_steps() {
    let (mut app, ctx, k) = v2490_saved_rig("v2490-direct");
    v2490_close(&mut app, &ctx);
    let flat = v2490_saved(&app, k);
    let write = |app: &mut App, v: f32| {
        let nodes = serde_json::json!([{"t": 0, "v": v}, {"t": 48_000, "v": 0.5}]);
        crate::mcp::testkit::structured(app, "automation.write", serde_json::json!({"asset": k, "nodes": nodes}));
    };
    write(&mut app, 1.0);
    write(&mut app, 1.5);
    frame_keys(&mut app, &ctx, vec![]);
    assert_eq!(v2490_steps(&app), (2, 0), "each call is a step: {}", app.status);
    v2490_undo(&mut app, &ctx);
    assert_eq!(v2490_saved(&app, k).nodes[0].v, 1.0, "{}", app.status);
    v2490_undo(&mut app, &ctx);
    assert_eq!(v2490_saved(&app, k), flat, "{}", app.status);
    // The arranger: find a node dot under the pointer, then three notches.
    let lanes: Vec<egui::Rect> = app.lane_rects.iter().map(|l| l.1).collect();
    let mut dot = None;
    'find: for r in lanes {
        for y in (r.min.y as i32..r.max.y as i32).step_by(4) {
            for x in (r.min.x as i32..(r.min.x as i32 + 400).min(r.max.x as i32)).step_by(6) {
                frame_keys(&mut app, &ctx, vec![moved(egui::pos2(x as f32, y as f32))]);
                if let Some(d) = app.auto_node_pts.iter().find(|d| d.0 == k && d.1 == 1) {
                    dot = Some(d.2);
                    break 'find;
                }
            }
        }
    }
    let dot = dot.expect("a node dot in the arranger");
    frame_keys(&mut app, &ctx, vec![moved(dot)]);
    for _ in 0..3 {
        frame_keys(&mut app, &ctx, vec![v385_wheel(1.0, egui::Modifiers::NONE)]);
    }
    for _ in 0..60 {
        frame_keys(&mut app, &ctx, vec![]);
    }
    let bent = app.assets[k].automation.as_ref().unwrap().nodes[1].c;
    assert!((bent - 0.3).abs() < 1e-5, "{bent} {}", app.status);
    assert_eq!(v2490_steps(&app), (1, 0), "one run of the wheel");
    v2490_undo(&mut app, &ctx);
    assert_eq!(v2490_saved(&app, k), flat, "{}", app.status);
}

#[test]
fn v2490_an_unwritable_file_keeps_the_step() {
    let (mut app, ctx, k) = v2490_saved_rig("v2490-busy");
    let flat = v2490_saved(&app, k);
    v2490_drag(&mut app, &ctx, true, &V2490_STROKE);
    v2490_click(&mut app, &ctx, "Save (overwrite asset)");
    let drawn = v2490_saved(&app, k);
    let good = app.assets[k].path.clone();
    app.assets[k].path = std::env::temp_dir().join("slooper-v2490-missing").join("x.slauto");
    v2490_undo(&mut app, &ctx);
    assert!(app.status.starts_with("cannot undo"), "{}", app.status);
    let memory = (**app.assets[k].automation.as_ref().unwrap()).clone();
    assert_eq!((v2490_ed(&app).curve(), memory), (drawn.clone(), drawn), "nothing moved");
    assert_eq!(v2490_steps(&app), (1, 0));
    app.assets[k].path = good;
    v2490_undo(&mut app, &ctx);
    assert_eq!((v2490_ed(&app).curve(), v2490_saved(&app, k)), (flat.clone(), flat), "{}", app.status);
}

#[test]
fn v2490_a_midi_take_is_one_step_and_the_undo_button_sees_it() {
    let (mut app, ctx, _) = v406_rig("v2490-take", false, TARGET_TRACK_VOL);
    frame_keys(&mut app, &ctx, vec![]);
    assert!(app.undo_unavailable());
    app.auto_edit.as_mut().unwrap().rec = true;
    for v in [0.6, 0.7, 0.8] {
        app.auto_edit.as_mut().unwrap().nodes[0].v = v;
        frame_keys(&mut app, &ctx, vec![]);
    }
    assert!(app.undo_unavailable(), "not while recording");
    app.auto_edit.as_mut().unwrap().rec = false;
    assert!(!app.undo_unavailable(), "an edit not filed yet counts");
    app.undo_project();
    assert_eq!((v2490_ed(&app).nodes[0].v, v2490_steps(&app)), (0.5, (0, 1)), "{}", app.status);
}

/// A script that left the folder drops its slot without a history entry. Only
/// what named a renumbered slot changes: every curve step stays.
#[test]
fn v2490_a_vanished_script_keeps_every_curve_step() {
    let mut app = headless_app("v2490-vanished");
    let ctx = egui::Context::default();
    app.sample_rate = 48_000;
    app.add_fx_script(0, "chorus");
    app.fx_rows[0].insert(0, ChainRow::Script {
        stem: "not_there".into(), params: Vec::new(), bypass: false,
        sc_srcs: 0, sc_duck_amount: 0.0, sc_last_amount: 0.0,
    });
    app.master_fx_rows.push(app.fx_rows[0][0].clone());
    frame_keys(&mut app, &ctx, vec![]);
    let write = |app: &mut App, args: serde_json::Value, v: f32| {
        let mut args = args;
        args["nodes"] = serde_json::json!([{"t": 0, "v": v}, {"t": 48_000, "v": v}]);
        crate::mcp::testkit::structured(app, "automation.write", args);
    };
    // One curve drives the chorus behind the missing slot, one the volume.
    write(&mut app, serde_json::json!({"name": "wet", "target": "fx:1:0", "track": 0}), 0.1);
    let wet = app.assets.len() - 1;
    write(&mut app, serde_json::json!({"name": "level", "target": "track.vol", "track": 0}), 0.1);
    let level = app.assets.len() - 1;
    frame_keys(&mut app, &ctx, vec![]);
    app.hist.reset();
    frame_keys(&mut app, &ctx, vec![]);
    write(&mut app, serde_json::json!({"asset": level}), 0.2);
    write(&mut app, serde_json::json!({"asset": wet}), 0.3);
    write(&mut app, serde_json::json!({"asset": level}), 0.4);
    let now = |app: &App| {
        let (w, l) = (v2490_saved(app, wet), v2490_saved(app, level));
        (w.target, w.nodes[0].v, l.target, l.nodes[0].v)
    };
    let want = |w: f32, l: f32| ("fx:0:0".to_string(), w, TARGET_TRACK_VOL.to_string(), l);
    app.prune_dead_script_rows();
    assert_eq!((now(&app), v2490_steps(&app)), (want(0.3, 0.4), (3, 0)), "{}", app.status);
    for (redo, values) in [(false, [(0.3, 0.2), (0.1, 0.2), (0.1, 0.1)]), (true, [(0.1, 0.2), (0.3, 0.2), (0.3, 0.4)])] {
        for (w, l) in values {
            v377_combo(&mut app, &ctx, egui::Key::Z, redo);
            assert_eq!(now(&app), want(w, l), "redo {redo}: {}", app.status);
        }
    }
}
