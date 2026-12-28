    // v1281 (card t_a16e9023): the whole mix-page column opens the track menu
    // and selects the track, like the docked strip (v1278).

    fn v1281_app(tag: &str) -> (App, egui::Context) {
        let mut app = headless_app(tag);
        let ctx = egui::Context::default();
        v335_float_columns(&mut app, [200.0, 60.0, 620.0, 600.0]);
        for _ in 0..4 {
            frame(&mut app, &ctx, vec![]);
        }
        (app, ctx)
    }

    /// Blank pixels of column 2: beside the name button, beside the pan
    /// readout, the readout text and the bottom corner under the last row.
    fn v1281_blank_points(app: &mut App, ctx: &egui::Context) -> Vec<egui::Pos2> {
        let col = app.mix_geom.column[1].intersect(app.mix_geom.mixer_view);
        let head = app.mix_geom.head[1];
        let pan = app.mix_geom.pan[1];
        assert!(head.width() < col.width(), "head stays the button: {head:?} in {col:?}");
        let readout = galley_centers(app, ctx, "pan    0", true)
            .into_iter()
            .find(|p| col.contains(*p))
            .expect("pan readout on column 2");
        let points = vec![
            egui::pos2(col.right() - 1.5, head.center().y),
            egui::pos2(col.right() - 8.0, readout.y),
            readout,
            egui::pos2(col.left() + 8.0, col.bottom() - MIX_SB_W - 6.0),
        ];
        assert!(col.bottom() - MIX_SB_W - 6.0 > pan.bottom() + 60.0, "blank below the rows: {col:?}");
        for p in &points {
            assert!(col.contains(*p) && !head.contains(*p), "blank {p:?} in {col:?}");
        }
        points
    }

    #[test]
    fn v1281_blank_column_right_click_opens_track_menu() {
        let (mut app, ctx) = v1281_app("v1281-rmb");
        for p in v1281_blank_points(&mut app, &ctx) {
            // A click elsewhere shuts the previous menu.
            v1278_click(&mut app, &ctx, egui::pos2(1100.0, 750.0), egui::PointerButton::Primary);
            assert!(!v1278_menu_open(&mut app, &ctx), "menu starts shut");
            v1278_click(&mut app, &ctx, p, egui::PointerButton::Secondary);
            assert!(v1278_menu_open(&mut app, &ctx), "track menu at blank {p:?}");
        }
    }

    #[test]
    fn v1281_blank_column_click_selects_track() {
        let (mut app, ctx) = v1281_app("v1281-lmb");
        for p in v1281_blank_points(&mut app, &ctx) {
            app.select_track_plain(0);
            v1278_click(&mut app, &ctx, p, egui::PointerButton::Primary);
            assert_eq!(app.selected, 1, "blank click at {p:?} selects the track");
            assert_eq!(app.track_sel, vec![1]);
        }
    }

    #[test]
    fn v1281_column_controls_keep_their_own_clicks() {
        let (mut app, ctx) = v1281_app("v1281-own");
        let col = app.mix_geom.column[1];
        for (name, r) in [
            ("vol", app.mix_geom.fader[1]),
            ("gain", app.mix_geom.gain[1]),
            ("pan", app.mix_geom.pan[1]),
        ] {
            v1278_click(&mut app, &ctx, r.center(), egui::PointerButton::Secondary);
            assert!(!v1278_menu_open(&mut app, &ctx), "{name}: no track menu");
        }
        let mute = galley_centers(&mut app, &ctx, "on", true)
            .into_iter()
            .find(|p| col.contains(*p))
            .expect("mute button on column 2");
        frame(&mut app, &ctx, vec![]);
        app.select_track_plain(0);
        v1278_click(&mut app, &ctx, mute, egui::PointerButton::Primary);
        assert_eq!(app.selected, 0, "mute click does not select the track");
        assert!(app.status.starts_with("track 2: "), "mute acted: {}", app.status);
        v1278_click(&mut app, &ctx, mute, egui::PointerButton::Secondary);
        assert!(!v1278_menu_open(&mut app, &ctx), "mute keeps its own right-click menu");
    }

    #[test]
    fn v1281_scrollbar_band_keeps_its_pixels() {
        let (mut app, ctx) = v1281_app("v1281-bar");
        let bar = app.mix_page_hsb_rect;
        let col = app.mix_geom.column[1];
        assert!(bar.is_positive() && col.bottom() > bar.top(), "bar over column: {bar:?} {col:?}");
        let p = egui::pos2(col.center().x, bar.center().y);
        v1278_click(&mut app, &ctx, p, egui::PointerButton::Secondary);
        assert!(!v1278_menu_open(&mut app, &ctx), "no track menu on the scrollbar at {p:?}");
    }
