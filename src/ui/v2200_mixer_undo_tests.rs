// v2200 (card t_99638d0b): Ctrl+Z over the mixer. Every pin works the painted
// controls (or the real MIDI / MCP entry point) and the real undo keys.

use super::mixer_undo::Mix;
use super::tests::{
    frame_keys, galley_at_last, mixer_galley_centers, moved, v197_mix, v377_combo, v377_press, v441_strip,
};
use super::*;
use crate::mcp::testkit::structured;
use serde_json::json;

fn button(at: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    }
}

fn click(app: &mut App, ctx: &egui::Context, at: egui::Pos2) {
    frame_keys(app, ctx, vec![moved(at), button(at, true)]);
    frame_keys(app, ctx, vec![button(at, false)]);
    frame_keys(app, ctx, vec![]);
}

/// The last move arrives together with the button-up, as it does for real.
fn drag(app: &mut App, ctx: &egui::Context, from: egui::Pos2, by: egui::Vec2) {
    frame_keys(app, ctx, vec![moved(from), button(from, true)]);
    for k in [0.3, 0.6] {
        frame_keys(app, ctx, vec![moved(from + by * k)]);
    }
    let n = app.hist.undo_len();
    frame_keys(app, ctx, vec![moved(from + by), button(from + by, false)]);
    assert_eq!(app.hist.undo_len(), n, "still the same gesture on the release frame");
    frame_keys(app, ctx, vec![]);
    frame_keys(app, ctx, vec![]);
}

fn rig(tag: &str) -> (App, egui::Context) {
    let (mut app, ctx) = v197_mix(tag);
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    for _ in 0..3 {
        frame_keys(&mut app, &ctx, vec![]);
    }
    assert!(app.undo_unavailable(), "opening the mixer is not an edit");
    (app, ctx)
}

/// Track 1's controls, read from the engine wherever it holds the value.
fn state(app: &App) -> (Vec<Mix>, Vec<u32>) {
    let e = &app.backend.engine;
    (
        vec![
            Mix::Vol(app.trk_vol[0]),
            Mix::Gain(app.trk_gain[0]),
            Mix::Pan(app.trk_pan[0]),
            Mix::Mute(!e.track_on(0)),
            Mix::Solo(e.track_solo(0)),
            Mix::Keys(e.sc_send(0)),
            Mix::Keys(app.sc_send[0]),
            Mix::Route(e.track_route(0), e.track_route_master(0)),
            Mix::Route(app.trk_route[0], app.trk_route_master[0]),
            Mix::KeyLevel(1, app.sc_recv_gain[1]),
            Mix::Vol(app.master_midi),
        ],
        [e.loop_vol(0), e.loop_gain(0), e.loop_pan(0), e.sc_recv_gain(0, 1)].map(f32::to_bits).to_vec(),
    )
}

/// `act` is one step: it changes the mixer, Ctrl+Z takes it back, redo returns it.
fn one_step(app: &mut App, ctx: &egui::Context, name: &str, act: impl FnOnce(&mut App, &egui::Context)) {
    let (before, n) = (state(app), app.hist.undo_len());
    act(app, ctx);
    frame_keys(app, ctx, vec![]);
    let after = state(app);
    assert_ne!(before, after, "{name} moved: {}", app.status);
    assert_eq!(app.hist.undo_len(), n + 1, "{name} is one step");
    v377_combo(app, ctx, egui::Key::Z, false);
    assert_eq!(state(app), before, "undo {name}: {}", app.status);
    assert!(app.status.starts_with("undo"), "{name}: {}", app.status);
    v377_combo(app, ctx, egui::Key::Z, true);
    assert_eq!(state(app), after, "redo {name}: {}", app.status);
}

#[test]
fn v2200_column_controls_undo_and_redo() {
    let (mut app, ctx) = rig("v2200col");
    let start = state(&app);
    one_step(&mut app, &ctx, "volume", |app, ctx| {
        let at = app.mix_geom.fader[0].center();
        drag(app, ctx, at, egui::vec2(0.0, 24.0));
    });
    one_step(&mut app, &ctx, "gain", |app, ctx| {
        let at = app.mix_geom.gain[0].center();
        drag(app, ctx, at, egui::vec2(0.0, -20.0));
    });
    one_step(&mut app, &ctx, "pan", |app, ctx| {
        let at = app.mix_geom.pan[0].center();
        drag(app, ctx, at, egui::vec2(-30.0, 0.0));
    });
    one_step(&mut app, &ctx, "mute", |app, ctx| {
        let at = mixer_galley_centers(app, ctx, "on")[0];
        click(app, ctx, at);
    });
    one_step(&mut app, &ctx, "solo", |app, ctx| {
        let at = mixer_galley_centers(app, ctx, "solo")[0];
        click(app, ctx, at);
    });
    v377_combo(&mut app, &ctx, egui::Key::Z, false);
    assert!(app.status.contains("track 1 solo"), "the echo names it: {}", app.status);
    for _ in 0..4 {
        v377_combo(&mut app, &ctx, egui::Key::Z, false);
    }
    assert_eq!(state(&app), start, "five steps back to where it began");
    assert!(app.undo_unavailable());
}

