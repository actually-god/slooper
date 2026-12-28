// v1036 (card t_433f7af3, UI sweep dialogs-misc-scroll): shrink every small
// dialog / popup to the window floor (780x480; plus the 560x380 sub-floor the
// v1009 sweep uses) and prove no content becomes unreachable.
//
// FINDINGS (2026-12-16 sweep, measured with the published scroll extents):
//   * fixed forms / notices (Rename asset, New sub-folder, Set value, Set
//     value menu, Learn knob, drums notice): a few rows, every glyph stays on
//     screen at the sub-floor -> NO scrollbar (a bar there is chrome for
//     nothing; pinned as "fits").
//   * three surfaces CAN outgrow the viewport and now ride the shared
//     `kit::floating_scroll` (law 6, the mixer/roll/sample-edit idiom): the
//     command palette list (its fixed 320 px ran to y=482 at the 480 px
//     floor - last rows off-screen, unreachable), the window menu (rows grow
//     with the window count) and Instance routing (canvas 582 px wide; the
//     WASAPI degraded lists). Each publishes (content, viewport) through
//     `publish_scroll_extent` (the v596 SE_SCROLL_EXTENT idiom).

fn v1036_frames(app: &mut App, ctx: &egui::Context, sz: egui::Vec2) -> Vec<egui::epaint::ClippedShape> {
    let mut last = Vec::new();
    for _ in 0..4 {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, sz)),
            time: Some(test_time()),
            ..Default::default()
        };
        ctx.global_style_mut(|s| s.animation_time = 0.0);
        let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
        last = std::mem::take(&mut out.shapes);
        let prims = ctx.tessellate(last.clone(), out.pixels_per_point);
        drop(prims);
        out.textures_delta.clear();
    }
    last
}

fn v1036_extent(ctx: &egui::Context, key: &str) -> Option<(egui::Vec2, egui::Vec2)> {
    ctx.data(|d| d.get_temp::<(egui::Vec2, egui::Vec2)>(egui::Id::new(key)))
}

/// (viewport centre, scroll offset) published next to the extent.
fn v1036_probe(ctx: &egui::Context, key: &str) -> Option<(egui::Pos2, egui::Vec2)> {
    ctx.data(|d| d.get_temp::<(egui::Pos2, egui::Vec2)>(egui::Id::new((key, "probe"))))
}

/// Wheel `dy` points over the scroll viewport published under `key`, settle,
/// return the resulting scroll offset. A clipped-but-not-scrollable area
/// stays at 0 - the geometry extents alone cannot tell the two apart.
fn v1036_wheel(app: &mut App, ctx: &egui::Context, sz: egui::Vec2, key: &str, dy: f32) -> egui::Vec2 {
    let (c, _) = v1036_probe(ctx, key).expect("probe published");
    let raw = |events: Vec<egui::Event>| egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, sz)),
        time: Some(test_time()),
        events,
        ..Default::default()
    };
    for ev in [
        vec![egui::Event::PointerMoved(c)],
        vec![egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -dy),
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
        }],
    ] {
        let mut out = ctx.run_ui(raw(ev), |ui| app.ui_root(ui));
        out.textures_delta.clear();
    }
    let _ = v1036_frames(app, ctx, sz);
    v1036_probe(ctx, key).expect("probe still published").1
}

/// (horizontal, vertical) overflow of a published (content, viewport) extent.
fn v1036_overflows(e: (egui::Vec2, egui::Vec2)) -> (bool, bool) {
    (e.0.x > e.1.x + 0.5, e.0.y > e.1.y + 0.5)
}

fn v1036_igraph_app(tag: &str, sz: egui::Vec2, degraded: bool) -> (App, egui::Context) {
    let ctx = egui::Context::default();
    let mut app = headless_app(tag);
    v1009_isolate(&mut app);
    app.igraph_os_windows = degraded;
    app.win_backend = if degraded { "wasapi".into() } else { "jack".into() };
    app.handle_evt(crate::audio::Evt::Graph(super::igraph_view::tests::mock_snapshot()));
    app.igraph_peers = vec![crate::instances::InstanceEntry {
        pid: 4242,
        name: None,
        backend: "wasapi".into(),
        version: "0.9.9".into(),
        started_at_ms: 1,
    }];
    app.set_igraph_open(true);
    app.igraph_peers_at = Some(std::time::Instant::now());
    let _ = v1036_frames(&mut app, &ctx, sz);
    (app, ctx)
}

