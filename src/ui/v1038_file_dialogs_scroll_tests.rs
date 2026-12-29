// v1038 (card t_5ee11138, UI sweep dialogs-file-scroll): shrink the file
// dialogs to the window floor (780x480) and the 560x380 sub-floor and prove
// no control becomes unreachable. Helpers (frames / extent / probe / wheel)
// are the v1036 family's (same module, include!d).
//
// FINDINGS (measured, printed below with --nocapture):
//   * SAVE PROJECT, TRACK TEMPLATES, Load project (import slices) are
//     non-resizable few-row forms: every glyph fits at 560x380 (v1033 sweep:
//     0 clipped) -> NO scrollbar (a bar there is chrome for nothing).
//   * EXPORT (resizable; up to 4 conditional notes) and LOAD PROJECT
//     (resizable; one row per saved project, 390 px wide rows) CAN outgrow the
//     viewport -> both ride the shared `kit::floating_scroll` (law 6) and publish
//     (content, viewport) via `publish_scroll_extent`.

/// Open EXPORT alone in `state`, in a new context.
fn v1038_export(app: &mut App, state: &str, sz: egui::Vec2) -> egui::Context {
    v1009_isolate(app);
    let ctx = fresh_ctx(app);
    app.export_path = "/tmp/v1038-out.wav".into();
    app.export_sel = state == "sel-empty";
    app.export_whole = state == "whole";
    app.export_tracks = state == "tracks";
    app.show_export = true;
    let _ = v1036_frames(app, &ctx, sz);
    ctx
}

