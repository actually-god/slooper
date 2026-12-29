// v2060 (card t_29ba3c50): the app's one history holds project snapshots and
// edits to things outside them. No shipped control records an edit yet, so
// these pins record track-volume edits themselves and drive the real keys.

use super::tests::{frame_keys, moved, v377_combo, v377_press, v377_rig};
use super::*;

fn v2060_apply(app: &mut App, s: crate::history::Scope, v: &u8) -> crate::history::Applied {
    let crate::history::Place::Mixer(crate::history::Bus::Track(t)) = s.place else {
        panic!("wrong scope {s:?}")
    };
    app.set_trk_vol(t, *v);
    crate::history::Applied::Done
}

fn v2060_set_vol(app: &mut App, v: u8) {
    use crate::history::{Bus, Place, Scope};
    let old = app.trk_vol[0];
    app.set_trk_vol(0, v);
    app.hist.record(
        Scope { place: Place::Mixer(Bus::Track(0)), item: 0 },
        "track 1 volume",
        old,
        v,
        v2060_apply,
    );
}

#[test]
fn v2060_ctrl_z_walks_clips_and_edits_in_time_order() {
    let (mut app, ctx, _c) = v377_rig("v2060order");
    let vol0 = app.trk_vol[0];
    v2060_set_vol(&mut app, 40);
    frame_keys(&mut app, &ctx, vec![]);
    app.select_one((0, 0, 0));
    v377_press(&mut app, &ctx, egui::Key::Delete);
    v2060_set_vol(&mut app, 70);
    frame_keys(&mut app, &ctx, vec![]);
    let now = |app: &App| (app.arr.tracks[0].lanes[0].clips.len(), app.trk_vol[0]);
    assert_eq!((now(&app), app.hist.undo_len()), ((0, 70), 3));
    for want in [(0, 40), (1, 40), (1, vol0)] {
        v377_combo(&mut app, &ctx, egui::Key::Z, false);
        assert_eq!(now(&app), want, "{}", app.status);
        assert!(app.status.starts_with("undo"), "{}", app.status);
    }
    assert!(app.status.contains("track 1 volume"), "the echo names the edit: {}", app.status);
    assert!(app.undo_unavailable() && !app.redo_unavailable());
    for want in [(1, 40), (0, 40), (0, 70)] {
        v377_combo(&mut app, &ctx, egui::Key::Z, true);
        assert_eq!(now(&app), want, "{}", app.status);
    }
    assert!(app.redo_unavailable());
}

#[test]
fn v2060_recorded_drag_is_one_step_and_asset_removal_clears_it() {
    let (mut app, ctx, _c) = v377_rig("v2060drag");
    let vol0 = app.trk_vol[0];
    let at = egui::pos2(700.0, 300.0);
    let button = |pressed| egui::Event::PointerButton {
        pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default(),
    };
    frame_keys(&mut app, &ctx, vec![moved(at), button(true)]);
    for v in [50, 60, 70] {
        v2060_set_vol(&mut app, v);
        frame_keys(&mut app, &ctx, vec![]);
    }
    assert_eq!(app.hist.undo_len(), 0, "no entry while the button is held");
    assert!(!app.undo_unavailable(), "but the toolbar's Undo already offers it");
    frame_keys(&mut app, &ctx, vec![button(false)]);
    frame_keys(&mut app, &ctx, vec![]);
    assert_eq!(app.hist.undo_len(), 1, "the whole drag is one step");
    v377_combo(&mut app, &ctx, egui::Key::Z, false);
    assert_eq!(app.trk_vol[0], vol0);
    v2060_set_vol(&mut app, 90);
    app.remove_asset_at(0);
    frame_keys(&mut app, &ctx, vec![]);
    assert_eq!((app.hist.undo_len(), app.hist.redo_len()), (0, 0), "every kind of entry is cleared");
}
