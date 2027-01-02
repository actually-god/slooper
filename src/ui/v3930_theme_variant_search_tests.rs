//! v3930 (card t_a6846e59): the dark / light dropdown in Settings has the
//! shared search box. The pins drive the Settings window through `ui_root`,
//! with the app's own key handling.
use super::v3190_preset_load_search_pins::Rig;
use crate::config::Config;

const ALL: [&str; 3] = ["search", "dark", "light"];

/// Settings, filtered to the section with the theme row.
fn settings_rig(tag: &str) -> Rig {
    let mut rig = Rig::new(tag);
    rig.app.light_theme = false;
    rig.app.ui_theme.clear();
    rig.app.save_config();
    rig.app.show_settings = true;
    rig.app.sett_filter = "theme".into();
    rig.settle();
    rig
}

/// Whether the light variant is chosen, which must also be the saved choice.
fn light(rig: &Rig) -> bool {
    assert_eq!(Config::load().light_theme(), rig.app.light_theme, "saved");
    rig.app.light_theme
}

#[test]
fn v3930_theme_variant_search_picks_the_original_variant() {
    let mut rig = settings_rig("v3930-pick");
    let status = rig.app.status.clone();
    let closed = rig.button("dark");
    assert_eq!(closed.size(), rig.button("plain").size(), "closed, it has the size of a plain dropdown");

    rig.click("dark");
    assert_eq!(rig.listed(), ALL, "a click opens the search box above both variants");
    assert!(rig.ctx.text_edit_focused(), "the search box has the keyboard");

    // Typing narrows; neither that nor Enter applies a variant. Escape cancels.
    rig.type_text("LIG");
    assert_eq!(rig.listed(), ["LIG", "light"]);
    rig.key(egui::Key::Enter, None);
    assert_eq!(rig.listed(), ["LIG", "light"], "Enter picks nothing");
    assert!(!light(&rig) && rig.ctx.global_style().visuals.dark_mode, "nothing was applied");
    rig.key(egui::Key::Escape, None);
    assert!(rig.list.is_empty(), "Escape closes the list: {:?}", rig.listed());
    assert!(rig.app.show_settings, "and not Settings");
    assert!(!rig.ctx.text_edit_focused(), "and gives the keyboard back");
    assert!(!light(&rig));
    assert_eq!((&rig.app.status, rig.app.sett_filter.as_str()), (&status, "theme"));
    assert_eq!(rig.button("dark"), closed, "closed, it keeps its place and size");

    // The next opening starts clean. The first row found is the second variant.
    rig.click("dark");
    assert_eq!(rig.listed(), ALL, "no search left from the last time");
    assert!(rig.ctx.text_edit_focused(), "the search box has the keyboard");
    rig.type_text("LIG");
    rig.click("light");
    assert!(rig.list.is_empty(), "a pick closes the list");
    assert!(light(&rig) && !rig.ctx.global_style().visuals.dark_mode, "the window is light");
    assert_eq!(rig.button("light"), closed, "the closed dropdown stays as it was");

    // And back. A search without a match says so.
    rig.click("light");
    rig.type_text("Q");
    assert_eq!(rig.listed(), ["Q", "no matches"]);
    rig.key(egui::Key::Escape, None);
    assert!(light(&rig));
    rig.click("light");
    rig.type_text("DA");
    assert_eq!(rig.listed(), ["DA", "dark"]);
    rig.click("dark");
    assert!(!light(&rig) && rig.ctx.global_style().visuals.dark_mode, "the window is dark again");
    assert_eq!(rig.button("dark"), closed);
}

/// A custom theme fixes the variant: the dropdown shows it and does not open.
#[test]
fn v3930_a_theme_still_locks_the_variant_dropdown() {
    let mut rig = settings_rig("v3930-locked");
    let closed = rig.button("dark").size();
    rig.app.light_theme = true;
    rig.app.ui_theme = "minimal".into();
    rig.app.save_config();
    rig.settle();
    assert_eq!(crate::theme::active_id().as_deref(), Some("minimal"));
    rig.click("dark");
    assert!(rig.list.is_empty(), "locked, it opens no list: {:?}", rig.listed());
    assert!(!rig.ctx.text_edit_focused(), "and takes no keyboard");
    assert!(light(&rig), "the user's own variant is kept");

    // Back on the built-in look, the kept variant shows and the search works.
    rig.click("minimal");
    rig.click("built-in");
    assert_eq!(crate::theme::active_id(), None);
    assert_eq!(rig.button("light").size(), closed);
    rig.click("light");
    assert_eq!(rig.listed(), ALL);
    assert!(rig.ctx.text_edit_focused());
    rig.type_text("DA");
    rig.click("dark");
    assert!(!light(&rig));
}
