use super::*;
use super::tests::frame;

#[test]
fn v1183_explicit_scan_retires_inflight_fingerprint() {
    use crate::assets::{IndexKind, IndexMsg};

    let mut app = tests::headless_app("v1183refresh");
    let ctx = egui::Context::default();
    let folder = std::env::temp_dir().join("sp-uity-v1183refresh-index");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("new.wav"), b"RIFFxxxxWAVEfmt ").unwrap();
    let path = folder.to_string_lossy().into_owned();
    app.rack = vec![crate::assets::RackFolder::new(path.clone())];
    app.rack_index_jobs.clear();

    // Hold the fingerprint reply until the explicit refresh has chosen
    // which job to keep. The scan itself uses the real filesystem worker.
    let (tx, rx) = std::sync::mpsc::channel();
    app.rack_index_jobs.push(RackIndexJob {
        path,
        kind: IndexKind::Fingerprint,
        rx,
        echo_old: vec![],
        echo: RackIndexEcho::Live,
    });
    assert!(app.rack_index_start(0, IndexKind::Scan, RackIndexEcho::Scanned));
    assert!(tx.send(IndexMsg::Fp(None)).is_err(), "old fingerprint can no longer land");
    assert_eq!(app.rack_index_jobs.len(), 1);
    assert!(app.rack_index_jobs[0].kind == IndexKind::Scan);

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        frame(&mut app, &ctx, vec![]);
        if app.status.starts_with("scanned") {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "missing scan echo: {}", app.status);
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert_eq!(app.rack[0].files.len(), 1);
    assert_eq!(app.rack[0].files[0].name, "new");
    std::fs::remove_dir_all(folder).unwrap();
}