fn v1036_igraph(tag: &str, sz: egui::Vec2, degraded: bool) -> Option<(egui::Vec2, egui::Vec2)> {
    let (_app, ctx) = v1036_igraph_app(tag, sz, degraded);
    v1036_extent(&ctx, if degraded { "igraph_degraded_extent" } else { "igraph_scroll_extent" })
}

fn v1036_palette(tag: &str, query: &str, sz: egui::Vec2) -> Option<(egui::Vec2, egui::Vec2)> {
    let ctx = egui::Context::default();
    let mut app = headless_app(tag);
    v1009_isolate(&mut app);
    app.palette = Some((query.to_string(), 0));
    app.palette_armed = true;
    let _ = v1036_frames(&mut app, &ctx, sz);
    v1036_extent(&ctx, "palette_scroll_extent")
}

/// v1036 ACCEPTANCE PIN: the scroll extent covers the full content wherever it
/// overflows, and no bar state where it fits.
#[test]
fn v1036_dialogs_scroll_extent_covers_content() {
    let floor = egui::vec2(780.0, 480.0);
    let sub = egui::vec2(560.0, 380.0);
    let short = egui::vec2(780.0, 200.0);
    let big = egui::vec2(1440.0, 853.0);

    // ---- command palette: the list clips to the room under its cursor ----
    for (sl, sz) in [("floor", floor), ("sub", sub), ("short", short)] {
        let e = v1036_palette(&format!("v1036p-{sl}"), "", sz).expect("palette scroll published");
        assert!(e.0.y > 400.0, "palette @{sl}: content extent is the FULL list (got {:?})", e.0);
        assert!(e.1.y + 100.0 <= sz.y || sz.y < 300.0, "palette @{sl}: viewport {:?} fits on screen {sz:?}", e.1);
        assert!(e.1.y < e.0.y, "palette @{sl}: overflow -> vertical bar");
        assert!(!v1036_overflows(e).0, "palette @{sl}: width fits, no horizontal bar");
    }
    let e = v1036_palette("v1036p-big", "", big).unwrap();
    assert_eq!(e.1.y, 320.0, "palette @default keeps its 320 px cap (zero drift)");
    let e = v1036_palette("v1036p-fit", "reload themes", big).unwrap();
    assert_eq!(v1036_overflows(e), (false, false), "a filtered palette that fits shows no bar: {e:?}");

    // ---- window menu with every window docked (most rows) ----
    for (sl, sz, want_v) in [("floor", floor, false), ("short", short, true)] {
        let ctx = egui::Context::default();
        let mut app = headless_app(&format!("v1036w-{sl}"));
        v1009_isolate(&mut app);
        app.show_rack = true;
        app.show_mixer = true;
        app.show_midi = true;
        app.show_settings = true;
        dock_all_windows(&mut app);
        app.win_menu = Some((0, [300.0, 120.0]));
        app.win_menu_armed = true;
        let _ = v1036_frames(&mut app, &ctx, sz);
        let e = v1036_extent(&ctx, "win_menu_scroll_extent").expect("win menu scroll published");
        assert!(e.0.y > 150.0, "winmenu @{sl}: extent covers every row (got {:?})", e.0);
        assert_eq!(v1036_overflows(e), (false, want_v), "winmenu @{sl}: {e:?}");
    }

    // ---- Instance routing: canvas (both axes) and the WASAPI lists (vertical) ----
    let e = v1036_igraph("v1036i-floor", floor, false).expect("igraph scroll published");
    assert_eq!(v1036_overflows(e), (false, false), "routing @floor fits, no bar: {e:?}");
    let e = v1036_igraph("v1036i-sub", sub, false).unwrap();
    assert_eq!(e.0.x, 582.0, "routing canvas extent is the full 582 px");
    assert_eq!(v1036_overflows(e), (true, false), "routing @sub: horizontal bar only: {e:?}");
    let e = v1036_igraph("v1036i-short", short, false).unwrap();
    assert!(v1036_overflows(e).1, "routing @short: vertical bar: {e:?}");
    assert!(e.0.y >= 128.0, "routing @short: extent covers the whole canvas: {e:?}");
    let e = v1036_igraph("v1036d-floor", floor, true).expect("degraded scroll published");
    assert_eq!(v1036_overflows(e), (false, false), "degraded @floor fits: {e:?}");
    let e = v1036_igraph("v1036d-short", short, true).unwrap();
    assert_eq!(v1036_overflows(e), (false, true), "degraded @short: vertical bar only: {e:?}");
    assert!(e.0.y >= 215.0, "degraded @short: extent covers every list row: {e:?}");
    // the wheel must actually MOVE every overflowing area (clipped != reachable)
    {
        let (mut app, ctx) = v1036_igraph_app("v1036d-wheel", short, true);
        let off = v1036_wheel(&mut app, &ctx, short, "igraph_degraded_extent", 400.0);
        assert!(off.y > 20.0, "degraded @short: wheel scrolls the list (offset {off:?})");
        let (mut app, ctx) = v1036_igraph_app("v1036i-wheel", short, false);
        let off = v1036_wheel(&mut app, &ctx, short, "igraph_scroll_extent", 400.0);
        assert!(off.y > 5.0, "routing @short: wheel scrolls the canvas (offset {off:?})");
        let ctx = egui::Context::default();
        let mut app = headless_app("v1036p-wheel");
        v1009_isolate(&mut app);
        app.palette = Some((String::new(), 0));
        app.palette_armed = true;
        let _ = v1036_frames(&mut app, &ctx, floor);
        let off = v1036_wheel(&mut app, &ctx, floor, "palette_scroll_extent", 400.0);
        assert!(off.y > 20.0, "palette @floor: wheel scrolls the list (offset {off:?})");
    }

    // ---- fixed forms: everything stays on screen at both small sizes (no bar needed) ----
    let none = |_: &mut App| {};
    for (sl, sz) in [("floor", floor), ("sub", sub)] {
        let dir = v1009_rack_seed("v1036f");
        let path = dir.join("kick.wav").to_string_lossy().into_owned();
        let rename = move |app: &mut App| app.rack_rename = Some((path.clone(), "kick2".to_string(), false));
        let newsub = |app: &mut App| app.rack_newsub = Some((0, "new-folder".to_string()));
        let setvalue = |app: &mut App| {
            app.value_dialog = Some((0, "track.vol".to_string(), "50".to_string()));
            app.value_dialog_focus = true;
        };
        let valuemenu = |app: &mut App| {
            app.value_menu = Some((0, "track.vol".to_string(), 100.0, egui::pos2(300.0, 120.0)));
            app.value_menu_armed = true;
        };
        let learn = |app: &mut App| app.arm_knob_learn(0);
        let drums = |app: &mut App| {
            app.show_drums = true;
            app.drum_commit_note = Some("kick step 3".to_string());
        };
        let drums_base = |app: &mut App| app.show_drums = true;
        type Seed<'a> = &'a dyn Fn(&mut App);
        let cases: [(&str, Seed, Seed); 6] = [
            ("rename", &rename, &none),
            ("newsub", &newsub, &none),
            ("setvalue", &setvalue, &none),
            ("valuemenu", &valuemenu, &none),
            ("learn", &learn, &none),
            ("drums", &drums, &drums_base),
        ];
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, sz);
        for (label, seed, base) in cases {
            let own = v1009_own(&format!("v1036-{label}"), sz, seed, base);
            assert!(own.len() >= 3, "{label} @{sl}: ownership alive (got {})", own.len());
            for (s, r, _) in &own {
                assert!(screen.contains_rect(r.shrink(0.5)), "{label} @{sl}: {s:?} {r:?} off screen {sz:?}");
            }
        }
    }
}

