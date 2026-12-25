// v1420 (card t_718335b7): the Parametric EQ gain axis zooms in steps with
// "-" / "+", out to +30..-120 dB, without touching a stored value. Pins drive
// the real editor window through `ui_root` (helpers: v1314 above).

/// (range text, top, bottom, gridline step) per zoom step, closest first.
const V1420_VIEWS: [(&str, f32, f32, f32); 5] = [
    ("+6..-6 dB", 6.0, -6.0, 2.0),
    ("+12..-12 dB", 12.0, -12.0, 3.0),
    ("+30..-30 dB", 30.0, -30.0, 6.0),
    ("+30..-60 dB", 30.0, -60.0, 15.0),
    ("+30..-120 dB", 30.0, -120.0, 30.0),
];

/// Kit widgets as the script's last frame laid them out.
fn v1420_widgets(app: &mut App, ctx: &egui::Context) -> Vec<(String, egui::Rect)> {
    crate::fxgui::KIT_PROBE.lock().unwrap().borrow_mut().clear();
    v1314_probe(app, ctx, vec![]);
    let seen = crate::fxgui::KIT_PROBE.lock().unwrap().borrow().clone();
    seen
}

/// Click the zoom button `name` and give the new view a frame to paint.
fn v1420_zoom(app: &mut App, ctx: &egui::Context, name: &str) -> V1314Frame {
    let p = v1420_widgets(app, ctx)
        .into_iter()
        .find(|w| w.0 == name)
        .unwrap_or_else(|| panic!("zoom button {name} missing"))
        .1
        .center();
    v1314_drag(app, ctx, p, p);
    v1314_probe(app, ctx, vec![])
}

fn v1420_range(f: &V1314Frame) -> String {
    f.texts
        .iter()
        .find(|t| t.0.ends_with(" dB") && t.0.contains(".."))
        .expect("range text")
        .0
        .clone()
}

/// From any view to step `i`.
fn v1420_go(app: &mut App, ctx: &egui::Context, i: usize) -> V1314Frame {
    for _ in 0..4 {
        v1420_zoom(app, ctx, "+");
    }
    for _ in 0..i {
        v1420_zoom(app, ctx, "-");
    }
    let f = v1314_probe(app, ctx, vec![]);
    assert_eq!(v1420_range(&f), V1420_VIEWS[i].0);
    f
}

fn v1420_params(app: &App) -> Vec<f32> {
    let inst = &app.fx_editor.as_ref().unwrap().inst;
    (0..26).map(|k| inst.param(k)).collect()
}

#[test]
fn v1420_eq_zoom_buttons_step_through_the_views() {
    let (mut app, ctx) = v1314_open("v1420step");
    let f = v1314_probe(&mut app, &ctx, vec![]);
    assert_eq!(v1420_range(&f), "+30..-30 dB", "opens on today's view");
    for want in ["+30..-60 dB", "+30..-120 dB", "+30..-120 dB"] {
        assert_eq!(v1420_range(&v1420_zoom(&mut app, &ctx, "-")), want);
    }
    for want in [
        "+30..-60 dB",
        "+30..-30 dB",
        "+12..-12 dB",
        "+6..-6 dB",
        "+6..-6 dB",
    ] {
        assert_eq!(v1420_range(&v1420_zoom(&mut app, &ctx, "+")), want);
    }
    // window state only: a reopened window starts on +30..-30 again
    app.open_fx_editor(0, 0);
    for _ in 0..5 {
        frame(&mut app, &ctx, vec![]);
    }
    let f = v1314_probe(&mut app, &ctx, vec![]);
    assert_eq!(v1420_range(&f), "+30..-30 dB");
}

/// Zoom buttons painted faded (a translucent wash over the whole button).
fn v1420_faded(app: &mut App, ctx: &egui::Context) -> Vec<String> {
    let buttons: Vec<(String, egui::Rect)> = v1420_widgets(app, ctx)
        .into_iter()
        .filter(|w| w.0 == "-" || w.0 == "+")
        .collect();
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    out.textures_delta.clear();
    buttons
        .into_iter()
        .filter(|(_, b)| {
            out.shapes.iter().any(|cs| match &cs.shape {
                egui::epaint::Shape::Rect(r) => {
                    (100..200).contains(&r.fill.a())
                        && (r.rect.min - b.min).length() < 1.0
                        && (r.rect.size() - b.size()).length() < 1.0
                }
                _ => false,
            })
        })
        .map(|(l, _)| l)
        .collect()
}

