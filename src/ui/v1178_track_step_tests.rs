use super::*;
use super::tests::headless_app;

#[test]
fn v1178_midi_track_steps_stop_at_configured_ends() {
    let mut app = headless_app("v1178-track-step");
    app.n_tracks = 24;
    for (action, cc) in [(MidiAction::SelectNext, 20), (MidiAction::SelectPrev, 21)] {
        let slot = MidiAction::ALL.iter().position(|&a| a == action).unwrap();
        app.midi_binds[slot] = Some(MidiBind { ty: 1, ch: 0, d1: cc });
    }
    let step = |app: &mut App, cc| {
        app.backend.evt_wake.send(Evt::Midi(crate::audio::RawMidiMsg {
            bytes: vec![0xb0, cc, 127],
        })).unwrap();
        app.drain_events();
        app.selected
    };
    // Cross the old 16-track boundary, then check both real ends.
    app.select_track_plain(15);
    assert_eq!(step(&mut app, 20), 16);
    app.select_track_plain(22);
    assert_eq!(step(&mut app, 20), 23);
    assert_eq!(step(&mut app, 20), 23);
    app.select_track_plain(1);
    assert_eq!(step(&mut app, 21), 0);
    assert_eq!(step(&mut app, 21), 0);
}