/// Save `n` projects into a new folder. The saving app must not be the one
/// under test: saving renames the open project.
fn v1038_projects(saver: &mut App, n: usize) -> std::path::PathBuf {
    let dir = crate::paths::data_dir().join(format!("v1038-{n}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    saver.project_dir = dir.to_string_lossy().into_owned();
    for i in 0..n {
        saver.do_save(&format!("v1038proj{i:02}"));
    }
    assert_eq!(crate::project::list_projects(&dir).len(), n, "every project saved");
    dir
}

/// Open LOAD PROJECT alone on `dir`, in a new context.
fn v1038_load(app: &mut App, dir: &std::path::Path, sz: egui::Vec2) -> egui::Context {
    v1009_isolate(app);
    let ctx = fresh_ctx(app);
    app.project_dir = dir.to_string_lossy().into_owned();
    app.show_load = true;
    let _ = v1036_frames(app, &ctx, sz);
    ctx
}

/// The scroll area is a REAL scroller: wheeled to the far end its viewport
/// reaches the bottom of the content (nothing stays unreachable) and the
/// viewport itself stays on screen.
fn v1038_reach_bottom(app: &mut App, ctx: &egui::Context, sz: egui::Vec2, key: &str, what: &str) {
    let e = v1036_extent(ctx, key).expect("extent published");
    assert!(e.1.y < e.0.y, "{what}: precondition - content {:?} overflows viewport {:?}", e.0, e.1);
    let mut off = egui::Vec2::ZERO;
    for _ in 0..12 {
        off = v1036_wheel(app, ctx, sz, key, 400.0);
    }
    assert!(off.y > 0.5, "{what}: wheel moved nothing (clipped, not scrollable): {off:?}");
    let e2 = v1036_extent(ctx, key).unwrap();
    assert!(
        off.y + e2.1.y >= e2.0.y - 1.0,
        "{what}: scrolled to the end, offset {} + viewport {} < content {} - last rows unreachable",
        off.y, e2.1.y, e2.0.y
    );
}

#[test]
fn v1038_export_scroll_extent_covers_content() {
    let floor = egui::vec2(780.0, 480.0);
    let sub = egui::vec2(560.0, 380.0);
    let short = egui::vec2(780.0, 200.0);
    let big = egui::vec2(1440.0, 853.0);
    let mut app = headless_app("v1038e");
    for state in ["default", "whole", "tracks", "sel-empty"] {
        // default window: everything fits -> NO bar on either axis.
        let ctx = v1038_export(&mut app, state, big);
        let e = v1036_extent(&ctx, "export_scroll_extent").expect("export extent published");
        eprintln!("v1038 export {state} @big: content {:?} viewport {:?}", e.0, e.1);
        assert_eq!(v1036_overflows(e), (false, false), "export {state} @big: fits -> no bar: {e:?}");
        // the floor + sub-floor: the viewport always stays on screen.
        for (sl, sz) in [("floor", floor), ("sub", sub), ("short", short)] {
            let ctx = v1038_export(&mut app, state, sz);
            let e = v1036_extent(&ctx, "export_scroll_extent").unwrap();
            eprintln!("v1038 export {state} @{sl}: content {:?} viewport {:?}", e.0, e.1);
            assert!(e.1.y <= sz.y, "export {state} @{sl}: viewport {:?} off-screen {sz:?}", e.1);
            assert!(!v1036_overflows(e).0, "export {state} @{sl}: width fits (min_width 430) -> no h bar: {e:?}");
            if v1036_overflows(e).1 {
                v1038_reach_bottom(&mut app, &ctx, sz, "export_scroll_extent", &format!("export {state} @{sl}"));
            }
        }
    }
    // the short window MUST overflow (else the bar path is untested).
    let ctx = v1038_export(&mut app, "tracks", short);
    let e = v1036_extent(&ctx, "export_scroll_extent").unwrap();
    assert!(v1036_overflows(e).1, "export tracks @short must overflow (bar path exercised): {e:?}");
}

#[test]
fn v1038_load_scroll_extent_covers_content() {
    let floor = egui::vec2(780.0, 480.0);
    let sub = egui::vec2(560.0, 380.0);
    let short = egui::vec2(780.0, 200.0);
    let narrow = egui::vec2(300.0, 600.0);
    let big = egui::vec2(1440.0, 853.0);
    let mut saver = headless_app("v1038save");
    let mut app = headless_app("v1038l");
    // few projects, roomy window: fits -> no bar.
    let few = v1038_projects(&mut saver, 2);
    let ctx = v1038_load(&mut app, &few, big);
    let e = v1036_extent(&ctx, "load_scroll_extent").expect("load extent published");
    eprintln!("v1038 load few @big: content {:?} viewport {:?}", e.0, e.1);
    assert_eq!(v1036_overflows(e), (false, false), "load few @big: fits -> no bar: {e:?}");
    // many projects: the list overflows vertically at every size and every
    // row stays reachable (wheel to the end).
    let many = v1038_projects(&mut saver, 16);
    for (sl, sz) in [("big", big), ("floor", floor), ("sub", sub), ("short", short)] {
        let ctx = v1038_load(&mut app, &many, sz);
        let e = v1036_extent(&ctx, "load_scroll_extent").unwrap();
        eprintln!("v1038 load many @{sl}: content {:?} viewport {:?}", e.0, e.1);
        assert!(e.0.y > 16.0 * 24.0, "load @{sl}: content extent is the FULL list (16 rows): {e:?}");
        assert!(e.1.y <= sz.y, "load @{sl}: viewport {:?} off-screen {sz:?}", e.1);
        v1038_reach_bottom(&mut app, &ctx, sz, "load_scroll_extent", &format!("load @{sl}"));
    }
    // narrower than the 390 px rows: a horizontal bar appears and the row
    // right edge becomes reachable.
    let four = v1038_projects(&mut saver, 4);
    let ctx = v1038_load(&mut app, &four, narrow);
    let e = v1036_extent(&ctx, "load_scroll_extent").unwrap();
    eprintln!("v1038 load @narrow: content {:?} viewport {:?}", e.0, e.1);
    assert!(e.1.x <= narrow.x, "load @narrow: viewport {:?} wider than screen", e.1);
    assert!(e.0.x >= 390.0 - 0.5, "load @narrow: content width covers the 390 px rows: {e:?}");
}

/// The three non-scrolling forms really DO fit (so adding a bar there would be
/// chrome for nothing): every own glyph stays inside its clip at the sub-floor.
#[test]
fn v1038_small_file_forms_need_no_scroll() {
    let sub = egui::vec2(560.0, 380.0);
    let mut saver = headless_app("v1038slicesave");
    let mut app = super::v1033_overlap_pins::v1033_app("v1038-small-form");
    let mut own_clipped = |label: &str, seed: &dyn Fn(&mut App), base: &dyn Fn(&mut App)| {
        let (g, _) = super::v1033_overlap_pins::v1033_own(&mut app, sub, seed, base);
        assert!(g.len() >= 4, "{label}: ownership floor, got {}", g.len());
        let clip = g.iter().map(|(_, _, c)| *c).max_by(|a, b| (a.width() * a.height()).partial_cmp(&(b.width() * b.height())).unwrap()).unwrap();
        for (s, r, c) in &g {
            if *c == clip {
                assert!(c.contains_rect(*r), "{label}: {s:?} {r:?} clipped outside {c:?} - needs a scroll area");
            }
        }
    };
    own_clipped("v1038save", &|a| { a.save_draft = "n".into(); a.show_save_prompt = true; }, &|a| { a.save_draft = "n".into(); a.show_save_prompt = false; });
    own_clipped("v1038tpl", &|a| { a.show_tpl = true; a.tpl_track = 0; }, &|a| { a.show_tpl = false; a.tpl_track = 0; });
    let dir = crate::paths::data_dir().join("v1038-slices");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    saver.project_dir = dir.to_string_lossy().into_owned();
    saver.do_save("v1038opt");
    let p = crate::project::project_path(&dir, "v1038opt");
    own_clipped(
        "v1038slices",
        &|a| { a.project_dir = dir.to_string_lossy().into_owned(); a.start_project_load(&p); },
        &|a| { a.project_dir = dir.to_string_lossy().into_owned(); a.start_project_load(&p); a.show_load_opts = false; },
    );
}
