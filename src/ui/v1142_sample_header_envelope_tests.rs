// Galley probes run at the same size as frame() so popup and floating
// editor targets are the ones actually reached by the test's input.
fn v1142_text(
    app: &mut App, ctx: &egui::Context, size: egui::Vec2,
) -> Vec<(String, egui::Rect, egui::Rect)> {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
        time: Some(test_time()),
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    let text = out.shapes.iter().filter_map(|shape| {
        let egui::epaint::Shape::Text(t) = &shape.shape else { return None };
        Some((t.galley.text().to_owned(), t.galley.rect.translate(t.pos.to_vec2()), shape.clip_rect))
    }).collect();
    drop(ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point));
    out.textures_delta.clear();
    text
}

pub(in crate::ui) fn v1142_hit(app: &mut App, ctx: &egui::Context, needle: &str, exact: bool) -> (String, egui::Pos2) {
    v1142_text(app, ctx, egui::vec2(1440.0, 853.0)).into_iter().rev()
        .find(|(s, r, clip)| clip.contains(r.center()) && if exact { s == needle } else { s.starts_with(needle) })
        .map(|(s, r, _)| (s, r.center()))
        .unwrap_or_else(|| panic!("missing visible {needle:?}"))
}

pub(in crate::ui) fn v1142_click(app: &mut App, ctx: &egui::Context, label: &str) {
    let (_, pos) = v1142_hit(app, ctx, label, true);
    click_pt(app, ctx, pos);
    frame(app, ctx, vec![]);
}

fn v1142_fields(app: &mut App, ctx: &egui::Context) -> [String; 4] {
    let text = v1142_text(app, ctx, egui::vec2(1440.0, 853.0));
    ["attack ", "decay ", "sustain ", "release "].map(|prefix| {
        // DragValue paints three adjacent atoms (prefix, number, suffix).
        // Anchor to the exact prefix, then recover the visible readout.
        let (i, (_, pr, clip)) = text.iter().enumerate().rev()
            .find(|(_, (s, r, clip))| s == prefix && clip.contains(r.center()))
            .unwrap_or_else(|| panic!("missing {prefix:?} control"));
        let adjacent = |left: egui::Rect, right: egui::Rect| {
            (left.max.x - right.min.x).abs() <= 2.0
                && (left.center().y - right.center().y).abs() <= 2.0
                && clip.contains(right.center())
        };
        let (value, vr, _) = &text[i + 1];
        assert!(adjacent(*pr, *vr) && value.parse::<f32>().is_ok(), "{prefix}: expected adjacent number, got {value:?}");
        let suffix = text.get(i + 2).filter(|(_, sr, _)| adjacent(*vr, *sr))
            .map_or("", |(s, _, _)| s.as_str());
        format!("{prefix}{value}{suffix}")
    })
}

