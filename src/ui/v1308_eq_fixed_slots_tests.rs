// v1308 (card t_993187a1): the Parametric EQ window keeps every knob, button
// and checkbox where it is, whatever the node type, band or values are.
// Pins drive the real editor window through `ui_root`.

const V1308_BUNDLED: &str = include_str!("../../effects/parametric_eq.rs");

type V1308Seen = Vec<(String, egui::Rect)>;

/// One frame -> (raw widget labels + rects, "gain —" placeholder painted).
fn v1308_probe(app: &mut App, ctx: &egui::Context) -> (V1308Seen, bool) {
    crate::fxgui::KIT_PROBE.lock().unwrap().borrow_mut().clear();
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1440.0, 853.0),
        )),
        time: Some(test_time()),
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    let seen = crate::fxgui::KIT_PROBE.lock().unwrap().borrow().clone();
    let blank = out.shapes.iter().any(|cs| {
        matches!(&cs.shape, egui::epaint::Shape::Text(t) if t.galley.text() == "gain \u{2014}")
    });
    out.textures_delta.clear();
    (seen, blank)
}

/// State-free name of a control: values, on/off, type and the selection
/// marker are what change, the control is what must not move.
fn v1308_slot(label: &str) -> Option<String> {
    for head in ["freq", "gain", "Q", "mix", "out", "type"] {
        if label.strip_prefix(head).is_some_and(|rest| rest.starts_with(' ')) {
            return Some(head.to_string());
        }
    }
    for head in ["B1 lp", "B6 hp"] {
        if label.starts_with(head) {
            return Some(head.to_string());
        }
    }
    if ["spectrum", "reset", "on"].contains(&label) {
        return Some(label.to_string());
    }
    let band = label.trim_start_matches("> ").trim_end_matches('-');
    (band.len() == 2 && band.starts_with('B')).then(|| band.to_string())
}

fn v1308_slots(seen: &V1308Seen) -> std::collections::BTreeMap<String, egui::Rect> {
    seen.iter()
        .filter_map(|(l, r)| v1308_slot(l).map(|k| (k, *r)))
        .collect()
}

fn v1308_click(app: &mut App, ctx: &egui::Context, name: &str) {
    let p = v1308_slots(&v1308_probe(app, ctx).0)[name].center();
    frame(app, ctx, vec![moved(p)]);
    frame(app, ctx, vec![btn(p, egui::PointerButton::Primary, true)]);
    frame(app, ctx, vec![btn(p, egui::PointerButton::Primary, false)]);
    // park the pointer off the window: no hover tooltip over the next probe
    frame(app, ctx, vec![moved(egui::pos2(2.0, 2.0))]);
}

fn v1308_type(seen: &V1308Seen) -> String {
    seen.iter()
        .find_map(|(l, _)| l.strip_prefix("type > "))
        .expect("type button")
        .to_string()
}

/// Every control of `seen` sits where `base` has it; only gain may be absent.
fn v1308_assert_fixed(
    base: &std::collections::BTreeMap<String, egui::Rect>,
    probe: &(V1308Seen, bool),
    what: &str,
) {
    let (seen, blank) = probe;
    let now = v1308_slots(seen);
    let gain = ["LOSH", "HISH", "PEAK"].contains(&v1308_type(seen).as_str());
    assert_eq!(now.contains_key("gain"), gain, "{what}: gain knob only for gain types");
    assert_eq!(*blank, !gain, "{what}: the empty gain slot is labelled");
    for (name, r) in base {
        if name == "gain" && !gain {
            continue;
        }
        let n = now.get(name).unwrap_or_else(|| panic!("{what}: {name} missing"));
        assert_eq!(n, r, "{what}: {name} moved");
    }
    assert_eq!(now.len(), base.len() - usize::from(!gain), "{what}: control set");
}

#[test]
fn v1308_eq_controls_stay_put_across_types_bands_and_values() {
    let mut app = headless_app("v1308slots");
    let ctx = egui::Context::default();
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    app.add_fx_script(0, "parametric_eq");
    frame(&mut app, &ctx, vec![]);
    app.open_fx_editor(0, 0);
    for _ in 0..5 {
        frame(&mut app, &ctx, vec![]);
    }
    // B1 boots as a low shelf, so every slot (gain too) is on screen.
    let base = v1308_slots(&v1308_probe(&mut app, &ctx).0);
    let want = [
        "B1", "B1 lp", "B2", "B3", "B4", "B5", "B6", "B6 hp", "Q", "freq", "gain", "mix", "on",
        "out", "reset", "spectrum", "type",
    ];
    assert_eq!(base.keys().map(String::as_str).collect::<Vec<_>>(), want);

    let mut types = std::collections::BTreeSet::new();
    for band in ["B1", "B2", "B3", "B4", "B5", "B6"] {
        v1308_click(&mut app, &ctx, band);
        for step in 0..8 {
            v1308_click(&mut app, &ctx, "type");
            let probe = v1308_probe(&mut app, &ctx);
            let typ = v1308_type(&probe.0);
            v1308_assert_fixed(&base, &probe, &format!("{band} step {step} type {typ}"));
            types.insert(typ);
        }
    }
    assert_eq!(types.len(), 8, "the real type button cycled all node types: {types:?}");

    for name in ["B1 lp", "B6 hp", "on", "spectrum", "B1", "B1 lp", "B6 hp", "on", "reset"] {
        v1308_click(&mut app, &ctx, name);
        let probe = v1308_probe(&mut app, &ctx);
        v1308_assert_fixed(&base, &probe, &format!("after {name}"));
    }

    // A value change (real knob drag) moves nothing either.
    for knob in ["freq", "gain", "Q", "mix", "out"] {
        let label = |v: &V1308Seen| {
            v.iter()
                .find(|(l, _)| v1308_slot(l).as_deref() == Some(knob))
                .map(|(l, _)| l.clone())
        };
        let before = v1308_probe(&mut app, &ctx).0;
        let p = v1308_slots(&before)[knob].center();
        // away from the near rail so every knob really changes
        let q = p + egui::vec2(0.0, if knob == "gain" || knob == "freq" { -60.0 } else { 60.0 });
        frame(&mut app, &ctx, vec![moved(p)]);
        frame(&mut app, &ctx, vec![btn(p, egui::PointerButton::Primary, true)]);
        frame(&mut app, &ctx, vec![moved(q)]);
        frame(&mut app, &ctx, vec![btn(q, egui::PointerButton::Primary, false)]);
        frame(&mut app, &ctx, vec![moved(egui::pos2(2.0, 2.0))]);
        let probe = v1308_probe(&mut app, &ctx);
        assert_ne!(label(&before), label(&probe.0), "{knob} drag changed the value");
        v1308_assert_fixed(&base, &probe, &format!("after dragging {knob}"));
    }
}

/// An install that still has the old script gets the new one at the next scan.
#[test]
fn v1308_eq_stale_install_copy_is_replaced() {
    let mut app = headless_app("v1308seed");
    let path = app.fx_registry.dir().join("parametric_eq.rs");
    let old = V1308_BUNDLED.replace("cx2 = 10.0 + band_w + 16.0", "cx2 = 10.0 + 90.0");
    assert_ne!(old, V1308_BUNDLED);
    std::fs::write(&path, &old).unwrap();
    // This folder outlives the run: an older .bak would hide a missing one.
    let _ = std::fs::remove_file(path.with_extension("rs.bak"));
    app.rescan_fx();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), V1308_BUNDLED);
    assert_eq!(std::fs::read_to_string(path.with_extension("rs.bak")).unwrap(), old);
}
