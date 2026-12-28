#![cfg(test)]
//! t_07f9fdee: whole-header secondary-click routing in real UI frames.

use super::*;
use super::tests::{click_pt, frame, label_center, rmb};

#[test]
fn v1242_blank_header_labels_and_buttons_open_dock_corners() {
    let mut app = headless_app("v1242header");
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![]);
    let bar = egui::containers::panel::PanelState::load(&ctx, egui::Id::new("topbar"))
        .expect("painted top panel").outer_rect;
    let blank = egui::pos2(bar.right() - 2.0, bar.top() + 2.0); // outer frame margin
    for kind in ["blank margin", "slooper · untitled", "METRO", "Windows"] {
        let point = if kind == "blank margin" { blank } else {
            label_center(&mut app, &ctx, kind).unwrap_or_else(|| panic!("{kind} painted"))
        };
        assert!(bar.contains(point), "{kind} lies inside the top panel");
        let metro_before = app.metro_on;
        rmb(&mut app, &ctx, point);
        assert!(label_center(&mut app, &ctx, "dock corners").is_some(), "{kind} must open the dock corner menu");
        assert_eq!(app.metro_on, metro_before, "secondary click must not toggle METRO");
        // v1255: this menu now carries the Windows entries too.
        assert!(label_center(&mut app, &ctx, "layout templates").is_some(), "{kind} menu lists the Windows entries");
        frame(&mut app, &ctx, vec![egui::Event::Key {
            key: egui::Key::Escape, physical_key: None, pressed: true,
            repeat: false, modifiers: egui::Modifiers::NONE,
        }, egui::Event::Key {
            key: egui::Key::Escape, physical_key: None, pressed: false,
            repeat: false, modifiers: egui::Modifiers::NONE,
        }]);
        assert!(label_center(&mut app, &ctx, "dock corners").is_none(), "Escape dismisses the popup");
    }
    let metro = label_center(&mut app, &ctx, "METRO").expect("METRO button");
    let before = app.metro_on;
    click_pt(&mut app, &ctx, metro);
    assert_ne!(app.metro_on, before, "primary click still toggles METRO");
    assert!(label_center(&mut app, &ctx, "dock corners").is_none());
}

#[test]
fn v1242_bpm_keeps_its_automation_menu() {
    let mut app = headless_app("v1242bpm");
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, vec![]);
    let bpm = app.bpm_rect.expect("painted tempo input").center();
    rmb(&mut app, &ctx, bpm);
    assert!(label_center(&mut app, &ctx, "Create automation clip").is_some());
    assert!(label_center(&mut app, &ctx, "dock corners").is_none());
}

#[test]
fn v1242_windows_button_has_layout_actions_but_no_corner_picks() {
    let mut app = headless_app("v1242windows");
    let ctx = egui::Context::default();
    let windows = label_center(&mut app, &ctx, "Windows").expect("Windows button");
    click_pt(&mut app, &ctx, windows);
    assert!(label_center(&mut app, &ctx, "layout templates").is_some());
    assert!(label_center(&mut app, &ctx, "dock corners").is_none());
}

#[test]
fn v1242_corner_surface_completeness_audit() {
    let src = include_str!("../ui.rs").split_once("\nmod tests {").unwrap().0;
    for retired in ["corner_map_pass", "corner_chip_covered", "dock-corner-map", "CORNER_INITIAL"] {
        assert!(!src.contains(retired), "remove the retired canvas route: {retired}");
    }
    let top_bar = src.split_once("fn top_bar(").unwrap().1
        .split_once("fn follow_playhead_button(").unwrap().0;
    let (controls, popup) = top_bar.split_once("egui::Popup::menu(&bar)").expect("header popup");
    assert!(!controls.contains("corner_toggle("), "no corner picks in inline controls or Windows");
    assert_eq!(popup.matches("corner_toggle(ui, app, corner)").count(), 1);
    assert_eq!(src.matches("corner_toggle(").count(), 2, "one renderer and one caller");
}
