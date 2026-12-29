//! v2250 (card t_715720b3): the granular window at its wider ranges: sliders
//! that keep small values easy, curves saved before the change, and the view.
use super::v1093_native_synth_scroll_pins::{extent, run, Kind};
use super::v1303_grain_window_pins::{find, inst, open, set, LEN, SR};
use super::*;

const C4: f64 = 60.0 / 127.0 * 0.999 * LEN as f64;

#[test]
fn v2250_new_curves_span_the_whole_range_and_old_ones_the_old() {
    if !crate::fx::rustc_available() {
        return;
    }
    let (mut app, _ctx) = open("v2250-auto", "granular");
    let desc = app.synth_registry.desc("granular").unwrap().clone();
    let old = [(2.0, 200.0), (1.0, 120.0), (0.0, 100.0), (-24.0, 24.0), (0.0, 12.0), (0.0, 2.0)];
    let new = [(1.0, 2000.0), (0.1, 500.0), (0.0, 2000.0), (-48.0, 48.0), (0.0, 48.0), (-4.0, 4.0)];
    let offered = auto_targets(&app, 0);
    for (k, (old, new)) in (2..8).zip(old.into_iter().zip(new)) {
        let pd = &desc.params[k];
        assert_eq!((pd.min, pd.max), new, "{}", pd.label);
        let (saved, full) = (format!("synth:{k}"), format!("synth:{k}:full"));
        assert!(offered.iter().any(|(id, _)| *id == full) && !offered.iter().any(|(id, _)| *id == saved));
        for (target, range) in [(&saved, old), (&full, new)] {
            for (n, want) in [(0.0, range.0), (1.0, range.1)] {
                assert!(app.apply_target_value(0, target, n));
                assert_eq!(inst(&app).values()[k], want, "{target} at {n}");
            }
        }
        // Reading a value and writing it back lands on the same value.
        for n in [0.0, 0.3, 0.8, 1.0] {
            let v = inst(&app).set_param_full(k, n).unwrap();
            assert!((pd.norm(v) - n).abs() < 1e-4, "{} {v}: {} vs {n}", pd.label, pd.norm(v));
        }
        assert_eq!(old_range_label(&offered, &saved).unwrap(), format!("synth \u{b7} {} (old range)", pd.label));
        assert_eq!(old_range_label(&offered, &full), None);
    }
    // Other settings, and other synths, keep their one target.
    assert_eq!(desc.params[1].target(1), "synth:1");
    assert_eq!(app.synth_registry.desc("fm").unwrap().params[2].target(2), "synth:2");
    // A knob bound before the change.
    let vb = crate::config::ValueBind {
        target: "synth:2".into(), track: 0, bind: MidiBind { ty: 0xb0, ch: 0, d1: 7 }, kind: 0, lo: 0, hi: 127,
    };
    app.value_binds.push(vb.clone());
    app.apply_value_binds(&vb.bind, Some(127));
    assert_eq!(inst(&app).values()[2], 200.0, "{}", app.status);
}

#[test]
fn v2250_small_values_get_a_wide_part_of_the_slider() {
    if !crate::fx::rustc_available() {
        return;
    }
    let (mut app, ctx) = open("v2250-log", "granular");
    let pos = app.dyn_wins.iter().position(|w| w.kind == DynKind::Synth(0)).expect("synth window");
    // Float it so the forced rect is honoured (the v89 idiom).
    app.dyn_wins[pos].dock = [0, 1, 0];
    extent(&mut app, &ctx, 4 + pos, Kind::Synth, [20.0, 10.0, 900.0, 830.0]);
    let button = |pos, pressed| egui::Event::PointerButton {
        pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default(),
    };
    // Slider ends, measured by dragging past them; then its middle.
    for (k, label, low, high) in [(2, "grain ms", 20.0, 80.0), (3, "density Hz", 3.0, 15.0), (4, "spray ms", 5.0, 30.0)] {
        let shapes = run(&mut app, &ctx, vec![]);
        let y = find(&shapes, label).center().y;
        let left = find(&shapes, "Grain window").left();
        let at = |app: &mut App, x: f32| {
            let p = egui::pos2(x, y);
            run(app, &ctx, vec![egui::Event::PointerMoved(p)]);
            run(app, &ctx, vec![button(p, true)]);
            run(app, &ctx, vec![button(p, false)]);
            run(app, &ctx, vec![egui::Event::PointerGone]);
            inst(app).values()[k]
        };
        let max = app.synth_registry.desc("granular").unwrap().params[k].max;
        let width = (20..400).step_by(4).map(|dx| dx as f32).find(|dx| at(&mut app, left + dx) == max).expect("right end");
        let v = at(&mut app, left + width / 2.0);
        assert!(v > low && v < high, "{label}: the middle of the slider is {v}");
    }
}

