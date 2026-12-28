    // v1292 (card t_5016f2b8): the sidechain surfaces — badge, popup rows,
    // hovers and the effect editor readout — show custom track names.

    const V1284_LONG: &str = "Extraordinarily long backing vocal double";

    /// [`v441_strip`] with track 2 named "Kick".
    fn v1292_rig(tag: &str) -> (App, egui::Context) {
        let (mut app, ctx) = v441_strip(tag);
        app.arr.set_track_name(1, "Kick");
        frame(&mut app, &ctx, vec![]);
        (app, ctx)
    }

    #[test]
    fn v1292_sc_popup_rows_and_badge_show_names() {
        let (mut app, ctx) = v1292_rig("v1292popup");
        app.set_sc_send_mask(0, 1 << 1);
        let band = app.mix_geom.column[0];
        assert_eq!(v1100_sc_badge_texts(&mut app, &ctx, band), ["Kick"]);
        v204_open_sc(&mut app, &ctx, 0);
        // Badge, the column 2 header (v1289), track row and per-effect row.
        let kicks = galleys_all(&mut app, &ctx, "Kick");
        assert_eq!(kicks.len(), 4, "badge, header, track row, effect row: {kicks:?}");
        let head = app.mix_geom.column[1];
        assert!(head.contains(kicks[1]), "column 2 header {head:?}: {kicks:?}");
        assert!(galley_at_last(&mut app, &ctx, "keyed by Kick").is_some());
        assert!(galley_at_last(&mut app, &ctx, "Track 2").is_none(), "no numbered twin");
        assert!(galley_at_last(&mut app, &ctx, "Track 4").is_some(), "unnamed rows keep numbers");
        click_pt(&mut app, &ctx, kicks[3]);
        assert!(app.status.starts_with("sc \"Sidechain Compressor\""), "{}", app.status);
    }

    #[test]
    fn v1292_sc_hovers_show_names() {
        let (mut app, ctx) = v1292_rig("v1292hover");
        app.arr.set_track_name(0, "Pad");
        let sc = v204_sc_pts(&mut app, &ctx, "SC")[0];
        let empty = "sidechain: nothing keys Pad yet";
        assert!(hover_until_tip(&mut app, &ctx, sc, &[empty]).iter().any(|s| s.contains(empty)));
        app.set_sc_send_mask(0, (1 << 1) | (1 << 2));
        app.set_slot_sc_src(0, 0, 1 << 1);
        let keyed = "keyed by Kick + T3";
        let slot = "\"Sidechain Compressor\" listens to Kick";
        let tips = hover_until_tip(&mut app, &ctx, sc, &[slot]);
        assert!(tips.iter().any(|s| s.contains(keyed) && s.contains(slot)), "{tips:?}");
    }

    #[test]
    fn v1292_native_fx_readout_shows_names() {
        let (mut app, ctx) = v1292_rig("v1292readout");
        app.set_slot_sc_src(0, 0, (1 << 1) | (1 << 2));
        app.open_fx_editor(0, 0);
        for _ in 0..5 {
            frame(&mut app, &ctx, vec![]);
        }
        assert!(galley_at_last(&mut app, &ctx, "own picks: Kick + T3").is_some());
        app.set_slot_sc_src(0, 0, 0);
        app.set_sc_send_mask(0, 1 << 1);
        app.open_fx_editor(0, 0); // the slot write rebuilt the instance
        for _ in 0..5 {
            frame(&mut app, &ctx, vec![]);
        }
        assert!(galley_at_last(&mut app, &ctx, "track row: Kick").is_some());
    }

    #[test]
    fn v1292_long_name_truncates_without_shifting_popup() {
        let (mut app, ctx) = v441_strip("v1292long");
        app.set_sc_send_mask(0, 1 << 2);
        v204_open_sc(&mut app, &ctx, 0);
        let other = galley_at_last(&mut app, &ctx, "Track 4").expect("row");
        let footer = galley_at_last(&mut app, &ctx, "keyed by T3").expect("footer");
        let header = galley_at_last(&mut app, &ctx, "effect 1 \u{b7}").expect("header");
        app.arr.set_track_name(1, V1284_LONG);
        for _ in 0..3 {
            frame(&mut app, &ctx, vec![]);
        }
        // An elided galley keeps its source text: measure what was painted.
        let cut = galley_at_last(&mut app, &ctx, V1284_LONG).map(|r| r.width());
        assert!(cut.is_some_and(|w| w <= 86.0), "track row must be cut: {cut:?}");
        assert_eq!(galley_at_last(&mut app, &ctx, "Track 4"), Some(other));
        assert_eq!(galley_at_last(&mut app, &ctx, "keyed by T3"), Some(footer));
        assert_eq!(galley_at_last(&mut app, &ctx, "effect 1 \u{b7}"), Some(header));
    }

    #[test]
    fn v1292_long_name_badge_stays_in_its_column() {
        let (mut app, ctx) = v441_strip("v1292badge");
        app.set_sc_send_mask(0, 1 << 1);
        app.arr.set_track_name(1, V1284_LONG);
        for _ in 0..3 {
            frame(&mut app, &ctx, vec![]);
        }
        let band = app.mix_geom.column[0];
        let badge = v1100_sc_badge_texts(&mut app, &ctx, band);
        assert_eq!(badge, ["Extraor\u{2026}"], "the compact name, one cue");
        assert_eq!(app.mix_geom.column[0], band, "the column never moves");
        let r = galley_at_last(&mut app, &ctx, &badge[0]).expect("badge paints");
        assert!(r.right() <= band.right(), "{r:?} leaves {band:?}");
    }
