//! v1305 (card t_8d4bff80): one record button arms every selected track.
//! Pins click the real strip buttons; the `Cmd::SetRecord`s the GUI sends are
//! replayed through the real manager loop (NULL audio never runs it) and the
//! resulting takes are handed back to the app.
use super::tests::{click_pt, frame, galley_centers, headless_app};
use super::*;

fn src(audio: bool, midi: bool) -> RecSrc {
    RecSrc { audio, preview: false, midi, auto: false }
}

/// Tracks 1 and 3 selected (ctrl-click), audio ticked everywhere.
fn rig(tag: &str) -> (App, egui::Context) {
    let mut app = headless_app(tag);
    app.show_master = false;
    app.show_rack = false;
    app.show_midi = false;
    app.show_binds = false;
    app.sample_rate = 48_000;
    app.backend.engine.set_sample_rate(48_000);
    for s in &mut app.rec_src[..4] {
        *s = src(true, false);
    }
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, vec![]);
    app.select_track_click(2, true, false);
    frame(&mut app, &ctx, vec![]);
    (app, ctx)
}

/// Play the manager's part for every record command sent since the last call.
fn pump(app: &mut App) {
    let cmds = std::mem::take(&mut *app.backend.record_cmds.lock().unwrap());
    for (tracks, on) in cmds {
        let cmd = Cmd::SetRecord { tracks, on };
        for ev in crate::audio::drain_cmd_events(&app.backend.engine, cmd) {
            app.handle_evt(ev);
        }
    }
}

fn recording(app: &App) -> Vec<usize> {
    (0..8)
        .filter(|&t| app.backend.engine.rec_state_of(t) == TR_REC)
        .collect()
}

fn feed(app: &App) {
    for t in recording(app) {
        for _ in 0..512 {
            app.backend.engine.rec_sample(t, 0.5);
        }
    }
}

fn clips(app: &App, t: usize) -> usize {
    app.arr.tracks[t].lanes.iter().map(|l| l.clips.len()).sum()
}

#[test]
fn v1305_rec_button_records_every_selected_track_and_stops_them_all() {
    let (mut app, ctx) = rig("v1305button");
    let before: Vec<usize> = (0..4).map(|t| clips(&app, t)).collect();
    let recs = galley_centers(&mut app, &ctx, "REC", true);
    // The dock paints one REC per strip, in track order; press track 3's.
    click_pt(&mut app, &ctx, recs[2]);
    pump(&mut app);
    assert_eq!(recording(&app), [0, 2], "{}", app.status);
    assert_eq!(app.status, "track 1, track 3: recording\u{2026}");
    feed(&app);
    frame(&mut app, &ctx, vec![]);
    // The top bar paints its own transport STOP; the strips are far below it.
    let mut stops = galley_centers(&mut app, &ctx, "STOP", true);
    stops.retain(|p| p.y > 80.0);
    assert_eq!(stops.len(), 2, "both selected strips offer STOP: {stops:?}");
    // STOP on the OTHER selected strip ends both.
    click_pt(&mut app, &ctx, stops[0]);
    pump(&mut app);
    assert_eq!(recording(&app), [0usize; 0]);
    assert_eq!(clips(&app, 0), before[0] + 1, "one clip on track 1");
    assert_eq!(clips(&app, 2), before[2] + 1, "one clip on track 3");
    assert_eq!(clips(&app, 1), before[1], "unselected track untouched");
    assert!(!app.backend.engine.transport_on());
}

#[test]
fn v1305_rec_outside_the_selection_records_that_track_only() {
    let (mut app, ctx) = rig("v1305outside");
    let recs = galley_centers(&mut app, &ctx, "REC", true);
    click_pt(&mut app, &ctx, recs[1]);
    pump(&mut app);
    assert_eq!(recording(&app), [1], "{}", app.status);
}

#[test]
fn v1305_rec_selected_binding_records_the_selection() {
    let (mut app, _ctx) = rig("v1305bind");
    app.rec_src[0] = src(true, true);
    app.rec_src[2] = src(false, true);
    app.fire_midi_action(MidiAction::RecSelected);
    pump(&mut app);
    assert_eq!(recording(&app), [0], "{}", app.status);
    assert!(app.midi_rec[0].armed && app.midi_rec[2].armed);
    app.fire_midi_action(MidiAction::RecSelected);
    pump(&mut app);
    assert_eq!(recording(&app), [0usize; 0]);
    assert!(!app.midi_rec[0].armed && !app.midi_rec[2].armed);
}

#[test]
fn v1305_selected_track_without_a_source_is_skipped_and_named() {
    let (mut app, _ctx) = rig("v1305skip");
    app.rec_src[2] = src(false, false);
    app.arr.set_track_name(2, "Bass");
    app.fire_midi_action(MidiAction::RecSelected);
    pump(&mut app);
    assert_eq!(recording(&app), [0]);
    assert_eq!(
        app.status,
        "track 1: recording\u{2026} \u{b7} skipped Bass (no source ticked)"
    );
}

#[test]
fn v1305_per_track_binding_stays_on_its_own_track() {
    let (mut app, _ctx) = rig("v1305pertrack");
    app.fire_midi_action(MidiAction::RecLoop(2));
    pump(&mut app);
    assert_eq!(recording(&app), [2], "{}", app.status);
}
