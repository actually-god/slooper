// v1309 (card t_c4678835): no knob, button, checkbox or label of the
// Parametric EQ meets another, and all of them are inside the window, for
// every band and type, at the default and the smallest window size.
// Pins drive the real editor window through `ui_root`.

struct V1309Frame {
    widgets: Vec<(String, egui::Rect)>,
    texts: Vec<(String, egui::Rect)>,
    canvas: egui::Rect,
}

/// Kit widgets the rest of the app records (taken before the editor opens).
type V1309Other = [(String, egui::Rect)];

fn v1309_probe(
    app: &mut App,
    ctx: &egui::Context,
    screen: egui::Vec2,
    events: Vec<egui::Event>,
    other: &V1309Other,
) -> V1309Frame {
    crate::fxgui::KIT_PROBE.lock().unwrap().borrow_mut().clear();
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen)),
        time: Some(test_time()),
        events,
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    let mut widgets = crate::fxgui::KIT_PROBE.lock().unwrap().borrow().clone();
    widgets.retain(|w| !other.contains(w));
    let all: Vec<(String, egui::Rect, egui::Rect)> = out
        .shapes
        .iter()
        .filter_map(|cs| match &cs.shape {
            egui::epaint::Shape::Text(t) => Some((
                t.galley.text().to_string(),
                t.galley.rect.translate(t.pos.to_vec2()),
                cs.clip_rect,
            )),
            _ => None,
        })
        .collect();
    out.textures_delta.clear();
    let canvas = all
        .iter()
        .find(|(s, _, _)| s == "pre EQ")
        .map_or(egui::Rect::NOTHING, |t| t.2);
    let texts = all
        .into_iter()
        .filter(|(s, _, clip)| *clip == canvas && !s.is_empty())
        .map(|(s, r, _)| (s, r))
        .collect();
    V1309Frame { widgets, texts, canvas }
}

fn v1309_assert_clean(f: &V1309Frame, screen: egui::Vec2, what: &str) {
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, screen);
    assert!(screen.contains_rect(f.canvas), "{what}: canvas {:?} off screen", f.canvas);
    // a galley inside a widget is that widget's own label
    let mut all = f.widgets.clone();
    all.extend(
        f.texts
            .iter()
            .filter(|(_, t)| !f.widgets.iter().any(|(_, w)| w.expand(1.0).contains_rect(*t)))
            .cloned(),
    );
    assert!(f.widgets.len() >= 15 && all.len() > f.widgets.len() + 20, "{what}: probe is blind");
    for (i, (a, ra)) in all.iter().enumerate() {
        assert!(
            f.canvas.expand(0.5).contains_rect(*ra),
            "{what}: {a:?} {ra:?} outside {:?}",
            f.canvas
        );
        for (b, rb) in &all[i + 1..] {
            assert!(
                !ra.shrink(0.25).intersects(rb.shrink(0.25)),
                "{what}: {a:?} {ra:?} meets {b:?} {rb:?}"
            );
        }
    }
}

fn v1309_click(
    app: &mut App,
    ctx: &egui::Context,
    screen: egui::Vec2,
    head: &str,
    other: &V1309Other,
) {
    let f = v1309_probe(app, ctx, screen, vec![], other);
    let p = f
        .widgets
        .iter()
        .find(|(l, _)| {
            l.trim_start_matches("> ").trim_end_matches('-') == head
                || (head == "type" && l.starts_with("type "))
        })
        .unwrap_or_else(|| panic!("{head} missing"))
        .1
        .center();
    for ev in [
        moved(p),
        btn(p, egui::PointerButton::Primary, true),
        btn(p, egui::PointerButton::Primary, false),
        // park the pointer off the window: no hover tooltip over the probe
        moved(egui::pos2(2.0, 2.0)),
    ] {
        v1309_probe(app, ctx, screen, vec![ev], other);
    }
}

/// Every band x every type x the widest values each caption can show.
/// Returns the canvas size it ran at.
fn v1309_run(tag: &str, screen: egui::Vec2, minimum: bool) -> egui::Vec2 {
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
    if minimum {
        let idx = app
            .dyn_wins
            .iter()
            .position(|w| matches!(w.kind, DynKind::Fx(_, _)))
            .expect("fx window")
            + 4;
        // ask for a sliver: the window's own floor answers
        let win = [20.0, 60.0, 80.0, 60.0];
        *win_rect_mut(&mut app, idx) = win;
        app.request_float_rect(idx, win);
        for _ in 0..6 {
            v1309_probe(&mut app, &ctx, screen, vec![], &other);
        }
    }
    let mut canvas = egui::Vec2::ZERO;
    let mut types = std::collections::BTreeSet::new();
    for band in 0..6usize {
        v1309_click(&mut app, &ctx, screen, &format!("B{}", band + 1), &other);
        for _ in 0..8 {
            v1309_click(&mut app, &ctx, screen, "type", &other);
            for (freq, gain, q, out) in [(20000.0, -120.0, 16.0, 0.0), (9990.0, -119.9, 10.0, 2.0)]
            {
                let inst = app.fx_editor.as_ref().unwrap().inst.clone();
                let base = band * 4;
                for (k, v) in [(base + 1, freq), (base + 2, gain), (base + 3, q), (25, out)] {
                    inst.set_param(k, v);
                }
                let f = v1309_probe(&mut app, &ctx, screen, vec![], &other);
                let typ = f.widgets.iter().find_map(|(l, _)| l.strip_prefix("type > "));
                types.insert(typ.expect("type button").to_string());
                canvas = f.canvas.size();
                v1309_assert_clean(&f, screen, &format!("{tag} B{} {typ:?} {freq}", band + 1));
            }
        }
    }
    assert_eq!(types.len(), 8, "{tag}: every node type was laid out: {types:?}");
    // the pointer sweeping the graph: its frequency readout meets nothing
    let c = v1309_probe(&mut app, &ctx, screen, vec![], &other).canvas;
    for i in 0..=20 {
        let x = c.min.x + 34.0 + (c.width() - 44.0) * i as f32 / 20.0;
        let at = egui::pos2(x.min(c.max.x - 11.0), c.min.y + 60.0);
        let f = v1309_probe(&mut app, &ctx, screen, vec![moved(at)], &other);
        v1309_assert_clean(&f, screen, &format!("{tag} hover {i}"));
    }
    // nothing overflows the editor body, so no scrollbar paints
    let (content, view) = ctx
        .data(|d| d.get_temp::<(egui::Vec2, egui::Vec2)>(egui::Id::new(crate::fxgui::FX_SCROLL_EXTENT)))
        .expect("fx scroll extent");
    assert!(content.x <= view.x + 1.0 && content.y <= view.y + 1.0, "{tag}: {content:?} > {view:?}");
    canvas
}

#[test]
fn v1309_eq_nothing_overlaps_at_the_default_size() {
    v1309_run("v1309default", egui::vec2(1440.0, 853.0), false);
}

#[test]
fn v1309_eq_nothing_overlaps_at_the_smallest_window() {
    let c = v1309_run("v1309min", egui::vec2(1440.0, 853.0), true);
    assert!(c.x < 690.0 && c.y < 310.0, "really the floor, not the default: {c:?}");
}

/// The app's own minimum size (main.rs `with_min_inner_size`).
#[test]
fn v1309_eq_nothing_overlaps_in_the_smallest_app_window() {
    v1309_run("v1309app", egui::vec2(780.0, 480.0), false);
}
