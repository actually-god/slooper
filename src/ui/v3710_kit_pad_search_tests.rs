//! v3710 (card t_2c186025): the sound dropdown of a drum kit pad has the shared
//! search box. The pins drive the synth window through `ui_root`, with the
//! app's own key handling.
use super::v3190_preset_load_search_pins::Rig;
use super::*;

/// Name and file of each sound, in rack order. "ROOM" matches the last two,
/// which share a name.
const SOUNDS: [(&str, &str); 4] = [
    ("Clap-Dry", "/kits/a/Clap-Dry.wav"),
    ("Hat-Shut", "/kits/a/Hat-Shut.wav"),
    ("Snare-Room", "/kits/a/Snare-Room.wav"),
    ("Snare-Room", "/kits/b/Snare-Room.wav"),
];
const ALL: [&str; 6] = ["search", "(silent)", "Clap-Dry", "Hat-Shut", "Snare-Room", "Snare-Room"];

/// The kit of track 1: pad 1 plays "Clap-Dry", pad 2 "Hat-Shut".
fn kit_rig(tag: &str) -> Rig {
    let mut rig = Rig::synth(tag, "piano");
    rig.app.assets.clear();
    for (name, path) in SOUNDS {
        rig.app.mcp05_test_add_audio_asset(name, path.into());
    }
    for (pad, (_, path)) in rig.app.kit_mut(0).iter_mut().zip(SOUNDS).take(2) {
        pad.asset_path = path.into();
    }
    // The width the pad's dropdown has had since v252.
    rig.plain = 110.0;
    rig.settle();
    rig
}

#[test]
fn v3710_kit_pad_search_picks_the_original_sound_for_that_pad() {
    if !fx::rustc_available() {
        return;
    }
    let mut rig = kit_rig("v3710-pick");
    let mut want = rig.app.kits_for_save();
    let status = rig.app.status.clone();
    let closed = rig.button("Hat-Shut");
    assert_eq!(closed.size(), rig.button("plain").size(), "the size of a plain dropdown");

    rig.click("Hat-Shut");
    assert_eq!(rig.listed(), ALL, "a click opens the search box above every sound");
    assert!(rig.ctx.text_edit_focused(), "the search box has the keyboard");

    // Typing narrows; neither that nor Enter assigns anything. Escape cancels.
    rig.type_text("ROOM");
    assert_eq!(rig.listed(), ["ROOM", "Snare-Room", "Snare-Room"]);
    rig.key(egui::Key::Enter, None);
    assert_eq!(rig.listed(), ["ROOM", "Snare-Room", "Snare-Room"], "Enter picks nothing");
    rig.key(egui::Key::Escape, None);
    assert!(rig.list.is_empty(), "Escape closes the list: {:?}", rig.listed());
    assert!(!rig.ctx.text_edit_focused(), "and gives the keyboard back");
    assert_eq!(rig.app.kits_for_save(), want, "nothing was assigned");
    assert_eq!(rig.app.status, status, "nothing was assigned");
    assert_eq!(rig.button("Hat-Shut"), closed, "the window stays, the dropdown keeps its place and size");

    // The next opening starts clean. Of two sounds with one name, the clicked
    // one is assigned, to this pad alone.
    rig.click("Hat-Shut");
    assert_eq!(rig.listed(), ALL, "no search left from the last time");
    assert!(rig.ctx.text_edit_focused(), "the search box has the keyboard");
    rig.type_text("ROOM");
    rig.click("Snare-Room"); // the lower one
    assert!(rig.list.is_empty(), "a pick closes the list");
    want[0][1].asset = SOUNDS[3].1.into();
    assert_eq!(rig.app.kits_for_save(), want, "{}", rig.app.status);
    assert_eq!(rig.app.status, "drum kit: pad 2 \u{b7} sample \u{201c}Snare-Room\u{201d}");
    assert_eq!(rig.button("Snare-Room"), closed, "closed, it keeps its place and size");
}

#[test]
fn v3710_kit_pad_search_finds_silent_and_says_when_nothing_matches() {
    if !fx::rustc_available() {
        return;
    }
    let mut rig = kit_rig("v3710-silent");
    let mut want = rig.app.kits_for_save();
    rig.click("Clap-Dry");
    rig.type_text("QQ");
    assert_eq!(rig.listed(), ["QQ", "no matches"]);
    rig.key(egui::Key::Escape, None);
    assert_eq!(rig.app.kits_for_save(), want);

    rig.click("Clap-Dry");
    rig.type_text("SIL");
    assert_eq!(rig.listed(), ["SIL", "(silent)"]);
    rig.click("(silent)");
    want[0][0].asset.clear();
    assert_eq!(rig.app.kits_for_save(), want, "only pad 1 is silent: {}", rig.app.status);

    // Another pad's list has no search left from this one.
    rig.click("Hat-Shut");
    assert_eq!(rig.listed(), ALL);
}
