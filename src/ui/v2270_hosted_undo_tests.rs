// v2270 (card t_557e2632): Ctrl+Z covers the parameters of hosted plugins, in
// slooper's parameter window and in the plugin's own editor. How an edit is
// found inside a plugin window is pinned in `vstedit::knobs`.

use super::tests::{frame_keys, kit_probe, moved, v377_combo, v377_press, v377_rig, v74_host_entry, V74Host};
use super::*;
use crate::vsthost::StageEntry;
use crate::vstedit::knobs::{Gesture, NOTCH_REST};
use std::time::{Duration, Instant};

fn row(entry: Option<Arc<dyn StageEntry>>) -> ChainRow {
    ChainRow::Vst {
        bypass: false,
        sc_srcs: 0,
        path: "/v74".into(),
        kind: crate::vsthost::VstKind::V2,
        plugin_id: None,
        name: "v74host".into(),
        params: vec![0.25, 0.0, 0.0],
        entry,
        state: None,
        open_rx: None,
        program: None,
    }
}

fn rig(tag: &str) -> (App, egui::Context, Arc<V74Host>) {
    let (mut app, ctx, _) = v377_rig(tag);
    app.show_rack = false;
    let e = v74_host_entry();
    app.fx_rows[0].push(row(Some(e.clone())));
    app.hist.reset();
    for _ in 0..3 {
        frame_keys(&mut app, &ctx, vec![]);
    }
    (app, ctx, e)
}

fn undo(app: &mut App, ctx: &egui::Context) {
    v377_combo(app, ctx, egui::Key::Z, false);
}

fn redo(app: &mut App, ctx: &egui::Context) {
    v377_combo(app, ctx, egui::Key::Z, true);
}

fn saved(app: &App, k: usize) -> f32 {
    match &app.fx_rows[0][0] {
        ChainRow::Vst { params, .. } => params[k],
        _ => panic!("hosted row"),
    }
}

/// What the editor pump does when the user lets go of a knob.
fn turned(e: &V74Host, k: usize, new: f32, notch: bool, at: Instant) {
    let old = e.params().get(k);
    e.params().adopt(k, new);
    e.params().file_gesture(Gesture::new(vec![(k, old, new)], notch, at));
}

#[test]
fn v2270_hosted_parameter_window_drag_is_one_step() {
    let (mut app, ctx, e) = rig("v2270win");
    app.open_params_window(GuiTarget::Chain(0, 0));
    for _ in 0..4 {
        frame_keys(&mut app, &ctx, vec![]);
    }
    let at = kit_probe("V74hz").last().expect("the slider is painted").center();
    let press = |pos, pressed| egui::Event::PointerButton {
        pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default(),
    };
    frame_keys(&mut app, &ctx, vec![moved(at)]);
    frame_keys(&mut app, &ctx, vec![press(at, true)]);
    for dx in [15.0, 30.0, 45.0] {
        frame_keys(&mut app, &ctx, vec![moved(at + egui::vec2(dx, 0.0))]);
    }
    assert_eq!(app.hist.undo_len(), 0, "no step while the button is held");
    let end = at + egui::vec2(60.0, 0.0);
    frame_keys(&mut app, &ctx, vec![moved(end), press(end, false)]);
    frame_keys(&mut app, &ctx, vec![]);
    frame_keys(&mut app, &ctx, vec![]);
    let v1 = e.params().get(0);
    assert!((v1 - 0.25).abs() > 0.05, "the drag moved it: {v1}");
    assert_eq!(app.hist.undo_len(), 1, "one drag, one step");
    undo(&mut app, &ctx);
    assert!(app.status.contains("v74host V74hz"), "{}", app.status);
    assert_eq!((e.params().get(0), app.hist.undo_len()), (0.25, 0));
    redo(&mut app, &ctx);
    assert_eq!(e.params().get(0), v1);
}

