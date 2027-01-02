//! v4120 (card t_29281b76): the quantize dropdown of the grid toolbar has the
//! shared search box. The pins drive the toolbar through `ui_root`, with the
//! app's own key handling.
use super::v3190_preset_load_search_pins::Rig;
use super::*;
use egui::Key;

/// The row under the list that adds a fraction.
const ENTRY: [&str; 4] = ["1", "/", "N", "save"];

/// An arranger that quantizes to triplets and snaps to quarter notes, over
/// these saved fractions, with one selected clip that is on neither grid.
fn rig(tag: &str, saved: Vec<u32>) -> Rig {
    let mut rig = Rig::new(tag);
    let app = &mut rig.app;
    (app.q_sub, app.q_custom) = (2, None);
    (app.snap_on, app.snap_sub, app.snap_custom) = (true, 0, None);
    app.snap_custom_presets = saved;
    let id = app.assets.len() as u32;
    let (file, pcm) = (std::path::PathBuf::new(), vec![0.25; 96_000].into());
    app.assets.push(crate::assets::Asset::audio(id, "clip".into(), file, pcm, false));
    app.arr.insert(0, 0, Clip::new(id, 48_123));
    app.select_one((0, 0, 0));
    app.save_config();
    rig.settle();
    rig
}

/// What the open list shows: the search, these rows, the entry row.
fn list_of(search: &str, rows: &[&str]) -> Vec<String> {
    let all = std::iter::once(&search).chain(rows).chain(&ENTRY);
    all.map(|s| s.to_string()).collect()
}

/// The quantize choice, which must also be the saved one.
fn grid(rig: &Rig) -> (usize, Option<u32>) {
    let (sub, custom, saved) = (rig.app.q_sub, rig.app.q_custom, Config::load());
    assert_eq!((saved.q_sub, saved.q_custom), (SUBDIVISIONS[sub].0, custom), "saved");
    (sub, custom)
}

/// Assert that the clip, the selection and the other grids are as `rig` set
/// them.
fn rest_is_untouched(rig: &Rig) {
    let app = &rig.app;
    let clips: Vec<u64> = app.arr.tracks[0].lanes[0].clips.iter().map(|c| c.pos).collect();
    assert_eq!((clips, &app.sel_clips), (vec![48_123], &vec![(0, 0, 0)]), "the clip");
    assert_eq!((app.snap_on, app.snap_sub, app.snap_custom), (true, 0, None), "the snap grid");
    assert_eq!(app.auto_snap_custom, None, "the automation grid");
}

#[test]
fn v4120_quantize_search_picks_the_original_row() {
    let mut rig = rig("v4120", vec![5, 7, 9]);
    let names = SUBDIVISIONS.map(|s| s.1);
    let saved = ["1/5", "\u{d7}", "1/7", "\u{d7}", "1/9", "\u{d7}"];
    let full = list_of("search", &[&names[..], &saved[..]].concat());
    let status = rig.app.status.clone();
    let closed = rig.button("triplet");
    assert_eq!(closed.size(), rig.button("plain").size(), "closed, it has the size of a plain dropdown");

    rig.click("triplet");
    assert_eq!(rig.listed(), full, "a click opens the search box above every option");
    assert!(rig.ctx.text_edit_focused(), "the search box has the keyboard");

    // Typing narrows, in any letter case, and picks nothing. The selected clip
    // gets none of the keys.
    rig.type_text("TRIP");
    let hits = list_of("TRIP", &["triplet", "triplet eighths"]);
    assert_eq!(rig.listed(), hits);
    for (key, text) in [(Key::Enter, None), (Key::ArrowRight, None), (Key::Delete, None), (Key::Space, Some(" "))] {
        rig.key(key, text);
        assert_eq!(rig.listed()[1..], hits[1..], "{key:?}");
    }
    assert!(!rig.app.backend.engine.transport_on(), "Space types a space");
    rig.key(Key::Escape, None);
    assert!(rig.list.is_empty(), "Escape closes the list: {:?}", rig.listed());
    assert!(!rig.ctx.text_edit_focused(), "and gives the keyboard back");
    assert_eq!((grid(&rig), &rig.app.status), ((2, None), &status), "nothing was picked");
    rest_is_untouched(&rig);
    assert_eq!(rig.button("triplet"), closed, "the closed dropdown keeps its place and size");

    // The next opening starts clean. The one match is the original option.
    rig.click("triplet");
    assert_eq!(rig.listed(), full, "no search left from the last time");
    assert!(rig.ctx.text_edit_focused(), "the search box has the keyboard");
    rig.type_text("eighths");
    assert_eq!(rig.listed(), list_of("eighths", &["triplet eighths"]));
    rig.click("triplet eighths");
    assert!(rig.list.is_empty(), "a pick closes the list");
    assert_eq!(grid(&rig), (4, None));
    assert!(rig.app.status.starts_with("quantize grid: triplet eighths"), "{}", rig.app.status);

    // A saved fraction is found by its name too, and becomes the grid.
    rig.click("triplet eighths");
    rig.type_text("1/7");
    assert_eq!(rig.listed(), list_of("1/7", &["1/7", "\u{d7}"]));
    rig.pick(1);
    assert_eq!((grid(&rig), rig.app.q_denom()), ((4, Some(7)), 7));
    assert!(rig.app.status.starts_with("quantize grid: 1/7"), "{}", rig.app.status);
    rest_is_untouched(&rig);
}

