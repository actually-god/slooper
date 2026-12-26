//! v1490: the first launch plays the whole intro; after that the Settings
//! checkbox decides. Same controlled clock and eframe sequence as v1450.
use super::*;
use super::tests::{frame, rack_visible, ready, splash_fill};
use crate::ui::headless_app;
use crate::ui::tests::{frame as app_frame, galley_centers};
use egui::{Event, Key, Shape, pos2};
use egui::epaint::ClippedShape;

fn key(pressed: bool) -> Event {
    Event::Key { key: Key::Space, physical_key: None, pressed,
        repeat: false, modifiers: Default::default() }
}

fn click(pressed: bool) -> Event {
    Event::PointerButton { pos: pos2(720., 540.), button: egui::PointerButton::Primary,
        pressed, modifiers: Default::default() }
}

/// Flight lines painted this frame; zero means no boat.
fn lines(shapes: &[ClippedShape]) -> usize {
    shapes.iter().filter(|s| matches!(s.shape, Shape::Path(_))).count()
}

/// A real GUI launch from the config on disk, run until loading finishes
/// (clock parked at 0.5 s, so the intro is mid-flight).
fn launch(ctx: &egui::Context, events: Vec<Event>) -> (Startup, Vec<ClippedShape>) {
    let mut boot = Startup::new(Backend::start());
    let first = frame(&mut boot, ctx, 0., vec![]);
    assert!(splash_fill(&first).is_some() && boot.app.is_none(), "paint before the slow scan");
    let mut last = frame(&mut boot, ctx, 0.5, events);
    let start = std::time::Instant::now();
    while boot.app.is_none() {
        assert!(start.elapsed().as_secs() < 30, "startup worker did not finish");
        std::thread::yield_now();
        last = frame(&mut boot, ctx, 0.5, vec![]);
    }
    (boot, last)
}

fn save_flags(tag: &str, seen: bool, on: bool) {
    let mut app = headless_app(tag);
    app.intro_seen = seen;
    app.intro_on_launch = on;
    app.save_config();
}

#[test]
fn v1490_intro_first_launch_plays_in_full_and_ignores_input() {
    // An existing user's file: neither key present.
    drop(headless_app("v1490first"));
    assert!(!std::fs::read_to_string(Config::path()).unwrap().contains("intro_"));
    let ctx = egui::Context::default();
    let (mut boot, shown) = launch(&ctx, vec![key(true), key(false), click(true), click(false)]);
    assert!(lines(&shown) > 0 && !rack_visible(&shown), "input must not skip");
    let late = frame(&mut boot, &ctx, 3.69, vec![key(true), key(false)]);
    assert!(lines(&late) == 38 && !rack_visible(&late));
    assert!(!ctx.input(|i| i.key_pressed(Key::Space) || i.pointer.any_pressed()));
    assert!(!Config::load().intro_seen, "not seen until it has played");
    assert!(rack_visible(&frame(&mut boot, &ctx, 3.71, vec![])));
    let saved = Config::load();
    assert!(saved.intro_seen && saved.intro_on_launch);
}

#[test]
fn v1490_intro_checked_plays_in_full_every_launch_and_skips_on_input() {
    save_flags("v1490on", true, true);
    let ctx = egui::Context::default();
    let (mut boot, shown) = launch(&ctx, vec![]);
    assert!(lines(&shown) > 0 && !rack_visible(&shown), "loaded early, still playing");
    let late = frame(&mut boot, &ctx, 3.69, vec![]);
    assert!(lines(&late) == 38 && !rack_visible(&late));
    assert!(rack_visible(&frame(&mut boot, &ctx, 3.71, vec![])));
    drop(boot);
    for input in [vec![key(true), key(false)], vec![click(true), click(false)]] {
        let ctx = egui::Context::default();
        let (mut boot, _) = launch(&ctx, input);
        assert!(rack_visible(&frame(&mut boot, &ctx, 0.6, vec![])), "skipped");
    }
}

#[test]
fn v1490_intro_unchecked_shows_only_the_background_until_loaded() {
    save_flags("v1490off", true, false);
    let ctx = egui::Context::default();
    let mut boot = Startup::new(Backend::start());
    let (tx, rx) = std::sync::mpsc::channel();
    boot.worker = Some(std::thread::spawn(move || rx.recv().unwrap()));
    for t in [0., 0.5, 2.0, 6.0] {
        let shown = frame(&mut boot, &ctx, t, vec![key(true), click(true)]);
        assert_eq!(splash_fill(&shown), Some(ctx.global_style().visuals.panel_fill), "t={t}");
        assert_eq!((shown.len(), lines(&shown)), (1, 0), "no boat at t={t}");
        assert!(!ctx.input(|i| i.key_pressed(Key::Space) || i.pointer.any_pressed()));
    }
    tx.send(Prepared::load()).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !boot.worker.as_ref().unwrap().is_finished() {
        assert!(std::time::Instant::now() < deadline, "job never returned");
        std::thread::yield_now();
    }
    // No 3.7 s wait: the main window the moment loading is done.
    assert!(rack_visible(&frame(&mut boot, &ctx, 6.1, vec![])));
}

#[test]
fn v1490_intro_held_skip_key_never_reaches_shortcuts() {
    let mut boot = ready("v1490held");
    let ctx = egui::Context::default();
    frame(&mut boot, &ctx, 0., vec![]);
    assert!(rack_visible(&frame(&mut boot, &ctx, 0.1, vec![key(true)])));
    for t in [0.8, 0.9] {
        frame(&mut boot, &ctx, t, vec![key(true)]); // OS auto-repeat
        assert!(!ctx.input(|i| i.key_pressed(Key::Space) || i.key_down(Key::Space)), "t={t}");
    }
    frame(&mut boot, &ctx, 1.0, vec![key(false)]);
    frame(&mut boot, &ctx, 1.5, vec![key(true)]);
    assert!(ctx.input(|i| i.key_pressed(Key::Space)), "a new press works again");
}

#[test]
fn v1490_intro_checkbox_persists_and_echoes() {
    let mut app = headless_app("v1490box");
    let ctx = egui::Context::default();
    app.show_settings = true;
    app.sett_filter = "intro".into();
    for _ in 0..3 {
        app_frame(&mut app, &ctx, vec![]);
    }
    for (on, word) in [(false, "off"), (true, "on"), (false, "off")] {
        let at = *galley_centers(&mut app, &ctx, "intro animation", true)
            .first()
            .expect("the checkbox in SETTINGS");
        for pressed in [true, false] {
            app_frame(&mut app, &ctx, vec![
                Event::PointerMoved(at),
                Event::PointerButton { pos: at, button: egui::PointerButton::Primary,
                    pressed, modifiers: Default::default() },
            ]);
        }
        assert_eq!(app.intro_on_launch, on);
        assert_eq!(Config::load().intro_on_launch, on, "saved");
        assert_eq!(app.status, format!("intro animation: {word} from the next launch"));
    }
    assert!(!Config::load().intro_seen, "a headless app never marks the intro seen");
    let next = App::from_prepared(Backend::start(), Prepared::load());
    assert!(!next.intro_on_launch, "survives a restart");
}
