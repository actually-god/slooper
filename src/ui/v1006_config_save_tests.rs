//! v1006 (card t_2fc37f4b): a failed config save must reach the user.
//!
//! `App::save_config` is the ONE production persistence path (163 call
//! sites). It used to consume `Config::save`'s `Result` with an
//! `eprintln!` only — invisible in a GUI-launched app — so a read-only
//! config dir / full disk / Windows AV lock silently stopped every later
//! setting from persisting. The fix stashes the error in a `RefCell`
//! (save_config keeps its `&self` signature) and the per-frame `logic()`
//! drain promotes it to `app.status` once per distinct error. These pins
//! drive that real seam and assert the status line.
//!
//! Failure injection is cross-platform (Linux + the windows-native suite):
//! `Config::save` writes via `write_atomic`, which creates a tmp sibling
//! `config.json.tmp-<pid>` then renames it over the target. Making that
//! tmp path a DIRECTORY makes `File::create` fail on BOTH OSes (EISDIR on
//! Linux, ERROR_ACCESS_DENIED on Windows) while the config dir stays
//! writable and `Config::load` can still read `config.json`. No chmod, no
//! root, no Unix-only path.
use super::*;

/// Make the NEXT `Config::save` fail: a directory at the atomic-write
/// tmp-sibling path. Idempotent; the per-tag sandbox is wiped by
/// `headless_app` on the next run and `temp_dir` is pruned, so a poison
/// leaked by a panic is harmless.
fn v1006_poison_config_save() {
    let path = crate::config::Config::path();
    let dir = path.parent().expect("config path has a parent");
    let tmp = dir.join(format!("config.json.tmp-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).expect("create poison dir");
}

/// Remove the poison so the next `Config::save` succeeds again.
fn v1006_unpoison_config_save() {
    let path = crate::config::Config::path();
    let dir = path.parent().expect("config path has a parent");
    let tmp = dir.join(format!("config.json.tmp-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
}

/// AC1 + AC2: a failed config save surfaces on the status line WITH the
/// underlying cause — not just a stderr line a GUI launch never shows.
#[test]
fn v1006_config_save_failure_reaches_status() {
    use eframe::App as _;
    let mut app = headless_app("v1006-savefail");
    let ctx = egui::Context::default();
    let mut f = eframe::Frame::_new_kittest();
    // A healthy save leaves the status alone (and proves save_config runs).
    app.save_config();
    app.logic(&ctx, &mut f);
    let healthy = app.status.clone();
    // Poison the write, then save — the failure must reach the status.
    v1006_poison_config_save();
    app.save_config();
    app.logic(&ctx, &mut f);
    assert!(
        app.status.starts_with("settings not saved:"),
        "a failed config save must surface on the status line, got {:?} (healthy was {:?})",
        app.status,
        healthy
    );
    assert!(
        app.status.contains("os error") || app.status.contains("directory"),
        "the status must carry the underlying cause, got {:?}",
        app.status
    );
    v1006_unpoison_config_save();
}

/// AC3: a REPEATED identical failure must not re-write the status line
/// every frame (once per distinct error — no per-drag-frame spam).
#[test]
fn v1006_config_save_failure_dedupes_per_distinct_error() {
    use eframe::App as _;
    let mut app = headless_app("v1006-savededup");
    let ctx = egui::Context::default();
    let mut f = eframe::Frame::_new_kittest();
    v1006_poison_config_save();
    // First failure surfaces the warning.
    app.save_config();
    app.logic(&ctx, &mut f);
    assert!(
        app.status.starts_with("settings not saved:"),
        "the first failure must surface, got {:?}",
        app.status
    );
    // A later, unrelated status message must NOT be clobbered by a repeated
    // identical failure (the dedupe marker suppresses the re-write).
    app.status = "unrelated status".into();
    app.save_config();
    app.logic(&ctx, &mut f);
    assert_eq!(
        app.status, "unrelated status",
        "a repeated identical save failure must NOT re-write the status line"
    );
    v1006_unpoison_config_save();
}

/// AC4: a SUCCESSFUL save retires the warning AND the dedupe marker, so a
/// later failure (even the same text) surfaces again.
#[test]
fn v1006_config_save_success_rearms_warning() {
    use eframe::App as _;
    let mut app = headless_app("v1006-saverearm");
    let ctx = egui::Context::default();
    let mut f = eframe::Frame::_new_kittest();
    // Fail once -> the warning surfaces.
    v1006_poison_config_save();
    app.save_config();
    app.logic(&ctx, &mut f);
    assert!(app.status.starts_with("settings not saved:"));
    // An unrelated message, then a SUCCESSFUL save: the stale warning must
    // not resurrect over it.
    app.status = "unrelated status".into();
    v1006_unpoison_config_save();
    app.save_config();
    app.logic(&ctx, &mut f);
    assert_eq!(
        app.status, "unrelated status",
        "a successful save must not resurrect the stale warning"
    );
    // A NEW failure (same text, but re-armed by the success) surfaces again.
    v1006_poison_config_save();
    app.save_config();
    app.logic(&ctx, &mut f);
    assert!(
        app.status.starts_with("settings not saved:"),
        "after a success, a later failure must surface again, got {:?}",
        app.status
    );
    v1006_unpoison_config_save();
}