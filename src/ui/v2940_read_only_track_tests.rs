// v2940 (card t_a3da6027): a saved per-track read-only flag. It lives on
// `arrange::Track`, so save/load, undo and a moved track carry it along.

use super::tests::{frame_keys, v377_rig};
use super::*;

fn v2940_on(app: &App) -> Vec<usize> {
    (0..MAX_LOOPS).filter(|&t| app.arr.tracks[t].read_only).collect()
}

fn undo_key(shift: bool) -> Vec<egui::Event> {
    let modifiers = egui::Modifiers { command: true, ctrl: true, shift, ..Default::default() };
    vec![egui::Event::Key {
        key: egui::Key::Z,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }]
}

fn v2940_saved(app: &mut App, name: &str) -> (crate::project::Project, serde_json::Value) {
    app.do_save(name);
    let path = crate::project::project_path(&app.projects_dir(), name);
    let text = std::fs::read_to_string(&path).expect("saved file");
    (crate::project::load(&path).expect("load"), serde_json::from_str(&text).unwrap())
}

#[test]
fn v2940_read_only_survives_reload_and_changes_nothing_else() {
    let (mut app, _ctx, _c) = v377_rig("v2940reload");
    assert_eq!(v2940_on(&app), Vec::<usize>::new(), "new tracks start with it off");
    app.arr.set_track_name(0, "Bus");
    app.arr.add_lane(0);
    app.set_track_route(0, 1 << 2, false);
    app.set_track_route(1, 1, true);
    let routes = |app: &App| (app.trk_route.to_vec(), app.trk_route_master.to_vec());
    let was_routes = routes(&app);

    let (_, off) = v2940_saved(&mut app, "v2940");
    assert!(
        off["tracks"].as_array().unwrap().iter().all(|t| t.get("read_only").is_none()),
        "off writes no key, so the file is the one an older build writes"
    );

    app.arr.tracks[0].read_only = true;
    let was = app.arr.clone();
    let (pr, mut on) = v2940_saved(&mut app, "v2940");
    let key = on["tracks"][0].as_object_mut().unwrap().remove("read_only");
    assert_eq!(key, Some(true.into()));
    assert_eq!(on, off, "the flag is the only difference in the saved file");

    // Load over a state with the flag on the wrong track.
    app.arr.tracks[0].read_only = false;
    app.arr.tracks[1].read_only = true;
    app.apply_load(&app.projects_dir(), &pr, &LoadSel::all());
    assert_eq!(v2940_on(&app), vec![0]);
    assert_eq!(app.arr, was, "clips, lanes and names are untouched");
    assert_eq!(routes(&app), was_routes, "routing is untouched");

    // An older file has no key: every track loads with it off.
    let old: crate::project::Project = serde_json::from_value(off).expect("legacy");
    app.apply_load(&app.projects_dir(), &old, &LoadSel::all());
    assert_eq!(v2940_on(&app), Vec::<usize>::new());
    assert_eq!(app.arr.tracks[0].lanes, was.tracks[0].lanes);
}

#[test]
fn v2940_read_only_follows_its_track_through_reorder() {
    let (mut app, _ctx, _c) = v377_rig("v2940reorder");
    app.arr.set_track_name(0, "Bus");
    app.arr.tracks[0].read_only = true;
    let bus = app.arr.tracks[0].clone();

    // Track 1 moves below track 4; tracks 2..4 move up one row.
    app.arr.tracks[..4].rotate_left(1);
    assert_eq!(v2940_on(&app), vec![3], "no flag stays behind on row 1");
    assert_eq!(app.arr.tracks[3], bus, "flag, name and clips moved together");

    let (pr, _) = v2940_saved(&mut app, "v2940order");
    app.arr = Arrangement::new();
    app.apply_load(&app.projects_dir(), &pr, &LoadSel::all());
    assert_eq!(v2940_on(&app), vec![3], "the new order survives a reload");
    assert_eq!(app.arr.tracks[3], bus);
}

#[test]
fn v2940_read_only_survives_undo_and_clearing_the_track() {
    let (mut app, ctx, _c) = v377_rig("v2940undo");
    app.arr.tracks[0].read_only = true;
    frame_keys(&mut app, &ctx, vec![]);
    frame_keys(&mut app, &ctx, undo_key(false));
    assert_eq!(v2940_on(&app), Vec::<usize>::new(), "Ctrl+Z: {}", app.status);
    frame_keys(&mut app, &ctx, undo_key(true));
    assert_eq!(v2940_on(&app), vec![0], "redo");

    // v3520: the app refuses to clear it while the setting is on.
    app.clear_track(0);
    assert!(app.arr.tracks[0].lanes.iter().any(|l| !l.clips.is_empty()), "{}", app.status);
    app.arr.clear_track(0);
    assert!(app.arr.tracks[0].lanes.iter().all(|l| l.clips.is_empty()), "cleared");
    assert_eq!(v2940_on(&app), vec![0], "a cleared track keeps its setting");
}
