//! Drive the same raw-input → logic → ui sequence as eframe, including the
//! pre-shortcut hook. A fixed egui clock avoids wall-clock timing races.
use super::*;
use crate::ui::headless_app;
use eframe::App as _;
use egui::{Event, Key, Shape, pos2};
use egui::epaint::{ClippedShape, ColorMode};

pub(super) fn frame(startup: &mut Startup, ctx: &egui::Context, t: f64, events: Vec<Event>) -> Vec<ClippedShape> {
    let mut frame = eframe::Frame::_new_kittest();
    let mut raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 1080.0))),
        time: Some(50.0 + t), events, ..Default::default()
    };
    startup.raw_input_hook(ctx, &mut raw);
    let mut out = ctx.run_ui(raw, |ui| {
        startup.logic(ui.ctx(), &mut frame);
        startup.ui(ui, &mut frame);
    });
    let shapes = std::mem::take(&mut out.shapes);
    drop(ctx.tessellate(shapes.clone(), out.pixels_per_point));
    out.textures_delta.clear();
    shapes
}

/// The intro's own backdrop: the one rect that covers the whole window.
pub(super) fn splash_fill(shapes: &[ClippedShape]) -> Option<egui::Color32> {
    let full = egui::Rect::from_min_max(pos2(0.,0.), pos2(1440.,1080.));
    shapes.iter().find_map(|s| match &s.shape {
        Shape::Rect(r) if r.rect == full => Some(r.fill),
        _ => None,
    })
}

fn splash(shapes: &[ClippedShape]) -> bool {
    splash_fill(shapes).is_some()
}

pub(super) fn rack_visible(shapes: &[ClippedShape]) -> bool {
    shapes.iter().any(|s| matches!(&s.shape, Shape::Text(t) if t.galley.text().contains("ASSET RACK")))
}

pub(super) fn ready(tag: &str) -> Startup {
    let app = headless_app(tag);
    Startup { backend: None, worker: None, app: Some(Box::new(app)),
        started: None, skipped: false, revealed: false, cfg: None,
        intro: Intro::Skippable, held: Vec::new(),
        theme: Default::default(), light: false, ui_theme: String::new() }
}

#[test]
fn v1450_intro_first_frame_precedes_loading_and_restores_session() {
    let mut saved = headless_app("v1450restore");
    saved.show_drums = true;
    saved.save_config();
    drop(saved);
    let ctx = egui::Context::default();
    let mut boot = Startup::new(Backend::start());
    assert!(splash(&frame(&mut boot, &ctx, 0., vec![])));
    assert!(boot.worker.is_none() && boot.app.is_none(), "paint before the slow scan");
    let start = std::time::Instant::now();
    while boot.app.is_none() {
        assert!(start.elapsed().as_secs() < 30, "startup worker did not finish");
        assert!(splash(&frame(&mut boot, &ctx, 0.5, vec![])));
        std::thread::yield_now();
    }
    let app = boot.app.as_ref().unwrap();
    assert!(app.show_drums, "persisted drum window must reopen");
    assert!(app.synth_registry.desc("piano").is_some());
    assert!(app.rack.iter().any(|f| !f.files.is_empty()), "saved sample folder was scanned");
    assert!(splash(&frame(&mut boot, &ctx, 3.69, vec![])));
    let shown = frame(&mut boot, &ctx, 3.71, vec![]);
    assert!(!splash(&shown) && rack_visible(&shown));
    assert!(rack_visible(&frame(&mut boot, &ctx, 5., vec![])), "no replay");
}

