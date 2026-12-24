//! v1302: the additive instrument window charts its partial levels. The bars
//! are checked against audio rendered by the real `additive.rs`, so the chart
//! cannot drift from the DSP.
use super::tests::headless_app;
use super::v1093_native_synth_scroll_pins::{extent, run, Kind};
use super::*;
use egui::epaint::{ClippedShape, Shape};

const TITLE: &str = "Partial levels";
const OUTPUT: &str = "Output waveform / spectrum";
const SR: usize = 48_000;

fn texts(shapes: &[ClippedShape]) -> Vec<(String, egui::Rect)> {
    shapes.iter().filter_map(|s| match &s.shape {
        Shape::Text(t) if s.clip_rect.contains(t.pos) => {
            Some((t.galley.text().to_string(), t.galley.rect.translate(t.pos.to_vec2())))
        }
        _ => None,
    }).collect()
}

fn find(shapes: &[ClippedShape], want: &str) -> egui::Rect {
    let all = texts(shapes);
    all.iter().find(|(s, _)| s == want)
        .unwrap_or_else(|| panic!("{want:?} must be visible; got {:?}", all.iter().map(|t| &t.0).collect::<Vec<_>>()))
        .1
}

/// The painted bars between the chart caption and the output caption,
/// left to right: (rect, is a partial in the bank).
fn bars(shapes: &[ClippedShape]) -> Vec<(egui::Rect, bool)> {
    let top = find(shapes, TITLE).bottom();
    let bottom = find(shapes, OUTPUT).top();
    let pal = crate::kit::active_palette();
    let mut out: Vec<_> = shapes.iter().filter_map(|s| match &s.shape {
        Shape::Rect(r) if r.rect.top() >= top && r.rect.bottom() <= bottom && r.rect.width() < 9.0
            && (r.fill == pal.spec_trace || r.fill == pal.muted) => Some((r.rect, r.fill == pal.spec_trace)),
        _ => None,
    }).collect();
    out.sort_by(|a, b| a.0.left().total_cmp(&b.0.left()));
    out
}

fn in_bank(shapes: &[ClippedShape]) -> usize {
    bars(shapes).iter().filter(|b| b.1).count()
}

fn open(tag: &str, stem: &str) -> (App, egui::Context) {
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    app.show_rack = false;
    app.show_mixer = false;
    app.show_master = false;
    app.set_track_synth_stem(0, stem);
    assert!(app.track_synth_inst[0].is_some(), "{stem} must bind: {}", app.status);
    app.synth_win = Some(0);
    for _ in 0..4 {
        run(&mut app, &ctx, vec![]);
    }
    (app, ctx)
}

fn inst(app: &App) -> std::sync::Arc<crate::synth::Instance> {
    match app.track_synth_inst[0].as_ref().map(|h| h.as_ref()) {
        Some(SynthHandle::Script(i)) => i.clone(),
        _ => panic!("additive is a script synth"),
    }
}

/// Amplitude of each harmonic of A2 (110 Hz) in a steady note rendered by a
/// fresh instance holding `values`, relative to the loudest.
fn rendered(app: &App, mut values: Vec<f32>) -> Vec<f32> {
    // Flat envelope, no vibrato, no per-partial decay.
    for (k, v) in [(9, 0.0), (10, 0.0), (11, 1.0), (13, 0.0), (15, 0.0)] {
        values[k] = v;
    }
    let voice = app.synth_registry.create_instance("additive", SR as f64, &values).expect("instance");
    let mut params = [0.0f32; crate::synth::MAX_PARAMS];
    voice.read_params(&mut params);
    voice.note_on(0, 45, 127);
    let mut skip = vec![0.0f32; SR / 10];
    let mut out = vec![0.0f32; SR];
    // SAFETY: this test owns the instance.
    unsafe {
        voice.process_into(&mut skip, &params);
        voice.process_into(&mut out, &params);
    }
    // One second holds a whole number of cycles of every harmonic.
    let amps: Vec<f32> = (1..=32).map(|h| {
        let step = std::f64::consts::TAU * 110.0 * h as f64 / SR as f64;
        let (re, im) = out.iter().enumerate().fold((0.0, 0.0), |(re, im), (i, &x)| {
            let (sin, cos) = (step * i as f64).sin_cos();
            (re + f64::from(x) * cos, im + f64::from(x) * sin)
        });
        f64::hypot(re, im) as f32
    }).collect();
    let peak = amps.iter().copied().fold(0.0, f32::max);
    assert!(peak > 0.0, "the note must sound");
    amps.iter().map(|a| a / peak).collect()
}