#[test]
fn v2270_hosted_edits_in_the_plugin_window_keep_their_place() {
    let (mut app, ctx, e) = rig("v2270order");
    let now = |a: &App| (a.arr.tracks[0].lanes[0].clips.len(), e.params().get(0));
    turned(&e, 0, 0.6, false, Instant::now());
    frame_keys(&mut app, &ctx, vec![]);
    assert_eq!(app.hist.undo_len(), 1);
    app.select_one((0, 0, 0));
    v377_press(&mut app, &ctx, egui::Key::Delete);
    turned(&e, 0, 0.9, false, Instant::now());
    frame_keys(&mut app, &ctx, vec![]);
    assert_eq!((now(&app), app.hist.undo_len()), ((0, 0.9), 3));
    for want in [(0, 0.6), (1, 0.6), (1, 0.25)] {
        undo(&mut app, &ctx);
        assert_eq!(now(&app), want, "{}", app.status);
        assert_eq!(saved(&app, 0), want.1, "the project saves what is heard");
    }
    for want in [(1, 0.6), (0, 0.6), (0, 0.9)] {
        redo(&mut app, &ctx);
        assert_eq!(now(&app), want, "{}", app.status);
    }
}

#[test]
fn v2270_hosted_a_wheel_run_waits_until_it_rests_or_undo_is_pressed() {
    let (mut app, ctx, e) = rig("v2270wheel");
    // Stamped ahead, so a slow runner cannot let the run rest too early.
    let t = Instant::now() + Duration::from_secs(60);
    turned(&e, 0, 0.3, true, t);
    turned(&e, 0, 0.35, true, t + Duration::from_millis(100));
    frame_keys(&mut app, &ctx, vec![]);
    assert_eq!(app.hist.undo_len(), 0, "the wheel may still turn");
    assert!(!app.undo_unavailable(), "but Undo is offered");
    undo(&mut app, &ctx);
    assert_eq!((e.params().get(0), app.hist.redo_len()), (0.25, 1), "both notches are one step");
    turned(&e, 0, 0.4, true, Instant::now() - 2 * NOTCH_REST);
    frame_keys(&mut app, &ctx, vec![]);
    assert_eq!((app.hist.undo_len(), app.hist.redo_len()), (1, 0), "a rested run files itself");
}

#[test]
fn v2270_hosted_automation_and_midi_make_no_step() {
    let (mut app, ctx, e) = rig("v2270auto");
    app.open_params_window(GuiTarget::Chain(0, 0));
    for i in 0..20 {
        e.set_param_rt(0, i as f32 / 20.0);
        assert!(app.apply_target_value(0, "fx:0:1", (i % 2) as f32));
        frame_keys(&mut app, &ctx, vec![]);
    }
    assert_eq!(app.hist.undo_len(), 0);
}

#[test]
fn v2270_hosted_set_value_and_mcp_are_steps() {
    let (mut app, ctx, e) = rig("v2270mcp");
    let synth = v74_host_entry();
    app.track_synth_inst[1] = Some(Arc::new(SynthHandle::Vst(synth.clone())));
    assert!(app.mcp05_fx_set_param(0, 0, 0, 0.7));
    assert!(app.mcp05_synth_set_param(1, 0, 0.8));
    assert_eq!(app.hist.undo_len(), 2);
    undo(&mut app, &ctx);
    assert_eq!((e.params().get(0), synth.params().get(0)), (0.7, 0.25));
    undo(&mut app, &ctx);
    assert_eq!(e.params().get(0), 0.25);
}

#[test]
fn v2270_hosted_undo_waits_for_a_plugin_that_is_still_loading() {
    let (mut app, ctx, e) = rig("v2270load");
    turned(&e, 0, 0.6, false, Instant::now());
    frame_keys(&mut app, &ctx, vec![]);
    let (_tx, rx) = std::sync::mpsc::channel();
    if let ChainRow::Vst { entry, open_rx, .. } = &mut app.fx_rows[0][0] {
        *entry = None;
        *open_rx = Some(rx);
    }
    undo(&mut app, &ctx);
    assert!(app.status.contains("still loading"), "{}", app.status);
    assert_eq!(app.hist.undo_len(), 1, "the step is kept");
    let fresh = v74_host_entry();
    fresh.params().set(0, 0.6);
    app.fx_rows[0][0] = row(Some(fresh.clone()));
    undo(&mut app, &ctx);
    assert_eq!((fresh.params().get(0), app.hist.undo_len()), (0.25, 0), "the new instance is turned back");
}