#[test]
fn v1450_intro_flight_matches_manim_landmarks() {
    let ctx = egui::Context::default();
    let mut boot = ready("v1450flight");
    frame(&mut boot, &ctx, 0., vec![]);
    // Independent reference: script.py Flight.window (seed 11), then the
    // original geometry.py final curves. 1080 square, inset 180 on each side.
    for (t, rib, leech, boom, alpha) in [
        (1., (685.09,824.63), (279.28,713.33), (466.82,605.79), 173),
        (2., (725.35,479.29), (411.97,311.60), (742.23,753.62), 215),
        (3.6, (564.89,253.07), (531.85,160.15), (891.62,725.28), 255),
    ] {
        let shapes = frame(&mut boot, &ctx, t, vec![]);
        assert!(splash(&shapes) && !rack_visible(&shapes));
        let paths: Vec<_> = shapes.iter().filter_map(|s| match &s.shape {
            Shape::Path(p) => {
                assert_eq!(s.clip_rect, egui::Rect::from_min_max(pos2(180.,0.), pos2(1260.,1080.)));
                Some(p)
            }
            _ => None,
        }).collect();
        assert_eq!(paths.len(), 38);
        for (p, (x, y)) in [(paths[0].points[0], rib), (*paths[32].points.last().unwrap(), leech),
            (*paths[37].points.last().unwrap(), boom)] {
            assert!(p.distance(pos2(x + 180., y)) < 0.65, "t={t}: {p:?} vs {x}/{y}");
        }
        let ColorMode::Solid(c) = paths[0].stroke.color else { panic!("solid artwork") };
        assert!(c.a().abs_diff(alpha) <= 1);
        if t > 3.1 {
            assert_eq!(c, crate::kit::INTRO_LINE);
            assert!((paths[32].stroke.width - 22.95).abs() < 0.01);
        }
    }
}

#[test]
fn v1450_intro_late_worker_holds_the_final_frame() {
    drop(headless_app("v1450late"));
    let mut boot = Startup::new(Backend::start());
    let ctx = egui::Context::default();
    frame(&mut boot, &ctx, 0., vec![]);
    let (tx, rx) = std::sync::mpsc::channel();
    boot.worker = Some(std::thread::spawn(move || rx.recv().unwrap()));
    assert!(splash(&frame(&mut boot, &ctx, 1.0, vec![])));
    let landed = frame(&mut boot, &ctx, 3.6, vec![]);
    let late = frame(&mut boot, &ctx, 6., vec![]);
    assert!(splash(&late));
    assert_eq!(landed, late, "art must not move, vanish or loop when loading is slow");
    tx.send(Prepared::load()).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !boot.worker.as_ref().unwrap().is_finished() {
        assert!(std::time::Instant::now() < deadline, "delayed job never returned");
        std::thread::yield_now();
    }
    assert!(rack_visible(&frame(&mut boot, &ctx, 6.1, vec![])));
}

#[test]
fn v1450_intro_key_skips_before_shortcuts() {
    let mut boot = ready("v1450key");
    let ctx = egui::Context::default();
    frame(&mut boot, &ctx, 0., vec![]);
    let key = |pressed| Event::Key { key: Key::Space, physical_key: None, pressed,
        repeat: false, modifiers: Default::default() };
    assert!(rack_visible(&frame(&mut boot, &ctx, 0.1, vec![key(true), key(false)])));
    assert!(!ctx.input(|i| i.key_pressed(Key::Space)), "skip must not play");
}

