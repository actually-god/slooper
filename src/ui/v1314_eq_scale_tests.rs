// v1314 (card t_23620c05): the Parametric EQ gain axis is linear and
// symmetric (+30..-30 dB, 0 dB mid-height), every gridline is labelled, the
// analyser scale reads dBFS, and every node can be dragged to any gridline.
// Pins drive the real editor window through `ui_root`.

struct V1314Frame {
    /// The graph backdrop.
    graph: egui::Rect,
    /// y of every full-width horizontal line, top first.
    grid: Vec<f32>,
    /// (text, centre, colour) of every galley on the canvas.
    texts: Vec<(String, egui::Pos2, egui::Color32)>,
    /// Centres of the 8 px node handles, left to right.
    nodes: Vec<egui::Pos2>,
}

fn v1314_probe(app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>) -> V1314Frame {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1440.0, 853.0),
        )),
        time: Some(test_time()),
        events,
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    out.textures_delta.clear();
    let canvas = out
        .shapes
        .iter()
        .find_map(|cs| match &cs.shape {
            egui::epaint::Shape::Text(t) if t.galley.text() == "pre EQ" => Some(cs.clip_rect),
            _ => None,
        })
        .expect("EQ canvas");
    let mine: Vec<&egui::epaint::Shape> = out
        .shapes
        .iter()
        .filter(|cs| cs.clip_rect == canvas)
        .map(|cs| &cs.shape)
        .collect();
    let graph = mine
        .iter()
        .find_map(|s| match s {
            // gx = 34 on the left, 10 px margin on the right
            egui::epaint::Shape::Rect(r) if (r.rect.width() - (canvas.width() - 44.0)).abs() < 1.5 => {
                Some(r.rect)
            }
            _ => None,
        })
        .expect("graph backdrop");
    let mut grid: Vec<f32> = mine
        .iter()
        .filter_map(|s| match s {
            egui::epaint::Shape::LineSegment { points: [a, b], .. }
                if a.y == b.y && (b.x - a.x - graph.width()).abs() < 1.0 =>
            {
                Some(a.y)
            }
            _ => None,
        })
        .collect();
    grid.sort_by(f32::total_cmp);
    let texts = mine
        .iter()
        .filter_map(|s| match s {
            egui::epaint::Shape::Text(t) => Some((
                t.galley.text().to_string(),
                t.galley.rect.translate(t.pos.to_vec2()).center(),
                t.galley
                    .job
                    .sections
                    .first()
                    .map_or(egui::Color32::TRANSPARENT, |s| s.format.color),
            )),
            _ => None,
        })
        .collect();
    let mut nodes: Vec<egui::Pos2> = mine
        .iter()
        .filter_map(|s| match s {
            egui::epaint::Shape::Rect(r)
                if r.fill.a() > 0 && (r.rect.size() - egui::vec2(8.0, 8.0)).length() < 0.1 =>
            {
                Some(r.rect.center())
            }
            _ => None,
        })
        .collect();
    nodes.sort_by(|a, b| a.x.total_cmp(&b.x));
    V1314Frame { graph, grid, texts, nodes }
}

fn v1314_open(tag: &str) -> (App, egui::Context) {
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    app.add_fx_script(0, "parametric_eq");
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    app.open_fx_editor(0, 0);
    for _ in 0..5 {
        frame(&mut app, &ctx, vec![]);
    }
    (app, ctx)
}

fn v1314_gain(app: &App, band: usize) -> f32 {
    app.fx_editor.as_ref().unwrap().inst.param(band * 4 + 2)
}

/// Press at `from`, move to `to` and release there.
fn v1314_drag(app: &mut App, ctx: &egui::Context, from: egui::Pos2, to: egui::Pos2) {
    for ev in [
        moved(from),
        btn(from, egui::PointerButton::Primary, true),
        moved(to),
        btn(to, egui::PointerButton::Primary, false),
        moved(egui::pos2(2.0, 2.0)),
    ] {
        v1314_probe(app, ctx, vec![ev]);
    }
}

