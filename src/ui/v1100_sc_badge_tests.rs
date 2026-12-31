    // Anchor to the SC button row within a particular mixer channel, so
    // a track caption or a popup option cannot count as a badge.
    fn v1100_sc_badge_texts(app: &mut App, ctx: &egui::Context, band: egui::Rect) -> Vec<String> {
        let texts = v327_band_texts(app, ctx, band);
        let sc = texts.iter().find(|(text, _)| text == "SC").expect("SC button paints").1;
        texts.into_iter().filter(|(_, r)| r.left() >= sc.right() && r.y_range().intersects(sc.y_range()))
            .map(|(text, _)| text).collect()
    }

    #[test]
    fn v1100_sc_badge_union_updates_on_effect_edits() {
        let (mut app, ctx) = v441_strip("v1100edits");
        app.set_sc_send_mask(0, 1 << 1);
        let band = app.mix_geom.column[0];
        assert_eq!(v1100_sc_badge_texts(&mut app, &ctx, band), ["T2"]);
        v204_open_sc(&mut app, &ctx, 0);
        for (option, expected) in [
            ("Track 4", "T2, T4"),
            ("Track 2", "T2, T4"), // already present at track scope
            ("Track 4", "T2"),
        ] {
            let pick = galley_at_last(&mut app, &ctx, option).expect("effect option paints");
            click_pt(&mut app, &ctx, pick.center());
            assert!(app.status.starts_with("sc \"Sidechain Compressor\" listens to"), "{}", app.status);
            assert_eq!(v1100_sc_badge_texts(&mut app, &ctx, band), [expected],
                "next paint after editing {option}");
        }
    }

    #[test]
    fn v1100_sc_badge_wide_strip_names_whole_union() {
        let (mut app, ctx) = v218_strip_view("v1100wide", 460.0);
        v80_chain_with(&mut app, &ctx, &["sidechain_comp", "compressor"]);
        app.chain_wins.clear();
        app.set_sc_send_mask(0, (1 << 1) | (1 << 4));
        app.set_slot_sc_src(0, 0, (1 << 1) | (1u128 << 127));
        app.set_slot_sc_src(0, 1, (1 << 2) | (1u128 << 127));
        frame(&mut app, &ctx, vec![]);
        let band = app.mix_strip_rects[0].1.intersect(app.mix_geom.mixer_view);
        let row = v1094_route_row_texts(&mut app, &ctx, band);
        assert!(row.iter().any(|(text, _)| text == "T2, T3, T5, T128"), "wide strip: {row:?}");
    }

    #[test]
    fn v1100_sc_badge_narrow_strip_keeps_controls_and_full_hover() {
        let (mut app, ctx) = v218_strip_view("v1100narrow", 296.0);
        app.n_tracks = 8;
        v80_chain_with(&mut app, &ctx, &["sidechain_comp"]);
        app.chain_wins.clear();
        app.arr.add_lane(0);
        app.set_track_route(0, 0xfe, true);
        app.set_sc_send_mask(0, 0x3e);
        app.set_slot_sc_src(0, 0, (1 << 1) | (1 << 7) | (1u128 << 127));
        for _ in 0..3 {
            frame(&mut app, &ctx, vec![]);
        }
        let band = app.mix_strip_rects[0].1.intersect(app.mix_geom.mixer_view);
        let row = v1094_route_row_texts(&mut app, &ctx, band);
        let find = |label: &str| row.iter().find(|(text, _)| text == label)
            .unwrap_or_else(|| panic!("missing {label}: {row:?}")).1;
        let sc = find("SC");
        let route = find("Route");
        let route_badge = row.iter().find(|(text, r)| text.starts_with("Master") && r.left() >= route.right())
            .expect("Route still names Master").1;
        let (badge, r) = row.iter().find(|(text, r)| text.ends_with('…') && r.left() >= sc.right())
            .unwrap_or_else(|| panic!("SC overflow must be visible: {row:?}"));
        let prefix = badge.strip_suffix('…').unwrap();
        // Inspect the painted job, not just the string: monospace lacks ….
        let mut out = ctx.run_ui(egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
            time: Some(test_time()),
            ..Default::default()
        }, |ui| app.ui_root(ui));
        let cue_fonts: Vec<_> = out.shapes.iter().filter_map(|cs| match &cs.shape {
            egui::Shape::Text(shape) if shape.galley.text() == badge => {
                shape.galley.job.sections.last().map(|section| section.format.font_id.clone())
            }
            _ => None,
        }).collect();
        out.textures_delta.clear();
        assert!(!cue_fonts.is_empty() && ctx.fonts_mut(|f| cue_fonts.iter().all(|id| f.has_glyph(id, '…'))),
            "the painted overflow cue must have a glyph in its actual font: {cue_fonts:?}");
        assert!(!prefix.is_empty(), "show at least the first source: {row:?}");
        for (i, part) in prefix.split(", ").enumerate() {
            assert_eq!(part, format!("T{}", i + 2), "never paint a partial ID: {row:?}");
        }
        for pair in [route, route_badge, sc, *r, find("+"), find("-"), find("0c/2L")].windows(2) {
            assert!(pair[0].right() <= pair[1].left(), "adjacent labels overlap: {row:?}");
        }
        let track = "keyed by T2 + T3 + T4 + T5 + T6";
        let slot = "\"Sidechain Compressor\" listens to T2 + T8 + T128";
        let texts = hover_until_tip(&mut app, &ctx, r.center(), &[slot]);
        assert!(texts.iter().any(|text| text.contains(track) && text.contains(slot)),
            "full hover must keep scope attribution: {texts:?}");
    }

    #[test]
    fn v1100_sc_badge_shared_renderer_inventory() {
        let source = include_str!("../ui.rs");
        let prod = source.split_once("\nmod tests").expect("production boundary").0;
        let active = |caller: &str| v86_fn_region(prod, caller).lines()
            .filter(|line| !line.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
        for (caller, call) in [
            ("fn mix_column(", "sc_row(ui, app, t,"),
            ("fn mixer_strip(", "sc_row_in(ui, app, t,"),
            ("fn sc_row(", "sc_row_in(ui, app, t,"),
            ("fn sc_row_in(", "sc_popup(&btn, app, t);"),
            ("fn sc_row_in(", "sc_badge(ui, app, sc_listened(app, t), width)"),
            ("fn sc_hover(", "sc_slot_listeners(app, t)"),
            ("fn sc_slot_listeners(", "sc_slot_picks(app, t)"),
            ("fn sc_listened(", "sc_slot_picks(app, t)"),
            ("fn sc_badge(", "fit_id_badge(ui,"),
            ("fn route_badge(", "fit_id_badge(ui,"),
        ] {
            assert_eq!(active(caller).matches(call).count(), 1, "{caller} must use {call} once");
        }
        assert_eq!(active("fn sc_row_in(").matches(".on_hover_ui(|ui| hover(ui, app))").count(), 2);
    }