#[test]
fn v2250_view_is_right_at_the_new_limits() {
    if !crate::fx::rustc_available() {
        return;
    }
    let (mut app, ctx) = open("v2250-view", "granular");
    let len = LEN as f64;
    let calm = [(2, 40.0), (4, 0.0), (5, 0.0), (7, 0.0), (8, 1.0)];
    let mut at = |patch: &[(usize, f32)]| {
        let d = set(&mut app, &ctx, &[&calm[..], patch].concat());
        assert!(d.wave_columns > 300 && !d.outline.is_empty(), "{patch:?}: drawn");
        assert!(d.outline.iter().all(|p| p.0 > -1.0 && p.0 < len + 1.0 && (-0.01..=1.01).contains(&p.1)), "{patch:?}");
        assert!((d.line.expect("start line") - C4).abs() < 100.0, "{patch:?}: {:?}", d.line);
        d
    };
    let ends = |o: &[(f64, f64)]| o.iter().fold((f64::MAX, f64::MIN), |m, p| (m.0.min(p.0), m.1.max(p.0)));

    // Spray wider than the sample covers all of it.
    let (a, b) = at(&[(4, 2000.0)]).spray.expect("spray");
    assert!(a < 1.0 && b > len - 1.0, "spray {a}..{b}");
    // One second of scan either way; the bar wraps, so compare its length.
    for scan in [-0.5f32, 0.5] {
        assert!((at(&[(7, scan)]).scan_frames - 0.5 * f64::from(SR)).abs() < 100.0, "scan {scan}");
    }
    for scan in [-4.0, 4.0] {
        assert!((at(&[(7, scan)]).scan_frames - len).abs() < 2.0, "scan {scan} covers the sample");
    }
    // The shortest grain, as `granular.rs` shapes it: the square window's
    // ramps meet at 0.7 of full height, Hann reaches all of it.
    for (shape, top) in [(0.0, 0.7), (1.0, 1.0)] {
        let d = at(&[(2, 1.0), (8, shape)]);
        let high = d.outline.iter().fold(0.0f64, |m, p| m.max(p.1));
        assert!((high - top).abs() < 0.02, "1 ms, shape {shape}: {high}");
        let (a, b) = ends(&d.outline);
        assert!(b - a < 150.0, "1 ms is {} frames", b - a);
    }
    // 2 s, exactly one pass; four octaves down, a sixteenth of it.
    let (a, b) = ends(&at(&[(2, 2000.0)]).outline);
    assert!(b - a > len * 0.98, "2 s: {a}..{b}");
    let (a, b) = ends(&at(&[(2, 2000.0), (5, -48.0)]).outline);
    assert!((b - a - len / 16.0).abs() < 100.0, "-48 st: {}", b - a);
    // Four octaves up, 16 passes: level lines over the whole width, spread
    // over the height.
    let up = at(&[(2, 2000.0), (5, 48.0)]).outline;
    let heights: Vec<f64> = up.iter().map(|p| p.1).collect();
    assert!(up.len() >= 20 && ends(&up).0 < 1.0 && ends(&up).1 > len - 1.0, "{up:?}");
    assert!(heights.iter().any(|h| *h < 0.05) && heights.iter().any(|h| *h > 0.95), "{heights:?}");
}
