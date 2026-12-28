use super::*;
use super::tests::{frame, headless_app, v1142_click, v1142_hit};

fn send_midi(app: &mut App, bytes: &[u8]) {
    app.backend.evt_wake.send(Evt::Midi(crate::audio::RawMidiMsg {
        bytes: bytes.to_vec(),
    })).unwrap();
    app.drain_events();
}

fn master_slot() -> usize {
    MidiAction::ALL.iter().position(|&a| a == MidiAction::VolMaster).unwrap()
}

#[test]
fn v1185_program_change_knob_learns_and_drives_master() {
    let mut app = headless_app("v1185-pc-learn");
    let ctx = egui::Context::default();
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    let slot = master_slot();
    app.arm_knob_learn(slot);
    send_midi(&mut app, &[0xc2, 35]);
    for _ in 0..4 {
        frame(&mut app, &ctx, vec![]);
    }
    v1142_click(&mut app, &ctx, "Lock axis");
    v1142_hit(&mut app, &ctx, "minimum raw value: 35", true);
    send_midi(&mut app, &[0xc2, 20]);
    v1142_hit(&mut app, &ctx, "minimum raw value: 20", true);
    v1142_click(&mut app, &ctx, "Lock min");
    send_midi(&mut app, &[0xc2, 100]);
    v1142_hit(&mut app, &ctx, "maximum raw value: 100", true);
    v1142_click(&mut app, &ctx, "Finish");
    assert!(app.knob_learn.is_none(), "Finish must close the calibration wizard");

    for (program, volume) in [(20, 0), (60, 64), (100, 127)] {
        send_midi(&mut app, &[0xc2, program]);
        assert_eq!(app.master_midi, volume, "program {program} on the learned axis");
    }
    send_midi(&mut app, &[0xc3, 20]);
    assert_eq!(app.master_midi, 127, "a different channel must not drive Master");
}

#[test]
fn v1185_continuous_midi_reads_cc_value_and_note_velocity() {
    let mut app = headless_app("v1185-cc-note");
    let slot = master_slot();
    app.midi_binds[slot] = Some(MidiBind { ty: 1, ch: 0, d1: 7 });
    send_midi(&mut app, &[0xb0, 11, 81]);
    assert_eq!(app.master_midi, 81, "CC value, not CC number");
    send_midi(&mut app, &[0xb0, 11, 0]);
    assert_eq!(app.master_midi, 0, "CC zero is a valid continuous value");

    app.midi_binds[slot] = Some(MidiBind { ty: 0, ch: 0, d1: 60 });
    send_midi(&mut app, &[0x90, 62, 49]);
    assert_eq!(app.master_midi, 49, "Note On velocity, not note number");
    send_midi(&mut app, &[0x90, 62, 0]);
    assert_eq!(app.master_midi, 49, "zero-velocity Note On is Note Off");
}
