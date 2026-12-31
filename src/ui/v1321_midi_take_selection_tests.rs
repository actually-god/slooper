//! v1321 (card t_f4867d7e): one performance, one MIDI take per selected track.
//! Pins click the real strip buttons and feed live MIDI through `handle_evt`,
//! the path the manager's events take.
use super::tests::{click_pt, frame, galley_centers, headless_app};
use super::*;
use std::sync::atomic::{AtomicBool, Ordering};

/// Tracks 1 and 3 selected (ctrl-click), only MIDI ticked.
fn rig(tag: &str) -> (App, egui::Context) {
    let mut app = headless_app(tag);
    app.show_master = false;
    app.show_rack = false;
    app.show_midi = false;
    app.show_binds = false;
    app.sample_rate = 48_000;
    app.backend.engine.set_sample_rate(48_000);
    for s in &mut app.rec_src[..4] {
        *s = RecSrc { audio: false, preview: false, midi: true, auto: false };
    }
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, vec![]);
    app.select_track_click(2, true, false);
    frame(&mut app, &ctx, vec![]);
    (app, ctx)
}

fn press_rec(app: &mut App, ctx: &egui::Context) {
    // The dock paints one REC per strip, in track order; press track 3's.
    let recs = galley_centers(app, ctx, "REC", true);
    click_pt(app, ctx, recs[2]);
    assert!(app.midi_rec[0].armed && app.midi_rec[2].armed, "{}", app.status);
}

fn press_stop(app: &mut App, ctx: &egui::Context) {
    let mut stops = galley_centers(app, ctx, "STOP", true);
    stops.retain(|p| p.y > 80.0); // the top bar has its own transport STOP
    click_pt(app, ctx, stops[0]);
}

fn midi(app: &mut App, bytes: &[u8]) {
    app.handle_evt(crate::audio::Evt::Midi(crate::audio::RawMidiMsg {
        bytes: bytes.to_vec(),
    }));
}

/// The pattern behind the one clip on track `t`.
fn take(app: &App, t: usize) -> std::sync::Arc<Pattern> {
    let ids: Vec<u32> = app.arr.tracks[t]
        .lanes
        .iter()
        .flat_map(|l| l.clips.iter().map(|c| c.asset))
        .collect();
    assert_eq!(ids.len(), 1, "one clip on track {}: {}", t + 1, app.status);
    let a = app.assets.iter().find(|a| a.id == ids[0]).expect("asset");
    a.pattern.clone().expect("a MIDI take")
}

/// `(note, velocity, start tick, length)` of every committed note.
fn notes(p: &Pattern) -> Vec<(u8, u8, u32, u32)> {
    p.notes.iter().map(|n| (n.note, n.vel, n.start, n.len)).collect()
}

fn no_clips(app: &App, t: usize) -> bool {
    app.arr.tracks[t].lanes.iter().all(|l| l.clips.is_empty())
}

/// C4 played and released, E4 still held when the take ends.
fn play(app: &mut App) {
    for (pos, bytes) in [
        (24_000, [0x90, 60, 100]),
        (48_000, [0x80, 60, 0]),
        (72_000, [0x90, 64, 90]),
    ] {
        app.backend.engine.force_pos(pos);
        midi(app, &bytes);
    }
    app.backend.engine.force_pos(96_000);
}

fn expected(p: &Pattern) -> Vec<(u8, u8, u32, u32)> {
    let tk = |s| p.samples_to_ticks(s, 48_000);
    vec![
        (60, 100, tk(24_000), tk(48_000) - tk(24_000)),
        (64, 90, tk(72_000), tk(96_000) - tk(72_000)),
    ]
}

#[test]
fn v1321_one_performance_commits_the_same_notes_on_every_selected_track() {
    let (mut app, ctx) = rig("v1321button");
    press_rec(&mut app, &ctx);
    play(&mut app);
    press_stop(&mut app, &ctx);
    for t in [0, 2] {
        let p = take(&app, t);
        assert_eq!(notes(&p), expected(&p), "track {}", t + 1);
    }
    assert!(no_clips(&app, 1) && no_clips(&app, 3), "unselected untouched");
}

#[test]
fn v1321_transport_stop_commits_the_same_notes_on_every_selected_track() {
    let (mut app, ctx) = rig("v1321transport");
    press_rec(&mut app, &ctx);
    play(&mut app);
    app.backend.engine.set_transport(false);
    app.handle_evt(crate::audio::Evt::Transport { on: false });
    for t in [0, 2] {
        let p = take(&app, t);
        assert_eq!(notes(&p), expected(&p), "track {}", t + 1);
    }
}

/// Plays the RT thread's part: the playhead moves while the GUI arms and
/// commits one track after the other.
fn rolling<R>(app: &mut App, f: impl FnOnce(&mut App) -> R) -> R {
    let eng = app.backend.engine.clone();
    let done = std::sync::Arc::new(AtomicBool::new(false));
    let stop = done.clone();
    let head = std::thread::spawn(move || {
        let mut pos = eng.pos();
        while !stop.load(Ordering::Relaxed) {
            pos += 16;
            eng.force_pos(pos);
        }
    });
    // Do not start until the playhead is seen moving.
    let at = app.backend.engine.pos();
    while app.backend.engine.pos() == at {
        std::hint::spin_loop();
    }
    let r = f(app);
    done.store(true, Ordering::Relaxed);
    head.join().unwrap();
    r
}

#[test]
fn v1321_takes_armed_and_stopped_together_share_one_window_while_rolling() {
    let (mut app, _ctx) = rig("v1321rolling");
    rolling(&mut app, |app| {
        app.fire_midi_action(MidiAction::RecSelected);
        midi(app, &[0x90, 60, 100]);
        app.fire_midi_action(MidiAction::RecSelected);
    });
    let (a, b) = (take(&app, 0), take(&app, 2));
    assert_eq!(notes(&a).len(), 1, "the held note was committed");
    assert_eq!(notes(&a), notes(&b), "same notes on both tracks");
    assert_eq!(a.len_ticks, b.len_ticks, "same take length");
    let at = |t: usize| app.arr.tracks[t].lanes.iter().flat_map(|l| &l.clips).next().map(|c| c.pos);
    assert_eq!(at(0), at(2), "both clips start together");
}

#[test]
fn v1321_transport_stop_shares_one_stop_position_while_rolling() {
    let (mut app, _ctx) = rig("v1321rollstop");
    // Armed at a parked playhead, so only the STOP position can differ.
    app.fire_midi_action(MidiAction::RecSelected);
    midi(&mut app, &[0x90, 60, 100]);
    rolling(&mut app, |app| {
        app.handle_evt(crate::audio::Evt::Transport { on: false });
    });
    let (a, b) = (take(&app, 0), take(&app, 2));
    assert_eq!(notes(&a).len(), 1, "the held note was committed");
    assert_eq!(notes(&a), notes(&b), "same notes on both tracks");
    assert_eq!(a.len_ticks, b.len_ticks, "same take length");
}
