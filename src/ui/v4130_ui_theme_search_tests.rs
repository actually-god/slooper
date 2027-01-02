//! v4130 (card t_b8c45ebe): the "ui theme" dropdown in Settings has the shared
//! search box. The pins drive the Settings window through `ui_root`, with the
//! app's own key handling.
use super::v3190_preset_load_search_pins::Rig;
use crate::config::Config;
use crate::theme;
use egui::Key;

/// The open list: the search box, the built-in look, the two bundled themes,
/// then the files of the themes folder.
const ALL: [&str; 8] = ["search", "built-in", "minimal", "analog", "broken", "hello", "night-blue", "night-red"];

/// Settings, filtered to the section with the theme row, over a themes folder
/// with two valid themes and a rejected one.
fn settings_rig(tag: &str) -> Rig {
    let mut rig = Rig::new(tag);
    let dir = theme::default_dir();
    assert!(dir.starts_with(std::env::temp_dir()), "a sandbox: {dir:?}");
    for (id, version, gap) in [("night-blue", 1, 3), ("night-red", 1, 2), ("broken", 99, 3)] {
        let src = format!(r#"{{"slooper-theme":{version},"name":"{id}","spacing":{{"item_spacing":[{gap},{gap}]}}}}"#);
        std::fs::write(dir.join(format!("{id}.theme.jsonc")), src).unwrap();
    }
    rig.app.light_theme = false;
    rig.app.ui_theme.clear();
    rig.app.save_config();
    rig.app.show_settings = true;
    rig.app.sett_filter = "theme".into();
    rig.settle();
    rig.click("reload");
    rig
}

/// The chosen theme id, which must also be the saved one.
fn chosen(rig: &Rig) -> &str {
    assert_eq!(Config::load().ui_theme, rig.app.ui_theme, "saved");
    &rig.app.ui_theme
}

/// Assert that the closed dropdown that shows `label` is as large as a plain
/// one in the same theme.
fn has_plain_size(rig: &mut Rig, label: &str) {
    assert_eq!(rig.button(label).size(), rig.button("plain").size(), "{label}: the size of a plain dropdown");
}

#[test]
fn v4130_ui_theme_search_picks_the_original_theme() {
    let mut rig = settings_rig("v4130-pick");
    let status = rig.app.status.clone();
    let closed = rig.button("built-in");
    has_plain_size(&mut rig, "built-in");

    rig.click("built-in");
    assert_eq!(rig.listed(), ALL, "a click opens the search box above every theme");
    assert!(rig.ctx.text_edit_focused(), "the search box has the keyboard");

    // Typing narrows; neither that nor Enter applies a theme. Escape cancels.
    rig.type_text("NIGHT");
    assert_eq!(rig.listed(), ["NIGHT", "night-blue", "night-red"]);
    rig.key(Key::Enter, None);
    assert_eq!(rig.listed(), ["NIGHT", "night-blue", "night-red"], "Enter picks nothing");
    assert_eq!((chosen(&rig), theme::active_id()), ("", None), "nothing was applied");
    rig.key(Key::Escape, None);
    assert!(rig.list.is_empty(), "Escape closes the list: {:?}", rig.listed());
    assert!(rig.app.show_settings, "and not Settings");
    assert!(!rig.ctx.text_edit_focused(), "and gives the keyboard back");
    assert_eq!((chosen(&rig), theme::active_id()), ("", None));
    assert_eq!((&rig.app.status, rig.app.sett_filter.as_str()), (&status, "theme"));
    assert_eq!(rig.button("built-in"), closed, "closed, it keeps its place and size");

    // The next opening starts clean. The one row found is the last theme.
    rig.click("built-in");
    assert_eq!(rig.listed(), ALL, "no search left from the last time");
    assert!(rig.ctx.text_edit_focused(), "the search box has the keyboard");
    rig.type_text("RED");
    assert_eq!(rig.listed(), ["RED", "night-red"]);
    rig.click("night-red");
    assert!(rig.list.is_empty(), "a pick closes the list");
    assert_eq!((chosen(&rig), theme::active_id().as_deref()), ("night-red", Some("night-red")));
    assert_eq!(rig.ctx.global_style().spacing.item_spacing, egui::vec2(2.0, 2.0), "the window wears it");
    assert_eq!(rig.app.status, "ui theme: night-red");
    has_plain_size(&mut rig, "night-red");

    // Back to the built-in look by its label, which is saved as the empty id.
    rig.click("night-red");
    rig.type_text("BUILT");
    assert_eq!(rig.listed(), ["BUILT", "built-in"]);
    rig.click("built-in");
    assert_eq!((chosen(&rig), theme::active_id()), ("", None));
    assert_eq!(rig.app.status, "ui theme: built-in");
    assert_eq!(rig.button("built-in"), closed);
}

/// A rejected theme stays in the list, so that picking it shows its error.
#[test]
fn v4130_ui_theme_search_finds_a_rejected_theme() {
    let mut rig = settings_rig("v4130-rejected");
    rig.click("built-in");
    rig.type_text("Q");
    assert_eq!(rig.listed(), ["Q", "no matches"]);
    rig.key(Key::Backspace, None);
    assert_eq!(rig.listed(), ALL, "an empty search lists every theme again");
    rig.type_text("BROK");
    rig.click("broken");
    assert_eq!((chosen(&rig), theme::active_id()), ("broken", None), "the built-in look stays");
    assert!(rig.app.status.contains("broken.theme.jsonc:1:"), "its error: {}", rig.app.status);
    has_plain_size(&mut rig, "broken");
}
