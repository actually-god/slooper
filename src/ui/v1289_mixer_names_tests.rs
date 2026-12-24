    // v1289 (card t_1754d1a1): custom track names on the mixer strips and
    // column headers: the name, truncation without layout shift, the full
    // name on hover, and numbers kept in Settings.

    const V1289_LONG: &str = "Lead Vocal double take with harmony";

    fn v1289_app(tag: &str, columns: bool) -> (App, egui::Context) {
        let mut app = headless_app(tag);
        let ctx = egui::Context::default();
        if columns {
            v335_float_columns(&mut app, [200.0, 60.0, 620.0, 600.0]);
        }
        for _ in 0..4 {
            frame(&mut app, &ctx, vec![]);
        }
        (app, ctx)
    }

    fn v1289_settle(app: &mut App, ctx: &egui::Context) {
        for _ in 0..4 {
            frame(app, ctx, vec![]);
        }
    }

    /// Every text painted by one frame, as (bounds, painted glyphs).
    fn v1289_painted(app: &mut App, ctx: &egui::Context) -> Vec<(egui::Rect, String)> {
        fn walk(shape: &egui::epaint::Shape, out: &mut Vec<(egui::Rect, String)>) {
            match shape {
                egui::epaint::Shape::Text(t) => {
                    let glyphs = t.galley.rows.iter().flat_map(|r| r.glyphs.iter());
                    let at = t.galley.mesh_bounds.translate(t.pos.to_vec2());
                    out.push((at, glyphs.map(|g| g.chr).collect()));
                }
                egui::epaint::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                _ => {}
            }
        }
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1440.0, 853.0),
            )),
            time: Some(test_time()),
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
        out.textures_delta.clear();
        let mut texts = Vec::new();
        for c in &out.shapes {
            walk(&c.shape, &mut texts);
        }
        texts
    }

    /// The label painted in column `t`'s header button: the topmost one, since
    /// the arranger behind the floating mixer paints first.
    fn v1289_head_text(app: &mut App, ctx: &egui::Context, t: usize) -> (egui::Rect, String) {
        let painted = v1289_painted(app, ctx);
        let head = app.mix_geom.head[t];
        painted
            .into_iter()
            .filter(|(r, _)| head.contains(r.center()))
            .last()
            .unwrap_or_else(|| panic!("a label in column {t}'s head {head:?}"))
    }

    fn v1289_column_rects(app: &App) -> Vec<Vec<egui::Rect>> {
        let g = &app.mix_geom;
        vec![g.column.clone(), g.head.clone(), g.fader.clone(), g.gain.clone(), g.pan.clone()]
    }

    #[test]
    fn v1289_column_header_shows_the_name_and_keeps_the_default() {
        let (mut app, ctx) = v1289_app("v1289col", true);
        assert_eq!(v1289_head_text(&mut app, &ctx, 0).1, "Ch 1");
        app.arr.set_track_name(0, "Bass");
        v1289_settle(&mut app, &ctx);
        assert_eq!(v1289_head_text(&mut app, &ctx, 0).1, "Bass");
        assert_eq!(v1289_head_text(&mut app, &ctx, 1).1, "Ch 2", "neighbour");
        app.arr.set_track_name(0, "");
        v1289_settle(&mut app, &ctx);
        assert_eq!(v1289_head_text(&mut app, &ctx, 0).1, "Ch 1", "default returns");
    }

    #[test]
    fn v1289_long_column_name_truncates_in_place_with_the_full_name_on_hover() {
        let (mut app, ctx) = v1289_app("v1289long", true);
        app.trk_color[0] = Some(0);
        v1289_settle(&mut app, &ctx);
        let before = v1289_column_rects(&app);
        app.arr.set_track_name(0, V1289_LONG);
        v1289_settle(&mut app, &ctx);
        assert_eq!(v1289_column_rects(&app), before, "no layout shift");

        let (at, shown) = v1289_head_text(&mut app, &ctx, 0);
        assert!(shown.ends_with('\u{2026}'), "cut: {shown:?}");
        assert!(V1289_LONG.starts_with(shown.trim_end_matches('\u{2026}').trim_end()), "{shown:?}");
        let head = app.mix_geom.head[0];
        assert!(at.left() >= head.left() + 10.0, "clear of the colour chip: {at:?} in {head:?}");
        assert!(at.right() <= head.right(), "inside the header: {at:?} in {head:?}");

        frame(&mut app, &ctx, vec![moved(head.center())]);
        for _ in 0..90 {
            frame(&mut app, &ctx, vec![]);
        }
        let tip = v1289_painted(&mut app, &ctx);
        assert!(tip.iter().any(|(_, s)| s.starts_with(V1289_LONG)), "full name on hover: {tip:?}");
    }

    #[test]
    fn v1289_long_strip_name_shifts_no_control() {
        let (mut app, ctx) = v1289_app("v1289strip", false);
        let strips = app.mix_strip_rects.clone();
        assert!(!strips.is_empty(), "docked strips paint");
        let area = strips[0].1.intersect(app.mix_geom.mixer_view);
        // Everything in the first strip except its name cell.
        let controls = |app: &mut App, ctx: &egui::Context| -> Vec<(egui::Rect, String)> {
            v1289_painted(app, ctx)
                .into_iter()
                .filter(|(r, _)| area.contains(r.center()))
                .filter(|(r, _)| r.center().x > area.left() + MIX_STRIP_NAME_W || r.center().y > area.top() + 20.0)
                .collect()
        };
        let before = controls(&mut app, &ctx);
        assert!(before.len() > 5, "the strip's controls paint: {before:?}");
        app.arr.set_track_name(strips[0].0, V1289_LONG);
        v1289_settle(&mut app, &ctx);
        let cut = v1289_painted(&mut app, &ctx).into_iter().any(|(r, s)| {
            area.contains(r.center()) && s.starts_with("Lead") && s.ends_with('\u{2026}')
        });
        assert!(cut, "the strip shows the cut name");
        assert_eq!(app.mix_strip_rects, strips, "strips stay put");
        assert_eq!(controls(&mut app, &ctx), before, "controls stay put");
    }

    #[test]
    fn v1289_settings_window_keeps_track_numbers() {
        let (mut app, ctx) = v1289_app("v1289settings", false);
        app.arr.set_track_name(0, "Zebra");
        app.show_mixer = false;
        app.show_settings = true;
        v1289_settle(&mut app, &ctx);
        let texts = v1289_painted(&mut app, &ctx);
        assert!(texts.iter().any(|(_, s)| s == "SETTINGS"), "settings is open: {texts:?}");
        // The arranger shows the name to the right of the panel; the panel
        // (left of the asset rack) never does, and never reads the lookup.
        let rack = texts.iter().find(|(_, s)| s == "ASSET RACK").expect("rack").0.left();
        assert!(!texts.iter().any(|(r, s)| r.left() < rack && s.contains("Zebra")), "{texts:?}");
        let src = include_str!("../ui.rs");
        let needle = concat!("track_", "label(");
        let body = v86_fn_region(src, concat!("fn settings_", "panel("));
        assert!(!body.contains(needle), "settings keeps numbers");
    }
