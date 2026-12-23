// v1149 (t_2efa6515): drive both surfaces through real frames.
fn v1149_type_export_name(app: &mut App, ctx: &egui::Context, old: &str, new: &str) {
    click_last_exact(app, ctx, old);
    let select_all = egui::Modifiers { command: true, ..Default::default() };
    let mut events = vec![key_ev(egui::Key::A, select_all), key_up(egui::Key::A, select_all)];
    if new.is_empty() {
        events.extend([key_ev(egui::Key::Backspace, egui::Modifiers::NONE),
            key_up(egui::Key::Backspace, egui::Modifiers::NONE)]);
    } else {
        events.push(egui::Event::Text(new.to_owned()));
    }
    frame(app, ctx, events);
}

fn v1149_export_fixture(tag: &str) -> (App, egui::Context, String, PathBuf) {
    let (mut app, ctx, asset, key) = v1105_selected_sample(tag);
    let source = app.assets[asset as usize].path.clone();
    // Render once so a raw-file copy or a double application cannot pass.
    app.sample_edits.insert(key.clone(), SampleEdit { pingpong: true, ..Default::default() });
    app.se_apply(&key);
    (app, ctx, key, source)
}

#[test]
fn v1149_header_export_matches_editor_name_render_and_destination() {
    let (mut app, ctx, key, source) = v1149_export_fixture("v1149parity");
    let original = std::fs::read(&source).unwrap();
    let dir = source.parent().unwrap().join("exported");
    std::fs::create_dir_all(&dir).unwrap();
    app.record_target = dir.display().to_string();
    let default = format!("{} (edit)", app.assets[0].name);
    assert!(galley_at_last(&mut app, &ctx, "save as new asset").is_none());
    let anchor = v1105_sample_anchor(&mut app, &ctx);
    v1105_secondary_click(&mut app, &ctx, anchor);
    click_last_exact(&mut app, &ctx, "Save as new asset");
    assert!(app.status.contains("Save as new asset shown"));
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "showing the tool does not export");
    click_pt(&mut app, &ctx, anchor);
    frame(&mut app, &ctx, vec![]);

    let custom = "copy: rendered";
    v1149_type_export_name(&mut app, &ctx, &default, custom);
    click_last_exact(&mut app, &ctx, "save as new asset");
    let from_header = dir.join("copy- rendered.wav");
    let header_wav = std::fs::read(&from_header).expect("header writes the sanitized stem in recordings");
    assert_eq!(crate::audio_io::decode_to_mono(&from_header, 48_000).unwrap().len(), app.assets[0].data.len());
    assert!(app.status.starts_with("sample edit -> ") && app.status.ends_with("copy- rendered.wav"));
    assert!(app.sample_edit_win.is_none());
    click_last_exact(&mut app, &ctx, "Edit sample");
    assert_eq!(app.sample_edit_win.as_deref(), Some(key.as_str()));
    for _ in 0..4 {
        frame(&mut app, &ctx, vec![]);
    }
    // Type in the last (editor) field; the header name must survive opening it.
    v1149_type_export_name(&mut app, &ctx, custom, "");
    click_last_exact(&mut app, &ctx, "save as new asset");
    let from_editor = dir.join(format!("{default}.wav"));
    assert_eq!(std::fs::read(&from_editor).expect("blank uses the default in the same destination"), header_wav);
    assert_eq!(std::fs::read(&source).unwrap(), original, "source stays byte-identical");
    // The hidden rack does not paint. Pump the real logic pass with the
    // same context so the rack drain can see the live gesture state.
    let rack_has_copy = |app: &App| app.rack[0].files.iter().any(|row| row.path == from_editor);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    let mut logic_frame = eframe::Frame::_new_kittest();
    while !rack_has_copy(&app) && std::time::Instant::now() < deadline {
        eframe::App::logic(&mut app, &ctx, &mut logic_frame);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(rack_has_copy(&app), "the new WAV lands as a rack asset");

    app.sample_edit_win = None;
    frame(&mut app, &ctx, vec![]);
    assert!(galleys_all(&mut app, &ctx, custom).is_empty(), "the editor's cleared draft is reflected in the header");
    let button = galleys_all(&mut app, &ctx, "save as new asset")[0];
    v1105_secondary_click(&mut app, &ctx, button);
    click_last_exact(&mut app, &ctx, "Save as new asset");
    assert!(app.status.contains("Save as new asset hidden"));
    assert!(galleys_all(&mut app, &ctx, "save as new asset").is_empty());
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2, "hiding the tool does not export");
}

#[test]
fn v1149_editor_export_using_source_name_never_overwrites_it() {
    let (mut app, ctx, _, source) = v1149_export_fixture("v1149collision");
    let original = std::fs::read(&source).unwrap();
    let dir = source.parent().unwrap();
    app.record_target = dir.display().to_string();
    let name = app.assets[0].name.clone();
    click_last_exact(&mut app, &ctx, "Edit sample");
    for _ in 0..4 {
        frame(&mut app, &ctx, vec![]);
    }
    v1149_type_export_name(&mut app, &ctx, &format!("{name} (edit)"), &name);
    click_last_exact(&mut app, &ctx, "save as new asset");
    assert!(std::fs::read(&source).unwrap() == original, "the source WAV must not be overwritten");
    let copy = dir.join(format!("{name}-2.wav"));
    assert!(copy.is_file(), "name collision must create a second asset");
    assert!(app.status.ends_with(&format!("{name}-2.wav")), "echo the actual filename: {}", app.status);
}

fn v1171_assert_export_scope_hover(show_header: bool) {
    let surface = if show_header { "clip header" } else { "sample editor" };
    let (mut app, ctx, _, source) = v1149_export_fixture(if show_header {
        "v1171header"
    } else {
        "v1171editor"
    });
    let dest = source.parent().unwrap().join("exported");
    std::fs::create_dir_all(&dest).unwrap();
    app.record_target = dest.display().to_string();

    if show_header {
        let anchor = v1105_sample_anchor(&mut app, &ctx);
        v1105_secondary_click(&mut app, &ctx, anchor);
        click_last_exact(&mut app, &ctx, "Save as new asset");
        click_pt(&mut app, &ctx, anchor);
    } else {
        click_last_exact(&mut app, &ctx, "Edit sample");
        assert!(app.sample_edit_win.is_some());
    }
    // Let the window/picker settle and the click-to-tooltip cooldown expire.
    for _ in 0..10 {
        frame(&mut app, &ctx, vec![]);
    }
    let button = galley_at_last(&mut app, &ctx, "save as new asset").expect("export button");
    let texts = hover_until_tip(&mut app, &ctx, button.center(), &["right-click a folder to set it"]);
    let tip = texts.iter().find(|t| t.contains("right-click a folder to set it"))
        .unwrap_or_else(|| panic!("no export tooltip on {surface}: {texts:?}"));
    for clause in [
        "Rendered into the WAV: reverse, ping-pong, pitch, pitch bend, stretch, and fades.",
        "Only in the project: sampler loop, attack skip, tail cut, and envelope.",
        "recordings folder",
        "Existing files are kept",
    ] {
        assert!(tip.contains(clause), "{surface} hover must explain {clause:?}: {tip:?}");
    }
    assert_eq!(std::fs::read_dir(dest).unwrap().count(), 0, "hover alone must not export");
}

#[test]
fn v1171_sample_editor_export_hover_explains_wav_scope() {
    v1171_assert_export_scope_hover(false);
}

#[test]
fn v1171_clip_header_export_hover_explains_wav_scope() {
    v1171_assert_export_scope_hover(true);
}