#[test]
fn v2200_route_and_sidechain_popups_undo() {
    let (mut app, ctx) = rig("v2200pop");
    let open = |app: &mut App, ctx: &egui::Context, name: &str| {
        let at = mixer_galley_centers(app, ctx, name)[0];
        click(app, ctx, at);
        frame_keys(app, ctx, vec![]);
    };
    let pick = |app: &mut App, ctx: &egui::Context, item: &str| {
        let at = galley_at_last(app, ctx, item).unwrap_or_else(|| panic!("{item} is listed")).center();
        click(app, ctx, at);
    };
    open(&mut app, &ctx, "Route");
    one_step(&mut app, &ctx, "route to track 2", |app, ctx| pick(app, ctx, "Track 2"));
    one_step(&mut app, &ctx, "route off master", |app, ctx| pick(app, ctx, "Master"));
    v377_press(&mut app, &ctx, egui::Key::Escape);
    open(&mut app, &ctx, "SC");
    one_step(&mut app, &ctx, "sidechain key", |app, ctx| pick(app, ctx, "Track 2"));
    one_step(&mut app, &ctx, "sidechain level", |app, ctx| {
        let text = galley_at_last(app, ctx, "100 %").expect("a key has a level slider").center();
        drag(app, ctx, text - egui::vec2(60.0, 0.0), egui::vec2(-25.0, 0.0));
    });
    one_step(&mut app, &ctx, "remove every key", |app, ctx| pick(app, ctx, "none"));
}

#[test]
fn v2200_master_volume_undoes() {
    let (mut app, ctx) = rig("v2200master");
    app.show_mixer = false; // the floating mixer would cover the fader
    app.show_master = true;
    for _ in 0..3 {
        frame_keys(&mut app, &ctx, vec![]);
    }
    one_step(&mut app, &ctx, "master volume", |app, ctx| {
        let at = app.mix_geom.master_fader.center();
        drag(app, ctx, at, egui::vec2(-12.0, 0.0));
    });
    v377_combo(&mut app, &ctx, egui::Key::Z, false);
    assert!(app.status.contains("master volume"), "{}", app.status);
    let live = f32::from_bits(app.backend.gain.load(std::sync::atomic::Ordering::Relaxed));
    assert_eq!(vol_midi(20.0 * live.log10()), app.master_midi, "the engine got the old volume too");
}

/// The docked strips have their own fader row, mute and reset buttons.
#[test]
fn v2200_strip_controls_undo() {
    let (mut app, ctx) = rig("v2200strip");
    app.mixer_view.float = MixerView::Strip;
    for _ in 0..4 {
        frame_keys(&mut app, &ctx, vec![]);
    }
    let vol = mixer_galley_centers(&mut app, &ctx, "vol ")[0];
    for (name, dy) in [("volume", 0), ("gain", 1), ("pan", 2)] {
        let row = mixer_galley_centers(&mut app, &ctx, ["vol ", "gain", "pan "][dy])[0];
        one_step(&mut app, &ctx, name, |app, ctx| {
            drag(app, ctx, egui::pos2(vol.x + 60.0, row.y), egui::vec2(20.0, 0.0));
        });
        one_step(&mut app, &ctx, "reset", |app, ctx| {
            let zeros = mixer_galley_centers(app, ctx, "0");
            let at = zeros.into_iter().find(|p| (p.y - row.y).abs() < 6.0).expect("reset button");
            click(app, ctx, at);
        });
    }
    for button in ["on", "solo"] {
        one_step(&mut app, &ctx, button, |app, ctx| {
            let all = mixer_galley_centers(app, ctx, button);
            let top = all.into_iter().min_by(|a, b| a.y.total_cmp(&b.y)).expect("painted");
            click(app, ctx, top);
        });
    }
}

