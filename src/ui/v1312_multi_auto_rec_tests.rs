//! v1312 (card t_0385a7df): every selected track records its own automation.
//! Pins press the real strip REC/STOP buttons and drag the real strip faders,
//! advancing the transport between drag frames, then read the written lanes.
use super::tests::{click_pt, frame, galley_centers, headless_app, moved};
use super::*;

const SR: u64 = 48_000;

/// Tracks 1 and 3 selected (ctrl-click), only the `auto` source ticked.
fn rig(tag: &str) -> (App, egui::Context) {
    let mut app = headless_app(tag);
    app.show_master = false;
    app.show_rack = false;
    app.show_midi = false;
    app.show_binds = false;
    app.sample_rate = SR as u32;
    app.backend.engine.set_sample_rate(SR as u32);
    for t in 0..4 {
        app.rec_src[t] = RecSrc {
            audio: false,
            preview: false,
            midi: false,
            auto: true,
        };
    }
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, vec![]);
    app.select_track_click(2, true, false);
    frame(&mut app, &ctx, vec![]);
    (app, ctx)
}

fn press(p: egui::Pos2, down: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos: p,
        button: egui::PointerButton::Primary,
        pressed: down,
        modifiers: Default::default(),
    }
}

/// Drag strip `t`'s `caption` fader by `dx`, the transport at `at` seconds on
/// the press and a quarter second later on every following frame.
fn drag_fader(app: &mut App, ctx: &egui::Context, caption: &str, t: usize, dx: f32, at: u64) {
    let cap = galley_centers(app, ctx, caption, true)[t];
    // The fader starts just right of the fixed 30px caption cell.
    let from = cap + egui::vec2(60.0, 0.0);
    let at = at * SR;
    app.backend.engine.force_pos(at);
    frame(app, ctx, vec![moved(from), press(from, true)]);
    for k in 1..=3u64 {
        app.backend.engine.force_pos(at + k * SR / 4);
        let p = from + egui::vec2(dx * k as f32 / 3.0, 0.0);
        frame(app, ctx, vec![moved(p)]);
    }
    frame(app, ctx, vec![press(from + egui::vec2(dx, 0.0), false)]);
}

/// The automation lanes placed on track `t`: (target, node values).
fn written(app: &App, t: usize) -> Vec<(String, Vec<f32>)> {
    let mut out: Vec<(String, Vec<f32>)> = app.arr.tracks[t]
        .lanes
        .iter()
        .flat_map(|l| l.clips.iter())
        .filter_map(|c| {
            app.assets
                .iter()
                .find(|a| a.id == c.asset)
                .and_then(|a| a.automation.as_deref())
        })
        .map(|a| (a.target.clone(), a.nodes.iter().map(|n| n.v).collect()))
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn armed(app: &App) -> Vec<usize> {
    (0..MAX_LOOPS).filter(|&t| app.auto_rec[t].armed).collect()
}

#[test]
fn v1312_every_selected_track_writes_its_own_automation() {
    let (mut app, ctx) = rig("v1312own");
    let recs = galley_centers(&mut app, &ctx, "REC", true);
    click_pt(&mut app, &ctx, recs[2]);
    assert_eq!(armed(&app), [0, 2], "{}", app.status);
    let vol0 = app.trk_vol;
    let pan0 = app.trk_pan;

    // One pass: track 1's volume, then track 3's volume and pan.
    drag_fader(&mut app, &ctx, "vol", 0, -30.0, 1);
    let v1 = vol_amp(app.trk_vol[0]);
    assert_eq!(app.trk_vol[2], vol0[2], "track 1's fader stays on track 1");
    drag_fader(&mut app, &ctx, "vol", 2, -60.0, 3);
    let v3 = vol_amp(app.trk_vol[2]);
    assert_eq!(vol_amp(app.trk_vol[0]), v1, "track 3's fader stays on track 3");
    drag_fader(&mut app, &ctx, "pan", 2, 30.0, 5);
    let p3 = pan01(app.trk_pan[2]);
    assert_eq!(app.trk_pan[0], pan0[0]);

    app.backend.engine.force_pos(7 * SR);
    let mut stops = galley_centers(&mut app, &ctx, "STOP", true);
    stops.retain(|p| p.y > 80.0);
    click_pt(&mut app, &ctx, stops[0]);
    assert_eq!(armed(&app), [0usize; 0]);

    let one = written(&app, 0);
    assert_eq!(one.len(), 1, "{one:?}");
    assert_eq!(one[0].0, crate::automation::TARGET_TRACK_VOL);
    assert!(one[0].1.len() >= 3, "{one:?}");
    assert_eq!(one[0].1.last(), Some(&v1), "{one:?}");

    let three = written(&app, 2);
    assert_eq!(three.len(), 2, "{three:?}");
    assert_eq!(three[0].0, crate::automation::TARGET_TRACK_PAN);
    assert_eq!(three[0].1.last(), Some(&p3), "{three:?}");
    assert_eq!(three[1].0, crate::automation::TARGET_TRACK_VOL);
    assert_eq!(three[1].1.last(), Some(&v3), "{three:?}");
    assert_ne!(v1, v3, "the two tracks hold different curves");

    assert!(written(&app, 1).is_empty() && written(&app, 3).is_empty());
}

#[test]
fn v1312_a_master_control_stays_with_the_recorder_that_holds_it() {
    let (mut app, _ctx) = rig("v1312master");
    app.backend.engine.force_pos(0);
    app.toggle_record_track(2);
    app.set_master_midi(40);
    // A lower-numbered recorder arms mid-pass; the take must not split.
    app.backend.engine.force_pos(SR);
    app.toggle_record_track(0);
    assert_eq!(armed(&app), [0, 2], "{}", app.status);
    app.set_master_midi(80);
    app.backend.engine.force_pos(2 * SR);
    app.set_master_midi(100);
    app.backend.engine.force_pos(3 * SR);
    app.toggle_record_track(2);
    app.toggle_record_track(0);
    assert!(written(&app, 0).is_empty(), "{:?}", written(&app, 0));
    let three = written(&app, 2);
    assert_eq!(three.len(), 1, "{three:?}");
    assert_eq!(three[0].0, crate::automation::TARGET_MASTER_VOL);
    assert_eq!(three[0].1, [vol_amp(40), vol_amp(80), vol_amp(100)]);
}
