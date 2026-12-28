// v1440 (card t_190951d2): Ctrl+wheel over the Parametric EQ graph steps the
// same gain views as "-" / "+" (helpers: v1314 and v1420 above).

/// One wheel event with the pointer resting at `at`, then the painted result.
fn v1440_wheel(app: &mut App, ctx: &egui::Context, at: egui::Pos2, up: f32, ctrl: bool) -> V1314Frame {
    let modifiers = egui::Modifiers { ctrl, command: ctrl, ..Default::default() };
    v1314_probe(app, ctx, vec![moved(at)]);
    v1314_probe(app, ctx, vec![egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: egui::vec2(0.0, up),
        phase: egui::TouchPhase::Move,
        modifiers,
    }]);
    v1314_probe(app, ctx, vec![])
}

fn v1440_graph(app: &mut App, ctx: &egui::Context) -> egui::Pos2 {
    v1314_probe(app, ctx, vec![]).graph.center()
}

#[test]
fn v1440_eq_ctrl_wheel_steps_the_button_views_and_stops_at_the_ends() {
    let (mut app, ctx) = v1314_open("v1440step");
    let at = v1440_graph(&mut app, &ctx);
    let stored = v1420_params(&app);
    for want in ["+30..-60 dB", "+30..-120 dB", "+30..-120 dB"] {
        assert_eq!(v1420_range(&v1440_wheel(&mut app, &ctx, at, -1.0, true)), want);
    }
    assert_eq!(v1420_faded(&mut app, &ctx), ["-"], "button follows the wheel");
    for want in [
        "+30..-60 dB",
        "+30..-30 dB",
        "+12..-12 dB",
        "+6..-6 dB",
        "+6..-6 dB",
    ] {
        assert_eq!(v1420_range(&v1440_wheel(&mut app, &ctx, at, 1.0, true)), want);
    }
    assert_eq!(v1420_faded(&mut app, &ctx), ["+"], "button follows the wheel");
    // the buttons carry on from the wheel's view, and the other way round
    assert_eq!(v1420_range(&v1420_zoom(&mut app, &ctx, "-")), "+12..-12 dB");
    assert_eq!(v1420_range(&v1440_wheel(&mut app, &ctx, at, -1.0, true)), "+30..-30 dB");
    assert_eq!(v1420_params(&app), stored, "zooming stores nothing");
}

#[test]
fn v1440_eq_only_ctrl_wheel_over_the_graph_zooms() {
    let (mut app, ctx) = v1314_open("v1440gate");
    let graph = v1314_probe(&mut app, &ctx, vec![]).graph;
    let strip = egui::pos2(graph.center().x, graph.bottom() + 70.0);
    let stored = v1420_params(&app);
    for up in [-1.0, 1.0] {
        let f = v1440_wheel(&mut app, &ctx, graph.center(), up, false);
        assert_eq!(v1420_range(&f), "+30..-30 dB", "plain wheel {up}");
        let f = v1440_wheel(&mut app, &ctx, strip, up, true);
        assert_eq!(v1420_range(&f), "+30..-30 dB", "Ctrl+wheel below the graph {up}");
    }
    assert_eq!(v1420_params(&app), stored);
}

#[test]
fn v1440_eq_touchpad_fractions_add_up_to_one_view_per_notch() {
    let (mut app, ctx) = v1314_open("v1440pad");
    let at = v1440_graph(&mut app, &ctx);
    // Ctrl stays down between the events, as it does during a swipe
    v1314_probe(&mut app, &ctx, vec![egui::Event::ModifiersChanged(egui::Modifiers::COMMAND)]);
    for _ in 0..3 {
        let f = v1440_wheel(&mut app, &ctx, at, -0.25, true);
        assert_eq!(v1420_range(&f), "+30..-30 dB", "short of a notch");
    }
    let f = v1440_wheel(&mut app, &ctx, at, -0.25, true);
    assert_eq!(v1420_range(&f), "+30..-60 dB", "four quarters are one step");
}

#[test]
fn v1440_eq_wheel_during_a_node_drag_leaves_view_and_gain() {
    let (mut app, ctx) = v1314_open("v1440drag");
    let f = v1314_probe(&mut app, &ctx, vec![]);
    let node = f.nodes[2];
    let to = egui::pos2(node.x, f.grid[2]);
    for ev in [moved(node), btn(node, egui::PointerButton::Primary, true), moved(to)] {
        v1314_probe(&mut app, &ctx, vec![ev]);
    }
    v1314_probe(&mut app, &ctx, vec![]);
    let gain = v1314_gain(&app, 2);
    assert!((gain - 18.0).abs() <= 0.25, "dragged to +18: {gain}");
    let f = v1440_wheel(&mut app, &ctx, to, -1.0, true);
    assert_eq!(v1420_range(&f), "+30..-30 dB");
    assert_eq!(v1314_gain(&app, 2), gain, "a still pointer keeps its gain");
    v1314_probe(&mut app, &ctx, vec![btn(to, egui::PointerButton::Primary, false)]);
    let f = v1440_wheel(&mut app, &ctx, to, -1.0, true);
    assert_eq!(v1420_range(&f), "+30..-60 dB", "zooms again once released");
    assert_eq!(v1314_gain(&app, 2), gain);
}

#[test]
fn v1440_eq_wheel_script_reaches_an_existing_install() {
    let dir = std::env::temp_dir().join(format!("sp-v1440-seed-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let new = include_str!("../../effects/parametric_eq.rs");
    let old = new.replace(concat!("gs.wheel ", "+= notches;"), "");
    assert_ne!(old, new, "the script reads the wheel");
    let path = dir.join("parametric_eq.rs");
    std::fs::write(&path, &old).unwrap();
    // the same seeding pass the app runs on its effects folder
    crate::fx::Registry::open(dir.clone()).rescan();
    let got = std::fs::read_to_string(&path).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(got == new, "stale copy replaced by the bundled script");
}
