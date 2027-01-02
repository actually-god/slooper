//! v4100 (card t_ec10bd84): the track dropdown of the drum machine has the
//! shared search box. The pins drive the window through `ui_root`, with the
//! app's own key handling.
use super::v3190_preset_load_search_pins::Rig;
use super::*;

/// Names of tracks 1 to 5. "KIT" matches the second and the last two, which
/// share a name.
const NAMES: [Option<&str>; 5] = [Some("Bass"), Some("Old kit"), None, Some("Kit"), Some("Kit")];
const ALL: [&str; 6] = ["search", "Bass", "Old kit", "Track 3", "Kit", "Kit"];

/// The drum machine on track 2. The first pad of each kit is named after its
/// track, so the grid shows whose kit it edits.
fn rig(tag: &str) -> Rig {
    let mut rig = Rig::new(tag);
    let app = &mut rig.app;
    app.n_tracks = NAMES.len();
    for (t, name) in NAMES.iter().enumerate() {
        app.arr.tracks[t].name = name.map(Into::into);
        app.kit_mut(t)[0].name = pad(t);
    }
    app.drum.track = 1;
    app.show_drums = true;
    app.save_config();
    rig.settle();
    rig
}

fn pad(track: usize) -> String {
    format!("pad-of-{}", track + 1)
}

/// The track being edited, which must also be the saved one and the one
/// whose pads the grid shows.
fn track(rig: &Rig) -> usize {
    let t = rig.app.drum.track;
    assert_eq!(Config::load().drum.expect("saved drums").track as usize, t, "saved");
    let shown: Vec<&str> = rig.texts.iter().map(|(s, _)| s.as_str()).filter(|s| s.starts_with("pad-of-")).collect();
    assert_eq!(shown, [pad(t)], "the grid shows the kit of that track");
    t
}

#[test]
fn v4100_drum_track_search_switches_to_the_kit_of_the_picked_track() {
    let mut rig = rig("v4100-pick");
    let (kits, status) = (rig.app.kits_for_save(), rig.app.status.clone());
    assert_eq!(track(&rig), 1);
    let closed = rig.button("Old kit");
    assert_eq!(closed.size(), rig.button("plain").size(), "the size of a plain dropdown");
    rig.click("Old kit");
    assert_eq!(rig.listed(), ALL, "a click opens the search box above every track");
    assert!(rig.ctx.text_edit_focused(), "the search box has the keyboard");

    // Typing narrows, in any letter case, and picks nothing. Escape cancels.
    rig.type_text("KIT");
    let hits = ["KIT", "Old kit", "Kit", "Kit"];
    assert_eq!(rig.listed(), hits);
    rig.key(egui::Key::Enter, None);
    assert_eq!(rig.listed(), hits, "Enter picks nothing");
    rig.key(egui::Key::Escape, None);
    assert!(rig.list.is_empty(), "Escape closes the list: {:?}", rig.listed());
    assert!(!rig.ctx.text_edit_focused(), "and gives the keyboard back");
    assert!(rig.app.show_drums, "the drum machine stays open");
    assert_eq!((track(&rig), &rig.app.status), (1, &status), "nothing was picked");
    assert_eq!(rig.button("Old kit"), closed, "the closed dropdown keeps its place and size");

    // The next opening starts clean. Of two tracks with one name, the clicked
    // one is picked.
    rig.click("Old kit");
    assert_eq!(rig.listed(), ALL, "no search left from the last time");
    assert!(rig.ctx.text_edit_focused(), "the search box has the keyboard");
    rig.type_text("KIT");
    rig.click("Kit"); // the lower one
    assert!(rig.list.is_empty(), "a pick closes the list");
    assert_eq!(track(&rig), 4);
    assert_eq!(rig.app.status, "drums: editing Kit\u{2019}s kit");
    assert_eq!(rig.button("Kit"), closed, "closed, it keeps its place and size");

    // A track without a name is found by its number.
    rig.click("Kit");
    rig.type_text("TRACK");
    assert_eq!(rig.listed(), ["TRACK", "Track 3"]);
    rig.click("Track 3");
    assert_eq!(track(&rig), 2);
    assert_eq!(rig.button("T3"), closed);
    assert_eq!(rig.app.kits_for_save(), kits, "no kit changed");
}

/// A row cuts a long name, the search still looks at all of it.
#[test]
fn v4100_drum_track_search_looks_at_the_whole_name() {
    let mut rig = rig("v4100-long");
    let name = format!("{} zebra", "Percussion ".repeat(6).trim_end());
    rig.app.arr.tracks[0].name = Some(name.as_str().into());
    rig.settle();
    rig.click("Old kit");
    let row = rig.listed()[1].to_string();
    assert!(row.starts_with("Percussion") && !row.contains("zebra"), "the row is cut: {row}");
    rig.type_text("ZEBRA");
    assert_eq!(rig.listed(), ["ZEBRA", row.as_str()]);
    rig.click(&row);
    assert_eq!(track(&rig), 0);

    rig.click("Percuss\u{2026}");
    rig.type_text("QQ");
    assert_eq!(rig.listed(), ["QQ", "no matches"]);
    rig.key(egui::Key::Escape, None);
    assert_eq!(track(&rig), 0);
}
