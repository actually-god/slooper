//! v1304: the `tri_osc` instrument window draws one cycle of its oscillator
//! mix. The trace is checked against audio rendered by the real `tri_osc.rs`,
//! so it cannot drift from the DSP.
use super::tests::headless_app;
use super::v1093_native_synth_scroll_pins::{extent, run, Kind};
use super::*;
use egui::epaint::{ClippedShape, Shape};

const TITLE: &str = "Oscillator mix";
const OUTPUT: &str = "Output waveform / spectrum";
const SR: f64 = 48_000.0;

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
    all.iter().find(|(s, _)| s.starts_with(want))
        .unwrap_or_else(|| panic!("{want:?} must be visible; got {:?}", all.iter().map(|t| &t.0).collect::<Vec<_>>()))
        .1
}

/// The painted trace as (0..1 across the bed, mix level).
fn trace(shapes: &[ClippedShape]) -> Vec<(f64, f64)> {
    let top = find(shapes, TITLE).bottom();
    let bottom = find(shapes, OUTPUT).top();
    let pal = crate::kit::active_palette();
    let bed = shapes.iter().find_map(|s| match &s.shape {
        Shape::Rect(r) if r.fill == pal.spec_bed && r.rect.top() >= top && r.rect.bottom() <= bottom => Some(r.rect),
        _ => None,
    }).expect("mix bed sits above the output plots");
    assert!((bed.height() - crate::kit::TRI_VIEW_H).abs() < 0.5);
    let path = shapes.iter().find_map(|s| match &s.shape {
        Shape::Path(p) if p.points.iter().all(|&q| bed.expand(0.5).contains(q)) => Some(p.points.clone()),
        _ => None,
    }).expect("the trace stays inside the bed");
    let half = bed.height() * 0.5 - 3.0;
    path.iter().map(|q| {
        (f64::from((q.x - bed.left()) / bed.width()), f64::from((bed.center().y - q.y) / half) * 3.2)
    }).collect()
}

fn level(trace: &[(f64, f64)], u: f64) -> f64 {
    let i = trace.partition_point(|p| p.0 < u).clamp(1, trace.len() - 1);
    let (a, b) = (trace[i - 1], trace[i]);
    a.1 + (b.1 - a.1) * (u - a.0) / (b.0 - a.0)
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
        _ => panic!("tri_osc is a script synth"),
    }
}

/// How far the rendered first sub cycle of A1 (55 Hz) is from the trace, at
/// its worst sample, in mix units. The filter is opened right up, leaving its
/// 0.75-sample delay; the first 100 samples are the attack.
fn worst(app: &App, mut values: Vec<f32>, trace: &[(f64, f64)]) -> f64 {
    for (k, v) in [(0, 0.8), (2, 0.0), (5, 16_000.0), (6, 0.0), (7, 0.0), (8, 0.001), (10, 0.0)] {
        values[k] = v;
    }
    let voice = app.synth_registry.create_instance("tri_osc", SR, &values).expect("instance");
    let mut params = [0.0f32; crate::synth::MAX_PARAMS];
    voice.read_params(&mut params);
    voice.note_on(0, 33, 127);
    let cycle = (SR / 27.5) as usize;
    let mut out = vec![0.0f32; cycle - 1];
    // SAFETY: this test owns the instance.
    unsafe { voice.process_into(&mut out, &params) };
    let sustain = 0.75 * 0.8 * 0.22;
    out.iter().enumerate().skip(100).map(|(n, &x)| {
        let u = 27.5 * (n as f64 + 1.0 - 0.75) / SR;
        (f64::from(x) / sustain - level(trace, u)).abs()
    }).fold(0.0, f64::max)
}

#[test]
fn v1304_mix_trace_matches_the_rendered_oscillators() {
    if !crate::fx::rustc_available() {
        return;
    }
    let (mut app, ctx) = open("v1304-dsp", "tri_osc");
    let mut seen: Vec<Vec<(f64, f64)>> = Vec::new();
    // waveform (the DSP rounds it), sub, detune
    for patch in [[0.0, 0.3, 12.0], [1.4, 0.0, 0.0], [1.6, 1.0, 50.0], [3.0, 1.0, 50.0]] {
        for (k, v) in [1, 3, 4].into_iter().zip(patch) {
            inst(&app).set_param(k, v);
        }
        run(&mut app, &ctx, vec![]);
        let drawn = trace(&run(&mut app, &ctx, vec![]));
        let err = worst(&app, inst(&app).values(), &drawn);
        assert!(err < 0.06, "{patch:?}: the trace is {err} away from the audio");
        if let Some(prev) = seen.last() {
            assert!(worst(&app, inst(&app).values(), prev) > 0.2, "{patch:?}: premise: the patch changed the audio");
        }
        seen.push(drawn);
    }
}

#[test]
fn v1304_mix_trace_follows_a_slider_drag() {
    let (mut app, ctx) = open("v1304-drag", "tri_osc");
    let pos = app.dyn_wins.iter().position(|w| w.kind == DynKind::Synth(0)).expect("synth window");
    // Float it so the forced rect is honoured (the v89 idiom).
    app.dyn_wins[pos].dock = [0, 1, 0];
    extent(&mut app, &ctx, 4 + pos, Kind::Synth, [20.0, 20.0, 580.0, 780.0]);
    let shapes = run(&mut app, &ctx, vec![]);
    let before = trace(&shapes);
    let y = find(&shapes, "sub").center().y;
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
    assert_eq!(inst(&app).values()[3], 1.0, "premise: the drag reached the sub slider");
    // The sub peaks a quarter of the way through its cycle.
    let grew = level(&trace(&shapes), 0.25) - level(&before, 0.25);
    assert!((grew - 0.7).abs() < 0.05, "the trace follows it: {grew}");
}

#[test]
fn v1304_only_the_tri_osc_instrument_has_a_mix_trace() {
    for (file, _) in crate::synth::BUNDLED {
        let Some(stem) = file.strip_suffix(".rs").filter(|&s| s != "drums") else { continue };
        let (mut app, ctx) = open(&format!("v1304-{stem}"), stem);
        let shapes = run(&mut app, &ctx, vec![]);
        find(&shapes, OUTPUT); // premise: the editor painted
        let drawn = texts(&shapes).iter().any(|t| t.0.starts_with(TITLE));
        assert_eq!(drawn, stem == "tri_osc", "{stem}: the mix trace belongs to tri_osc alone");
    }
}
