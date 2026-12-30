//! v2120 (card t_e4d2c860): a project whose asset file is gone still saves,
//! keeps its clips and the file's name, and plays again once the file is back.
use super::v1093_native_synth_scroll_pins::run;
use super::*;

fn v2120_app(tag: &str) -> (App, PathBuf) {
    let mut app = headless_app(tag);
    super::tests::clear_canvas(&mut app);
    app.sample_rate = 48_000;
    // The default folder is shared between test apps on Windows, where a
    // reused name would stop at the overwrite prompt.
    let own = std::env::temp_dir().join(format!("sp-uity-{tag}")).join("projects");
    let _ = std::fs::remove_dir_all(&own);
    app.project_dir = own.to_string_lossy().into_owned();
    let dir = app.projects_dir().join("samples");
    std::fs::create_dir_all(&dir).unwrap();
    (app, dir)
}

fn v2120_wav(path: &Path, frames: usize) {
    crate::audio_io::export(path, 48_000, &vec![0.25; frames], crate::audio_io::ExportFormat::Wav).unwrap();
}

/// Adds an asset for `path` and a clip on it at `pos`, on track 0.
fn v2120_add(app: &mut App, name: &str, path: &Path, pos: u64) {
    let id = app.assets.len() as u32;
    app.assets.push(Asset::audio(id, name.into(), path.to_path_buf(), Arc::from(vec![0.25; 4_800]), false));
    app.arr.insert(0, 0, Clip::new(id, pos));
}

fn v2120_clips(app: &App) -> Vec<(u32, u64)> {
    app.arr.tracks[0].lanes[0].clips.iter().map(|c| (c.asset, c.pos)).collect()
}

#[test]
fn v2120_project_with_a_missing_sample_saves_and_finds_it_again() {
    let (mut app, dir) = v2120_app("v2120-save");
    let (gone, kept) = (dir.join("gone kick.wav"), dir.join("kept.wav"));
    v2120_wav(&gone, 4_800);
    v2120_wav(&kept, 4_800);
    v2120_add(&mut app, "gone kick", &gone, 0);
    v2120_add(&mut app, "kept", &kept, 9_600);
    let key = app.assets[0].edit_key(0);
    app.sample_edits.insert(key.clone(), SampleEdit { reverse: true, ..Default::default() });
    app.do_save("old");
    assert!(app.status.starts_with("saved project") && !app.status.contains("missing"), "{}", app.status);
    std::fs::remove_file(&gone).unwrap();

    let ctx = egui::Context::default();
    let mut from = "old";
    // The same name first, then a new one, each from a fresh load.
    for (round, to) in ["old", "new"].into_iter().enumerate() {
        app.test_load_all(&project::project_path(&app.projects_dir(), from));
        assert!(app.status.contains("1 file missing or unreadable, silent: gone kick"), "{}", app.status);
        assert!(app.assets[0].path.as_os_str().is_empty(), "no slot may match the placeholder by path");
        run(&mut app, &ctx, vec![]);

        let pos = 48_000 * (round as u64 + 1);
        app.arr.insert(0, 0, Clip::new(1, pos));
        app.do_save(to);
        assert!(app.status.starts_with(&format!("saved project \u{201c}{to}\u{201d}")), "{}", app.status);
        assert!(app.status.contains("silent: gone kick"), "{}", app.status);

        let saved = project::load(&project::project_path(&app.projects_dir(), to)).expect("the file is written");
        assert_eq!(saved.assets[0].name, "gone kick");
        assert_eq!(Path::new(&saved.assets[0].file), gone, "the file's name is kept");
        assert_eq!(Path::new(&saved.assets[1].file), kept);
        assert!(saved.sample_edits.contains_key(&key), "its sample edit is kept");
        from = to;
    }

    v2120_wav(&gone, 4_800);
    app.test_load_all(&project::project_path(&app.projects_dir(), "new"));
    assert!(!app.status.contains("missing"), "{}", app.status);
    assert_eq!(app.assets[0].path, gone);
    assert_eq!(app.assets[0].data.len(), 4_800, "the sample is back");
    assert!(app.se_source.contains_key(&key), "with its edit");
    assert_eq!(v2120_clips(&app), [(0, 0), (1, 9_600), (1, 48_000), (1, 96_000)]);
}

/// The sample editor can open on the empty stand-in too.
#[test]
fn v2120_an_edit_on_a_missing_sample_does_not_block_the_save() {
    let (mut app, dir) = v2120_app("v2120-edit");
    v2120_add(&mut app, "gone", &dir.join("gone.wav"), 0);
    app.do_save("old");
    app.test_load_all(&project::project_path(&app.projects_dir(), "old"));
    let key = app.assets[0].edit_key(0);
    app.sample_edits.insert(key.clone(), SampleEdit { reverse: true, ..Default::default() });
    app.se_apply(&key);
    assert!(app.se_source.contains_key(&key), "the edit took");
    app.do_save("new");
    assert!(app.status.starts_with("saved project"), "{}", app.status);
    assert!(project::project_path(&app.projects_dir(), "new").exists());
}

/// A file that is there but does not parse used to add no asset at all, so
/// every later clip played the wrong one.
#[test]
fn v2120_an_unreadable_file_keeps_later_clips_on_their_own_asset() {
    for ext in ["mid", "slauto", "wav"] {
        let (mut app, dir) = v2120_app(&format!("v2120-bad-{ext}"));
        let (bad, good) = (dir.join(format!("bad.{ext}")), dir.join("good.wav"));
        std::fs::write(&bad, b"not a real file").unwrap();
        v2120_wav(&good, 4_800);
        v2120_add(&mut app, "bad", &bad, 0);
        v2120_add(&mut app, "good", &good, 9_600);
        app.do_save("old");
        app.test_load_all(&project::project_path(&app.projects_dir(), "old"));
        let names: Vec<&str> = app.assets.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["bad", "good"], "{ext}");
        assert_eq!(v2120_clips(&app), [(0, 0), (1, 9_600)], "{ext}");
        assert!(app.status.contains("1 file missing or unreadable, silent: bad"), "{ext}: {}", app.status);

        app.do_save("old");
        let saved = project::load(&project::project_path(&app.projects_dir(), "old")).unwrap();
        assert_eq!(Path::new(&saved.assets[0].file), bad, "{ext}");
        assert_eq!(std::fs::read(&bad).unwrap(), b"not a real file", "the save leaves the file alone");
    }
}
