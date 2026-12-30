// v1311 (card t_09b22f4b): Shift+right button deletes arranger clips with the
// toolbar Paint tool on or off. Reuses the v1275 app: clips at 0.0, 1.5 and
// 3.0 s on track 0 and at 1.5 s on track 1.

fn v1311_btn(p: egui::Pos2, down: bool) -> egui::Event {
    btn(p, egui::PointerButton::Secondary, down)
}

/// Shift down, right press, move through each point, release, Shift up.
/// Returns the cursor seen while the button is held.
fn v1311_drag(app: &mut App, ctx: &egui::Context, pts: &[egui::Pos2]) -> egui::CursorIcon {
    frame_keys(app, ctx, vec![v386_shift(true)]);
    let cursor = v1275_right_drag(app, ctx, pts);
    frame_keys(app, ctx, vec![v386_shift(false)]);
    cursor
}

fn v1311_no_menu(app: &mut App, ctx: &egui::Context) {
    for label in ["Copy  (Ctrl+C)", "Paste here  (Ctrl+V)"] {
        assert!(galley_at_last(app, ctx, label).is_none(), "no clip menu: {label}");
    }
}

#[test]
fn v1311_shift_right_click_deletes_the_clip_with_paint_off_or_on() {
    for armed in [false, true] {
        let tag = if armed { "v1311-click-on" } else { "v1311-click-off" };
        let (mut app, ctx, sr) = v1275_app(tag);
        if armed {
            v1252_click_icon(&mut app, &ctx);
        }
        assert_eq!(app.asset_paint, armed);
        app.sel_asset = None; // deleting needs no asset to paint
        let assets = app.assets.len();
        let steps = app.hist.undo_len();
        let p = v1252_at(&app, 0, 1.8);
        let cursor = v1311_drag(&mut app, &ctx, &[p]);
        assert_eq!(cursor, ROLL_SWEEP_CURSOR, "paint {armed}: delete cursor");
        assert_eq!(v1252_starts(&app, 0, sr), [0.0, 3.0], "paint {armed}");
        assert_eq!(v1252_starts(&app, 1, sr), [1.5]);
        assert_eq!(app.assets.len(), assets, "asset files stay");
        assert_eq!(app.hist.undo_len(), steps + 1);
        v1311_no_menu(&mut app, &ctx);
    }
}

#[test]
fn v1311_shift_right_drag_removes_crossed_clips_as_one_undo_step() {
    let (mut app, ctx, sr) = v1275_app("v1311-sweep");
    let steps = app.hist.undo_len();
    // Starts on empty grid, crosses two clips on track 0, then track 1's.
    let path = [
        v1252_at(&app, 0, 4.5),
        v1252_at(&app, 0, 1.8),
        v1252_at(&app, 0, 0.3),
        v1252_at(&app, 1, 1.9),
    ];
    let cursor = v1311_drag(&mut app, &ctx, &path);
    assert_eq!(cursor, ROLL_SWEEP_CURSOR);
    assert!(v1252_starts(&app, 0, sr).is_empty(), "{:?}", v1252_starts(&app, 0, sr));
    assert!(v1252_starts(&app, 1, sr).is_empty(), "crosses tracks");
    assert_eq!(app.hist.undo_len(), steps + 1, "the whole sweep commits once");
    v1311_no_menu(&mut app, &ctx);
    v377_combo(&mut app, &ctx, egui::Key::Z, false);
    assert_eq!(v1252_starts(&app, 0, sr), [0.0, 1.5, 3.0]);
    assert_eq!(v1252_starts(&app, 1, sr), [1.5], "one undo brings all back");
}

/// A tap can deliver press and release in the same frame.
#[test]
fn v1311_shift_right_tap_within_one_frame_deletes_and_opens_no_menu() {
    let (mut app, ctx, sr) = v1275_app("v1311-tap");
    let steps = app.hist.undo_len();
    let p = v1252_at(&app, 0, 1.8);
    frame_keys(&mut app, &ctx, vec![v386_shift(true), moved(p)]);
    frame_keys(&mut app, &ctx, vec![v1311_btn(p, true), v1311_btn(p, false)]);
    frame_keys(&mut app, &ctx, vec![v386_shift(false)]);
    frame_keys(&mut app, &ctx, vec![]);
    assert_eq!(v1252_starts(&app, 0, sr), [0.0, 3.0]);
    assert_eq!(app.hist.undo_len(), steps + 1);
    v1311_no_menu(&mut app, &ctx);
}

