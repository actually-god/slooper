//! v3490 (card t_f7a1ffcf): SETTINGS is one movable, dockable window. Opening
//! it leaves the arranger alone.

use super::tests::{click_pt, frame, frame_keys, galley_at_last, headless_app};
use super::*;
use egui::{pos2, vec2, Context, Event, Key, Modifiers, PointerButton, Pos2, Rect};

fn rig(tag: &str) -> (App, Context) {
    let mut app = headless_app(tag);
    let ctx = Context::default();
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    settle(&mut app, &ctx);
    (app, ctx)
}

fn settle(app: &mut App, ctx: &Context) {
    for _ in 0..4 {
        frame(app, ctx, vec![]);
    }
}

/// A real click on the top bar's hamburger button.
fn hamburger(app: &mut App, ctx: &Context) {
    click_pt(app, ctx, pos2(20.0, TOPBAR_H * 0.5));
    settle(app, ctx);
}

fn slot(app: &App) -> usize {
    let n = app.dyn_wins.iter().filter(|w| w.kind == DynKind::Settings).count();
    assert_eq!(n, 1, "one SETTINGS window");
    win_slot(app, "settings").expect("SETTINGS is registered")
}

fn rect(app: &App) -> Rect {
    let r = win_rect(app, slot(app));
    Rect::from_min_size(pos2(r[0], r[1]), vec2(r[2], r[3]))
}

/// Where the arranger and the docks are.
fn layout(app: &App) -> (Rect, [f32; 4], [f32; 4]) {
    (app.ruler_rect.expect("the arranger is on screen"), app.dock_rects[0], app.dock_rects[3])
}

fn tap(app: &mut App, ctx: &Context, key: Key, modifiers: Modifiers) {
    let ev = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
    frame_keys(app, ctx, vec![Event::ModifiersChanged(modifiers), ev(true)]);
    frame_keys(app, ctx, vec![ev(false), Event::ModifiersChanged(Modifiers::NONE)]);
}

/// Ctrl+K, type `query`, Enter.
fn palette(app: &mut App, ctx: &Context, query: &str) {
    tap(app, ctx, Key::K, Modifiers::COMMAND);
    frame_keys(app, ctx, vec![]);
    for c in query.chars() {
        frame_keys(app, ctx, vec![Event::Text(c.to_string())]);
    }
    tap(app, ctx, Key::Enter, Modifiers::NONE);
    assert!(app.palette.is_none(), "the palette ran {query:?}");
    settle(app, ctx);
}

fn drag(app: &mut App, ctx: &Context, from: Pos2, to: Pos2) {
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    frame(app, ctx, vec![Event::PointerMoved(from)]);
    frame(app, ctx, vec![button(from, true)]);
    for k in 1..=10 {
        frame(app, ctx, vec![Event::PointerMoved(from + (to - from) * (k as f32 / 10.0))]);
    }
    frame(app, ctx, vec![button(to, false)]);
    settle(app, ctx);
}

fn title(app: &App) -> Pos2 {
    let r = rect(app);
    pos2(r.center().x, r.min.y + 13.0)
}

/// The drum machine, put over the SETTINGS title bar and in front of it.
fn cover(app: &mut App, ctx: &Context) {
    app.show_drums = true;
    settle(app, ctx);
    let drums = win_slot(app, "drums").expect("drum window");
    let at = rect(app).min;
    let r = [at.x + 30.0, at.y, 620.0, 300.0];
    *win_rect_mut(app, drums) = r;
    app.request_float_rect(drums, r);
    ctx.move_to_top(egui::LayerId::new(egui::Order::Middle, egui::Id::new("drum_machine_window")));
    settle(app, ctx);
    assert_ne!(ctx.layer_id_at(title(app)), Some(layer()), "SETTINGS is covered");
}

fn layer() -> egui::LayerId {
    egui::LayerId::new(egui::Order::Middle, egui::Id::new(SETTINGS_WIN_ID))
}

#[test]
fn v3490_settings_opens_over_an_unchanged_arranger() {
    let (mut app, ctx) = rig("v3490open");
    let before = layout(&app);
    assert!(before.0.width() > 200.0, "the arranger is laid out");
    hamburger(&mut app, &ctx);
    assert!(app.show_settings);
    assert_eq!(layout(&app), before, "the arranger and the docks keep their place");
    assert!(!is_docked(&app, slot(&app)), "it floats by default");
    let r = rect(&app);
    assert!(r.min.y >= TOPBAR_H && r.max.y <= 853.0 && r.width() >= 400.0, "on screen: {r:?}");

    // "Dock all" leaves a closed SETTINGS alone, so the next open is the same.
    app.show_settings = false;
    dock_all_windows(&mut app);
    settle(&mut app, &ctx);
    hamburger(&mut app, &ctx);
    assert!(!is_docked(&app, slot(&app)));
    assert_eq!(layout(&app), before);
}

#[test]
fn v3490_every_trigger_opens_or_raises_the_one_window() {
    let (mut app, ctx) = rig("v3490trig");
    hamburger(&mut app, &ctx);
    let triggers: [fn(&mut App, &Context); 4] = [
        hamburger,
        |app, ctx| palette(app, ctx, "settings"),
        |app, ctx| palette(app, ctx, "settings ports"),
        |app, ctx| {
            let slot = win_slot(app, "settings").unwrap();
            set_visible(app, slot, true);
            settle(app, ctx);
        },
    ];
    for (n, trigger) in triggers.iter().enumerate() {
        cover(&mut app, &ctx);
        trigger(&mut app, &ctx);
        assert!(app.show_settings, "trigger {n} never closes it");
        assert_eq!(ctx.layer_id_at(title(&app)), Some(layer()), "trigger {n} brings it to the front");
        app.show_settings = false;
        settle(&mut app, &ctx);
        trigger(&mut app, &ctx);
        assert!(app.show_settings, "trigger {n} opens it");
        slot(&app);
        if n == 2 {
            assert_eq!(app.sett_filter, "ports", "the palette category still filters");
        }
    }
}

