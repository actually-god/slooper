    // Read visible Route-row galleys in a single mixer channel's bounds.
    fn v1094_route_row_texts(
        app: &mut App,
        ctx: &egui::Context,
        band: egui::Rect,
    ) -> Vec<(String, egui::Rect)> {
        let texts = v327_band_texts(app, ctx, band);
        let route = texts.iter().find(|(text, _)| text == "Route").expect("Route button paints").1;
        texts.into_iter().filter(|(_, r)| r.y_range().intersects(route.y_range())).collect()
    }

    #[test]
    fn v1094_route_badge_shared_renderer_inventory() {
        let source = include_str!("../ui.rs");
        let prod = source.split_once("\nmod tests").expect("production boundary").0;
        let active = |region: &str| {
            region.lines().filter(|line| !line.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n")
        };
        for (caller, call) in [
            ("fn mix_column(", concat!("route_", "row(ui, app, t,")),
            ("fn mixer_strip(", concat!("route_", "row_in(ui, app, t,")),
            ("fn route_row(", concat!("route_", "row_in(ui, app, t,")),
            ("fn route_row_in(", concat!("route_", "popup(&btn, app, t);")),
            ("fn route_row_in(", concat!("route_", "badge(ui, app, t,")),
            ("fn route_badge(", concat!("route_", "destinations(app, t)")),
            ("fn route_hover(", concat!("route_", "destinations(app, t)")),
        ] {
            assert_eq!(active(v86_fn_region(prod, caller)).matches(call).count(), 1,
                "{caller} must use the shared {call} seam exactly once");
        }
        let row = active(v86_fn_region(prod, "fn route_row_in("));
        assert_eq!(row.matches(concat!(".on_hover_", "ui(|ui| hover(ui, app))")).count(), 2,
            "both the button and badge carry the same full-list hover");
    }

    #[test]
    fn v1094_route_badge_refreshes_after_popup_edits() {
        let (mut app, ctx) = v197_mix("v1094edit");
        let band = app.mix_geom.column[0];
        let row = |app: &mut App| v1094_route_row_texts(app, &ctx, band)
            .into_iter().map(|(text, _)| text).collect::<Vec<_>>();
        assert_eq!(row(&mut app), ["Route"], "Master-only is blank beside Route");
        v197_open(&mut app, &ctx, 0);
        for (item, badge) in [
            ("Track 2", "Master, T2"),
            ("Master", "T2"),
            ("Track 2", "None"),
            ("Track 3", "T3"),
            ("Track 3", "None"),
        ] {
            let hit = galley_at_last(&mut app, &ctx, item).expect("popup stays open");
            click_pt(&mut app, &ctx, hit.center());
            assert_eq!(row(&mut app), ["Route", badge], "next paint after clicking {item}");
        }
        let hit = galley_at_last(&mut app, &ctx, "Master").expect("popup still open");
        click_pt(&mut app, &ctx, hit.center());
        assert_eq!(row(&mut app), ["Route"], "back to the blank default");
    }

    #[test]
    fn v1094_route_badge_folds_without_crowding_strip_controls() {
        let (mut app, ctx) = v218_strip_view("v1094narrow", 296.0);
        app.n_tracks = 8;
        app.arr.add_lane(0);
        app.set_sc_send_mask(0, 1 << 6);
        app.set_track_route(0, u128::MAX & !1, true);
        for _ in 0..3 {
            frame(&mut app, &ctx, vec![]);
        }
        let band = app.mix_strip_rects[0].1.intersect(app.mix_geom.mixer_view);
        let row = v1094_route_row_texts(&mut app, &ctx, band);
        let badge = row.iter().find(|(text, _)| text.ends_with('…')).expect("overflow is visible");
        let prefix = badge.0.strip_suffix('…').unwrap();
        assert!(prefix.starts_with("Master"), "show at least the first destination: {row:?}");
        for (i, part) in prefix.split(", ").enumerate() {
            let label = if i == 0 { "Master".to_string() } else { format!("T{}", i + 1) };
            assert_eq!(label, part, "never paint a partial destination: {row:?}");
        }
        let mut prior = badge.1;
        for label in ["SC", "SC1", "+", "-", "0c/2L"] {
            let r = row.iter().find(|(text, _)| text == label).unwrap_or_else(|| {
                panic!("{label} stayed visible at the strip floor: {row:?}");
            }).1;
            assert!(prior.right() <= r.left(), "{label} overlaps the preceding label: {row:?}");
            prior = r;
        }
        // Use a smaller but still overflowing set to exercise the real tooltip,
        // including a stored destination outside the visible track count.
        app.set_track_route(0, (0xFE) | (1u128 << 127), true);
        let row = v1094_route_row_texts(&mut app, &ctx, band);
        let badge = row.iter().find(|(text, _)| text.ends_with('…')).expect("set still overflows");
        let target = "route: sends to Master, T2, T3, T4, T5, T6, T7, T8, T128";
        let texts = hover_until_tip(&mut app, &ctx, badge.1.center(), &[target]);
        assert!(texts.iter().any(|text| text.starts_with(target)), "full badge hover: {texts:?}");
    }

    #[test]
    fn v1094_route_badge_complete_on_both_mixer_surfaces() {
        let (mut app, ctx) = v218_strip_view("v1094wide", 460.0);
        app.n_tracks = 6;
        // Deliberately set high-bit destinations last in the sorted display,
        // regardless of input order or whether their UI tracks are visible.
        app.set_track_route(0, (1u128 << 127) | (1 << 4) | (1 << 1), true);
        frame(&mut app, &ctx, vec![]);
        let band = app.mix_strip_rects[0].1.intersect(app.mix_geom.mixer_view);
        let row = v1094_route_row_texts(&mut app, &ctx, band);
        assert!(row.iter().any(|(text, _)| text == "Master, T2, T5, T128"),
            "wide strip: {row:?}; channel bounds {band:?}; full band {:?}",
            v327_band_texts(&mut app, &ctx, band));

        v335_float_columns(&mut app, [560.0, 60.0, 620.0, 700.0]);
        for _ in 0..4 {
            frame(&mut app, &ctx, vec![]);
        }
        let band = app.mix_geom.column[0].intersect(app.mix_geom.mixer_view);
        let row = v1094_route_row_texts(&mut app, &ctx, band);
        assert!(row.iter().any(|(text, _)| text.starts_with("Master") && text.ends_with('…')),
            "narrow column: {row:?}");
        let route = row.iter().find(|(text, _)| text == "Route").unwrap().1.center();
        let target = "route: sends to Master, T2, T5, T128";
        let texts = hover_until_tip(&mut app, &ctx, route, &[target]);
        assert!(texts.iter().any(|text| text.starts_with(target)), "full button hover: {texts:?}");
    }
