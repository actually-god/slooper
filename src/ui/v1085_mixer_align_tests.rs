// v1085: measure galleys and rails from the same settled mixer frame.
type V1085Text = Vec<(String, egui::Rect)>;

fn v1085_rig(view: MixerView, width: f32, edge: Option<i16>) -> (App, V1085Text, Vec<egui::Rect>) {
    let mut app = headless_app("v1085-mixer-align");
    let ctx = egui::Context::default();
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    clear_canvas(&mut app);
    app.show_master = false;
    app.show_mixer = true;
    app.n_tracks = 3;
    app.mixer_view = MixerViewMemory { side: view, top_bottom: view, float: view };
    app.side_wins.dock[3] = edge.map_or([0, 1, 0], |edge| [1, edge, 0]);
    app.side_wins.mixer = [200.0, 60.0, width, 600.0];
    if matches!(edge, Some(2 | 3)) { app.side_wins.mixer[3] = 500.0; }
    for _ in 0..4 { frame(&mut app, &ctx, vec![moved(egui::pos2(300.0, 150.0))]); }
    let d = app.dock_rects[3];
    let ev = if edge.is_some() {
        vec![moved(egui::pos2(d[0] + d[2] / 2.0, d[1] + d[3] / 2.0))]
    } else {
        vec![]
    };
    frame(&mut app, &ctx, ev.clone());
    let mut out = v338_frame(&mut app, &ctx, ev);
    let style = ctx.global_style();
    let (mut text, mut rails) = (Vec::new(), Vec::new());
    for cs in &out.shapes {
        match &cs.shape {
            egui::epaint::Shape::Text(t) => {
                let r = t.galley.rect.translate(t.pos.to_vec2());
                if cs.clip_rect.contains(r.center()) { text.push((t.galley.text().trim().to_owned(), r)); }
            }
            egui::Shape::Rect(r) if cs.clip_rect.contains(r.rect.center())
                && r.fill == style.visuals.widgets.inactive.bg_fill
                && (r.rect.width() - style.spacing.slider_width).abs() <= 1.0 => rails.push(r.rect),
            _ => {}
        }
    }
    let _ = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
    (app, text, rails)
}
fn v1085_cases() -> impl Iterator<Item = (f32, Option<i16>)> {
    [700.0, 853.0, MIX_STRIP_CONTENT_W].into_iter().map(|w| (w, None))
        .chain((0..4).map(|edge| (400.0, Some(edge))))
}

#[test]
fn v1085_strip_rows_share_label_value_and_reset_columns() {
    for (width, edge) in v1085_cases() {
        let (app, text, rails) = v1085_rig(MixerView::Strip, width, edge);
        let mut tracks = 0;
        for strip in app.mix_geom.strip.iter().filter(|r| r.is_positive()) {
            let mut rows = Vec::new();
            for name in ["vol", "gain", "pan"] {
                let Some((_, cap)) = text.iter().find(|(s, r)| s == name && strip.contains(r.center())) else {
                    break;
                };
                let mut fields: Vec<_> = text.iter().filter(|(_, r)| strip.contains(r.center())
                    && r.min.x >= cap.max.x && (r.center().y - cap.center().y).abs() <= 1.0).collect();
                fields.sort_by(|a, b| a.1.min.x.total_cmp(&b.1.min.x));
                let expected = if name == "pan" { 2 } else { 3 };
                assert_eq!(fields.len(), expected, "{width}/{edge:?}/{name}: {fields:?}");
                let value = fields[0].1;
                let rail = rails.iter().find(|r| strip.contains(r.center())
                    && (r.center().y - cap.center().y).abs() <= 1.0
                    && cap.max.x <= r.min.x && r.max.x <= value.min.x)
                    .unwrap_or_else(|| panic!("{width}/{edge:?}/{name}: groove between caption and value"));
                let (reset_text, reset) = fields[expected - 1];
                assert_eq!(reset_text, "0");
                assert!(fields.windows(2).all(|p| p[0].1.max.x <= p[1].1.min.x), "overlap: {fields:?}");
                rows.push((cap.min.x, value.max.x, reset.center().x, cap.center().y, rail.min.x));
            }
            if let [vol, gain, pan] = rows.as_slice() {
                for row in [gain, pan] {
                    assert!((row.0 - vol.0).abs() <= 1.0, "captions: {rows:?}");
                    assert!((row.1 - vol.1).abs() <= 1.0, "readouts: {rows:?}");
                    assert!((row.2 - vol.2).abs() <= 1.0, "reset: {rows:?}");
                    assert!((row.4 - vol.4).abs() <= 1.0, "slider: {rows:?}");
                }
                assert!(((pan.3 - gain.3) - (gain.3 - vol.3)).abs() <= 1.0, "pitch: {rows:?}");
                if tracks == 0 { eprintln!("strip {width}/{edge:?}: {rows:?}"); }
                tracks += 1;
            }
        }
        assert!(tracks > 0, "no visible strip rows at {width}/{edge:?}");
    }
}

/// COLUMNS view: every vol / gain caption AND dB readout is centred on the
/// vertical tray it labels (<= 1 px), at every width.
#[test]
fn v1085_columns_captions_and_readouts_centre_on_trays() {
    for (width, edge) in v1085_cases() {
        let (app, text, _) = v1085_rig(MixerView::Columns, width, edge);
        let mut checked = 0;
        for (vf, gf) in app.mix_geom.fader.iter().zip(&app.mix_geom.gain) {
            if !vf.is_positive() || !gf.is_positive() || gf.max.x + 5.0 > app.mix_geom.mixer_view.max.x { continue; }
            for (name, tray) in [("vol", vf), ("gain", gf)] {
                let x = tray.center().x;
                let Some((_, c)) = text.iter().find(|(s, r)| s == name && (r.center().x - x).abs() < 20.0
                    && (0.0..30.0).contains(&(tray.min.y - r.max.y))) else { continue };
                assert!((c.center().x - x).abs() <= 1.0, "{width}/{edge:?}/{name}: {c:?} vs {tray:?}");
                let (_, r) = text.iter().find(|(s, r)| s.starts_with('+') && (r.center().x - x).abs() < 20.0
                    && (0.0..20.0).contains(&(r.min.y - tray.max.y)))
                    .unwrap_or_else(|| panic!("{width}/{edge:?}/{name}: no dB readout near {tray:?}"));
                assert!((r.center().x - x).abs() <= 1.0, "{width}/{edge:?}/{name}: {r:?} vs {tray:?}");
                if checked < 2 { eprintln!("columns {width}/{edge:?}/{name}: caption {c:?}; tray {tray:?}; readout {r:?}"); }
                checked += 1;
            }
        }
        assert!(checked >= 2, "no complete column measured at {width}/{edge:?}");
    }
}

/// Completeness audit: all three strip rows use the fixed-cell labels, and
/// the two column text bands both use the tray-anchor renderer.
#[test]
fn v1085_mixer_align_completeness_audit() {
    let src = include_str!("../ui.rs");
    let prod = &src[..src.find("\nmod tests").expect("mod tests anchor")];
    let calls = |f: &str, needle: &str| v86_fn_region(prod, f).lines()
        .filter(|l| !l.trim_start().starts_with("//") && l.contains(needle)).count();
    assert_eq!(calls("fn mixer_strip(", concat!("level_", "row(")), 3);
    assert_eq!(calls("fn level_row(", concat!("mix_strip_", "label(")), 2);
    assert_eq!(calls("fn mix_column(", concat!("mix_tray_", "label(")), 2);
    assert_eq!(calls("fn mix_tray_label(", concat!("Label::", "new(")), 1);
}
