// v1700: poly mode is gone; a project saved with it on opens as an ordinary one.
use super::tests::{clear_canvas, frame, headless_app, painted_texts};
use super::*;

#[test]
fn v1700_project_saved_in_poly_mode_opens_as_mono() {
    let mut app = headless_app("v1700-poly-project");
    clear_canvas(&mut app);
    let dir = std::env::temp_dir().join(format!("slooper-v1700-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let id = app.assets.len() as u32;
    let mut pat = Pattern::new(120);
    pat.notes.push(crate::midipat::Note { ch: 0, note: 60, vel: 100, press: 0, start: 0, len: 96, bend: None });
    let mid = dir.join("m.mid");
    pat.save_mid(&mid).unwrap();
    app.assets.push(crate::assets::Asset::midi(id, "m".into(), mid, Arc::new(pat), false));
    app.arr.insert(0, 0, crate::arrange::Clip::new(id, 0));
    app.arr.insert(0, 1, crate::arrange::Clip::new(id, 0));
    let path = project::project_path(&dir, "old");
    project::save(&path, &app.build_project("old".into())).unwrap();

    let mut old: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert!(old["tracks"][0].get("poly").is_none(), "the key is no longer written");
    old["tracks"][0]["poly"] = true.into();
    std::fs::write(&path, old.to_string()).unwrap();
    app.status.clear();
    app.test_load_all(&path);
    assert!(!app.status.starts_with("load:"), "{}", app.status);
    let clips: Vec<usize> = app.arr.tracks[0].lanes.iter().map(|l| l.clips.len()).collect();
    assert_eq!(clips, [1, 1], "both lanes load");
    assert!(app.track_synth_inst[0].is_some(), "the track has its instrument");

    app.show_master = false;
    let ctx = egui::Context::default();
    for _ in 0..4 {
        frame(&mut app, &ctx, vec![]);
    }
    let texts = painted_texts(&mut app, &ctx);
    assert!(texts.iter().any(|t| t == "GUI"), "the instrument row paints: {texts:?}");
    assert!(!texts.iter().any(|t| t == "mono" || t == "poly"), "no mode button");
    let _ = std::fs::remove_dir_all(&dir);
}