#[test]
fn v3490_settings_moves_docks_and_keeps_its_place() {
    let (mut app, ctx) = rig("v3490dock");
    hamburger(&mut app, &ctx);
    let (r0, from) = (rect(&app), title(&app));
    drag(&mut app, &ctx, from, from + vec2(300.0, 120.0));
    let moved = rect(&app);
    assert!((moved.min - r0.min - vec2(300.0, 120.0)).length() < 2.0, "{r0:?} -> {moved:?}");

    // Closed and opened again, and what a restart reads back.
    app.show_settings = false;
    settle(&mut app, &ctx);
    hamburger(&mut app, &ctx);
    assert!((rect(&app).min - moved.min).length() < 1.0, "reopens where it was");
    app.save_config();
    let text = std::fs::read_to_string(Config::path()).unwrap();
    let cfg: Config = serde_json::from_str(&text).unwrap();
    let seed = dyn_seed_for(&cfg.dyn_docks);
    let saved = seed.iter().find(|(k, ..)| *k == DynKind::Settings).expect("its place is saved");
    assert!((saved.2[0] - moved.min.x).abs() < 1.0 && (saved.2[1] - moved.min.y).abs() < 1.0);

    // Dropped on the left edge it docks there, and floats out again.
    let from = title(&app);
    drag(&mut app, &ctx, from, pos2(20.0, 420.0));
    let idx = slot(&app);
    assert!(is_docked(&app, idx) && dock_edge(&app, idx) == 0, "{:?}", app.dyn_wins[idx - 4].dock);
    assert!(app.dock_rects[idx][2] > 100.0, "the dock paints it");
    for w in ["all", "tuning"] {
        assert!(galley_at_last(&mut app, &ctx, w).is_some(), "docked body paints {w:?}");
    }
    float_out(&mut app, idx);
    settle(&mut app, &ctx);
    assert!(!is_docked(&app, slot(&app)) && app.show_settings);
}

#[test]
fn v3490_escape_closes_settings_after_everything_else() {
    let (mut app, ctx) = rig("v3490esc");
    let path = app.rack[0].files[0].path.clone();
    let a = app.ensure_asset(Path::new(&path)).unwrap() as u32;
    app.arr.insert(0, 0, Clip::new(a, 0));
    hamburger(&mut app, &ctx);

    // The search box lets go first.
    let search = galley_at_last(&mut app, &ctx, "search settings\u{2026}").expect("search box");
    click_pt(&mut app, &ctx, search.center());
    frame_keys(&mut app, &ctx, vec![Event::Text("tuning".into())]);
    assert_eq!(app.sett_filter, "tuning", "typing filters the window");
    tap(&mut app, &ctx, Key::Escape, Modifiers::NONE);
    assert!(app.show_settings, "the first Escape leaves the search box");

    // Then a selection.
    app.select_one((0, 0, 0));
    tap(&mut app, &ctx, Key::Escape, Modifiers::NONE);
    assert!(app.sel_clips.is_empty() && app.show_settings, "one Escape, one thing");

    // Covered by another window it stays; uncovered, Escape closes it.
    cover(&mut app, &ctx);
    tap(&mut app, &ctx, Key::Escape, Modifiers::NONE);
    assert!(app.show_settings, "covered: stays");
    app.show_drums = false;
    settle(&mut app, &ctx);
    tap(&mut app, &ctx, Key::Escape, Modifiers::NONE);
    assert!(!app.show_settings, "Escape closes it");
    assert_eq!(app.status, "settings closed");

    // Docked it is part of the layout: the palette closes it, Escape does not.
    hamburger(&mut app, &ctx);
    let idx = slot(&app);
    app.dyn_wins[idx - 4].dock = [1, 1, 5];
    settle(&mut app, &ctx);
    tap(&mut app, &ctx, Key::Escape, Modifiers::NONE);
    assert!(app.show_settings, "docked: stays");
    palette(&mut app, &ctx, "hide window settings");
    assert!(!app.show_settings);
}

#[test]
fn v3490_settings_rides_layouts_and_resets_to_floating() {
    let (mut app, ctx) = rig("v3490lay");
    hamburger(&mut app, &ctx);
    capture_win_layout(&mut app, "mixing".into());
    app.show_settings = false;
    settle(&mut app, &ctx);
    apply_win_layout(&mut app, "mixing");
    settle(&mut app, &ctx);
    assert!(app.show_settings, "a layout brings it back");
    reset_window_layout(&mut app);
    settle(&mut app, &ctx);
    assert!(!is_docked(&app, slot(&app)), "the stock SETTINGS floats");
    assert_eq!(DynKind::from_key(&DynKind::Settings.key()), Some(DynKind::Settings));
}

/// At the size the app starts with, it still opens below the top bar.
#[test]
fn v3490_settings_opens_below_the_top_bar_in_a_short_window() {
    let mut app = headless_app("v3490short");
    let ctx = Context::default();
    app.open_settings();
    for _ in 0..6 {
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1080.0, 640.0))),
            time: Some(super::tests::test_time()),
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
        out.textures_delta.clear();
    }
    let r = rect(&app);
    assert!(r.min.y >= TOPBAR_H && r.max.y <= 640.0 && r.max.x <= 1080.0, "{r:?}");
}
