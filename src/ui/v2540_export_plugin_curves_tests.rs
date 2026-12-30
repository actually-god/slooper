//! v2540 (card t_9ad74c84): automation clips for instrument and effect parameters
//! are in the exported file, in every scope, and the file follows the same values
//! as the real audio callback. The live instances are left alone.
use super::tests::frame;
use super::v2480_export_playhead_pins::{pcm, rig, Rig, AT, FX_OUT, SYNTH_GAIN};
use super::*;
use crate::automation::{Automation, Node};

/// The part of the file that is checked: the note is held all the way.
const LEN: u64 = 19_000;
/// Clip A: starts 1500 samples into its curve, plays 1.5 curves, then holds.
const A: u64 = AT + 4_000;
const A_LEN: u64 = 6_000;
const A_CUT: u64 = 1_500;
const A_PLAY: u64 = 9_000;
/// Clip B takes over while A holds.
const B: u64 = A + 11_000;
const B_LEN: u64 = 3_000;
/// Value by hand and the two curves, normalized.
const HAND: f32 = 0.4;
const RAMPS: [(f32, f32); 2] = [(0.1, 0.9), (0.7, 0.2)];

/// The normalized value at a timeline position, worked out by hand.
fn value(pos: u64) -> f32 {
    let line = |(from, to): (f32, f32), u: f32| from + (to - from) * u;
    if pos >= B {
        line(RAMPS[1], (pos - B).min(B_LEN - 1) as f32 / B_LEN as f32)
    } else if pos >= A {
        line(RAMPS[0], (((pos - A).min(A_PLAY - 1) + A_CUT) % A_LEN) as f32 / A_LEN as f32)
    } else {
        HAND
    }
}

/// Smallest and largest value within `reach` samples of `pos`.
fn around(pos: u64, reach: u64) -> (f32, f32) {
    let near = (pos.saturating_sub(reach)..=pos + reach).map(value);
    near.fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)))
}

/// Track `t` alone is on. Its level is proportional to the parameter under test.
fn song(t: usize) -> Rig {
    let mut r = rig("v2540", &[], None);
    r.app.apply_fx_script_native(0, 0, 4, 0.0); // overdrive "mix": dry, times "out"
    r.app.apply_fx_script_native(0, 0, 5, HAND * 2.0);
    match r.app.track_synth_inst[1].as_deref() {
        Some(SynthHandle::Script(fm)) => {
            fm.set_param(9, 1.0); // "bright": no filter
            fm.set_param(0, HAND);
        }
        _ => panic!("the rig plays the built-in FM"),
    }
    r.app.backend.engine.set_track_on(1 - t, false);
    r.sel = vec![(t, 0, 0)];
    r
}

/// Put the two curves on track `t`'s second lane.
fn automate(r: &mut Rig, t: usize, target: &str) {
    let lane = r.app.arr.add_lane(t);
    for ((from, to), len, at) in [(RAMPS[0], A_LEN, A), (RAMPS[1], B_LEN, B)] {
        let id = r.app.assets.len() as u32;
        let nodes = vec![Node { t: 0, v: from, c: 0.0 }, Node { t: len as i64, v: to, c: 0.0 }];
        let curve = Automation { target: target.into(), len_samples: len as i64, nodes };
        r.app.assets.push(Asset::automation_asset(id, format!("{target}-{at}"), PathBuf::new(), Arc::new(curve), false));
        let mut clip = Clip::new(id, at);
        if at == A {
            (clip.cut, clip.play_len) = (A_CUT, Some(A_PLAY));
        }
        r.app.arr.insert(t, lane, clip);
    }
    r.sel = vec![(t, 0, 0), (t, lane, 0), (t, lane, 1)];
    r.publish();
    frame(&mut r.app, &r.ctx, vec![]);
}

/// One scope's file for track `t`, by timeline position.
fn file(r: &mut Rig, t: usize, scope: &str) -> Vec<f32> {
    let mut out = if scope == "selection" { vec![0.0; AT as usize] } else { Vec::new() };
    let files = r.export(scope);
    let wav = if scope == "every track" { &files[t].1 } else { &files[0].1 };
    out.extend(pcm(wav).iter().map(|v| *v as f32 / 32_768.0));
    out
}

fn check(t: usize, target: &str) {
    let mut r = song(t);
    let scopes = ["project", "selection", ["track 1", "track 2"][t], "every track"];
    let plain = scopes.map(|s| file(&mut r, t, s));
    let by_hand = r.live(target);
    automate(&mut r, t, target);
    for (scope, plain) in scopes.iter().zip(&plain) {
        let got = file(&mut r, t, scope);
        let (mut loud, mut moved) = (0.0f32, 0.0f32);
        for pos in (AT..AT + LEN).step_by(7) {
            let (x, base) = (got[pos as usize], plain[pos as usize] / HAND);
            let (lo, hi) = around(pos, 256);
            let (a, b) = (base * lo, base * hi);
            assert!(
                (a.min(b) - 3e-4..=a.max(b) + 3e-4).contains(&x),
                "{target}, {scope}: sample {pos} is {x}, expected {}",
                base * value(pos)
            );
            loud = loud.max(x.abs());
            moved = moved.max((x - plain[pos as usize]).abs());
        }
        assert!(loud > 0.05 && moved > 0.05, "{target}, {scope}: peak {loud}, the curve changes it by {moved}");
    }
    assert_eq!(r.live(target), by_hand, "{target}: exports leave the live parameter alone");

    // The same project through the real callback, block by block.
    let e = r.app.backend.engine.clone();
    e.seek_to(0);
    e.set_transport(true);
    let mut heard = 0;
    while e.pos() < AT + LEN - 512 {
        let pos = e.pos();
        let level = (r.block)();
        // Playback fades a starting track in over its first block.
        if pos >= AT + 1_024 {
            let base = plain[0][pos as usize..][..512].iter().fold(0.0f32, |m, x| m.max(x.abs())) / HAND;
            // An instrument plays before the block's curves are read, so it follows
            // one block later.
            let (lo, hi) = around(pos, 512);
            assert!((base * lo - 2e-3..=base * hi + 2e-3).contains(&level), "{target}: block at {pos} plays {level}");
            heard += 1;
        }
    }
    assert!(heard > 20);

    // The curve has moved the live parameter; an export leaves it there.
    let live = r.live(target);
    assert!((live - by_hand).abs() > 0.05, "{target}: moved by the curve");
    let again = file(&mut r, t, "project");
    assert_eq!(r.live(target), live, "{target}: while playing");
    r.stop();
    assert!(again == file(&mut r, t, "project"), "{target}: the export follows the playhead");
    assert_eq!(r.live(target), live, "{target}: stopped");

    // A curve that is not selected changes nothing.
    r.sel.truncate(1);
    assert!(file(&mut r, t, "selection") == plain[1], "{target}: only the sound is selected");
}

#[test]
fn v2540_effect_curve_is_in_the_export() {
    check(0, FX_OUT);
}

#[test]
fn v2540_instrument_curve_is_in_the_export() {
    check(1, SYNTH_GAIN);
}
