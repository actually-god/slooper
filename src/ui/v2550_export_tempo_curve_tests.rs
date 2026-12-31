//! v2550 (card t_2a9d072e): a tempo curve is in the exported file, in every scope,
//! as in playback: synced effects follow it, clips and notes stay where they are.
//! The onsets are compared with positions worked out by hand and with the real
//! audio callback.
use super::tests::frame;
use super::v2480_export_playhead_pins::{pcm, rig, Rig, AT, SR};
use super::*;
use crate::automation::{Automation, Node, TARGET_MASTER_TEMPO};

/// A constant signal, so every sample shows the gate.
const DC: f32 = 0.5;
const LEN: u64 = 72_000;
/// The tempo ramp: from 90 to 180 BPM, then held.
const A: u64 = AT + 12_000;
const A_LEN: u64 = 24_000;
/// Gate cycles a beat, half of each open.
const RATE: f64 = 4.0;

fn bpm(pos: u64) -> f64 {
    if pos < A {
        120.0
    } else {
        (90.0 + 90.0 * (pos - A).min(A_LEN - 1) as f64 / A_LEN as f64).round()
    }
}

/// Whether the gate is open at `pos` when the tempo was last read at `read`.
/// `None` close to an edge.
fn open(pos: u64, read: u64) -> Option<bool> {
    // The position in beats is worked out from the timeline position and that tempo.
    let half = |p: u64| (p as f64 * bpm(read) / (60.0 * SR as f64) * RATE * 2.0).floor() as i64;
    // The gate takes some samples to close.
    (half(pos - 64) == half(pos + 2)).then_some(half(pos) % 2 == 0)
}

/// The constant signal on track 1 through the gater, the note on track 2, and with
/// `curve` the ramp on track 1's second lane.
fn song(curve: bool) -> Rig {
    let mut r = rig("v2550", &[], None);
    let app = &mut r.app;
    app.assets[0] = Asset::audio(0, "dc".into(), PathBuf::from("dc.wav"), vec![DC; LEN as usize].into(), false);
    app.remove_fx_row(0, 0);
    app.add_fx_script(0, "gater");
    let gater = app.fx_live[0][0].clone().expect("the gater runs");
    for (k, v) in [RATE as f32, 2.0, 0.5, 0.1, 0.0, 1.0, 1.0, 0.0, 1.0].into_iter().enumerate() {
        app.apply_fx_script_native(0, 0, k, v);
    }
    let slot = crate::audio::FxSlot::scripted(gater.clone(), gater.editor_desc().clone());
    app.backend.engine.set_track_fx(0, TrackFx { slots: Arc::new(vec![slot]) });
    r.sel = vec![(0, 0, 0)];
    if curve {
        let nodes = vec![Node { t: 0, v: 90.0, c: 0.0 }, Node { t: A_LEN as i64, v: 180.0, c: 0.0 }];
        let ramp = Automation { target: TARGET_MASTER_TEMPO.into(), len_samples: A_LEN as i64, nodes };
        let app = &mut r.app;
        app.assets.push(Asset::automation_asset(2, "ramp".into(), PathBuf::new(), Arc::new(ramp), false));
        let lane = app.arr.add_lane(0);
        app.arr.insert(0, lane, Clip::new(2, A));
        r.sel.push((0, lane, 0));
    }
    r.publish();
    frame(&mut r.app, &r.ctx, vec![]);
    r
}

