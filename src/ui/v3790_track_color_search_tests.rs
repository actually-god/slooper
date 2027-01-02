    // v3790 (card t_0e18b37c): the "Track color" list has the shared search box,
    // in both menus that offer it.

    const V3790_COLORS: [&str; 10] = [
        "\u{25a0} rose", "\u{25a0} amber", "\u{25a0} gold", "\u{25a0} lime", "\u{25a0} teal",
        "\u{25a0} sky", "\u{25a0} azure", "\u{25a0} violet", "\u{25a0} magenta", "\u{25a0} slate",
    ];

    /// Right-click `at`: where the menu is, and its "Track color" entry.
    fn v3790_menu(r: &mut V3310, at: egui::Pos2) -> (egui::Rect, egui::Pos2) {
        rmb(&mut r.app, &r.ctx, at);
        (0..3).for_each(|_| r.step(vec![]));
        assert_eq!(r.popups.len(), 1, "only the track's menu: {:?}", r.popups);
        let (area, texts) = &r.popups[0];
        (*area, texts.iter().find(|(t, _)| t == "Track color").expect("Track color").1)
    }

    /// Track 1's menu: of its empty lane in the grid, or of its mixer strip.
    fn v3790_drive(tag: &str, strip: bool) {
        let mut app = headless_app(tag);
        let ctx = egui::Context::default();
        ctx.global_style_mut(|s| s.animation_time = 0.0);
        clear_canvas(&mut app);
        app.show_master = false;
        (0..3).for_each(|_| { frame(&mut app, &ctx, vec![]); });
        let at = if strip {
            let heads = galley_centers(&mut app, &ctx, "Track 1", true);
            heads.into_iter().find(|c| c.x > 1000.0 && c.y < 853.0).expect("strip header")
        } else {
            egui::pos2(700.0, app.grid_anchor - app.vscroll + app.track_h(0) * 0.5)
        };
        let mut r = V3310 { app, ctx, popups: vec![] };
        let all: Vec<&str> = std::iter::once("search").chain(V3790_COLORS).chain(["Reset"]).collect();
        let (teal, slate) = (V3790_COLORS[4], V3790_COLORS[9]);

        let closed = v3790_menu(&mut r, at);
        r.click(closed.1);
        assert_eq!(r.list(), all, "the list opens with a search box above every color");
        assert!(r.ctx.text_edit_focused(), "the search box has the keyboard");
        assert_eq!(r.popups[0].0, closed.0, "the menu beside it keeps its size and place");

        // Typing narrows and applies nothing, nor does Enter. Escape cancels.
        let before = (r.app.status.clone(), r.app.hist.undo_len());
        r.type_text("TE");
        assert_eq!(r.list(), ["TE", teal, slate, "Reset"]);
        r.key(egui::Key::Enter, None);
        assert_eq!(r.list(), ["TE", teal, slate, "Reset"], "Enter picks nothing");
        r.type_text("X");
        assert_eq!(r.list(), ["TEX", "no matches", "Reset"]);
        r.key(egui::Key::Escape, None);
        assert!(r.popups.len() < 2, "Escape closes the list: {:?}", r.popups);
        assert!(!r.ctx.text_edit_focused(), "and gives the keyboard back");
        assert_eq!(r.app.trk_color[0], None, "nothing was picked");
        assert_eq!((r.app.status.clone(), r.app.hist.undo_len()), before, "nothing was picked");
        r.key(egui::Key::Escape, None);
        assert!(r.popups.is_empty(), "{:?}", r.popups);

        // The next opening starts clean. The second match is still slate.
        assert_eq!(v3790_menu(&mut r, at), closed, "the menu and its entry look as before");
        r.click(closed.1);
        assert_eq!(r.list(), all, "no search left from the last time");
        r.type_text("TE");
        r.pick(2);
        assert!(r.popups.is_empty(), "a pick closes the menu: {:?}", r.popups);
        assert_eq!(r.app.trk_color[0], Some(9));
        assert_eq!(r.app.status, "track 1 color: slate");

        // Reset answers under a narrowed list too.
        let entry = v3790_menu(&mut r, at).1;
        r.click(entry);
        r.type_text("TE");
        r.pick(3);
        assert!(r.popups.is_empty(), "{:?}", r.popups);
        assert_eq!(r.app.trk_color[0], None);
        assert_eq!(r.app.status, "track 1 color reset \u{b7} built-in clip colors");
    }

    #[test]
    fn v3790_grid_track_color_search_picks_the_original_color() {
        v3790_drive("v3790grid", false);
    }

    #[test]
    fn v3790_strip_track_color_search_picks_the_original_color() {
        v3790_drive("v3790strip", true);
    }
