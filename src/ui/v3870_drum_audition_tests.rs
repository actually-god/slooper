//! Local pattern playback, measured at the painted column and preview output.
use super::tests::{click_pt, test_time};
use super::v1093_native_synth_scroll_pins::{rig, run, Kind};
use super::*;
use egui::epaint::{ClippedShape, Shape};
use std::sync::mpsc::{channel, Receiver};

fn setup(tag: &str) -> (App, egui::Context, Receiver<Cmd>) {
    let (mut app, ctx, _) = rig(tag, Kind::Drums);
    app.backend.engine.set_sample_rate(48_000);
    app.metro_bpm = "120".into();
    let kick = app.rack[0].files[0].path.clone();
    app.kit_mut(0)[0].asset_path = kick.to_string_lossy().into_owned();
    app.kit_mut(0)[0].vel = 127;
    app.drum.grid[0][0] = 127;
    run(&mut app, &ctx, vec![]);
    assert!(app.kit(0)[0].asset.is_some());
    let (tx, rx) = channel();
    app.backend.cmd_tx = tx;
    (app, ctx, rx)
}

fn click(app: &mut App, ctx: &egui::Context, label: &str) {
    let at = run(app, ctx, vec![]).iter().find_map(|s| match &s.shape {
        Shape::Text(t) if t.galley.text() == label => Some(t.visual_bounding_rect().center()),
        _ => None,
    }).unwrap_or_else(|| panic!("missing {label}"));
    click_pt(app, ctx, at);
}

/// Advance the shared 64 Hz frame clock without a wall-time sleep.
fn after(app: &mut App, ctx: &egui::Context, ticks: usize) -> Vec<ClippedShape> {
    for _ in 1..ticks { test_time(); }
    run(app, ctx, vec![])
}

fn cursor(app: &App, shapes: &[ClippedShape]) -> Option<usize> {
    let mut cols = app.drum_probe.iter().filter(|(p, _, cell)| *p == 0 && shapes.iter().any(|s| {
        matches!(&s.shape, Shape::Rect(r) if r.stroke.color == COL_PLAYHEAD && r.rect.contains_rect(*cell))
    }));
    let found = cols.next().map(|c| c.1);
    assert!(cols.next().is_none(), "only one column plays");
    found
}

/// The null manager has no thread. Deliver its commands and count starts, not
/// just surviving voices (the single-voice preview would mask doubles).
fn deliver(app: &App, rx: &Receiver<Cmd>) -> usize {
    let e = &app.backend.engine;
    let mut hits = 0;
    for cmd in rx.try_iter() {
        match cmd {
            Cmd::PreviewPlay { id, samples } => {
                hits += 1;
                e.play_preview(id, samples);
            }
            Cmd::PreviewStop { id: Some(id) } => e.stop_preview_id(id),
            Cmd::PreviewStop { id: None } => panic!("must not stop unrelated previews"),
            Cmd::Seek { .. } | Cmd::PlayAll | Cmd::StopAll | Cmd::SetProject { .. } => {
                panic!("pattern preview must not change project playback")
            }
            _ => {}
        }
    }
    hits
}

#[test]
fn v3870_drum_loop_follows_tempo_with_project_parked() {
    let (mut app, ctx, rx) = setup("v3870-loop");
    let e = app.backend.engine.clone();
    e.seek_to(12_345);
    let mut block = crate::audio::test_output_pump(&e, 512);
    block();
    let arr = app.arr.clone();
    app.drum.grid[0][1] = 64;
    click(&mut app, &ctx, "play");
    assert_eq!(deliver(&app, &rx), 1);
    assert!(block() > 0.0, "first step reaches output");
    for (ticks, step, hits) in [(7, 0, 0), (1, 1, 1), (1, 1, 0), (7, 2, 0), (112, 0, 1), (128, 0, 1)] {
        let shapes = after(&mut app, &ctx, ticks);
        assert_eq!(cursor(&app, &shapes), Some(step), "after {ticks} ticks");
        assert_eq!(deliver(&app, &rx), hits, "step {step}");
        if hits > 0 { assert!(block() > 0.0); }
    }
    click(&mut app, &ctx, "■ stop");
    assert_eq!(deliver(&app, &rx), 0);
    assert!(!e.preview_active(), "stop cuts short a ringing hit");
    let shapes = after(&mut app, &ctx, 128);
    assert_eq!(cursor(&app, &shapes), None);
    assert_eq!(deliver(&app, &rx), 0);
    assert_eq!((e.pos(), e.transport_on()), (12_345, false));
    assert_eq!(app.arr, arr);
}

