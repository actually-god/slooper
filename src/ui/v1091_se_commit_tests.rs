// v1091 (card t_ea834146): ONE asset-keyed sample-edit commit boundary
// (`App::se_commit`) shared by the sample-editor window and the future
// header toolbar. REQUIREMENTS: scratch slooper-v1091/REQUIREMENTS.md.
//   R1 a commit targets ONLY the keyed asset (other asset's data, record
//      and per-clip gain/fades untouched).
//   R2 one committed edit = exactly ONE apply + ONE project push; an
//      unchanged record commits nothing (no duplicate apply).
//   R3 heavy (pitch/bend/stretch) edits defer while a canvas drag is live
//      and flush once on release - same policy as before the extraction.
//   R4 the window delegates (source pin, both polarities).

fn v1091_two_assets(tag: &str) -> (App, String, String) {
    let mut app = headless_app(tag);
    let samples = std::env::temp_dir().join(format!("sp-uity-{tag}")).join("samples");
    let _ = std::fs::remove_dir_all(&samples);
    v28_wav(&samples, "a.wav");
    v28_wav(&samples, "b.wav");
    app.rack[0].path = samples.display().to_string();
    app.rack_rescan(0);
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, vec![]);
    let (pa, pb) = (samples.join("a.wav"), samples.join("b.wav"));
    let _ = app.ensure_asset(&pa);
    let _ = app.ensure_asset(&pb);
    (app, pa.to_string_lossy().into_owned(), pb.to_string_lossy().into_owned())
}

fn v1091_data(app: &App, key: &str) -> Vec<f32> {
    app.assets.iter().find(|a| a.path.to_string_lossy() == key).expect("asset").data.to_vec()
}

#[test]
fn v1091_commit_targets_only_the_keyed_asset_and_applies_once() {
    let (mut app, ka, kb) = v1091_two_assets("v1091a");
    let b_before = v1091_data(&app, &kb);
    let a_before = v1091_data(&app, &ka);
    let mut clip = crate::arrange::Clip::new(0, 0);
    clip.gain = 0.5;
    clip.fade_in = 123;
    clip.fade_out = 77;
    app.arr.tracks[0].lanes[0].clips.push(clip);
    let pushes0 = app.backend.set_project_pushes.load(Ordering::Relaxed);

    let cur = SampleEdit::default();
    let ed = SampleEdit { reverse: true, ..Default::default() };
    assert!(app.se_commit(&ka, &cur, &ed, false), "a changed record commits");

    let mut expect = a_before.clone();
    expect.reverse();
    assert_eq!(v1091_data(&app, &ka), expect, "keyed asset re-rendered through the edit");
    assert_eq!(app.sample_edits.get(&ka), Some(&ed), "record stored under the key");
    assert_eq!(v1091_data(&app, &kb), b_before, "unrelated asset data untouched");
    assert!(!app.sample_edits.contains_key(&kb), "unrelated asset gets no record");
    let c = &app.arr.tracks[0].lanes[0].clips[0];
    assert_eq!((c.gain, c.fade_in, c.fade_out), (0.5, 123, 77), "per-clip gain/fades unchanged");
    assert_eq!(
        app.backend.set_project_pushes.load(Ordering::Relaxed),
        pushes0 + 1,
        "one committed edit = exactly one publish"
    );
    assert!(app.status.contains("reverse on"), "verb echo kept: {:?}", app.status);

    // Same record again = nothing committed: no second apply / push.
    assert!(!app.se_commit(&ka, &ed, &ed, false), "unchanged record is not a commit");
    assert_eq!(
        app.backend.set_project_pushes.load(Ordering::Relaxed),
        pushes0 + 1,
        "no duplicate apply for one committed edit"
    );
    assert_eq!(v1091_data(&app, &ka), expect, "not re-reversed back");

    // Reset folds to identity: source restored, record forgotten, B still alone.
    assert!(app.se_commit(&ka, &ed, &SampleEdit::default(), true));
    assert_eq!(v1091_data(&app, &ka), a_before, "reset restores the pristine source");
    assert!(!app.sample_edits.contains_key(&ka));
    assert_eq!(v1091_data(&app, &kb), b_before);
    assert!(app.status.contains("sample edit reset") || app.status.contains("reset"), "{:?}", app.status);
}

#[test]
fn v1091_heavy_edit_defers_during_drag_and_flushes_once() {
    let (mut app, ka, _kb) = v1091_two_assets("v1091b");
    let before = v1091_data(&app, &ka);
    let pushes0 = app.backend.set_project_pushes.load(Ordering::Relaxed);
    let cur = SampleEdit::default();
    let ed = SampleEdit { pitch_cents: 300.0, ..Default::default() };
    app.se_drag = Some(SeDrag { kind: SeDragKind::Pitch, e0: cur.clone() });
    assert!(app.se_commit(&ka, &cur, &ed, false));
    assert_eq!(app.se_defer.as_deref(), Some(ka.as_str()), "heavy edit mid-drag defers");
    assert_eq!(v1091_data(&app, &ka), before, "no re-render while the pointer is down");
    assert_eq!(app.backend.set_project_pushes.load(Ordering::Relaxed), pushes0, "no push mid-drag");
    assert_eq!(app.sample_edits.get(&ka), Some(&ed), "record is current for the live canvas");

    // Pointer released: the next window frame flushes the deferred apply once.
    app.se_drag = None;
    let ctx = egui::Context::default();
    app.sample_edit_win = Some(ka.clone());
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![]);
    assert!(app.se_defer.is_none(), "deferred apply consumed");
    assert_eq!(
        app.backend.set_project_pushes.load(Ordering::Relaxed),
        pushes0 + 1,
        "deferred edit publishes exactly once on release"
    );
    assert_ne!(v1091_data(&app, &ka), before, "pitch edit finally rendered");
    // Non-heavy edit during a drag applies immediately (policy unchanged).
    let ed2 = SampleEdit { reverse: true, ..ed.clone() };
    app.se_drag = Some(SeDrag { kind: SeDragKind::FadeIn, e0: ed.clone() });
    assert!(app.se_commit(&ka, &ed, &ed2, false));
    assert!(app.se_defer.is_none(), "light edit never defers");
}

#[test]
fn v1091_window_routes_through_the_one_commit_boundary() {
    let whole = include_str!("../ui.rs");
    let prod = whole.split("\nmod tests {").next().unwrap();
    let win = v86_fn_region(prod, "fn sample_edit_window(");
    // The region runs to the next plain `fn` - past the boundary's own doc.
    let win = &win[..win.find(concat!("/// v1091 (card ", "t_ea834146)")).expect("boundary doc")];
    let call = concat!("self.se_", "commit(&key, &cur, &ed, reset)");
    assert_eq!(win.matches(call).count(), 1, "window commits through se_commit once");
    assert!(
        !win.contains(concat!("self.sample_edits.", "insert(")),
        "the window no longer writes the record inline"
    );
    assert!(
        !win.contains(concat!("self.se_", "apply(&key)")),
        "the window no longer applies inline (one boundary)"
    );
    let def = &prod[prod.find("pub(crate) fn se_commit(").expect("boundary")..];
    let def = &def[..def.find("pub(crate) fn request_env_apply_all").expect("next fn")];
    assert_eq!(def.matches(concat!("self.sample_edits.", "insert(")).count(), 1);
    assert!(def.contains(concat!("self.se_", "apply(key)")), "boundary owns the apply");
}