/// A pick only sets the grid. Notes move when **Quantize notes** is clicked.
#[test]
fn v4120_quantize_search_moves_notes_only_on_the_button() {
    let mut rig = rig("v4120roll", vec![]);
    rig.app.roll_open_or_retarget(None);
    let roll = rig.app.piano_roll.as_mut().unwrap();
    let (ch, note, vel, press, start, len, bend) = (0, 60, 100, 0, 130, 100, None);
    roll.pat.notes = vec![crate::midipat::Note { ch, note, vel, press, start, len, bend }];
    rig.settle();
    let notes = |rig: &Rig| -> Vec<(u32, u32)> {
        rig.app.piano_roll.as_ref().unwrap().pat.notes.iter().map(|n| (n.start, n.len)).collect()
    };
    rig.click("triplet");
    rig.type_text("SIXTEENTH");
    assert_eq!(rig.listed(), list_of("SIXTEENTH", &["sixteenth note"]));
    assert_eq!(notes(&rig), [(130, 100)], "typing moves no note");
    rig.click("sixteenth note");
    assert_eq!((grid(&rig), notes(&rig)), ((3, None), vec![(130, 100)]), "nor does the pick");
    rig.click_icon("Quantize notes");
    assert_eq!(notes(&rig), [(120, 120)], "the button quantizes to the picked grid");
    assert_eq!(rig.app.status, "quantized 1 note(s) to sixteenth note");
}

/// The list keeps its other tools: delete a saved fraction, add one.
#[test]
fn v4120_quantize_search_keeps_delete_and_add() {
    let last = 99 + crate::config::SNAP_CUSTOM_CAP as u32;
    let mut rig = rig("v4120edit", (100..=last).collect());
    rig.click("triplet");
    let listed = rig.listed();
    assert_eq!(listed[..2], ["search", SUBDIVISIONS[0].1], "the longest list");
    assert_eq!(listed[listed.len() - 4..], ENTRY, "the entry row is in view");
    rig.type_text("1/101");
    assert_eq!(rig.listed(), list_of("1/101", &["1/101", "\u{d7}"]));
    rig.pick(2);
    let mut want: Vec<u32> = (100..=last).filter(|n| *n != 101).collect();
    assert_eq!(rig.app.snap_custom_presets, want, "only the row's own fraction is deleted");
    assert_eq!(grid(&rig), (2, None));
    rig.key(Key::Escape, None);

    // Digits go to the field that was clicked, and Enter there saves.
    rig.click("triplet");
    let n = rig.listed().iter().position(|t| *t == "N").expect("the 1/N field");
    rig.pick(n);
    rig.type_text("11");
    assert_eq!(rig.app.snap_draft, "11");
    assert_eq!(rig.listed()[0], "search", "the search stays empty");
    rig.key(Key::Enter, None);
    want.insert(0, 11);
    assert_eq!(rig.app.snap_custom_presets, want);
    assert_eq!((grid(&rig), rig.app.snap_custom), ((2, Some(11)), None));
}
