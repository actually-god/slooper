//! v2510 (card t_b3ffa7af): automation clips for volume, gain, pan, mute and the
//! master volume are in the exported file, in every scope, and the file follows
//! the same levels as the real audio callback.
use super::tests::frame;
use super::v2480_export_playhead_pins::{pcm, rig, Rig, AT, SCOPES};
use super::*;
use crate::automation::{self as au, Automation, Node};

/// A constant signal, so every sample shows the level.
const DC: f32 = 0.25;
const LEN: u64 = 72_000;
/// Clip A: starts 3000 samples into its curve, plays 1.5 curves, then holds.
const A: u64 = AT + 6_000;
const A_LEN: u64 = 12_000;
const A_CUT: u64 = 3_000;
const A_PLAY: u64 = 18_000;
/// Clip B takes over while A holds.
const B: u64 = A + 30_000;
const B_LEN: u64 = 6_000;
/// The strip as the user left it.
const VOL: u8 = 110;
const GAIN: u8 = 70;
const PAN: u8 = 40;
const MASTER: u8 = 105;

const TARGETS: [&str; 5] =
    [au::TARGET_TRACK_VOL, au::TARGET_TRACK_GAIN, au::TARGET_TRACK_PAN, au::TARGET_TRACK_MUTE, au::TARGET_MASTER_VOL];

/// (from, to) of the two curves.
fn values(target: &str) -> [(f32, f32); 2] {
    match target {
        au::TARGET_TRACK_PAN => [(0.5, 1.0), (0.0, 0.4)],
        au::TARGET_TRACK_MUTE => [(0.0, 1.0), (1.0, 0.0)],
        _ => [(0.2, 1.6), (1.0, 0.5)],
    }
}

/// The curve's value at a timeline position, worked out by hand.
fn curve(target: &str, pos: u64) -> Option<f32> {
    let [a, b] = values(target);
    let line = |(from, to): (f32, f32), u: f32| from + (to - from) * u;
    if pos >= B {
        Some(line(b, (pos - B).min(B_LEN - 1) as f32 / B_LEN as f32))
    } else if pos >= A {
        let t = ((pos - A).min(A_PLAY - 1) + A_CUT) % A_LEN;
        Some(line(a, t as f32 / A_LEN as f32))
    } else {
        None
    }
}

/// The sample the export should hold at a timeline position.
fn want(target: &str, pos: u64) -> f32 {
    if !(AT..AT + LEN).contains(&pos) {
        return 0.0;
    }
    let v = curve(target, pos);
    let on = |t: &str, hand: f32| v.filter(|_| t == target).unwrap_or(hand);
    if on(au::TARGET_TRACK_MUTE, 0.0) >= 0.5 {
        return 0.0;
    }
    let th = on(au::TARGET_TRACK_PAN, pan01(PAN)) * std::f32::consts::FRAC_PI_2;
    let master = if target == au::TARGET_MASTER_VOL { on(target, vol_amp(MASTER)) } else { 1.0 };
    DC * on(au::TARGET_TRACK_VOL, vol_amp(VOL))
        * on(au::TARGET_TRACK_GAIN, gain_amp(GAIN))
        * (th.cos() + th.sin())
        * std::f32::consts::FRAC_1_SQRT_2
        * master
}

/// The constant signal on track 1 with the two clips on its second lane; a master
/// curve sits on track 3. Track 2 keeps its note and is switched off.
fn song(target: &str) -> Rig {
    let mut r = rig("v2510", &[], None);
    let app = &mut r.app;
    app.assets[0] = Asset::audio(0, "dc".into(), PathBuf::from("dc.wav"), vec![DC; LEN as usize].into(), false);
    app.backend.engine.set_track_fx(0, TrackFx::default());
    app.backend.engine.set_track_on(1, false);
    app.set_trk_vol(0, VOL);
    app.set_trk_gain(0, GAIN);
    app.set_trk_pan(0, PAN);
    app.set_master_midi(MASTER);
    let t = if target == au::TARGET_MASTER_VOL { 2 } else { 0 };
    let lane = app.arr.add_lane(t);
    for ((from, to), len, at) in [(values(target)[0], A_LEN, A), (values(target)[1], B_LEN, B)] {
        let id = app.assets.len() as u32;
        let curve = Automation {
            target: target.into(),
            len_samples: len as i64,
            nodes: vec![Node { t: 0, v: from, c: 0.0 }, Node { t: len as i64, v: to, c: 0.0 }],
        };
        app.assets.push(Asset::automation_asset(id, format!("{target}-{at}"), PathBuf::new(), Arc::new(curve), false));
        let mut clip = Clip::new(id, at);
        if at == A {
            (clip.cut, clip.play_len) = (A_CUT, Some(A_PLAY));
        }
        app.arr.insert(t, lane, clip);
    }
    r.sel = vec![(0, 0, 0), (t, lane, 0), (t, lane, 1)];
    r.publish();
    frame(&mut r.app, &r.ctx, vec![]);
    r
}

/// One scope's file for track 1, as levels by timeline position.
fn file(r: &mut Rig, scope: &str) -> Vec<f32> {
    let mut out = if scope == "selection" { vec![0.0; AT as usize] } else { Vec::new() };
    out.extend(pcm(&r.export(scope)[0].1).iter().map(|v| *v as f32 / 32_768.0));
    out
}

