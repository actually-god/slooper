use super::*;
use super::tests::frame;

/// The live tick's quiet walk can still be queued when the user drops a file
/// (a drag defers landing). The move supersedes that walk; its `Live` echo must
/// not ride along, or the replacement reports the move as "rack updated".
#[test]
fn v1315_file_move_status_survives_queued_live_scan() {
    use crate::assets::IndexKind;

    let mut app = tests::headless_app("v1315move");
    let ctx = egui::Context::default();
    let lib = std::env::temp_dir().join("sp-uity-v1315move").join("lib");
    let _ = std::fs::remove_dir_all(&lib);
    for (dir, file) in [("kit-a", "pad.wav"), ("kit-b", "hat.wav")] {
        std::fs::create_dir_all(lib.join(dir)).unwrap();
        std::fs::write(lib.join(dir).join(file), b"RIFFxxxxWAVEfmt ").unwrap();
    }
    app.rack = vec![crate::assets::RackFolder::new(lib.to_string_lossy().into_owned())];
    app.rack_rescan(0);
    app.rack_index_jobs.clear();

    // No frame between these two calls, so the job cannot land first.
    assert!(app.rack_index_start(0, IndexKind::Scan, RackIndexEcho::Live));
    let hat = lib.join("kit-b").join("hat.wav");
    app.rack_move(&hat.to_string_lossy(), &lib.join("kit-a"));
    assert!(app.status.starts_with("moved"), "{}", app.status);

    let moved = lib.join("kit-a").join("hat.wav");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !app.rack_index_jobs.is_empty() || !app.rack[0].files.iter().any(|f| f.path == moved) {
        frame(&mut app, &ctx, vec![]);
        assert!(std::time::Instant::now() < deadline, "the re-index never landed");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert!(
        app.status.starts_with("moved"),
        "the move's status survives the landing: {}",
        app.status
    );
    std::fs::remove_dir_all(lib).unwrap();
}