#[test]
fn v1142_header_envelope_shares_values_and_restores_inherited_defaults() {
    let (mut app, ctx, key, other) = v1075_open("v1142-envelope");
    let a = app.assets.iter().position(|a| a.path.to_string_lossy() == key).unwrap() as u32;
    // Non-zero, non-envelope edit. Known declick values: the playable region
    // starts at 0.5 and ends at 0.75 with zero local slope (2 and 3 ms).
    app.sample_edit_win = None;
    clear_canvas(&mut app);
    let mut data = vec![0.5; 4800];
    data[..240].fill(0.0);
    data[2400..].fill(0.75);
    app.assets[a as usize].data = Arc::from(data);
    app.sample_edits.insert(key.clone(), SampleEdit { attack_offset_ms: 5.0, ..Default::default() });
    app.arr.insert(0, 0, Clip::new(a, 0));
    app.select_one((0, 0, 0));
    frame(&mut app, &ctx, vec![]);
    let (_, anchor) = v1142_hit(&mut app, &ctx, "sample", true);
    v1105_secondary_click(&mut app, &ctx, anchor);
    for label in ["ADSR", "Curve", "Auto"] {
        v1142_click(&mut app, &ctx, label);
        assert!(app.status.contains(&format!("{label} shown")), "independent picker entry: {}", app.status);
    }
    click_pt(&mut app, &ctx, anchor);
    frame(&mut app, &ctx, vec![]);
    assert_eq!(v1079_five(&app.sample_edits[&key]), (None, None, None, None, None));
    assert_eq!(crate::config::Config::load().sample_header_tools, ["envelope_adsr", "envelope_auto", "envelope_curve"]);
    v1142_click(&mut app, &ctx, "env auto");
    assert!(!app.status.contains("env attack"), "already-auto reset does not echo an edit");
    v1142_click(&mut app, &ctx, "ADSR");
    let inherited = v1142_fields(&mut app, &ctx);
    assert!(inherited.iter().all(|s| s.ends_with("(auto)")), "{inherited:?}");
    for (text, wanted) in inherited.iter().zip([2.0, 0.0, 1.0, 3.0]) {
        assert_eq!(text.split_whitespace().nth(1).unwrap().parse::<f32>().unwrap(), wanted, "{text}");
    }
    for (label, val) in [("attack ", "3.5"), ("decay ", "40"), ("sustain ", "0.5"), ("release ", "12")] {
        let (_, p) = v1142_hit(&mut app, &ctx, label, false);
        click_pt(&mut app, &ctx, p);
        // DragValue selects its text on focus, so a text event replaces it.
        frame(&mut app, &ctx, vec![egui::Event::Text(val.into())]);
        frame(&mut app, &ctx, vec![key_ev(egui::Key::Enter, egui::Modifiers::NONE), key_up(egui::Key::Enter, egui::Modifiers::NONE)]);
        frame(&mut app, &ctx, vec![]);
        assert!(app.status.contains(&format!("env {label}")), "{label} status: {}", app.status);
    }
    let explicit = v1142_fields(&mut app, &ctx);
    assert!(explicit.iter().all(|s| !s.contains("(auto)")), "{explicit:?}");
    v1142_click(&mut app, &ctx, "ADSR");
    v1142_click(&mut app, &ctx, "curve: linear (auto)");
    v1142_click(&mut app, &ctx, "exp in");
    assert_eq!(v1079_five(&app.sample_edits[&key]), (Some(3.5), Some(40.0), Some(0.5), Some(12.0), Some(3)));
    assert!(app.status.contains("env curve \u{b7} exp in"), "{}", app.status);

    v1142_click(&mut app, &ctx, "Edit sample");
    assert_eq!(app.sample_edit_win.as_deref(), Some(key.as_str()));
    assert_eq!(v1142_fields(&mut app, &ctx), explicit, "editor paints the committed header values");
    let (_, editor_curve) = v1142_hit(&mut app, &ctx, "curve: exp in", true);
    assert_eq!(ctx.layer_id_at(editor_curve).unwrap().order, egui::Order::Middle);
    app.sample_edit_win = None;
    frame(&mut app, &ctx, vec![]);

    v1142_click(&mut app, &ctx, "env auto");
    assert_eq!(app.sample_edits[&key], SampleEdit { attack_offset_ms: 5.0, ..Default::default() });
    assert!(!app.sample_edits.contains_key(&other), "Auto is not Apply to all");
    for echo in ["env attack auto", "env decay auto", "env sustain auto", "env release auto", "env curve \u{b7} auto"] {
        assert!(app.status.contains(echo), "{echo} missing from {}", app.status);
    }
    v1142_click(&mut app, &ctx, "Edit sample");
    assert_eq!(v1142_fields(&mut app, &ctx), inherited, "editor shows the same computed defaults again");
    v1075_host_clear();
}

#[test]
fn v1142_header_envelope_inventory_fits_minimum_with_a_dock() {
    let (mut app, ctx, _, _) = v1105_selected_sample("v1142-envelope-min");
    for i in 0..win_count(&app) {
        if i != 3 {
            set_visible(&mut app, i, false);
        }
    }
    assert!(win_visible(&app, 3) && is_docked(&app, 3) && dock_edge(&app, 3) == 1);
    app.sample_header_tools.extend(["envelope_adsr", "envelope_curve", "envelope_auto"].map(str::to_owned));
    let size = egui::vec2(780.0, 480.0);
    v1142_text(&mut app, &ctx, size);
    let text = v1142_text(&mut app, &ctx, size);
    let ruler = app.ruler_rect.expect("ruler painted");
    let dock = app.dock_rects[3][0];
    assert!(dock > ruler.min.x && dock < size.x);
    for label in ["ADSR", "curve: linear (auto)", "env auto", "Edit sample"] {
        let matching: Vec<_> = text.iter().filter(|(s, r, _)| {
            s == label && r.min.x >= ruler.min.x - 0.5 && r.max.y <= ruler.min.y
        }).collect();
        assert_eq!(matching.len(), 1, "{label:?} in header at {size:?}");
        let (_, r, clip) = matching[0];
        assert!(r.max.x <= dock + 0.5 && clip.expand(0.5).contains_rect(*r), "{label}: {r:?} clipped at {clip:?}, dock x={dock}");
    }
    assert!(!text.iter().any(|(s, _, _)| s == "apply to all"), "copy action remains editor-only");
}