#[test]
fn v1302_partial_bars_match_the_rendered_note() {
    if !crate::fx::rustc_available() {
        return;
    }
    let (mut app, ctx) = open("v1302-dsp", "additive");
    // (param index, value), each patch applied on top of the previous one.
    let patches: [&[(usize, f32)]; 4] = [
        &[],
        &[(1, 9.7), (2, -0.8), (3, 1.0)],
        &[(1, 32.0), (4, -1.0), (5, 0.0), (6, 0.7)],
        &[(1, 24.0), (7, 1800.0), (8, 1.0), (6, 0.4)],
    ];
    for patch in patches {
        for &(k, v) in patch {
            inst(&app).set_param(k, v);
        }
        run(&mut app, &ctx, vec![]);
        let bars = bars(&run(&mut app, &ctx, vec![]));
        assert_eq!(bars.len(), 32, "{patch:?}: one slot per harmonic");
        let values = inst(&app).values();
        let np = values[1] as usize;
        assert_eq!(bars.iter().filter(|b| b.1).count(), np, "{patch:?}: bars in the bank");
        let full = bars.iter().map(|b| b.0.height()).fold(0.0, f32::max);
        assert!(full > 40.0, "{patch:?}: the loudest partial fills the chart");
        let want = rendered(&app, values);
        for (i, ((bar, live), amp)) in bars.iter().zip(&want).enumerate() {
            assert!((bar.width() - bars[0].0.width()).abs() < 0.01, "equal width");
            if i < np {
                // A live partial never paints below 1 px.
                let height = (amp * full).max(1.0);
                assert!(*live && (bar.height() - height).abs() < 1.0,
                    "{patch:?}: partial {} is {} px, the note says {height}", i + 1, bar.height());
            } else {
                assert!(!live && *amp < 1e-3, "{patch:?}: partial {} is outside the bank", i + 1);
            }
        }
    }
}

#[test]
fn v1302_partial_chart_follows_a_slider_drag() {
    let (mut app, ctx) = open("v1302-drag", "additive");
    let pos = app.dyn_wins.iter().position(|w| w.kind == DynKind::Synth(0)).expect("synth window");
    // Float it so the forced rect is honoured (the v89 idiom).
    app.dyn_wins[pos].dock = [0, 1, 0];
    let idx = 4 + pos;
    extent(&mut app, &ctx, idx, Kind::Synth, [20.0, 20.0, 580.0, 780.0]);
    let shapes = run(&mut app, &ctx, vec![]);
    assert!(find(&shapes, TITLE).bottom() + crate::kit::PARTIAL_VIEW_H <= find(&shapes, OUTPUT).top(),
        "chart sits above the output plots");
    assert_eq!(in_bank(&shapes), 16, "factory bank");
    let y = find(&shapes, "partials").center().y;
    let from = egui::pos2(find(&shapes, TITLE).left() + 50.0, y);
    let to = egui::pos2(from.x + 400.0, y);
    let button = |pos, pressed| egui::Event::PointerButton {
        pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default(),
    };
    run(&mut app, &ctx, vec![egui::Event::PointerMoved(from)]);
    run(&mut app, &ctx, vec![button(from, true)]);
    run(&mut app, &ctx, vec![egui::Event::PointerMoved(to)]);
    run(&mut app, &ctx, vec![button(to, false)]);
    run(&mut app, &ctx, vec![egui::Event::PointerGone]);
    let shapes = run(&mut app, &ctx, vec![]);
    assert_eq!(inst(&app).values()[1], 32.0, "premise: the drag reached the partials slider");
    assert_eq!(in_bank(&shapes), 32, "the chart follows it");
}

#[test]
fn v1302_only_the_additive_instrument_has_partial_levels() {
    for (file, _) in crate::synth::BUNDLED {
        let Some(stem) = file.strip_suffix(".rs").filter(|&s| s != "drums") else { continue };
        let (mut app, ctx) = open(&format!("v1302-{stem}"), stem);
        let shapes = run(&mut app, &ctx, vec![]);
        find(&shapes, OUTPUT); // premise: the editor painted
        let drawn = texts(&shapes).iter().any(|t| t.0 == TITLE);
        assert_eq!(drawn, stem == "additive", "{stem}: partial levels belong to additive alone");
    }
}
