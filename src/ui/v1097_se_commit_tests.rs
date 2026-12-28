// v1097 (t_ea834146): editor gestures and future header callers share
// the same asset edit record and publish path, not clip-local properties.
fn v1097_assets(tag: &str) -> (App, [usize; 2]) {
    let mut app = headless_app(tag);
    // These assets are loaded directly. Keep them outside the watched
    // `samples` rack so a live scan cannot replace the edit's status echo.
    let dir = std::env::temp_dir().join(format!("sp-uity-{tag}")).join("edit-fixtures");
    let ids = ["a.wav", "b.wav"].map(|name| {
        v28_wav(&dir, name);
        app.ensure_asset(&dir.join(name)).expect("fixture asset")
    });
    (app, ids)
}

#[test]
fn v1174_sample_edit_fixtures_do_not_echo_rack_updates() {
    use crate::assets::{run_index_job, IndexKind};

    let (mut app, [a, _]) = v1097_assets("v1174sampleecho");
    let key = app.assets[a].path.to_string_lossy().into_owned();
    let rack = &app.rack[0];
    let (tx, rx) = std::sync::mpsc::channel();
    // Queue real scan results without racing a worker. Deliver them in the
    // frame after the commit: this is where v1097 lost its editor echo.
    run_index_job(Path::new(&rack.path), IndexKind::Scan, tx);
    app.rack_index_jobs.push(RackIndexJob {
        path: rack.path.clone(),
        kind: IndexKind::Scan,
        rx,
        echo_old: rack.files.iter().map(|f| f.path.clone()).collect(),
        echo: RackIndexEcho::Live,
    });
    app.se_commit(&key, SampleEdit { reverse: true, ..Default::default() }, false);
    assert!(app.status.contains("reverse on"), "commit echo: {}", app.status);
    frame(&mut app, &egui::Context::default(), vec![]);
    assert!(!app.rack_indexing(0), "live scan must have landed");
    assert!(app.status.contains("reverse on"), "echo after live scan: {}", app.status);
}

#[test]
fn v1097_editor_and_direct_commit_have_asset_parity() {
    let (mut app, [a, b]) = v1097_assets("v1097parity");
    let ka = app.assets[a].path.to_string_lossy().into_owned();
    let kb = app.assets[b].path.to_string_lossy().into_owned();
    let original = app.assets[a].data.clone();
    let untouched = app.assets[b].data.clone();
    app.arr.tracks[0].lanes[0].clips.push(Clip {
        gain: 0.5,
        fade_in: 123,
        fade_out: 77,
        ..Clip::new(a as u32, 0)
    });
    app.sample_edit_win = Some(ka.clone());
    let ctx = egui::Context::default();
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    let reverse = galley_at_last(&mut app, &ctx, "reverse").expect("editor Reverse checkbox");
    let before = app.backend.set_project_pushes.load(Ordering::Relaxed);
    click_pt(&mut app, &ctx, reverse.center());
    frame(&mut app, &ctx, vec![]);
    let edit = SampleEdit { reverse: true, ..Default::default() };
    assert_eq!(app.sample_edits.get(&ka), Some(&edit));
    assert!(app.assets[a].data.iter().eq(original.iter().rev()), "editor reverse renders A");
    assert!(Arc::ptr_eq(&app.assets[b].data, &untouched), "B is untouched");
    assert!(!app.sample_edits.contains_key(&kb));
    assert_eq!(app.backend.set_project_pushes.load(Ordering::Relaxed), before + 1);
    assert!(app.status.contains("reverse on"), "editor echo: {}", app.status);

    // Same change from outside the window, targeting B while A is open.
    let a_edit = app.assets[a].data.clone();
    app.se_commit(&kb, edit.clone(), false);
    let b_edit = app.assets[b].data.clone();
    assert_eq!(app.sample_edits.get(&kb), Some(&edit));
    assert_eq!(a_edit, b_edit, "both surfaces render the same edit");
    assert!(Arc::ptr_eq(&app.assets[a].data, &a_edit), "A was not reapplied");
    assert_eq!(app.backend.set_project_pushes.load(Ordering::Relaxed), before + 2);
    app.se_commit(&kb, edit.clone(), false);
    assert!(Arc::ptr_eq(&app.assets[b].data, &b_edit), "unchanged edit does not rerender");
    assert_eq!(app.backend.set_project_pushes.load(Ordering::Relaxed), before + 2, "no extra publish");
    let clip = &app.arr.tracks[0].lanes[0].clips[0];
    assert_eq!((clip.gain, clip.fade_in, clip.fade_out), (0.5, 123, 77));

    app.se_commit(&ka, edit, true);
    assert!(Arc::ptr_eq(&app.assets[a].data, &original), "reset restores the source");
    assert!(!app.sample_edits.contains_key(&ka));
    assert!(Arc::ptr_eq(&app.assets[b].data, &b_edit), "reset does not affect B");
    assert_eq!(app.backend.set_project_pushes.load(Ordering::Relaxed), before + 3);
}

#[test]
fn v1097_editor_drag_defers_only_its_own_asset() {
    let (mut app, [a, b]) = v1097_assets("v1097defer");
    let ka = app.assets[a].path.to_string_lossy().into_owned();
    let kb = app.assets[b].path.to_string_lossy().into_owned();
    let original = app.assets[a].data.clone();
    let before = app.backend.set_project_pushes.load(Ordering::Relaxed);
    app.sample_edit_win = Some(ka.clone());
    app.se_drag = Some(SeDrag { kind: SeDragKind::Stretch, start_x: 0.0, stretch0: 1.0 });
    let edit = SampleEdit { pitch_cents: 300.0, ..Default::default() };
    app.se_commit(&ka, edit.clone(), false);
    assert_eq!(app.se_defer.as_deref(), Some(ka.as_str()));
    assert_eq!(app.sample_edits.get(&ka), Some(&edit), "controls see the new value mid-drag");
    assert_eq!(app.backend.set_project_pushes.load(Ordering::Relaxed), before);

    app.se_commit(&kb, SampleEdit { pitch_cents: 100.0, ..Default::default() }, false);
    assert_eq!(app.se_defer.as_deref(), Some(ka.as_str()), "B cannot take over A's pending render");
    assert_eq!(app.backend.set_project_pushes.load(Ordering::Relaxed), before + 1, "B applies immediately");
    assert!(Arc::ptr_eq(&app.assets[a].data, &original), "A still waits for release");

    app.se_drag = None;
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![]);
    assert!(app.se_defer.is_none());
    assert_ne!(app.assets[a].data, original, "A renders on release");
    assert_eq!(app.backend.set_project_pushes.load(Ordering::Relaxed), before + 2, "A applies once");
}
