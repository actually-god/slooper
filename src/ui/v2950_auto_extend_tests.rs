//! v2950 (card t_cb80425a): a one-bar volume curve extended to two bars is edited
//! in its new bar with the real automation manager, saved, and then heard there,
//! in the export and through the real audio callback.
use super::tests::{click_pt, frame, galley_at_last};
use super::v2480_export_playhead_pins::{pcm, rig, AT, SR};
use super::*;
use crate::automation::{Automation, Node, TARGET_TRACK_VOL};

const BAR: u64 = 2 * SR as u64; // 120 bpm, 4/4
const DC: f32 = 0.25;

#[test]
fn v2950_a_node_in_the_extended_bar_is_saved_and_heard() {
    let mut r = rig("v2950", &[], None);
    let app = &mut r.app;
    // A constant signal, so every sample shows the level.
    app.assets[0] = Asset::audio(0, "dc".into(), PathBuf::from("dc.wav"), vec![DC; 3 * BAR as usize].into(), false);
    app.backend.engine.set_track_fx(0, TrackFx::default());
    app.backend.engine.set_track_on(1, false);
    let one = Automation {
        target: TARGET_TRACK_VOL.into(),
        len_samples: BAR as i64,
        nodes: vec![Node { t: 0, v: 0.2, c: 0.0 }, Node { t: BAR as i64, v: 1.0, c: 0.0 }],
    };
    let k = app.assets.len();
    let clip = Clip::new(k as u32, AT);
    let (two, wide) = one.extended(&clip, 2 * BAR).expect("extends");
    let path = app.record_dir().join("v2950.slauto");
    std::fs::write(&path, two.to_json().unwrap()).unwrap();
    app.assets.push(Asset::automation_asset(k as u32, "v2950".into(), path.clone(), Arc::new(two), false).mark_project());
    let lane = app.arr.add_lane(0);
    app.arr.insert(0, lane, wide);

    // Click three quarters along the canvas: the middle of the new bar.
    app.open_auto_editor(Some(k));
    for _ in 0..3 {
        frame(app, &r.ctx, vec![]);
    }
    let c = app.auto_canvas_rect.expect("canvas");
    click_pt(app, &r.ctx, egui::pos2(c.min.x + c.width() * 0.75, c.max.y - c.height() * 0.25));
    let nodes = app.auto_edit.as_ref().expect("the editor is open").nodes.clone();
    assert_eq!(nodes.len(), 3, "{}", app.status);
    assert_eq!(nodes[..2], one.nodes[..], "the first bar's nodes stay");
    let new = nodes[2];
    assert!((new.t - BAR as i64 * 3 / 2).abs() < BAR as i64 / 20, "{new:?} is in the middle of the new bar");
    assert!((new.v - 0.5).abs() < 0.05, "{new:?}");
    let save = galley_at_last(app, &r.ctx, "Save (overwrite asset)").expect("save button").center();
    click_pt(app, &r.ctx, save);
    let file = Automation::from_json(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!((file.len_samples, &file.nodes), (2 * BAR as i64, &nodes), "{}", app.status);
    assert_eq!(**app.assets[k].automation.as_ref().unwrap(), file, "memory and file agree");

    // The level at a timeline position, worked out by hand.
    let line = |a: f32, b: f32, u: f32| a + (b - a) * u.clamp(0.0, 1.0);
    let want = |pos: u64| {
        let t = pos.saturating_sub(AT) as f32;
        let bar = BAR as f32;
        DC * if t < bar { line(0.2, 1.0, t / bar) } else { line(1.0, new.v, (t - bar) / (new.t as f32 - bar)) }
    };
    r.publish();
    let got = pcm(&r.export("project")[0].1);
    let end = AT + 3 * BAR - 2_048;
    for pos in (AT + 2_048..end).step_by(499) {
        let x = got[pos as usize] as f32 / 32_768.0;
        assert!((x - want(pos)).abs() < 2e-3, "export: sample {pos} is {x}, expected {}", want(pos));
    }
    let e = r.app.backend.engine.clone();
    e.seek_to(AT + 2_048);
    e.set_transport(true);
    (r.block)();
    (r.block)();
    while e.pos() < end {
        let pos = e.pos();
        let heard = (r.block)();
        assert!((heard - want(pos)).abs() < 4e-3, "playback: block at {pos} is {heard}, expected {}", want(pos));
    }
    r.stop();
}
