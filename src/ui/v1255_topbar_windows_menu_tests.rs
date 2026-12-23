#![cfg(test)]
//! t_83ffa4e3 (v1255): the top-bar secondary-click menu carries the Windows
//! menu entries through the SAME renderer as the Windows button popup.

use super::*;
use super::tests::{click_pt, frame, galley_at, label_center, rmb};

/// The window toggles + layout actions the Windows popup lists (exact galley
/// texts) — the secondary-click menu must list the SAME rows.
const ENTRIES: [&str; 11] = [
    "asset rack",
    "mixer dock",
    "mixer follows tracks",
    "MIDI bindings",
    "MIDI monitor",
    "master out",
    "drum machine",
    "layout templates",
    "dock all windows",
    "float all windows",
    "reset window layout",
];

/// Two warm frames, then the blank outer-frame corner of the top bar (the
/// v1242 probe point — inside the bar, away from every control).
fn topbar_blank(app: &mut App, ctx: &egui::Context) -> egui::Pos2 {
    frame(app, ctx, vec![]);
    frame(app, ctx, vec![]);
    let bar = egui::containers::panel::PanelState::load(&ctx, egui::Id::new("topbar"))
        .expect("painted top panel")
        .outer_rect;
    egui::pos2(bar.right() - 2.0, bar.top() + 2.0)
}

#[test]
fn v1255_rmb_menu_lists_the_same_windows_entries() {
    let mut app = headless_app("v1255rmb");
    let ctx = egui::Context::default();
    let blank = topbar_blank(&mut app, &ctx);
    // Secondary click: the dock-corner section AND the Windows entries.
    rmb(&mut app, &ctx, blank);
    assert!(label_center(&mut app, &ctx, "dock corners").is_some());
    for e in ENTRIES {
        assert!(
            label_center(&mut app, &ctx, e).is_some(),
            "the secondary-click menu must list {e:?}"
        );
    }
    // A row in this menu drives the real state, and the menu stays open so
    // two windows can be toggled in one visit (v47).
    let drums = app.show_drums;
    let row = label_center(&mut app, &ctx, "drum machine").expect("drum row");
    click_pt(&mut app, &ctx, row);
    assert_ne!(app.show_drums, drums, "the menu row toggles the drum machine");
    assert!(label_center(&mut app, &ctx, "dock corners").is_some());
    app.show_drums = drums;
    frame(&mut app, &ctx, vec![]);
    // Escape dismisses the whole menu.
    frame(
        &mut app,
        &ctx,
        vec![
            egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    assert!(label_center(&mut app, &ctx, "dock corners").is_none());
    // The Windows button stays and still offers the SAME rows (law 6).
    let w = label_center(&mut app, &ctx, "Windows").expect("Windows button");
    click_pt(&mut app, &ctx, w);
    for e in ENTRIES {
        assert!(
            label_center(&mut app, &ctx, e).is_some(),
            "the Windows popup must list {e:?}"
        );
    }
    // ...and it still has NO corner picks (the v1242 split holds).
    assert!(label_center(&mut app, &ctx, "dock corners").is_none());
}

#[test]
fn v1255_layout_name_box_keeps_focus_in_the_rmb_menu() {
    let mut app = headless_app("v1255focus");
    let ctx = egui::Context::default();
    let blank = topbar_blank(&mut app, &ctx);
    rmb(&mut app, &ctx, blank);
    // The layout-name box is reachable INSIDE the secondary-click menu.
    let boxy =
        galley_at(&mut app, &ctx, "new layout name").expect("name box inside the RMB menu");
    click_pt(&mut app, &ctx, boxy.center());
    for c in "set".chars() {
        frame(&mut app, &ctx, vec![egui::Event::Text(c.to_string())]);
    }
    // The focus click did NOT dismiss the menu (CloseOnClickOutside).
    assert!(
        label_center(&mut app, &ctx, "dock corners").is_some(),
        "the menu survives the focus click"
    );
    assert_eq!(
        app.layout_name, "set",
        "typing lands in the box while the menu is open"
    );
    // Capturing through the box proves the text really committed.
    let cap = label_center(&mut app, &ctx, "capture").expect("capture button");
    click_pt(&mut app, &ctx, cap);
    frame(&mut app, &ctx, vec![]);
    assert_eq!(app.win_layouts.len(), 1);
    assert_eq!(app.win_layouts[0].name, "set");
}

#[test]
fn v1255_shared_renderer_completeness_audit() {
    let src = include_str!("../ui.rs");
    // ONE definition of the shared body.
    assert_eq!(
        src.matches("fn windows_menu_body(").count(),
        1,
        "one shared renderer"
    );
    // TWO active call sites (Windows button + top-bar menu); commented-out
    // lines never count (the W12e commented-out-call trap).
    let calls = src
        .lines()
        .filter(|l| {
            !l.trim_start().starts_with("//") && l.contains("windows_menu_body(ui, app)")
        })
        .count();
    assert_eq!(calls, 2, "both entry points call the shared renderer");
    // The rows live exactly once, inside the shared body.
    let body = src
        .split_once("fn windows_menu_body(")
        .unwrap()
        .1
        .split_once("\nfn ")
        .unwrap()
        .0
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    for row in [
        "dock all windows",
        "float all windows",
        "reset window layout",
        "layout templates",
        "new layout name",
    ] {
        assert_eq!(
            body.matches(row).count(),
            1,
            "row {row:?} lives once in the shared body"
        );
    }
    // Neither popup closure inlines the rows anymore.
    let windows_popup = src
        .split_once("egui::Popup::menu(&wresp)")
        .unwrap()
        .1
        .split_once("let mresp = ui.button")
        .unwrap()
        .0;
    assert!(windows_popup.contains("windows_menu_body(ui, app)"));
    assert!(
        !windows_popup.contains("dock all windows"),
        "no inline rows left in the Windows popup"
    );
    let rmb_popup = src
        .split_once("egui::Popup::menu(&bar)")
        .unwrap()
        .1
        .split_once("fn follow_playhead_button(")
        .unwrap()
        .0;
    assert!(rmb_popup.contains("windows_menu_body(ui, app)"));
    assert!(
        !rmb_popup.contains("dock all windows"),
        "no inline rows left in the RMB menu"
    );
}