#[test]
fn v2200_midi_controller_moves_stay_out_of_history() {
    let (mut app, ctx) = rig("v2200midi");
    let cc = |d1: u8, v: u8| crate::audio::Evt::Midi(crate::audio::RawMidiMsg { bytes: vec![0xB0 | d1, 20, v] });
    let bind = |ch: u8| crate::midi::MidiBind { ty: 1, ch, d1: 20 };
    use crate::automation as au;
    for (ch, target, kind) in [
        (0, au::TARGET_TRACK_VOL, 0),
        (1, au::TARGET_TRACK_GAIN, 0),
        (2, au::TARGET_TRACK_PAN, 0),
        (3, au::TARGET_MASTER_VOL, 0),
        (4, au::TARGET_TRACK_MUTE, 1),
        (5, au::TARGET_TRACK_SOLO, 1),
    ] {
        app.value_binds.push(crate::config::ValueBind {
            target: target.into(), track: 0, bind: bind(ch), kind, lo: 0, hi: 127,
        });
    }
    app.midi_binds[MidiAction::idx(MidiAction::VolMaster)] = Some(bind(6));
    app.midi_binds[MidiAction::idx(MidiAction::PlayLoop(0))] = Some(bind(7));
    // the user moves the fader, then the controller takes over
    let vol0 = app.trk_vol[0];
    let at = app.mix_geom.fader[0].center();
    drag(&mut app, &ctx, at, egui::vec2(0.0, 24.0));
    app.hist.reset(); // the new bindings are an undoable edit of their own
    frame_keys(&mut app, &ctx, vec![]);
    for ch in 0..8 {
        let before = state(&app);
        for v in [30, 60, 90] {
            app.handle_evt(cc(ch, v));
            frame_keys(&mut app, &ctx, vec![]);
        }
        assert_ne!(state(&app), before, "controller {ch} moved its control");
        assert!(app.undo_unavailable(), "controller {ch} left no history");
    }
    // an undo of something else leaves the controller's values alone
    let at = app.mix_geom.fader[1].center();
    drag(&mut app, &ctx, at, egui::vec2(0.0, 24.0));
    let live = state(&app);
    assert_ne!(app.trk_vol[0], vol0);
    v377_combo(&mut app, &ctx, egui::Key::Z, false);
    assert_eq!(state(&app), live, "only track 2's fader went back");
    assert!(app.undo_unavailable() && !app.redo_unavailable());
}

#[test]
fn v2200_keys_typed_values_and_mcp_calls_undo() {
    let (mut app, ctx) = rig("v2200mcp");
    app.short_keys[MidiAction::idx(MidiAction::PlaySelected)] = Some(KeyBind::bare(egui::Key::F6));
    frame_keys(&mut app, &ctx, vec![]);
    one_step(&mut app, &ctx, "mute key", |app, ctx| v377_press(app, ctx, egui::Key::F6));
    one_step(&mut app, &ctx, "typed volume", |app, _| {
        assert!(app.apply_user_value(0, crate::automation::TARGET_TRACK_VOL, "-12"));
    });
    for (control, value) in [
        ("vol", json!(70)),
        ("gain", json!(60)),
        ("pan", json!(20)),
        ("mute", json!(false)),
        ("solo", json!(true)),
        ("sc_send", json!([1])),
        ("route", json!([2])),
    ] {
        one_step(&mut app, &ctx, control, |app, _| {
            structured(app, "mixer.set", json!({"track": 0, "control": control, "value": value}));
        });
    }
    one_step(&mut app, &ctx, "master_vol", |app, _| {
        structured(app, "mixer.set", json!({"control": "master_vol", "value": 50}));
    });
    one_step(&mut app, &ctx, "unsolo all", |app, _| app.unsolo_all());
    one_step(&mut app, &ctx, "settings.set", |app, _| {
        let levels = json!([{"t": 0, "s": 1, "gain": 0.5}]);
        structured(app, "settings.set", json!({"name": "sc_recv_gain", "value": levels}));
    });
}

/// The SC popup also picks sources for one effect only.
#[test]
fn v2200_sidechain_sources_of_one_effect_undo() {
    let (mut app, ctx) = v441_strip("v2200slot");
    app.hist.reset(); // the rig's own chain edits
    frame_keys(&mut app, &ctx, vec![]);
    let keys = |app: &App| chain_row_sc_pick(&app.fx_rows[0][0]).unwrap();
    let at = mixer_galley_centers(&mut app, &ctx, "SC")[0];
    click(&mut app, &ctx, at);
    frame_keys(&mut app, &ctx, vec![]);
    for (item, before, after) in [("Track 2", 0, 1 << 1), ("track row", 1 << 1, 0)] {
        assert_eq!(keys(&app), before);
        // the effect's own rows are painted after the track's
        let at = galley_at_last(&mut app, &ctx, item).unwrap_or_else(|| panic!("{item} is listed")).center();
        click(&mut app, &ctx, at);
        assert_eq!((keys(&app), app.sc_send[0]), (after, 0), "{item}: {}", app.status);
        v377_combo(&mut app, &ctx, egui::Key::Z, false);
        assert_eq!(keys(&app), before, "undo {item}: {}", app.status);
        assert!(app.status.contains("track 1 effect 1 sidechain"), "{}", app.status);
        v377_combo(&mut app, &ctx, egui::Key::Z, true);
        assert_eq!(keys(&app), after, "redo {item}: {}", app.status);
    }
    assert_eq!(app.hist.undo_len(), 2);
}