/// The gate of `got` (levels by timeline position) opens and shuts where the curve's
/// tempo says, and not where the tempo set by hand would.
fn gated(got: &[f32], what: &str) {
    let full = got[AT as usize..].iter().fold(0.0f32, |m, x| m.max(x.abs()));
    assert!(full > 0.2, "{what}: peak {full}");
    let hand = |pos: u64| (pos as f64 * 120.0 / (60.0 * SR as f64) * RATE).fract() < 0.5;
    let (mut seen, mut moved) = ([0; 2], 0);
    for pos in (AT + 400..AT + LEN - 400).step_by(7) {
        // The tempo is read every 256 samples, and the gate takes 64 to close.
        let Some(want) = open(pos, pos).filter(|w| (pos - 320..pos).step_by(8).all(|r| open(pos, r) == Some(*w))) else {
            continue;
        };
        let x = got[pos as usize].abs() / full;
        assert!(if want { x > 0.9 } else { x < 0.1 }, "{what}: level {x} at {pos}, gate open: {want}");
        seen[usize::from(want)] += 1;
        moved += usize::from(hand(pos) != want);
    }
    assert!(seen[0] > 1_000 && seen[1] > 1_000 && moved > 500, "{what}: {seen:?} samples, {moved} off the old grid");
}

fn levels(wav: &[u8]) -> Vec<f32> {
    pcm(wav).iter().map(|v| *v as f32 / 32_768.0).collect()
}

#[test]
fn v2550_tempo_curve_is_in_the_export() {
    let mut plain = song(false);
    let mut r = song(true);
    let end = r.app.total_len() as usize;
    assert!(end as u64 >= AT + LEN && r.app.total_len() == plain.app.total_len());

    // Every track: the gate follows the curve, the note has not moved.
    let note = plain.export("track 2").remove(0).1;
    let onset = pcm(&note).iter().position(|v| v.abs() > 30).expect("the note sounds");
    assert!((AT as usize..AT as usize + 200).contains(&onset), "the note starts at {onset}");
    let files = r.export("every track");
    gated(&levels(&files[0].1), "every track");
    assert!(files[1].1 == note, "every track: the note plays as without the curve");
    assert!(r.export("track 2")[0].1 == note, "track 2");

    let track = levels(&r.export("track 1")[0].1);
    gated(&track, "track 1");
    let sel = levels(&r.export("selection")[0].1);
    assert_eq!(sel.len() as u64, LEN, "the selection is as long as its clips");
    gated(&[vec![0.0; AT as usize], sel].concat(), "selection");
    // The whole project is the two tracks together.
    let mix = levels(&r.export("project")[0].1);
    let rest: Vec<f32> = mix.iter().zip(levels(&note)).map(|(m, n)| m - n).collect();
    gated(&rest, "project");
    for (what, len) in [("track", track.len()), ("note", pcm(&note).len()), ("project", mix.len())] {
        assert_eq!(len, end, "{what}: the whole timeline");
    }

    // The same project through the real callback, block by block.
    let e = r.app.backend.engine.clone();
    e.set_track_on(1, false);
    e.seek_to(0);
    e.set_transport(true);
    let full = track.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    let mut heard = [0; 2];
    while e.pos() < AT + LEN - 1_024 {
        let pos = e.pos();
        let level = (r.block)() / full;
        // Playback fades a starting track in over its first block.
        if pos < AT + 1_024 {
            continue;
        }
        // It reads the tempo at the start of each block, so the gate can also open or
        // shut right there.
        let gate: Vec<_> = (pos..pos + 512).map(|p| open(p, pos)).collect();
        let was_shut = open(pos - 1, pos - 512) == Some(false);
        if was_shut && gate.iter().all(|g| *g == Some(false)) {
            assert!(level < 0.1, "block at {pos} plays {level}");
            heard[0] += 1;
        } else if gate.iter().filter(|g| **g == Some(true)).count() > 64 {
            assert!(level > 0.9, "block at {pos} plays {level}");
            heard[1] += 1;
        }
    }
    assert!(heard[0] > 10 && heard[1] > 20, "{heard:?}");

    // Playing moved the tempo on screen; the file is the same.
    frame(&mut r.app, &r.ctx, vec![]);
    assert_ne!(r.app.metro_bpm_parsed(), 120, "the box follows the curve");
    assert!(levels(&r.export("track 1")[0].1) == track, "the export follows the playhead");
    r.stop();

    // A curve that is not selected changes nothing.
    r.sel.truncate(1);
    assert!(r.export("selection")[0].1 == plain.export("selection")[0].1, "only the sound is selected");
}
