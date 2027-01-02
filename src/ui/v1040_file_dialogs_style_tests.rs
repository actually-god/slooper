// v1040 (card t_12ee2fae, UI sweep dialogs-file-style): the five file dialogs
// (EXPORT, SAVE PROJECT, LOAD PROJECT, TRACK TEMPLATES, Load project) wear the
// SAME control chrome as the small dialogs (v1037) - reference = the main GUI /
// kit defaults. Helpers (v1037_paint/open/find/box) are v1037's (same module).
//
// DRIFT FOUND (measured on painted frames, 1440x853):
//   * Load project (the import-slice chooser) title: 18 px REGULAR while its
//     four siblings were 18 px STRONG -> `kit::dialog_title`.
//   * primary action: `Import` 110 px strong, `kit::confirm` confirm 90 px strong,
//     `Save` / `Export` plain natural width -> `kit::dialog_primary` (strong, 90 px floor).
//   * text boxes: spelled `TextEdit::singleline(..).desired_width(..)` twins of
//     `kit::dialog_field` (same 19 px row) -> routed through it (no pixel change).
//   * notes: 12 hand-spelled `.weak().small()` recipes -> `kit::dialog_note`
//     (no pixel change; tone = shared weak tone, measured 2.70:1, owned by the
//     v1037 pin - NO new tone here, so no new law-8 number).
//   * LOAD PROJECT list rows (390x24 strong) are a dialog pick-list, not the rack's
//     20 px small selectable row (a different widget); documented, unchanged
//     (law 1: smallest change).

fn v1040_seed_export(a: &mut App) {
    a.show_export = true;
    a.export_path = "/tmp/v1040.wav".into();
    a.export_whole = true;
}
fn v1040_seed_save(a: &mut App) {
    a.show_save_prompt = true;
    a.save_draft = "proj".into();
}
fn v1040_seed_tpl(a: &mut App) {
    a.show_tpl = true;
    a.tpl_name = "tpl-x".into();
}
fn v1040_seed_load(a: &mut App) {
    a.show_load = true;
}
fn v1040_seed_opts(a: &mut App) {
    let dir = crate::paths::data_dir().join("v1040-opts");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut a0 = headless_app("v1040optsseed");
    a0.project_dir = dir.to_string_lossy().into_owned();
    a0.do_save("v1040opt");
    a.project_dir = dir.to_string_lossy().into_owned();
    a.start_project_load(&crate::project::project_path(&dir, "v1040opt"));
}

fn v1040_assert_primary(v: &V1037Paint, ctx: &egui::Context, label: &str, btn: &str) {
    // windows paint last: the dialog button is the LAST galley of that text
    // (the main GUI has its own "Export" / "Save" toolbar items).
    let t = v.iter().rev().find(|(s, ..)| s == btn).unwrap_or_else(|| panic!("{btn} not painted"));
    assert_eq!(t.1, crate::kit::TEXT_BODY_PX, "{label}: {btn} label is body size");
    assert_eq!(t.2, ctx.global_style().visuals.strong_text_color(), "{label}: {btn} is the strong primary");
    let c = t.3.center();
    let fr = v
        .iter()
        .filter(|(s, _, _, r)| s == "R" && r.contains(c) && r.width() < 400.0 && r.height() < 30.0)
        .map(|(_, rad, _, r)| (*rad, *r))
        .min_by(|a, b| a.1.area().total_cmp(&b.1.area()))
        .unwrap_or_else(|| panic!("{label}: no button frame around {btn:?}"));
    assert_eq!(fr.0, 2.0, "{label}: {btn} 2 px corner");
    assert_eq!(fr.1.height(), 18.0, "{label}: {btn} 18 px tall");
    assert!(
        fr.1.width() >= crate::kit::DIALOG_PRIMARY_MIN_W - 0.5,
        "{label}: {btn} >= the {} px primary floor, got {}",
        crate::kit::DIALOG_PRIMARY_MIN_W,
        fr.1.width()
    );
}

#[test]
fn v1040_file_dialog_controls_share_one_style() {
    type Seed<'a> = &'a dyn Fn(&mut App);
    let cases: [(&str, Seed, &str); 5] = [
        ("export", &v1040_seed_export, "EXPORT"),
        ("save", &v1040_seed_save, "SAVE PROJECT"),
        ("tpl", &v1040_seed_tpl, "TRACK TEMPLATES"),
        ("load", &v1040_seed_load, "LOAD PROJECT"),
        ("opts", &v1040_seed_opts, "Load project"),
    ];
    let mut app = headless_app("v1040");
    for (label, seed, title) in cases {
        let (v, ctx) = v1037_open(&mut app, seed);
        let st = ctx.global_style().visuals.strong_text_color();
        let t = v1037_find(&v, title);
        assert_eq!(t.1, 18.0, "{label}: title is the 18 px heading");
        assert_eq!(t.2, st, "{label}: title is STRONG like every dialog");
    }
    // primary action buttons: strong label, >= 90 px, 18 px tall, 2 px corner.
    for (label, seed, btn) in [
        ("export", &v1040_seed_export as Seed, "Export"),
        ("save", &v1040_seed_save, "Save"),
        ("opts", &v1040_seed_opts, "Import"),
    ] {
        let (v, ctx) = v1037_open(&mut app, seed);
        v1040_assert_primary(&v, &ctx, label, btn);
    }
    // text boxes: the 19 px SAVE PROJECT row height on both file-dialog boxes.
    let (sv, sctx) = v1037_open(&mut app, &v1040_seed_save);
    let bx = sctx.global_style().visuals.extreme_bg_color;
    let h = v1037_box(&sv, bx, "proj").height();
    let (ev, _) = v1037_open(&mut app, &v1040_seed_export);
    let eh = v1037_box(&ev, bx, "/tmp/v1040.wav").height();
    assert!((h - eh).abs() < 0.5, "export path box {eh} vs save name box {h}");
    assert!((h - 19.0).abs() < 0.5, "text box row is 19 px, got {h}");
    // notes: small weak (the shared dialog_note).
    for (label, seed, note) in [
        ("export", &v1040_seed_export as Seed, "Whole project = every sounding track, all lanes, mixer trims, pans, effects and the master chain. Per-track and selection exports skip the master chain."),
        ("opts", &v1040_seed_opts, "Tracks, clips and assets always load \u{2014} these are the setup slices."),
    ] {
        let (v, ctx) = v1037_open(&mut app, seed);
        let n = v
            .iter()
            .find(|(s, ..)| s.replace('\n', " ").trim() == note)
            .unwrap_or_else(|| panic!("{label}: note {note:?} must paint"));
        assert_eq!(n.1, crate::kit::TEXT_SMALL_PX, "{label}: note is small");
        assert_eq!(n.2, ctx.global_style().visuals.weak_text_color(), "{label}: note weak tone");
    }
}