#[test]
fn v1450_intro_click_skips_before_pointer_dispatch() {
    let mut boot = ready("v1450click");
    let ctx = egui::Context::default();
    frame(&mut boot, &ctx, 0., vec![]);
    let button = |pressed| Event::PointerButton { pos: pos2(720.,540.),
        button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    assert!(rack_visible(&frame(&mut boot, &ctx, 0.1, vec![button(true)])));
    assert!(!ctx.input(|i| i.pointer.any_pressed()));
    frame(&mut boot, &ctx, 0.2, vec![button(false)]);
    assert!(!ctx.input(|i| i.pointer.any_click()));
}

/// Fill of the biggest rect in an ordinary frame: the main window's ground.
fn main_window_fill(shapes: &[ClippedShape]) -> egui::Color32 {
    shapes.iter().filter_map(|s| match &s.shape {
        Shape::Rect(r) if r.fill.a() == 255 => Some((r.rect.area(), r.fill)),
        _ => None,
    }).max_by(|a, b| a.0.total_cmp(&b.0)).expect("a painted main window").1
}

#[test]
fn v1480_intro_background_is_the_theme_window_background() {
    // (saved ui_theme, saved light switch)
    for (n, (id, light)) in [("", false), ("", true), ("minimal", false), ("analog", false),
        ("v1480-none", false)].into_iter().enumerate()
    {
        let mut saved = headless_app(&format!("v1480fill{n}"));
        saved.ui_theme = id.into();
        saved.light_theme = light;
        saved.save_config();
        drop(saved);
        let ctx = egui::Context::default();
        let mut boot = Startup::new(Backend::start());
        let first = splash_fill(&frame(&mut boot, &ctx, 0., vec![])).expect("intro");
        assert!(boot.app.is_none(), "themed before the worker finishes");
        let start = std::time::Instant::now();
        while boot.app.is_none() {
            assert!(start.elapsed().as_secs() < 30, "startup worker did not finish");
            assert_eq!(splash_fill(&frame(&mut boot, &ctx, 0.5, vec![])), Some(first), "{id}");
            std::thread::yield_now();
        }
        boot.app.as_mut().unwrap().status = "engine ready".into();
        assert_eq!(splash_fill(&frame(&mut boot, &ctx, 3.6, vec![])), Some(first), "{id}");
        let shown = frame(&mut boot, &ctx, 3.71, vec![]);
        assert!(!splash(&shown) && rack_visible(&shown));
        assert_eq!(main_window_fill(&shown), first, "jump at reveal: {id:?} light={light}");
        assert_eq!(main_window_fill(&frame(&mut boot, &ctx, 4., vec![])), first, "{id:?}");
        // The expected colour, from the theme itself rather than the code under test.
        let want = match crate::theme::with_entry(id, |e| e.theme.clone()).flatten() {
            Some(theme) => {
                let mut style = egui::Style::default();
                crate::theme::apply(&mut style, &theme);
                style.visuals.panel_fill
            }
            None if light => egui::Visuals::light().panel_fill,
            None => egui::Visuals::dark().panel_fill,
        };
        assert_eq!(first, want, "{id:?} light={light}");
        let app = boot.app.as_mut().unwrap();
        if id == "v1480-none" {
            assert!(app.status.contains("unavailable"), "{}", app.status);
        }
        // The handed-over state still restores the untouched built-in style.
        app.ui_theme.clear();
        app.light_theme = false;
        frame(&mut boot, &ctx, 4.1, vec![]);
        let style = ctx.global_style();
        assert_eq!(style.spacing.item_spacing, egui::Style::default().spacing.item_spacing, "{id:?}");
        assert_eq!(style.visuals.panel_fill, egui::Visuals::dark().panel_fill, "{id:?}");
    }
}

/// v1580: the window's exit hook stops plugin teardown before the `App` drops.
#[test]
fn v1580_exit_hook_stops_plugin_teardown() {
    let mut boot = ready("v1580_exit");
    assert!(!crate::vsthost::TEARDOWN.undo_quit());
    eframe::App::on_exit(&mut boot, None);
    assert!(crate::vsthost::TEARDOWN.undo_quit(), "quit reached the teardown list");
}

#[test]
fn v1450_intro_gate_is_gui_launch_only() {
    let src = include_str!("../main.rs");
    let active: Vec<&str> = src
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .map(|l| l.trim())
        .collect();
    let at = |needle: &str| {
        active
            .iter()
            .position(|l| l.contains(needle))
            .unwrap_or_else(|| panic!("main.rs must contain {needle}"))
    };
    assert_eq!(
        active
            .iter()
            .filter(|l| l.contains("slooper::ui::Startup::new(backend)"))
            .count(),
        1,
        "Startup::new is called exactly once (the GUI launch seam)"
    );
    assert!(!active.iter().any(|l| l.contains("ui::App::new(backend)")), "blocking App::new before first paint");
    let bi = at("slooper::ui::Startup::new(backend)");
    let rn = at("let out = eframe::run_native");
    // The app is built by a creator that a renderer runs, not by main: the
    // construction sits in the creator's boxed closure, and every launch
    // attempt (OpenGL, then Direct3D 12 on Windows) gets it from there.
    let make = at("let creator = || -> eframe::AppCreator<'static>");
    let boxed = at("Box::new(move |cc|");
    assert!(
        make < boxed && boxed < bi && bi < rn,
        "the intro arms inside the creator closure run_native calls"
    );
    let launches: Vec<&&str> = active
        .iter()
        .filter(|l| l.contains("eframe::run_native("))
        .collect();
    assert!(!launches.is_empty());
    for l in &launches {
        assert!(l.contains(", creator())"), "launch bypasses the creator: {l}");
    }
    for exit in [
        "--mcp-bridge",
        "--run-script",
        "SLOOPER_EDITOR_PROBE",
        "slooper_probe_invocation",
    ] {
        assert!(
            at(exit) < make && at(exit) < rn,
            "{exit} must exit before any window can show the intro"
        );
    }
}