/// `got` must lie in the range `want` covers from `back` samples before `pos` to
/// `ahead` after it.
fn near(got: f32, want: impl Fn(u64) -> f32, pos: u64, (back, ahead): (u64, u64)) -> bool {
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    for p in (pos.saturating_sub(back)..=pos + ahead).step_by(16).chain([pos]) {
        (lo, hi) = (lo.min(want(p)), hi.max(want(p)));
    }
    (lo - 5e-4..=hi + 5e-4).contains(&got)
}

fn check_target(target: &str) {
    let mut r = song(target);
    let mut project = Vec::new();
    for scope in SCOPES.iter().filter(|s| **s != "track 2") {
        let got = file(&mut r, scope);
        assert!(got.len() as u64 >= AT + LEN, "{target}, {scope}: {} samples", got.len());
        for pos in (AT..AT + LEN).step_by(37) {
            let x = got[pos as usize];
            assert!(
                near(x, |p| want(target, p.clamp(AT, AT + LEN - 1)), pos, (256, 256)),
                "{target}, {scope}: sample {pos} is {x}, expected {}",
                want(target, pos)
            );
        }
        if *scope == "project" {
            project = got;
        }
    }

    // The same project through the real callback, block by block.
    let e = r.app.backend.engine.clone();
    e.seek_to(0);
    e.set_transport(true);
    let at = |p: u64| project.get(p as usize).map_or(0.0, |x| x.abs());
    // The test callback has a master fader of its own: at 0 dB before A, then one
    // block on its way to the curve.
    let first = if target == au::TARGET_MASTER_VOL { A + 1_024 } else { 0 };
    while e.pos() < AT + LEN {
        let pos = e.pos();
        let heard = (r.block)();
        // Playback reaches a new level one block later.
        assert!(pos < first || near(heard, at, pos, (512, 512)), "{target}: block at {pos} plays {heard}, file {}", at(pos));
    }
    r.stop();

    // Playing moved the controls on screen; the file is the same.
    if target == au::TARGET_MASTER_VOL {
        r.app.backend.gain.store(0.5f32.to_bits(), std::sync::atomic::Ordering::Relaxed);
        frame(&mut r.app, &r.ctx, vec![]);
        assert_ne!(r.app.master_midi, MASTER, "the fader follows the curve");
    }
    assert!(file(&mut r, "project") == project, "{target}: the export follows the playhead");
}

#[test]
fn v2510_volume_curve_is_in_the_export() {
    check_target(au::TARGET_TRACK_VOL);
}

#[test]
fn v2510_gain_curve_is_in_the_export() {
    check_target(au::TARGET_TRACK_GAIN);
}

#[test]
fn v2510_pan_curve_is_in_the_export() {
    check_target(au::TARGET_TRACK_PAN);
}

#[test]
fn v2510_mute_curve_is_in_the_export() {
    check_target(au::TARGET_TRACK_MUTE);
}

#[test]
fn v2510_master_curve_is_in_the_export() {
    check_target(au::TARGET_MASTER_VOL);
}

/// Curve clips that are not selected change nothing in a selection export, and a
/// switched-off track's curves change nothing in a project export.
#[test]
fn v2510_only_the_curves_that_play_are_exported() {
    let flat = |x: &[f32], what: &str| {
        let first = x[AT as usize];
        assert!(first > 0.01 && x[AT as usize..(AT + LEN) as usize].iter().all(|v| *v == first), "{what}");
    };
    for target in TARGETS {
        let mut r = song(target);
        let all = r.sel.clone();
        r.sel.truncate(1);
        flat(&file(&mut r, "selection"), &format!("{target}: only the audio clip is selected"));
        // B alone: the strip as set by hand up to B.
        r.sel = vec![all[0], all[2]];
        let got = file(&mut r, "selection");
        flat(&[&got[..B as usize - 256], &vec![got[AT as usize]; LEN as usize]].concat(), &format!("{target}: before B"));
        let end = (AT + LEN - 1) as usize;
        assert!((got[end] - want(target, end as u64)).abs() < 5e-4, "{target}: B holds");
    }
    let mut r = song(au::TARGET_MASTER_VOL);
    r.app.backend.engine.set_track_on(2, false);
    flat(&file(&mut r, "project"), "the master curve's track is off");
}

/// The master fader before its curve starts: moved by hand after playback, and
/// left where the curve put it once the curve is gone.
#[test]
fn v2510_master_fader_by_hand_reaches_the_export() {
    let mut r = song(au::TARGET_MASTER_VOL);
    let level = |r: &mut Rig| file(r, "project")[AT as usize + 100];
    let one = level(&mut r) / vol_amp(MASTER);
    r.app.set_master_midi(60);
    assert!((level(&mut r) - one * vol_amp(60)).abs() < 2e-4, "before the next frame");
    frame(&mut r.app, &r.ctx, vec![]);
    assert!((level(&mut r) - one * vol_amp(60)).abs() < 2e-4, "after it");
    // A curve moves the fader, then its clips are removed and put back.
    r.app.backend.gain.store(vol_amp(100).to_bits(), std::sync::atomic::Ordering::Relaxed);
    frame(&mut r.app, &r.ctx, vec![]);
    assert!((level(&mut r) - one * vol_amp(60)).abs() < 2e-4, "still the hand");
    let lanes = std::mem::take(&mut r.app.arr.tracks[2].lanes);
    assert!((level(&mut r) - one).abs() < 2e-4, "no curve: the fader is not in the file");
    r.app.arr.tracks[2].lanes = lanes;
    assert!((level(&mut r) - one * vol_amp(100)).abs() < 2e-4, "the value the curve left");
}
