// v1282 (card t_85e7efc6): a saved per-track name and the ONE label lookup.
// The name lives on `arrange::Track`, so save/load, undo and every lane edit
// carry it with its track.

use crate::arrange::LabelForm;

fn v1282_labels(app: &App, t: usize) -> (String, String) {
    (
        app.arr.track_label(t, LabelForm::Full).into_owned(),
        app.arr.track_label(t, LabelForm::Compact).into_owned(),
    )
}

fn v1282_pair(full: &str, compact: &str) -> (String, String) {
    (full.to_string(), compact.to_string())
}

#[test]
fn v1282_lookup_gives_full_and_compact_forms() {
    let mut a = crate::arrange::Arrangement::new();
    assert_eq!(a.track_label(2, LabelForm::Full), "Track 3");
    assert_eq!(a.track_label(2, LabelForm::Compact), "T3");

    a.set_track_name(2, "  Bass\n ");
    assert_eq!(a.track_label(2, LabelForm::Full), "Bass");
    assert_eq!(a.track_label(2, LabelForm::Compact), "Bass");
    assert_eq!(a.track_label(1, LabelForm::Full), "Track 2", "neighbour");

    // The compact cut counts characters, not bytes, and leaves no blank
    // before the ellipsis.
    a.set_track_name(2, "Lead Vö double");
    assert_eq!(a.track_label(2, LabelForm::Full), "Lead Vö double");
    assert_eq!(a.track_label(2, LabelForm::Compact), "Lead Vö\u{2026}");
    a.set_track_name(2, "ééééééééé");
    assert_eq!(a.track_label(2, LabelForm::Compact), "ééééééé\u{2026}");

    a.set_track_name(2, &"x".repeat(500));
    assert_eq!(a.track_label(2, LabelForm::Full).chars().count(), 64);

    a.set_track_name(2, " \t ");
    assert_eq!(a.tracks[2].name, None, "blank restores the default");
    assert_eq!(a.track_label(2, LabelForm::Compact), "T3");

    // Out of range is inert, never a panic.
    a.set_track_name(crate::audio::MAX_LOOPS, "nobody");
}

#[test]
fn v1282_name_round_trips_through_save_and_load() {
    let mut app = headless_app("v1282roundtrip");
    app.arr.set_track_name(0, "Kick");
    app.arr.set_track_name(5, "Lead Vocal double");
    app.do_save("v1282names");
    let path = crate::project::project_path(&app.projects_dir(), "v1282names");
    let text = std::fs::read_to_string(&path).expect("saved file");
    let pr = crate::project::load(&path).expect("load");
    assert_eq!(pr.tracks[0].name.as_deref(), Some("Kick"));
    assert_eq!(pr.tracks[1].name, None);

    // An unnamed track writes no key: only the two named ones do.
    let json: serde_json::Value = serde_json::from_str(&text).unwrap();
    let keyed = json["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|t| t.get("name").is_some())
        .count();
    assert_eq!(keyed, 2, "{text}");

    app.arr.set_track_name(0, "stale");
    app.arr.set_track_name(1, "stale too");
    app.apply_load(&app.projects_dir(), &pr, &LoadSel::all());
    assert_eq!(v1282_labels(&app, 0), v1282_pair("Kick", "Kick"));
    assert_eq!(v1282_labels(&app, 1), v1282_pair("Track 2", "T2"));
    assert_eq!(
        v1282_labels(&app, 5),
        v1282_pair("Lead Vocal double", "Lead Vo\u{2026}")
    );

    // An older file has no name keys at all: every track loads unnamed.
    let mut old = json.clone();
    for t in old["tracks"].as_array_mut().unwrap() {
        t.as_object_mut().unwrap().remove("name");
    }
    let old: crate::project::Project = serde_json::from_value(old).expect("legacy");
    app.apply_load(&app.projects_dir(), &old, &LoadSel::all());
    assert_eq!(v1282_labels(&app, 0), v1282_pair("Track 1", "T1"));
    assert_eq!(v1282_labels(&app, 5), v1282_pair("Track 6", "T6"));
}

#[test]
fn v1282_name_follows_its_track_through_undo_and_edits() {
    let (mut app, ctx, _c) = v377_rig("v1282undo");
    app.arr.set_track_name(0, "Drums");
    frame_keys(&mut app, &ctx, vec![]);
    let cmd = |shift: bool| {
        let m = egui::Modifiers { command: true, ctrl: true, shift, ..Default::default() };
        vec![key_ev(egui::Key::Z, m)]
    };
    frame_keys(&mut app, &ctx, cmd(false));
    assert_eq!(app.arr.tracks[0].name, None, "Ctrl+Z: {}", app.status);
    frame_keys(&mut app, &ctx, cmd(true));
    assert_eq!(app.arr.tracks[0].name.as_deref(), Some("Drums"), "redo");

    // Lane add / remove and clearing the clips leave the name in place.
    let k = app.arr.add_lane(0);
    assert!(app.arr.remove_lane(0, k));
    assert_eq!(app.arr.tracks[0].name.as_deref(), Some("Drums"));
    app.clear_track(0);
    assert_eq!(n_clips(&app), 0, "cleared");
    assert_eq!(app.arr.tracks[0].name.as_deref(), Some("Drums"));
}

#[test]
fn v1282_hidden_tracks_keep_their_names() {
    let mut app = headless_app("v1282count");
    app.n_tracks = 8;
    app.arr.set_track_name(6, "Pads");
    app.n_tracks = 4; // remove tracks 5..8 from view
    let pr = app.build_project("v1282count".into());
    app.arr.set_track_name(6, "");
    app.apply_load(Path::new("."), &pr, &LoadSel::all());
    app.n_tracks = 8; // add them back
    assert_eq!(v1282_labels(&app, 6), v1282_pair("Pads", "Pads"));
}
