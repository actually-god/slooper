//! v1284: the FM instrument window draws its operator routing, live from the
//! real sliders, above the output visualizer; no other instrument gets it.
use super::tests::headless_app;
use super::v1093_native_synth_scroll_pins::{extent, rig, run, Kind};
use super::*;
use egui::epaint::{ClippedShape, Shape};

const TITLE: &str = "Operator routing";

/// Every visible text: (string, position, color).
fn texts(shapes: &[ClippedShape]) -> Vec<(String, egui::Rect, egui::Color32)> {
    shapes.iter().filter_map(|s| match &s.shape {
        Shape::Text(t) if s.clip_rect.contains(t.pos) => Some((
            t.galley.text().to_string(),
            t.galley.rect.translate(t.pos.to_vec2()),
            t.galley.job.sections[0].format.color,
        )),
        _ => None,
    }).collect()
}

fn find(shapes: &[ClippedShape], want: &str) -> (egui::Rect, egui::Color32) {
    let all = texts(shapes);
    let hit = all.iter().find(|(s, ..)| s == want)
        .unwrap_or_else(|| panic!("{want:?} must be visible; got {:?}", all.iter().map(|t| &t.0).collect::<Vec<_>>()));
    (hit.1, hit.2)
}

/// Drag the real slider whose caption is `label` toward one end of its rail.
fn drag_slider(app: &mut App, ctx: &egui::Context, label: &str, rail_left: f32, dx: f32) -> Vec<ClippedShape> {
    let y = find(&run(app, ctx, vec![]), label).0.center().y;
    let from = egui::pos2(rail_left + 50.0, y);
    let to = egui::pos2(from.x + dx, y);
    let button = |pos, pressed| egui::Event::PointerButton {
        pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default(),
    };
    run(app, ctx, vec![egui::Event::PointerMoved(from)]);
    run(app, ctx, vec![button(from, true)]);
    run(app, ctx, vec![egui::Event::PointerMoved(to)]);
    run(app, ctx, vec![button(to, false)]);
    run(app, ctx, vec![egui::Event::PointerGone])
}

#[test]
fn v1284_fm_routing_follows_the_live_sliders() {
    let (mut app, ctx, idx) = rig("v1284-fm", Kind::Synth);
    let shapes = run(&mut app, &ctx, vec![]);
    let title = find(&shapes, TITLE).0;
    let output = find(&shapes, "Output waveform / spectrum").0;
    assert!(title.bottom() + crate::kit::FM_VIEW_H <= output.top(), "routing sits above the output plots");
    // Factory values, next to the sliders that set them at the default size.
    for want in ["mod \u{d7}2.00", "index 3.00", "carrier \u{d7}1", "fb 0.20", "sub 0.20"] {
        let r = find(&shapes, want).0;
        assert!(r.top() > title.bottom() && r.bottom() < output.top(), "{want:?} is inside the diagram");
    }
    find(&shapes, "ratio x");
    find(&shapes, "mod index");

    extent(&mut app, &ctx, idx, Kind::Synth, [20.0, 20.0, 580.0, 780.0]);
    let inst = app.track_synth_inst[0].clone().expect("fm bound");
    let values = || match inst.as_ref() {
        SynthHandle::Script(i) => i.values(),
        SynthHandle::Vst(_) => unreachable!("fm is a script synth"),
    };
    let left = find(&run(&mut app, &ctx, vec![]), TITLE).0.left();
    let text = crate::kit::active_palette().text;
    let muted = crate::kit::active_palette().muted;

    let shapes = drag_slider(&mut app, &ctx, "ratio x", left, 300.0);
    assert_eq!(values()[1], 8.0, "premise: the drag reached the ratio slider");
    find(&shapes, "mod \u{d7}8.00");

    // Zero index, feedback and sub do nothing in the DSP: painted muted.
    for (slider, k, live, off) in [
        ("mod index", 2, "index 3.00", "index 0.00"),
        ("feedback", 7, "fb 0.20", "fb 0.00"),
        ("sub", 8, "sub 0.20", "sub 0.00"),
    ] {
        assert_eq!(find(&run(&mut app, &ctx, vec![]), live).1, text, "{live}: live part");
        let shapes = drag_slider(&mut app, &ctx, slider, left, -300.0);
        assert_eq!(values()[k], 0.0, "premise: {slider} dragged to zero");
        assert_eq!(find(&shapes, off).1, muted, "{off}: muted at zero");
    }
}

/// v1302-v1304: the additive, granular and tri_osc panels follow the same
/// rule, so one pass over the bundled instruments checks all four.
#[test]
fn v1284_only_the_fm_instrument_has_operator_routing() {
    let panels = [
        ("fm", TITLE),
        ("additive", "Partial levels"),
        ("granular", "Grain window"),
        ("tri_osc", "Oscillator mix"),
    ];
    let mut app = headless_app("v1284-others");
    let ctx = egui::Context::default();
    app.show_rack = false;
    app.show_mixer = false;
    app.show_master = false;
    let stems: Vec<_> = synth::BUNDLED.iter()
        .filter_map(|(file, _)| file.strip_suffix(".rs"))
        .filter(|&s| s != "fm" && s != "drums")
        .collect();
    assert!(stems.len() >= 7, "the other bundled instruments: {stems:?}");
    for stem in std::iter::once("fm").chain(stems) {
        app.set_track_synth_stem(0, stem);
        assert!(app.track_synth_inst[0].is_some(), "{stem} must bind");
        app.open_synth_window(0);
        for _ in 0..4 {
            run(&mut app, &ctx, vec![]);
        }
        let shapes = run(&mut app, &ctx, vec![]);
        find(&shapes, "Output waveform / spectrum"); // premise: the editor painted
        let all = texts(&shapes);
        for (owner, title) in panels {
            let drawn = all.iter().any(|t| t.0.starts_with(title));
            assert_eq!(drawn, stem == owner, "{stem}: {title:?} belongs to {owner} alone");
        }
        app.synth_wins.clear();
        run(&mut app, &ctx, vec![]);
    }
}
