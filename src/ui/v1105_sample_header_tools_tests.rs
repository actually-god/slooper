// Drive the sample header through the real strip, not direct widget calls.
pub(in crate::ui) fn v1105_selected_sample(tag: &str) -> (App, egui::Context, u32, String) {
    let (mut app, ctx, asset) = v1102_audio_clip_app(tag);
    app.select_one((0, 0, 0));
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    let key = app.assets[asset as usize].path.to_string_lossy().into_owned();
    (app, ctx, asset, key)
}

fn v1105_secondary_click(app: &mut App, ctx: &egui::Context, p: egui::Pos2) {
    use egui::PointerButton::Secondary;
    frame(app, ctx, vec![moved(p)]);
    frame(app, ctx, vec![btn(p, Secondary, true)]);
    frame(app, ctx, vec![btn(p, Secondary, false)]);
    frame(app, ctx, vec![]);
}

/// The Sample group caption: exact-match galley (the strip's "Edit sample"
/// button must NOT collide with the group anchor).
fn v1105_sample_anchor(app: &mut App, ctx: &egui::Context) -> egui::Pos2 {
    let pts = galley_centers(app, ctx, "sample", true);
    assert_eq!(pts.len(), 1, "one Sample group caption, even with nothing enabled: {pts:?}");
    pts[0]
}

#[test]
fn v1105_sample_picker_stays_reachable_with_no_tools() {
    let (mut app, ctx, asset, key) = v1105_selected_sample("v1105-picker");
    let clip = app.arr.tracks[0].lanes[0].clips[0];
    let audio = app.assets[asset as usize].data.clone();
    assert!(galley_at(&mut app, &ctx, "reverse").is_none(), "Reverse is opt-in");
    let anchor = v1105_sample_anchor(&mut app, &ctx);
    v1105_secondary_click(&mut app, &ctx, anchor);
    assert!(
        !galley_centers(&mut app, &ctx, "sample tools", true).is_empty(),
        "labeled picker"
    );
    let item = galley_at_last(&mut app, &ctx, "Reverse").expect("registered Reverse checklist row");
    click_pt(&mut app, &ctx, item.center());
    assert!(galley_at(&mut app, &ctx, "reverse").is_some(), "Reverse shown in header");
    assert!(app.status.contains("Reverse shown"));
    let item = galley_at_last(&mut app, &ctx, "Reverse").expect("checklist stays open");
    click_pt(&mut app, &ctx, item.center());
    assert!(galley_at(&mut app, &ctx, "reverse").is_none(), "Reverse hidden from header");
    assert!(app.status.contains("Reverse hidden"));
    assert!(!app.sample_edits.contains_key(&key), "membership is not an edit");
    assert!(std::sync::Arc::ptr_eq(&audio, &app.assets[asset as usize].data));
    let after = app.arr.tracks[0].lanes[0].clips[0];
    assert_eq!((clip.gain, clip.fade_in, clip.fade_out), (after.gain, after.fade_in, after.fade_out));
    assert_eq!(app.sel_clips, vec![(0, 0, 0)]);
    assert!(galley_at(&mut app, &ctx, "Edit sample").is_some());
    assert!(app.sample_edit_win.is_none());
}

/// AC#2: the header checkbox and the editor checkbox are ONE state. A header
/// click commits through the editor's own `se_commit` path (echo included),
/// the editor renders the committed record back, and an editor click flips
/// the record the header renders. Both directions verified.
#[test]
fn v1105_header_reverse_syncs_editor_bidirectionally() {
    let (mut app, ctx, _asset, key) = v1105_selected_sample("v1105sync");
    // Enable Reverse through the picker (membership only, no edit record).
    let anchor = v1105_sample_anchor(&mut app, &ctx);
    v1105_secondary_click(&mut app, &ctx, anchor);
    let row = galley_at_last(&mut app, &ctx, "Reverse").expect("checklist row");
    click_pt(&mut app, &ctx, row.center());
    // Close the checklist: primary click on the caption = outside the popup;
    // the caption acts on nothing but secondary clicks.
    click_pt(&mut app, &ctx, anchor);
    frame(&mut app, &ctx, vec![]);
    assert!(!app.sample_edits.contains_key(&key), "membership alone is not an edit");

    // HEADER -> RECORD: the header checkbox commits via the editor's path.
    let hdr = galley_at_last(&mut app, &ctx, "reverse").expect("header Reverse checkbox");
    click_pt(&mut app, &ctx, hdr.center());
    frame(&mut app, &ctx, vec![]);
    let want = SampleEdit { reverse: true, ..Default::default() };
    assert_eq!(
        app.sample_edits.get(&key),
        Some(&want),
        "header click commits the shared edit record"
    );
    assert!(app.status.contains("reverse on"), "header echo: {}", app.status);

    // EDITOR renders the committed state (one state, one renderer).
    app.sample_edit_win = Some(key.clone());
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    assert_eq!(
        app.sample_edits.get(&key),
        Some(&want),
        "the open editor renders from the committed record"
    );
    assert!(galley_at_last(&mut app, &ctx, "reverse").is_some(), "shared reverse checkbox paints");

    // RECORD -> HEADER (other direction): the editor checkbox flips it back.
    let es = galley_at_last(&mut app, &ctx, "reverse").expect("editor Reverse checkbox");
    click_pt(&mut app, &ctx, es.center());
    frame(&mut app, &ctx, vec![]);
    assert!(
        !app.sample_edits.get(&key).is_some_and(|e| e.reverse),
        "editor click flips the record the header renders"
    );
    assert!(app.status.contains("reverse off"), "editor echo after the header flip: {}", app.status);

    // The header widget survives the flip and still renders the new state.
    app.sample_edit_win = None;
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    assert!(galley_at_last(&mut app, &ctx, "reverse").is_some(), "header checkbox still present");
}