/// The roll's v860 rule: Shift up pauses the sweep, Shift down resumes it
/// from the pointer without deleting what was crossed in between.
#[test]
fn v1311_releasing_shift_pauses_the_sweep_without_backfill() {
    let (mut app, ctx, sr) = v1275_app("v1311-pause");
    let steps = app.hist.undo_len();
    let empty = v1252_at(&app, 0, 4.5);
    let past = v1252_at(&app, 0, 0.3);
    frame_keys(&mut app, &ctx, vec![v386_shift(true), moved(empty)]);
    frame_keys(&mut app, &ctx, vec![v1311_btn(empty, true)]);
    frame_keys(&mut app, &ctx, vec![v386_shift(false)]);
    frame_keys(&mut app, &ctx, vec![moved(past)]);
    assert_eq!(v1252_starts(&app, 0, sr), [0.0, 1.5, 3.0], "paused");
    frame_keys(&mut app, &ctx, vec![v386_shift(true), moved(past)]);
    assert_eq!(v1252_starts(&app, 0, sr), [1.5, 3.0], "only the clip under it");
    // Shift comes up before the button: still no menu.
    frame_keys(&mut app, &ctx, vec![v386_shift(false)]);
    frame_keys(&mut app, &ctx, vec![v1311_btn(past, false)]);
    frame_keys(&mut app, &ctx, vec![]);
    assert_eq!(v1252_starts(&app, 0, sr), [1.5, 3.0]);
    assert_eq!(app.hist.undo_len(), steps + 1);
    v1311_no_menu(&mut app, &ctx);
}

/// Plain right-click on a node dot removes the node. With Shift it is the
/// clip that goes, and the kept asset is not edited on the way.
#[test]
fn v1311_shift_right_click_on_an_automation_node_keeps_the_curve() {
    let (mut app, ctx, sr) = v1275_app("v1311-node");
    let sr32 = sr as i64;
    let node = |t| crate::automation::Node { t, v: 1.0, c: 0.0 };
    let auto = crate::automation::Automation {
        target: crate::automation::TARGET_TRACK_VOL.to_string(),
        len_samples: sr32,
        nodes: vec![node(0), node(sr32 / 2), node(sr32)],
    };
    let a = app.assets.len();
    let asset = crate::assets::Asset {
        id: a as u32 + 1000,
        name: "ride".into(),
        path: std::path::PathBuf::new(),
        data: std::sync::Arc::from(vec![0.0f32; 0]),
        dirty: false,
        pattern: None,
        automation: Some(std::sync::Arc::new(auto)),
        project: false,
        missing: None,
    };
    app.assets.push(asset);
    app.arr.insert(1, 0, Clip::new(a as u32, 4 * sr));
    for _ in 0..3 {
        frame_keys(&mut app, &ctx, vec![]);
    }
    let rect = app.lane_rects.iter().find(|(id, _)| *id == (1, 0)).expect("lane").1;
    let c = *app.arr.tracks[1].lanes[0].clips.iter().find(|c| c.asset == a as u32).unwrap();
    let body = egui::Rect::from_min_max(
        egui::pos2(rect.min.x, rect.min.y + 1.0),
        egui::pos2(rect.max.x, rect.max.y - 1.0),
    );
    let n = app.assets[a].automation.as_ref().unwrap().nodes[1];
    let grid = (rect.min.x - app.hscroll, sr as f64, app.px_per_sec as f64);
    let dot = auto_node_center(&app, &c, &n, grid.0, grid.1, grid.2, body).expect("dot");
    frame_keys(&mut app, &ctx, vec![v386_shift(true), moved(dot)]);
    frame_keys(&mut app, &ctx, vec![v1311_btn(dot, true), v1311_btn(dot, false)]);
    frame_keys(&mut app, &ctx, vec![v386_shift(false)]);
    assert!(
        app.arr.tracks[1].lanes[0].clips.iter().all(|c| c.asset != a as u32),
        "the automation clip is deleted"
    );
    assert_eq!(app.assets[a].automation.as_ref().unwrap().nodes.len(), 3, "curve intact");
}

#[test]
fn v1311_plain_and_ctrl_shift_right_click_delete_nothing() {
    let (mut app, ctx, sr) = v1275_app("v1311-plain");
    let p = v1252_at(&app, 0, 1.8);
    let ctrl_shift = egui::Modifiers { ctrl: true, command: true, ..egui::Modifiers::SHIFT };
    frame_keys(&mut app, &ctx, vec![egui::Event::ModifiersChanged(ctrl_shift), moved(p)]);
    v1275_right_drag(&mut app, &ctx, &[p, p + egui::vec2(80.0, 0.0)]);
    frame_keys(&mut app, &ctx, vec![v386_shift(false)]);
    assert_eq!(v1252_starts(&app, 0, sr), [0.0, 1.5, 3.0], "Ctrl keeps its meaning");
    v1275_right_drag(&mut app, &ctx, &[p]);
    assert_eq!(v1252_starts(&app, 0, sr), [0.0, 1.5, 3.0]);
    assert!(
        galley_at_last(&mut app, &ctx, "Copy  (Ctrl+C)").is_some(),
        "a plain right-click still opens the clip menu"
    );
}
