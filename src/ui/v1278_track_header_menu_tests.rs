    // v1278 (card t_2d32e6f3): the whole arranger track header (the docked
    // mixer strip) opens the track menu and selects the track.

    fn v1278_app(tag: &str) -> (App, egui::Context) {
        let mut app = headless_app(tag);
        let ctx = egui::Context::default();
        app.add_child_lane(1);
        app.set_track_h(1, 260.0);
        for _ in 0..3 {
            frame(&mut app, &ctx, vec![]);
        }
        (app, ctx)
    }

    fn v1278_strip(app: &App, t: usize) -> egui::Rect {
        app.mix_strip_rects
            .iter()
            .find(|(i, _)| *i == t)
            .expect("strip visible")
            .1
    }

    fn v1278_click(app: &mut App, ctx: &egui::Context, p: egui::Pos2, b: egui::PointerButton) {
        // Idle frames keep successive presses from reading as double-clicks.
        for _ in 0..30 {
            frame(app, ctx, vec![]);
        }
        frame(app, ctx, vec![moved(p)]);
        frame(app, ctx, vec![btn(p, b, true)]);
        frame(app, ctx, vec![btn(p, b, false)]);
        frame(app, ctx, vec![]);
    }

    fn v1278_menu_open(app: &mut App, ctx: &egui::Context) -> bool {
        galley_at(app, ctx, "Clip crossfade").is_some()
    }

    /// Blank pixels: below the row stack of a tall two-lane track, its bottom
    /// corners, and the clip/lane readout text.
    fn v1278_blank_points(app: &mut App, ctx: &egui::Context) -> Vec<egui::Pos2> {
        // The visible part: a tall strip can run below the panel's edge.
        let s = v1278_strip(app, 1).intersect(app.mix_geom.mixer_view);
        assert!(s.height() > 180.0, "tall strip: {s:?}");
        let readout = galley_at(app, ctx, "0c/2L").expect("readout painted").center();
        assert!(s.contains(readout), "readout on track 2: {readout:?} in {s:?}");
        vec![
            egui::pos2(s.left() + 2.0, s.bottom() - 2.0),
            egui::pos2(s.left() + 150.0, s.bottom() - 2.0),
            egui::pos2(s.left() + 150.0, s.center().y + 60.0),
            readout,
        ]
    }

    #[test]
    fn v1278_blank_header_right_click_opens_track_menu() {
        let (mut app, ctx) = v1278_app("v1278-rmb");
        for p in v1278_blank_points(&mut app, &ctx) {
            // A click elsewhere shuts the previous menu.
            v1278_click(&mut app, &ctx, egui::pos2(900.0, 500.0), egui::PointerButton::Primary);
            assert!(!v1278_menu_open(&mut app, &ctx), "menu starts shut");
            v1278_click(&mut app, &ctx, p, egui::PointerButton::Secondary);
            assert!(v1278_menu_open(&mut app, &ctx), "track menu at blank {p:?}");
        }
    }

    #[test]
    fn v1278_blank_header_click_selects_track() {
        let (mut app, ctx) = v1278_app("v1278-lmb");
        for p in v1278_blank_points(&mut app, &ctx) {
            app.select_track_plain(0);
            v1278_click(&mut app, &ctx, p, egui::PointerButton::Primary);
            assert_eq!(app.selected, 1, "blank click at {p:?} selects the track");
            assert_eq!(app.track_sel, vec![1]);
        }
    }

    #[test]
    fn v1278_controls_keep_their_own_clicks() {
        let (mut app, ctx) = v1278_app("v1278-own");
        let s = v1278_strip(&app, 1);
        let mute = galley_centers(&mut app, &ctx, "on", true)
            .into_iter()
            .find(|p| s.contains(*p))
            .expect("mute button on track 2");
        frame(&mut app, &ctx, vec![]);
        app.select_track_plain(0);
        v1278_click(&mut app, &ctx, mute, egui::PointerButton::Primary);
        assert_eq!(app.selected, 0, "mute click does not select the track");
        assert!(app.status.starts_with("track 2: "), "mute acted: {}", app.status);
        v1278_click(&mut app, &ctx, mute, egui::PointerButton::Secondary);
        assert!(!v1278_menu_open(&mut app, &ctx), "mute keeps its own right-click menu");
    }