/// Law 6/7 source pin: the file dialogs spell NO twin of the shared chrome.
/// Needles are concat-split so this file's own literals cannot satisfy them.
#[test]
fn v1040_file_dialogs_use_the_kit_chrome() {
    let ui = crate::ui::ui_src();
    let prod = &ui[..ui.find("\nmod tests").unwrap_or(ui.len())];
    let seg = |a: &str, b: &str| {
        let i = prod.find(a).unwrap_or_else(|| panic!("{a} missing"));
        let j = prod[i..].find(b).map(|k| i + k).unwrap_or_else(|| panic!("{b} missing"));
        &prod[i..j]
    };
    let segs = [
        seg(concat!("fn export_", "window("), "/// The unified per-track mixer chain window"),
        seg(concat!("fn save_prompt_", "window("), "/// v61 (S12): TRACK TEMPLATES"),
        seg(concat!("fn track_template_", "window("), "/// Browse the projects folder"),
        seg(concat!("fn load_", "window("), "// v170 (card t_3d0dfae8)"),
        // v3980: the body is a closure shared by the in-app and the separate
        // window, so it sits ABOVE the `Window::new` call: start at the fn.
        seg(concat!("fn load_opts_", "window("), "/// v293: mark a render worker"),
    ];
    for (k, s) in segs.iter().enumerate() {
        assert_eq!(s.matches(concat!(".weak()", ".small()")).count(), 0, "seg {k}: notes ride kit::dialog_note");
        assert_eq!(s.matches(concat!("TextEdit::", "singleline")).count(), 0, "seg {k}: boxes ride kit::dialog_field");
        assert_eq!(s.matches(concat!("Window::new(RichText", "::new")).count(), 0, "seg {k}: titles ride kit::dialog_title");
    }
    assert_eq!(segs[0].matches(concat!("kit::dialog_", "primary(")).count(), 1, "EXPORT Export");
    assert_eq!(segs[1].matches(concat!("kit::dialog_", "primary(")).count(), 1, "SAVE PROJECT Save");
    assert_eq!(segs[4].matches(concat!("kit::dialog_", "primary(")).count(), 1, "Load project Import");
    assert_eq!(segs[4].matches(concat!("let title = \"Load ", "project\";")).count(), 1, "Load project title");
    assert_eq!(v251_active_calls(segs[4], concat!("egui::Window::new(crate::kit::dialog_", "title(title))")), 1, "Load project title rides the kit");
    assert_eq!(segs[4].matches(concat!("min_size(egui::vec2(", "110")).count(), 0, "no 110 px Import twin");
    let kit = include_str!("../kit.rs");
    let body = |signature: &str| {
        let (_, rest) = kit.split_once(signature).unwrap_or_else(|| panic!("{signature} missing"));
        rest.split_once("\n}\n").unwrap().0
    };
    let primary = body(concat!("pub(crate) fn dialog_", "primary("));
    assert!(primary.contains(".strong()") && primary.contains("DIALOG_PRIMARY_MIN_W"), "{primary}");
    // Plain confirmations delegate to the same renderer as script previews.
    let plain = body(concat!("pub(crate) fn con", "firm("));
    let shared = body(concat!("pub(crate) fn confirm_", "with("));
    assert_eq!(v251_active_calls(plain, concat!("confirm_", "with(ui, ask,")), 1, "confirm delegates to confirm_with");
    assert_eq!(v251_active_calls(shared, concat!("dialog_", "primary(ui, ask.confirm_label,")), 1, "confirm_with rides the primary");
}

#[test]
fn v3650_script_preview_keeps_the_strong_run_button() {
    use super::v3600_user_scripts_pins::{Rig, LEVELS};
    let mut r = Rig::new("v3650run");
    r.add("levels.slscript", LEVELS);
    r.app.show_settings = false;
    r.choose("levels");
    assert!(r.asked(), "{}", r.app.status);
    let paint = v1037_paint(&mut r.app, &r.ctx);
    v1040_assert_primary(&paint, &r.ctx, "script preview", "Run");
}
