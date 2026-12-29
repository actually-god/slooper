//! v2080 (card t_da2cc2ac): the granular "start %" slider moves where grains
//! read the sample, as an offset from the spot the key picks. The view and the
//! audio must agree, 0 must be the old sound, and older saves load as 0.
use super::grain_view::START;
use super::v1093_native_synth_scroll_pins::{extent, run, Kind};
use super::v1303_grain_window_pins::{drawn, find, inst, open, rendered, set, texts, LEN, SR};
use super::*;

const C4: f64 = 60.0 / 127.0 * 0.999;

/// Where a C4 grain starts with the slider at `pct`, in frames.
fn expected(pct: f64) -> f64 {
    (C4 + pct / 100.0).rem_euclid(1.0) * LEN as f64
}

#[test]
fn v2080_start_moves_the_drawn_and_the_heard_grains() {
    if !crate::fx::rustc_available() {
        return;
    }
    let (mut app, ctx) = open("v2080-dsp", "granular");
    assert_eq!(inst(&app).values()[START.0], 0.0, "starts at the key's own position");
    // -80 and 60 wrap round an end of the sample.
    for pct in [0.0f32, 25.0, -30.0, -80.0, 60.0, 100.0, -100.0] {
        let d = set(&mut app, &ctx, &[(2, 60.0), (4, 0.0), (7, 0.0), (8, 0.0), (START.0, pct)]);
        let want = expected(f64::from(pct));
        let line = d.line.expect("start line");
        assert!((line - want).abs() < 100.0, "{pct}%: line at {line}, want {want}");
        for (start, _) in rendered(&app, 0.0) {
            assert!((start - want).abs() < 150.0, "{pct}%: a grain reads from {start}, want {want}");
        }
    }
}

#[test]
fn v2080_held_note_follows_start() {
    if !crate::fx::rustc_available() {
        return;
    }
    let (app, _ctx) = open("v2080-held", "granular");
    // The sample is a rising ramp, so the level tells the position.
    let level = |from: f32, to: f32| {
        let v = app
            .synth_registry
            .create_instance("granular", f64::from(SR), &[0.0, 0.8, 40.0, 30.0, 0.0, 0.0, 0.0, 0.0, 1.0, from])
            .expect("instance");
        let mut out = vec![0.0f32; SR as usize];
        let mut params = [0.0f32; crate::synth::MAX_PARAMS];
        v.note_on(0, 60, 127);
        for (n, half) in out.chunks_mut(SR as usize / 2).enumerate() {
            v.set_param(START.0, if n == 0 { from } else { to });
            v.read_params(&mut params);
            // SAFETY: this test owns the instance.
            unsafe { v.process_into(half, &params) };
        }
        // Skip the grains that were already sounding at the change.
        let tail = &out[SR as usize / 2 + 4_800..];
        tail.iter().sum::<f32>() / tail.len() as f32
    };
    let (still, moved, there) = (level(0.0, 0.0), level(0.0, 40.0), level(40.0, 40.0));
    assert!(moved > still * 1.5, "the held note moved: {still} -> {moved}");
    assert!((moved / there - 1.0).abs() < 0.01, "and landed where a new note starts: {moved} vs {there}");
    // An offset that puts the playhead at frame 0 is a position like any other.
    let zero = level((-100.0 * C4) as f32, (-100.0 * C4) as f32);
    assert!(zero > 0.0 && zero < still * 0.1, "reads the beginning of the sample: {zero}");
}

