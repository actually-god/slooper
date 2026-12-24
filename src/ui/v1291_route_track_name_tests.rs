// v1291 (card t_c52cfec7): custom track names on the routing surfaces (Route
// popup rows, Route badge and hover, cable chooser and jack hover, theme
// canvas and cable labels).

    const V1291_LONG: &str = "Extremely long bass name for the drop";

    #[test]
    fn v1291_route_popup_rows_read_the_name_and_cut_long_ones() {
        let (mut app, ctx) = v197_mix("v1291popup");
        app.arr.set_track_name(1, "Bass");
        app.arr.set_track_name(2, V1291_LONG);
        v197_open(&mut app, &ctx, 0);
        let texts = painted_texts(&mut app, &ctx);
        assert!(texts.iter().any(|t| t == "Bass"), "named row: {texts:?}");
        assert!(texts.iter().any(|t| t == "Track 4"), "unnamed row unchanged: {texts:?}");
        assert!(!texts.iter().any(|t| t == V1291_LONG), "{texts:?}");
        let cut = texts
            .iter()
            .find(|t| t.starts_with("Extr") && t.ends_with('\u{2026}') && t.chars().count() > 8)
            .unwrap_or_else(|| panic!("long name is cut: {texts:?}"))
            .clone();
        let row = galley_at_last(&mut app, &ctx, &cut).expect("cut row paints");
        assert!(row.width() <= 86.0, "cut to the name column: {row:?}");
        let tip = format!("destination: {V1291_LONG} ");
        let hovered = hover_until_tip(&mut app, &ctx, row.center(), &[&tip]);
        assert!(hovered.iter().any(|t| t.starts_with(&tip)), "hover spells it out: {hovered:?}");
        let bass = galley_at_last(&mut app, &ctx, "Bass").expect("named row");
        click_pt(&mut app, &ctx, bass.center());
        assert_eq!(app.trk_route[0], 1 << 1, "the named row routes to track 2");
    }

    #[test]
    fn v1291_route_badge_and_hover_read_the_name() {
        let (mut app, ctx) = v218_strip_view("v1291badge", 460.0);
        app.n_tracks = 4;
        app.arr.set_track_name(1, "Bass");
        app.set_track_route(0, (1 << 1) | (1 << 2), true);
        frame(&mut app, &ctx, vec![]);
        let band = app.mix_strip_rects[0].1.intersect(app.mix_geom.mixer_view);
        let row = v1094_route_row_texts(&mut app, &ctx, band);
        assert!(row.iter().any(|(t, _)| t == "Master, Bass, T3"), "{row:?}");
        assert!(route_hover(&app, 0).starts_with("route: sends to Master, Bass, T3 "));
        // A long name takes the short form in the badge, the whole one on hover.
        app.arr.set_track_name(1, V1291_LONG);
        app.set_track_route(0, 1 << 1, false);
        let row = v1094_route_row_texts(&mut app, &ctx, band);
        assert!(row.iter().any(|(t, _)| t == "Extreme\u{2026}"), "{row:?}");
        assert!(route_hover(&app, 0).contains(V1291_LONG));
    }

    #[test]
    fn v1291_cable_chooser_and_jack_hover_read_the_name() {
        for columns in [false, true] {
            let (mut app, ctx) = rig(if columns { "v1291cc" } else { "v1291cs" }, columns);
            let v = vis(&app, columns);
            let (a, b) = (v[0], v[1]);
            app.arr.set_track_name(a, "Bass");
            app.arr.set_track_name(b, V1291_LONG);
            let (out_a, _) = halves(&app, columns, a);
            let (_, in_b) = halves(&app, columns, b);
            let tip = "patch cable: drag from Bass OUT (sender)";
            let hovered = hover_until_tip(&mut app, &ctx, out_a, &[tip]);
            assert!(hovered.iter().any(|t| t.starts_with(tip)), "columns={columns}: {hovered:?}");
            drag(&mut app, &ctx, out_a, in_b, true);
            for _ in 0..2 {
                frame(&mut app, &ctx, vec![]);
            }
            let head = "patch Bass OUT > Extreme\u{2026} IN";
            assert!(galley_at_last(&mut app, &ctx, head).is_some(), "columns={columns}: header");
            done();
        }
    }

    #[test]
    fn v1291_theme_labels_follow_rename_and_stay_cached() {
        let mut app = headless_app("v1291labels");
        app.refresh_theme_labels(3);
        assert_eq!(app.theme_labels, ["Track 1", "Track 2", "Track 3"]);
        assert_eq!(app.theme_tags, ["T1", "T2", "T3"]);
        app.arr.set_track_name(1, V1291_LONG);
        app.refresh_theme_labels(3);
        assert_eq!(app.theme_labels[1], V1291_LONG);
        assert_eq!(app.theme_tags[1], "Extreme\u{2026}");
        let ptr = app.theme_labels.as_ptr();
        app.refresh_theme_labels(3);
        assert_eq!(app.theme_labels.as_ptr(), ptr, "no rebuild without a rename");
        app.arr.set_track_name(1, "");
        app.refresh_theme_labels(3);
        assert_eq!(app.theme_labels[1], "Track 2");
    }