// v1117 (card t_fc0c5e07): header tool membership persists in the user UI
// preferences (config.json) - never in the project or the asset.
fn v1117_toggle_reverse(app: &mut App, ctx: &egui::Context) {
    let anchor = v1105_sample_anchor(app, ctx);
    v1105_secondary_click(app, ctx, anchor);
    let row = galley_at_last(app, ctx, "Reverse").expect("checklist row");
    click_pt(app, ctx, row.center());
}

#[test]
fn v1117_tool_selection_survives_restart_including_empty() {
    let (mut app, ctx, _asset, key) = v1105_selected_sample("v1117persist");
    assert!(crate::config::Config::load().sample_header_tools.is_empty());
    v1117_toggle_reverse(&mut app, &ctx);
    assert_eq!(crate::config::Config::load().sample_header_tools, vec!["reverse".to_string()]);
    assert!(!app.sample_edits.contains_key(&key), "preference, not a sample edit");
    // Restart: a brand-new App reads the saved preference.
    let mut app2 = App::new(Backend::start());
    app2.drain_events();
    assert!(sample_header_tools::is_enabled(&app2, "reverse"), "enabled tool survives restart");
    // Intentionally empty: untick, save, restart -> stays empty (not re-defaulted).
    let row = galley_at_last(&mut app, &ctx, "Reverse").expect("checklist stays open");
    click_pt(&mut app, &ctx, row.center());
    assert!(app.sample_header_tools.is_empty());
    assert!(crate::config::Config::load().sample_header_tools.is_empty());
    let mut app3 = App::new(Backend::start());
    app3.drain_events();
    assert!(app3.sample_header_tools.is_empty(), "empty selection survives restart");
    // ...and the right-click target is still discoverable with nothing enabled.
    frame(&mut app, &ctx, vec![]);
    let _ = v1105_sample_anchor(&mut app, &ctx);
}

#[test]
fn v1117_old_and_unknown_tool_ids_load_without_error() {
    let (_app, _ctx, _asset, _key) = v1105_selected_sample("v1117old");
    let path = crate::config::Config::path();
    // Older config: key absent -> no optional tools.
    std::fs::write(&path, r#"{"master_vol":70}"#).unwrap();
    assert!(crate::config::Config::load().sample_header_tools.is_empty());
    let mut old = App::new(Backend::start());
    old.drain_events();
    assert!(old.sample_header_tools.is_empty());
    // Newer/foreign ids and duplicates: known kept once, unknown dropped.
    std::fs::write(
        &path,
        r#"{"master_vol":70,"sample_header_tools":["reverse","no-such-tool","reverse",""]}"#,
    )
    .unwrap();
    assert!(!path.with_extension("corrupt").exists());
    let mut app = App::new(Backend::start());
    app.drain_events();
    let got: Vec<&str> = app.sample_header_tools.iter().map(|s| s.as_str()).collect();
    assert_eq!(got, vec!["reverse"], "unknown ids dropped");
    // A save rewrites only the recognized ids.
    app.save_config();
    assert_eq!(crate::config::Config::load().sample_header_tools, vec!["reverse".to_string()]);
}

#[test]
fn v1158_clip_header_hover_distinguishes_sample_edit_scope() {
    let (mut app, ctx, asset, _) = v1105_selected_sample("v1158samplescope");
    app.sample_header_tools.insert("reverse".into());
    assert!(galley_at(&mut app, &ctx, "reverse").is_some(), "Reverse paints in the header");

    let clip_label = format!("{} \u{b7}", app.assets[asset as usize].name);
    let clip = galley_at(&mut app, &ctx, &clip_label).expect("clip header label").center();
    let mut tip = |pos, marker| {
        hover_until_tip(&mut app, &ctx, pos, &[marker])
            .into_iter()
            .find(|t| t.contains(marker))
            .unwrap_or_else(|| panic!("missing painted hover help: {marker}"))
    };
    let clip_tip = tip(clip, "track 1 \u{b7} lane 1");
    let sample = v1105_sample_anchor(&mut app, &ctx);
    let sample_tip = hover_until_tip(&mut app, &ctx, sample, &["click to choose"])
        .into_iter()
        .find(|t| t.contains("click to choose"))
        .expect("Sample caption explains how to choose controls");
    let edit = galley_at(&mut app, &ctx, "Edit sample").expect("Edit sample button").center();
    let edit_tip = hover_until_tip(&mut app, &ctx, edit, &["save-as keeps the original"]);

    let shared = "affect all clips that use this sample";
    assert!(
        clip_tip.contains("Gain affects only this clip. Fades affect all clips that use this sample")
            && clip_tip.contains(&format!("Sample tool edits {shared}")),
        "clip-name hover must distinguish local and shared edits: {clip_tip}"
    );
    assert!(sample_tip.contains(shared), "Sample caption must explain shared scope: {sample_tip}");
    assert!(edit_tip.iter().any(|t| t.contains("edits apply to this asset across the project")));
}
