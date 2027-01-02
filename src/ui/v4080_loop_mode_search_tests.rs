//! v4080 (card t_8de6f067): the loop mode dropdown of the grid toolbar has the
//! shared search box. The pins drive the toolbar through `ui_root`, with the
//! app's own key handling.
use super::v3190_preset_load_search_pins::Rig;
use super::*;

/// The open list with an empty search.
const ALL: [&str; 4] = ["search", LOOP_MODES[0], LOOP_MODES[1], LOOP_MODES[2]];

/// A looping arranger in mode 1, with a marked area that is not the clip.
fn rig(tag: &str) -> Rig {
    let mut rig = Rig::new(tag);
    let app = &mut rig.app;
    (app.loop_tl, app.loop_mode) = (true, 1);
    app.loop_area = (12_000, 30_000);
    let id = app.assets.len() as u32;
    let (file, pcm) = (std::path::PathBuf::new(), vec![0.25; 96_000].into());
    app.assets.push(crate::assets::Asset::audio(id, "clip".into(), file, pcm, false));
    app.arr.insert(0, 0, Clip::new(id, 48_000));
    app.save_config();
    rig.settle();
    rig
}

/// The mode in use, which must also be the saved one, and the loop it gives.
fn mode(rig: &Rig) -> (usize, (u64, u64)) {
    assert_eq!(Config::load().loop_mode, rig.app.loop_mode, "saved");
    (rig.app.loop_mode, rig.app.loop_region_eff())
}

#[test]
fn v4080_loop_mode_search_picks_the_original_mode() {
    let mut rig = rig("v4080");
    let (shown, before) = (LOOP_MODES[1], mode(&rig));
    let closed = rig.button(shown);
    let status = rig.app.status.clone();
    rig.click(shown);
    assert_eq!(rig.listed(), ALL, "a click opens the search box above every mode");
    assert!(rig.ctx.text_edit_focused(), "the search box has the keyboard");

    // Typing narrows, in any letter case, and picks nothing.
    rig.type_text("ONG");
    let hits = ["ONG", LOOP_MODES[1], LOOP_MODES[2]];
    assert_eq!(rig.listed(), hits);
    rig.key(egui::Key::Enter, None);
    assert_eq!(rig.listed(), hits, "Enter picks nothing");
    rig.key(egui::Key::Space, Some(" "));
    assert!(!rig.app.backend.engine.transport_on(), "Space types a space");
    rig.key(egui::Key::Escape, None);
    assert!(rig.list.is_empty(), "Escape closes the list: {:?}", rig.listed());
    assert!(!rig.ctx.text_edit_focused(), "and gives the keyboard back");
    assert_eq!((mode(&rig), &rig.app.status), (before, &status), "nothing was picked");
    assert_eq!(rig.button(shown), closed, "the closed dropdown keeps its place and size");

    // The next opening starts clean. The second match is still the third mode.
    rig.click(shown);
    assert_eq!(rig.listed(), ALL, "no search left from the last time");
    assert!(rig.ctx.text_edit_focused(), "the search box has the keyboard");
    rig.type_text("ong");
    rig.click(LOOP_MODES[2]);
    assert!(rig.list.is_empty(), "a pick closes the list");
    assert_eq!(mode(&rig).0, 2);
    assert_eq!(rig.app.status, "loop mode: whole song");
    assert_eq!(rig.button(LOOP_MODES[2]).left_top(), closed.left_top(), "it stays in its place");

    // One match: the first mode, which loops the marked area.
    rig.click(LOOP_MODES[2]);
    rig.type_text("AREA");
    assert_eq!(rig.listed(), ["AREA", LOOP_MODES[0]]);
    rig.click(LOOP_MODES[0]);
    assert_eq!(mode(&rig), (0, (12_000, 30_000)));
    assert_eq!(rig.app.status, "loop mode: area");
    let area = rig.button(LOOP_MODES[0]);
    assert_eq!(area.left_top(), closed.left_top());
    assert_eq!(area.size(), rig.button("plain").size(), "with a short name, the size of a plain dropdown");
}

/// The loop checkbox still turns the dropdown off with it.
#[test]
fn v4080_loop_mode_dropdown_stays_off_without_the_loop() {
    let mut rig = rig("v4080off");
    rig.click("loop");
    assert!(!rig.app.loop_tl, "a click on the checkbox ends the loop");
    rig.click(LOOP_MODES[1]);
    assert!(rig.list.is_empty() && !rig.ctx.text_edit_focused(), "{:?}", rig.listed());
    rig.click("loop");
    rig.click(LOOP_MODES[1]);
    assert_eq!(rig.listed(), ALL);
}
