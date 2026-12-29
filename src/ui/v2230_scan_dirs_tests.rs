//! v2230 pin — a test app's plugin scan stays off the machine's installed
//! plugins. The scan runs on the one plugin thread, so a slow or stuck
//! system plugin starved a later test's bind for over 120 s.

use super::headless_app;

#[test]
fn v2230_test_app_scan_skips_system_folders() {
    let mut app = headless_app("v2230scan");
    let sandbox = std::env::temp_dir();
    // The host may have no plugin folder at all (CI runners do not), so the
    // default set gets one outside the sandbox through CLAP_PATH.
    let installed = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let saved = std::env::var_os("CLAP_PATH");
    std::env::set_var("CLAP_PATH", &installed);
    let system = crate::vsthost::default_vst_dirs();
    let scanned = app.vst_scan_dirs();
    match saved {
        Some(v) => std::env::set_var("CLAP_PATH", v),
        None => std::env::remove_var("CLAP_PATH"),
    }
    assert!(
        system.contains(&installed) && !installed.starts_with(&sandbox),
        "premise: the app's default set reaches outside the sandbox: {system:?}"
    );
    let outside: Vec<_> = scanned.into_iter().filter(|d| !d.starts_with(&sandbox)).collect();
    assert!(outside.is_empty(), "a test scan would load installed plugins from {outside:?}");

    // A listed folder is still walked, wherever it is, and the rescan uses
    // the same set.
    let listed = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("v2230-listed-folder");
    app.vst_dirs = vec![listed.display().to_string()];
    let dirs = app.vst_scan_dirs();
    assert!(dirs.contains(&listed), "a listed folder must be scanned: {dirs:?}");
    app.vst_rescan();
    assert_eq!(app.vst_note, format!("scanning {} folder(s)\u{2026}", dirs.len()));
}