#[test]
fn v3870_drum_edit_sounds_once_on_its_step_not_on_press() {
    let (mut app, ctx, rx) = setup("v3870-live");
    let e = app.backend.engine.clone();
    let arr = app.arr.clone();
    e.set_transport(true);
    click(&mut app, &ctx, "play");
    assert_eq!(deliver(&app, &rx), 1);
    let at = app.drum_probe.iter().find(|(p, s, _)| (*p, *s) == (0, 1)).unwrap().2.center();
    click_pt(&mut app, &ctx, at);
    assert_eq!(app.drum.grid[0][1], 127);
    assert_eq!(deliver(&app, &rx), 0, "no extra pad tap during playback");
    e.seek_to(48_000);
    after(&mut app, &ctx, 5);
    assert_eq!(deliver(&app, &rx), 0, "project seek is not a step edge");
    let shapes = after(&mut app, &ctx, 1);
    assert_eq!(cursor(&app, &shapes), Some(1));
    assert_eq!(deliver(&app, &rx), 1);
    // A different preview replaced the hit, even on the very same sample.
    let id = app.kit(0)[0].asset.unwrap() as u32;
    e.play_preview(id, Arc::from([0.5; 16]));
    click(&mut app, &ctx, "■ stop");
    assert_eq!(deliver(&app, &rx), 0);
    assert!(e.preview_active());
    assert_eq!((e.pos(), e.transport_on()), (48_000, true));
    assert_eq!(app.arr, arr);
}

#[test]
fn v3870_drum_triplet_tempo_change_preserves_phase_and_close_stops() {
    let (mut app, ctx, rx) = setup("v3870-rate");
    app.drum.sub = 3;
    app.metro_bpm = "160".into(); // 8 ticks per triplet step
    app.drum.grid[0][1] = 100;
    click(&mut app, &ctx, "play");
    assert_eq!(deliver(&app, &rx), 1);
    after(&mut app, &ctx, 4);
    app.metro_bpm = "80".into(); // remaining half now takes 8 ticks
    after(&mut app, &ctx, 7);
    assert_eq!(deliver(&app, &rx), 0);
    let shapes = after(&mut app, &ctx, 1);
    assert_eq!(cursor(&app, &shapes), Some(1));
    assert_eq!(deliver(&app, &rx), 1);
    app.show_drums = false;
    after(&mut app, &ctx, 1);
    assert_eq!(deliver(&app, &rx), 0);
    assert!(!app.backend.engine.preview_active());
    app.show_drums = true;
    after(&mut app, &ctx, 192);
    assert!(!app.drum.playing);
    assert_eq!(deliver(&app, &rx), 0);
}

#[test]
fn v3870_drum_commit_replaces_loop_with_only_the_stamped_hits() {
    let (mut app, ctx, rx) = setup("v3870-commit");
    click(&mut app, &ctx, "play");
    assert_eq!(deliver(&app, &rx), 1);
    assert!(app.arr.tracks[0].lanes[0].clips.is_empty());
    click(&mut app, &ctx, "commit to track");
    assert_eq!(app.arr.tracks[0].lanes[0].clips.len(), 1);
    assert!(!app.drum.playing, "do not double the committed clips");
    after(&mut app, &ctx, 128);
    assert!(!rx.try_iter().any(|c| matches!(c, Cmd::PreviewPlay { .. })));
}