#[test]
fn v1420_eq_the_button_at_an_end_is_faded() {
    let (mut app, ctx) = v1314_open("v1420fade");
    assert!(v1420_faded(&mut app, &ctx).is_empty(), "both live at +30..-30");
    v1420_go(&mut app, &ctx, 0);
    assert_eq!(v1420_faded(&mut app, &ctx), ["+"]);
    v1420_go(&mut app, &ctx, 4);
    assert_eq!(v1420_faded(&mut app, &ctx), ["-"]);
}

#[test]
fn v1420_eq_every_view_has_even_labelled_gridlines() {
    let (mut app, ctx) = v1314_open("v1420grid");
    for (i, (name, top, low, step)) in V1420_VIEWS.into_iter().enumerate() {
        let f = v1420_go(&mut app, &ctx, i);
        let n = ((top - low) / step).round() as usize;
        assert_eq!(f.grid.len(), n + 1, "{name}: gridlines {:?}", f.grid);
        assert!((f.grid[0] - f.graph.top()).abs() < 0.5, "{name}: top edge");
        assert!((f.grid[n] - f.graph.bottom()).abs() < 0.5, "{name}: bottom edge");
        let mut last = f32::NEG_INFINITY;
        for (k, y) in f.grid.iter().enumerate() {
            let even = f.graph.top() + f.graph.height() * k as f32 / n as f32;
            assert!((y - even).abs() < 0.5, "{name}: line {k} at {y}, want {even}");
            let db = top - step * k as f32;
            let lab = if db == 0.0 {
                "0 dB".to_string()
            } else {
                format!("{db:+.0}")
            };
            let t = f
                .texts
                .iter()
                .find(|t| t.0 == lab && t.1.x < f.graph.left())
                .unwrap_or_else(|| panic!("{name}: label {lab} missing"));
            assert!((t.1.y - y).abs() < 1.0, "{name}: {lab} beside its line");
            // 9 pt labels: 12 px between centres keeps them apart
            assert!(t.1.y - last >= 12.0, "{name}: {lab} crowds the one above");
            last = t.1.y;
        }
    }
}

#[test]
fn v1420_eq_drag_to_a_gridline_sets_that_gain_in_every_view() {
    let (mut app, ctx) = v1314_open("v1420drag");
    let band = 2;
    for (i, (name, top, low, step)) in V1420_VIEWS.into_iter().enumerate() {
        app.fx_editor.as_ref().unwrap().inst.set_param(band * 4 + 2, 0.0);
        v1420_go(&mut app, &ctx, i);
        let n = ((top - low) / step).round() as usize;
        for k in (0..=n).chain([1]) {
            let f = v1314_probe(&mut app, &ctx, vec![]);
            let node = f.nodes[band];
            v1314_drag(&mut app, &ctx, node, egui::pos2(node.x, f.grid[k]));
            let want = top - step * k as f32;
            let got = v1314_gain(&app, band);
            assert!((got - want).abs() <= 0.25, "{name} gridline {want}: gain {got}");
            // the node sits where that gain is on this axis
            let f = v1314_probe(&mut app, &ctx, vec![]);
            let y = f.grid[k].clamp(f.graph.top() + 4.0, f.graph.bottom() - 4.0);
            assert!((f.nodes[band].y - y).abs() < 1.0, "{name} {want}: node {:?}", f.nodes[band]);
        }
    }
}

