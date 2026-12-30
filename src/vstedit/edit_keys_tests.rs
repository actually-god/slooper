// v2380 (card t_836a1f21): the parts of the edit keys both editor hosts share.

use super::*;

const Z: Combo = Combo { key: Key::Z, ctrl: true, shift: false };

fn drain() -> Vec<MidiAction> {
    std::iter::from_fn(next).collect()
}

#[test]
fn v2380_only_published_combos_are_taken() {
    let mut table = [None; 10];
    table[3] = Some((Z, MidiAction::Undo));
    publish(table);
    assert_eq!(action_for(Z), Some(MidiAction::Undo));
    assert_eq!(action_for(Combo { shift: true, ..Z }), None);
    assert_eq!(action_for(Combo { ctrl: false, ..Z }), None);
    publish([None; 10]);
    assert_eq!(action_for(Z), None);
}

#[test]
fn v2380_keys_wait_for_the_knob_turned_before_them() {
    drain();
    pressed(7, MidiAction::Undo, false);
    pressed(7, MidiAction::Redo, false);
    pressed(8, MidiAction::CopyClips, false);
    deliver(7, |_| false);
    assert_eq!(drain(), [], "the plugin may not have read the mouse yet");
    std::thread::sleep(CATCH_UP);
    deliver(7, |_| true);
    assert_eq!(drain(), [], "an edit is still open");
    deliver(7, |_| false);
    assert_eq!(drain(), [MidiAction::Undo, MidiAction::Redo], "in order, this window's only");
    forget(8);
    deliver(8, |_| false);
    assert_eq!(drain(), [], "its window closed");
}

#[test]
fn v2380_a_held_key_repeats_undo_and_redo_only() {
    drain();
    for a in [MidiAction::Undo, MidiAction::Redo, MidiAction::CopyClips, MidiAction::CutClips, MidiAction::PasteClips] {
        pressed(9, a, true);
    }
    std::thread::sleep(CATCH_UP);
    deliver(9, |_| false);
    assert_eq!(drain(), [MidiAction::Undo, MidiAction::Redo]);
}

#[test]
fn v2380_clipboard_keys_count_as_in_the_main_window() {
    let c = |key, ctrl, shift| Combo { key, ctrl, shift };
    assert_eq!(Combo::of_press(Key::Copy, false, false), c(Key::C, true, false));
    assert_eq!(Combo::of_press(Key::Cut, false, false), c(Key::X, true, false));
    assert_eq!(Combo::of_press(Key::Paste, false, false), c(Key::V, true, false));
    let ctrl_insert = if cfg!(windows) { c(Key::C, true, false) } else { c(Key::Insert, true, false) };
    assert_eq!(Combo::of_press(Key::Insert, true, false), ctrl_insert);
    let shift_insert = if cfg!(windows) { c(Key::V, true, false) } else { c(Key::Insert, false, true) };
    assert_eq!(Combo::of_press(Key::Insert, false, true), shift_insert);
    assert_eq!(Combo::of_press(Key::Insert, false, false), c(Key::Insert, false, false));
}

#[test]
fn v2380_scan_codes_name_the_us_keys() {
    for (scan, key) in [
        (2, Key::Num1), (13, Key::Equals), (16, Key::Q), (27, Key::CloseBracket), (30, Key::A),
        (41, Key::Backtick), (43, Key::Backslash), (44, Key::Z), (46, Key::C), (53, Key::Slash),
    ] {
        assert_eq!(physical(scan), Some(key), "{scan}");
    }
    for scan in [0, 1, 14, 28, 29, 42, 54, 200] {
        assert_eq!(physical(scan), None, "{scan}");
    }
}
