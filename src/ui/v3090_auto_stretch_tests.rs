//! v3090 (card t_ad95ad32): a stretched volume curve is heard over its new
//! length, in the export and through the real audio callback, while a second
//! clip of the same curve keeps its own length.
use super::v2480_export_playhead_pins::{pcm, rig, AT, SR};
use super::*;
use crate::automation::{Automation, Node, TARGET_TRACK_VOL};

const LEN: u64 = SR as u64;
const DC: f32 = 0.25;

#[test]
fn v3090_a_stretched_curve_is_heard_over_its_new_length() {
    let mut r = rig("v3090", &[], None);
    let app = &mut r.app;
    // A constant signal, so every sample shows the level.
    app.assets[0] = Asset::audio(0, "dc".into(), PathBuf::from("dc.wav"), vec![DC; 6 * LEN as usize].into(), false);
    app.backend.engine.set_track_fx(0, TrackFx::default());
    app.backend.engine.set_track_on(1, false);
    let node = |t: u64, v| Node { t: t as i64, v, c: 0.0 };
    let curve = Arc::new(Automation {
        target: TARGET_TRACK_VOL.into(),
        len_samples: LEN as i64,
        nodes: vec![node(0, 0.2), node(LEN / 2, 1.0), node(LEN, 0.6)],
    });
    let k = app.assets.len() as u32;
    app.assets.push(Asset::automation_asset(k, "v3090".into(), PathBuf::new(), curve.clone(), false));
    let lane = app.arr.add_lane(0);
    let second = AT + 4 * LEN;
    app.arr.insert(0, lane, Clip::new(k, AT).stretch_right_to(AT + 3 * LEN, LEN));
    app.arr.insert(0, lane, Clip::new(k, second));

    // The level at a timeline position, worked out by hand.
    let line = |a: f32, b: f32, u: f32| a + (b - a) * u.clamp(0.0, 1.0);
    let want = |pos: u64| {
        let (start, len) = if pos < second { (AT, 3 * LEN) } else { (second, LEN) };
        let u = (pos - start) as f32 / len as f32 * 2.0;
        DC * if u < 1.0 { line(0.2, 1.0, u) } else { line(1.0, 0.6, u - 1.0) }
    };
    r.publish();
    let got = pcm(&r.export("project")[0].1);
    let end = AT + 6 * LEN - 2_048;
    // The level ramps where the second clip takes over.
    let near_jump = |pos: u64| pos.abs_diff(second) < 2_048;
    for pos in (AT + 2_048..end).step_by(499).filter(|p| !near_jump(*p)) {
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
        assert!(
            near_jump(pos) || (heard - want(pos)).abs() < 4e-3,
            "playback: block at {pos} is {heard}, expected {}",
            want(pos)
        );
    }
    r.stop();
    assert_eq!(r.app.assets[k as usize].automation.as_ref(), Some(&curve), "the curve itself does not change");
}