#[test]
fn v1420_eq_deepest_gain_sits_in_its_place_and_is_grabbable() {
    let (mut app, ctx) = v1314_open("v1420deep");
    let inst = app.fx_editor.as_ref().unwrap().inst.clone();
    inst.set_param(2, -120.0);
    inst.set_param(2 * 4 + 2, -90.0);
    let f = v1420_go(&mut app, &ctx, 4);
    // -120 is the bottom edge (handle body kept inside), -90 its gridline
    assert!((f.nodes[0].y - (f.graph.bottom() - 4.0)).abs() < 0.5, "{:?}", f.nodes[0]);
    assert!((f.nodes[2].y - f.grid[4]).abs() < 0.5, "{:?} vs {}", f.nodes[2], f.grid[4]);
    let node = f.nodes[0];
    v1314_drag(&mut app, &ctx, node, egui::pos2(node.x, f.grid[3]));
    let got = v1314_gain(&app, 0);
    assert!((got + 60.0).abs() <= 0.25, "grabbed and dragged to -60: {got}");
}

#[test]
fn v1420_eq_zooming_and_clicking_off_view_nodes_change_nothing() {
    let (mut app, ctx) = v1314_open("v1420keep");
    let inst = app.fx_editor.as_ref().unwrap().inst.clone();
    for (b, g) in [-120.0f32, -45.0, 30.0, -12.0, -31.0, 9.0].into_iter().enumerate() {
        inst.set_param(b * 4 + 2, g);
    }
    let stored = v1420_params(&app);
    for (i, (name, top, low, _)) in V1420_VIEWS.into_iter().enumerate() {
        let f = v1420_go(&mut app, &ctx, i);
        assert_eq!(v1420_params(&app), stored, "after zooming to {name}");
        for b in 0..6 {
            let gain = stored[b * 4 + 2];
            if gain > low && gain < top {
                continue;
            }
            // off-centre presses, inside the 16 px grab box
            let p = f.nodes[b] + egui::vec2(2.0, -2.0);
            v1314_drag(&mut app, &ctx, p, p);
            assert_eq!(v1420_params(&app), stored, "{name}: B{} after a click", b + 1);
        }
    }
    // a sideways drag moves the frequency and keeps the hidden gain
    let f = v1420_go(&mut app, &ctx, 0);
    let n = f.nodes[0];
    v1314_drag(&mut app, &ctx, n, n + egui::vec2(20.0, 0.0));
    assert_eq!(v1314_gain(&app, 0), -120.0);
    assert!(v1420_params(&app)[1] > stored[1] + 1.0, "frequency followed");
}

#[test]
fn v1420_eq_zoom_controls_overlap_nothing_and_move_nothing() {
    for (tag, size) in [("v1420fit", [1440.0, 853.0]), ("v1420small", [780.0, 480.0])] {
        let screen = egui::vec2(size[0], size[1]);
        let mut app = headless_app(tag);
        let ctx = egui::Context::default();
        ctx.global_style_mut(|s| s.animation_time = 0.0);
        app.add_fx_script(0, "parametric_eq");
        for _ in 0..3 {
            v1309_probe(&mut app, &ctx, screen, vec![], &[]);
        }
        let other = v1309_probe(&mut app, &ctx, screen, vec![], &[]).widgets;
        app.open_fx_editor(0, 0);
        for _ in 0..5 {
            v1309_probe(&mut app, &ctx, screen, vec![], &other);
        }
        let first = v1309_probe(&mut app, &ctx, screen, vec![], &other).widgets;
        let rects = |w: &[(String, egui::Rect)]| w.iter().map(|w| w.1).collect::<Vec<_>>();
        for name in ["-", "-", "-", "+", "+", "+", "+", "+"] {
            // exact label: v1309_click trims the "-" of an off band
            let p = first.iter().find(|w| w.0 == name).expect("zoom button").1.center();
            for ev in [
                moved(p),
                btn(p, egui::PointerButton::Primary, true),
                btn(p, egui::PointerButton::Primary, false),
                // park the pointer off the window: no hover tooltip
                moved(egui::pos2(2.0, 2.0)),
            ] {
                v1309_probe(&mut app, &ctx, screen, vec![ev], &other);
            }
            let f = v1309_probe(&mut app, &ctx, screen, vec![], &other);
            v1309_assert_clean(&f, screen, &format!("{tag} after {name}"));
            assert_eq!(rects(&f.widgets), rects(&first), "{tag}: a control moved");
            assert!(f.texts.iter().any(|t| t.0.contains("..")), "{tag}: range shown");
        }
    }
}
include!("v1440_eq_wheel_zoom_tests.rs");