#[test]
fn v1314_eq_gain_scale_is_symmetric_and_labelled() {
    let (mut app, ctx) = v1314_open("v1314scale");
    let f = v1314_probe(&mut app, &ctx, vec![]);
    let names = [
        "+30", "+24", "+18", "+12", "+6", "0 dB", "-6", "-12", "-18", "-24", "-30",
    ];
    assert_eq!(f.grid.len(), names.len(), "gridlines {:?}", f.grid);
    assert!((f.grid[0] - f.graph.top()).abs() < 0.5, "+30 on the top edge");
    assert!((f.grid[10] - f.graph.bottom()).abs() < 0.5, "-30 on the bottom edge");
    assert!((f.grid[5] - f.graph.center().y).abs() < 0.5, "0 dB mid-height");
    for (i, y) in f.grid.iter().enumerate() {
        let even = f.graph.top() + f.graph.height() * i as f32 / 10.0;
        assert!((y - even).abs() < 0.5, "gridline {i} at {y}, want {even}");
        let lab = f
            .texts
            .iter()
            .find(|t| t.0 == names[i] && t.1.x < f.graph.left())
            .unwrap_or_else(|| panic!("label {} missing", names[i]));
        assert!((lab.1.y - y).abs() < 1.0, "{} beside its line: {} vs {y}", names[i], lab.1.y);
    }
}

#[test]
fn v1314_eq_analyser_scale_is_its_own() {
    let (mut app, ctx) = v1314_open("v1314dbfs");
    let f = v1314_probe(&mut app, &ctx, vec![]);
    let gain = f.texts.iter().find(|t| t.0 == "0 dB").expect("gain label").2;
    for name in ["0 dBFS", "-45 dBFS", "-90 dBFS"] {
        let t = f.texts.iter().find(|t| t.0 == name).unwrap_or_else(|| panic!("{name} missing"));
        assert!(t.1.x > f.graph.center().x && t.1.x < f.graph.right(), "{name} at the right edge");
        assert!(t.2.g() > t.2.r() && t.2 != gain, "{name} in the analyser colour: {:?}", t.2);
    }
}

#[test]
fn v1314_eq_drag_to_a_gridline_sets_that_gain() {
    let (mut app, ctx) = v1314_open("v1314drag");
    let band = 2;
    for i in [0usize, 2, 4, 5, 6, 8, 10, 1, 9, 3, 7] {
        let f = v1314_probe(&mut app, &ctx, vec![]);
        let node = f.nodes[band];
        v1314_drag(&mut app, &ctx, node, egui::pos2(node.x, f.grid[i]));
        let want = 30.0 - 6.0 * i as f32;
        let got = v1314_gain(&app, band);
        assert!((got - want).abs() <= 0.25, "gridline {want}: gain {got}");
    }
}

#[test]
fn v1314_eq_off_graph_nodes_clamp_and_stay_grabbable() {
    let (mut app, ctx) = v1314_open("v1314clamp");
    let inst = app.fx_editor.as_ref().unwrap().inst.clone();
    let stored = [-120.0f32, -45.0, 30.0, -30.0, -31.0, -90.0];
    for (b, g) in stored.iter().enumerate() {
        inst.set_param(b * 4 + 2, *g);
    }
    v1314_probe(&mut app, &ctx, vec![]);
    let f = v1314_probe(&mut app, &ctx, vec![]);
    assert_eq!(f.nodes.len(), 6, "every node painted");
    for (b, n) in f.nodes.clone().into_iter().enumerate() {
        assert!(f.graph.expand(0.5).contains(n), "B{} inside the graph: {n:?}", b + 1);
        // a click selects the node and leaves the stored gain alone
        v1314_drag(&mut app, &ctx, n, n);
        assert_eq!(v1314_gain(&app, b), stored[b], "B{} after a click", b + 1);
        let lab = format!("B{}: ", b + 1);
        let after = v1314_probe(&mut app, &ctx, vec![]);
        assert!(after.texts.iter().any(|t| t.0.starts_with(&lab)), "B{} selected", b + 1);
        // and dragging it to 0 dB takes it there
        v1314_drag(&mut app, &ctx, n, egui::pos2(n.x, f.grid[5]));
        assert!(v1314_gain(&app, b).abs() <= 0.25, "B{}: {}", b + 1, v1314_gain(&app, b));
    }
}

#[test]
fn v1314_eq_script_reaches_an_existing_install() {
    let dir = std::env::temp_dir().join(format!("sp-v1314-seed-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let new = include_str!("../../effects/parametric_eq.rs");
    let old = new.replace("(30.0, -30.0, 6.0),", "(30.0, -96.0, 6.0),");
    assert_ne!(old, new);
    let path = dir.join("parametric_eq.rs");
    std::fs::write(&path, &old).unwrap();
    // the same seeding pass the app runs on its effects folder
    crate::fx::Registry::open(dir.clone()).rescan();
    let got = std::fs::read_to_string(&path).unwrap();
    let bak = std::fs::read_to_string(dir.join("parametric_eq.rs.bak")).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(got == new, "stale copy replaced by the bundled script");
    assert!(bak == old, "old copy kept as .bak");
}
include!("v1420_eq_gain_zoom_tests.rs");