/// Law 6 source pin: the scrolling surfaces use the shared helper and no raw
/// `ScrollArea` twin is left in the routing view's production part or in the
/// palette / window-menu passes. Needles are concat-split so this file's own
/// literals cannot satisfy them (the vacuous-self-match trap).
#[test]
fn v1036_scroll_surfaces_use_the_shared_helper() {
    let iv = include_str!("igraph_view.rs");
    let prod = &iv[..iv.find(concat!("pub(crate) mod ", "tests {")).expect("tests mod marker")];
    let raw = concat!("egui::Scroll", "Area::");
    assert_eq!(prod.matches(raw).count(), 0, "routing view: no raw ScrollArea twin");
    assert_eq!(prod.matches(concat!("kit::floating_", "scroll(")).count(), 2, "routing view: canvas + degraded helper calls");
    let ui = include_str!("../ui.rs");
    let a = ui.find(concat!("fn palette_", "pass(")).unwrap();
    let b = ui.find(concat!("fn win_menu_", "pass(")).unwrap();
    let c = ui.find(concat!("fn draw_", "docked(")).unwrap();
    assert_eq!(ui[a..b].matches(raw).count(), 0, "palette: no raw ScrollArea");
    assert_eq!(ui[a..b].matches(concat!("crate::kit::floating_", "scroll(")).count(), 1, "palette: shared helper");
    assert_eq!(ui[b..c].matches(concat!("crate::kit::floating_", "scroll(")).count(), 1, "window menu: shared helper");
}