#[test]
fn v2080_older_presets_and_projects_load_with_start_at_zero() {
    if !crate::fx::rustc_available() {
        return;
    }
    let (mut app, _ctx) = open("v2080-old", "granular");
    let old = vec![0.0f32, 0.5, 90.0, 20.0, 8.0, 7.0, 2.0, 0.3, 0.4];
    let mut want = old.clone();
    want.push(0.0);

    let rec = crate::config::SynthPresetSave { synth: "granular".into(), name: "old".into(), values: old.clone() };
    let dir = App::synth_preset_dir("granular");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("old.json"), serde_json::to_string(&rec).unwrap()).unwrap();
    inst(&app).set_param(START.0, 40.0);
    app.synth_preset_apply(0, "old");
    assert_eq!(inst(&app).values(), want, "preset: {}", app.status);

    // The ramp has no file to load back.
    app.assets.clear();
    app.track_synth_params[0] = old;
    app.do_save("old");
    let path = crate::project::project_path(&app.projects_dir(), "old");
    inst(&app).set_param(START.0, 40.0);
    app.track_synth_params[0] = inst(&app).values();
    app.test_load_all(&path);
    assert_eq!(inst(&app).values(), want, "project: {}", app.status);

    // A newer project keeps its own value.
    inst(&app).set_param(START.0, -35.0);
    app.track_synth_params[0] = inst(&app).values();
    app.do_save("new");
    let path = crate::project::project_path(&app.projects_dir(), "new");
    inst(&app).set_param(START.0, 0.0);
    app.track_synth_params[0] = inst(&app).values();
    app.test_load_all(&path);
    assert_eq!(inst(&app).values()[START.0], -35.0, "{}", app.status);
}

#[test]
fn v2080_start_slider_drags_explains_itself_and_automates() {
    if !crate::fx::rustc_available() {
        return;
    }
    let (mut app, ctx) = open("v2080-ui", "granular");
    let target = format!("synth:{}", START.0);
    assert!(auto_targets(&app, 0).contains(&(target.clone(), "synth \u{b7} start %".to_string())));
    // A curve's bottom, middle and top.
    for (at, want) in [(0.0, -100.0), (0.5, 0.0), (1.0, 100.0)] {
        assert_eq!(inst(&app).set_param_norm(START.0, at), Some(want));
    }
    assert!(app.apply_target_value(0, &target, 0.5));
    assert_eq!(app.track_synth_params[0][START.0], 0.0);

    let pos = app.dyn_wins.iter().position(|w| w.kind == DynKind::Synth(0)).expect("synth window");
    // Float it so the forced rect is honoured (the v89 idiom).
    app.dyn_wins[pos].dock = [0, 1, 0];
    extent(&mut app, &ctx, 4 + pos, Kind::Synth, [20.0, 10.0, 900.0, 830.0]);
    let shapes = run(&mut app, &ctx, vec![]);
    let y = find(&shapes, "start %").center().y;
    let from = egui::pos2(find(&shapes, "Grain window").left() + 30.0, y);
    let to = egui::pos2(from.x + 500.0, y);
    let button = |pos, pressed| egui::Event::PointerButton {
        pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default(),
    };
    run(&mut app, &ctx, vec![egui::Event::PointerMoved(from)]);
    let mut tip = String::new();
    for _ in 0..70 {
        let all = texts(&run(&mut app, &ctx, vec![]));
        if let Some((t, _)) = all.into_iter().find(|(t, _)| t.starts_with("Moves where grains start")) {
            tip = t;
            break;
        }
    }
    assert!(tip.contains("Held notes follow it") && tip.contains("range -100..100"), "hover text: {tip:?}");
    run(&mut app, &ctx, vec![button(from, true)]);
    run(&mut app, &ctx, vec![egui::Event::PointerMoved(to)]);
    run(&mut app, &ctx, vec![button(to, false)]);
    run(&mut app, &ctx, vec![egui::Event::PointerGone]);
    assert_eq!(inst(&app).values()[START.0], 100.0, "the drag reached the slider");
    assert_eq!(app.track_synth_params[0][START.0], 100.0, "and is saved");
    // +100% is one full turn: back at the key's own position.
    let line = drawn(&run(&mut app, &ctx, vec![])).line.expect("start line");
    assert!((line - expected(0.0)).abs() < 100.0, "{line}");
}
