//! v3750 (card t_1953fc27): drum steps painted and erased with a drag. Every
//! pin moves the real pointer over the real window and presses the real keys.
use super::tests::{frame_keys, moved, v135_frame_texts, v377_combo, v377_press};
use super::v1093_native_synth_scroll_pins::{rig, Kind};
use super::*;
use crate::mcp::testkit::structured;
use egui::PointerButton::{Primary, Secondary};
use egui::{vec2, Event, Pos2, Rect};

type Grid = Vec<Vec<u8>>;

fn open(tag: &str) -> (App, egui::Context) {
    let (mut app, ctx, _) = rig(&format!("v3750-{tag}"), Kind::Drums);
    for (p, vel) in [(0, 110), (1, 90), (2, 70)] {
        app.kit_mut(0)[p].vel = vel;
    }
    for _ in 0..3 {
        frame_keys(&mut app, &ctx, vec![]);
    }
    assert_eq!(app.hist.undo_len(), 0);
    (app, ctx)
}

fn cell(app: &App, pad: usize, step: usize) -> Rect {
    app.drum_probe.iter().find(|(p, s, _)| (*p, *s) == (pad, step)).expect("step cell").2
}

fn button(pos: Pos2, button: egui::PointerButton, pressed: bool) -> Event {
    Event::PointerButton { pos, button, pressed, modifiers: Default::default() }
}

/// Press at the first point, move through the others one frame each, release.
fn stroke(app: &mut App, ctx: &egui::Context, b: egui::PointerButton, path: &[Pos2]) {
    frame_keys(app, ctx, vec![moved(path[0])]);
    frame_keys(app, ctx, vec![button(path[0], b, true)]);
    for at in &path[1..] {
        frame_keys(app, ctx, vec![moved(*at)]);
    }
    frame_keys(app, ctx, vec![button(*path.last().unwrap(), b, false)]);
    frame_keys(app, ctx, vec![]);
    frame_keys(app, ctx, vec![]);
}

fn click(app: &mut App, ctx: &egui::Context, at: Pos2) {
    stroke(app, ctx, Primary, &[at]);
}

fn undo(app: &mut App, ctx: &egui::Context) {
    v377_combo(app, ctx, egui::Key::Z, false);
}

fn redo(app: &mut App, ctx: &egui::Context) {
    v377_combo(app, ctx, egui::Key::Z, true);
}

fn saved(row: usize) -> Vec<u8> {
    let path = std::path::Path::new(&std::env::var("XDG_CONFIG_HOME").unwrap()).join("slooper").join("config.json");
    let cfg: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    serde_json::from_value(cfg["drum"]["grid"][row].clone()).unwrap()
}

/// The steps of `row` that are on.
fn on(app: &App, row: usize) -> Vec<usize> {
    (0..app.drum.steps).filter(|s| app.drum.grid[row][*s] > 0).collect()
}

/// `edit` is one undo step: undo and redo move between before and after.
fn one_step(app: &mut App, ctx: &egui::Context, what: &str, edit: impl FnOnce(&mut App, &egui::Context)) {
    let (before, n): (Grid, usize) = (app.drum.grid.clone(), app.hist.undo_len());
    edit(app, ctx);
    let after = app.drum.grid.clone();
    assert_ne!(after, before, "{what}: changes the pattern");
    assert_eq!(app.hist.undo_len(), n + 1, "{what}: one undo step");
    undo(app, ctx);
    assert_eq!(app.drum.grid, before, "{what}: undone");
    redo(app, ctx);
    assert_eq!(app.drum.grid, after, "{what}: redone");
}

#[test]
fn v3750_paint_stroke_fills_each_crossed_step_once() {
    let (mut app, ctx) = open("paint");
    app.drum.grid[0][4] = 33;
    let at = |app: &App, p, s| cell(app, p, s).center();
    // Right, back over the same steps, and right again.
    let path = [1, 2, 3, 4, 5, 6, 5, 4, 3, 2, 3, 4].map(|s| at(&app, 0, s));
    one_step(&mut app, &ctx, "stroke", |app, ctx| stroke(app, ctx, Primary, &path));
    assert_eq!(app.drum.grid[0][..8], [0, 110, 110, 110, 33, 110, 110, 0], "pad velocity; a lit step keeps its own");
    assert_eq!(saved(0), app.drum.grid[0], "the stroke is saved");

    // One fast move over ten steps skips none.
    let path = [at(&app, 1, 2), at(&app, 1, 12)];
    one_step(&mut app, &ctx, "fast stroke", |app, ctx| stroke(app, ctx, Primary, &path));
    assert_eq!(on(&app, 1), (2..=12).collect::<Vec<_>>());

    // Several moves in one frame: the corner counts, not only the last point.
    let (from, corner, to) = (at(&app, 3, 0), at(&app, 3, 5), at(&app, 6, 5));
    let past = at(&app, 7, 9);
    one_step(&mut app, &ctx, "corner", |app, ctx| {
        frame_keys(app, ctx, vec![moved(from)]);
        frame_keys(app, ctx, vec![button(from, Primary, true)]);
        frame_keys(app, ctx, vec![moved(corner), moved(to), button(to, Primary, false), moved(past)]);
        frame_keys(app, ctx, vec![]);
        frame_keys(app, ctx, vec![]);
    });
    assert_eq!(on(&app, 3), [0, 1, 2, 3, 4, 5]);
    for row in [4, 5, 6] {
        assert_eq!(on(&app, row), [5], "row {row}");
    }
    assert!(on(&app, 7).is_empty(), "nothing after the release");
}

#[test]
fn v3750_erase_stroke_clears_each_crossed_step() {
    for (tag, b, first) in [("lit", Primary, 90), ("right", Secondary, 0)] {
        let (mut app, ctx) = open(tag);
        app.drum.grid[2] = vec![80; 16];
        app.drum.grid[2][3] = first;
        app.drum.grid[2][6] = 0;
        let path = [3, 4, 5, 6, 7, 6, 5].map(|s| cell(&app, 2, s).center());
        one_step(&mut app, &ctx, tag, |app, ctx| stroke(app, ctx, b, &path));
        assert_eq!(on(&app, 2), [0, 1, 2, 8, 9, 10, 11, 12, 13, 14, 15], "{tag}: crossing an empty step leaves it empty");
        assert_eq!(saved(2), app.drum.grid[2], "{tag}");
    }
}

#[test]
fn v3750_clicks_and_velocity_still_work_and_undo_one_by_one() {
    let (mut app, ctx) = open("click");
    let c = cell(&app, 0, 3);
    one_step(&mut app, &ctx, "click on", |app, ctx| click(app, ctx, c.center()));
    assert_eq!((on(&app, 0), app.drum.grid[0][3]), (vec![3], 110));

    // Two notches of one wheel turn are one step; the next turn is another.
    let notch = |dy| Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line, delta: vec2(0.0, dy), phase: egui::TouchPhase::Move, modifiers: Default::default(),
    };
    for _ in 0..2 {
        let was = app.drum.grid[0][3];
        one_step(&mut app, &ctx, "wheel", |app, ctx| {
            frame_keys(app, ctx, vec![moved(c.center())]);
            frame_keys(app, ctx, vec![notch(-0.2)]);
            frame_keys(app, ctx, vec![notch(-0.2)]);
            for _ in 0..90 {
                frame_keys(app, ctx, vec![]);
            }
        });
        assert!(app.drum.grid[0][3] < was && app.drum.grid[0][3] > 0);
    }
    one_step(&mut app, &ctx, "click off", |app, ctx| click(app, ctx, c.center()));
    assert!(on(&app, 0).is_empty());

    // A shaky click at the edge of a step is a click: the next step stays off.
    let edge = cell(&app, 0, 1).right_center() - vec2(1.0, 0.0);
    let end = edge + vec2(5.0, 0.0);
    assert!(cell(&app, 0, 2).contains(end), "the pointer does reach the next step");
    one_step(&mut app, &ctx, "shaky click", |app, ctx| stroke(app, ctx, Primary, &[edge, end]));
    assert_eq!(on(&app, 0), [1]);

    // Press and release within one frame.
    let tap = cell(&app, 1, 8).center();
    one_step(&mut app, &ctx, "tap", |app, ctx| {
        frame_keys(app, ctx, vec![moved(tap)]);
        frame_keys(app, ctx, vec![button(tap, Primary, true), button(tap, Primary, false)]);
        frame_keys(app, ctx, vec![]);
        frame_keys(app, ctx, vec![]);
    });
    assert_eq!(on(&app, 1), [8]);
}

/// Ctrl+Z must not skip over a clear to the stroke before it.
#[test]
fn v3750_every_other_pattern_edit_is_one_undo_step() {
    let (mut app, ctx) = open("edits");
    app.drum.grid[0] = vec![100; 16];
    app.drum.grid[1][2] = 50;
    frame_keys(&mut app, &ctx, vec![]);
    let c = cell(&app, 1, 2).center();
    one_step(&mut app, &ctx, "Delete over a step", |app, ctx| {
        frame_keys(app, ctx, vec![moved(c)]);
        frame_keys(app, ctx, vec![moved(c)]);
        v377_press(app, ctx, egui::Key::Delete);
    });
    assert!(on(&app, 1).is_empty());
    undo(&mut app, &ctx);
    let x = cell(&app, 0, 0).left_center() - vec2(6.0 + INSTR_KILL_W / 2.0, 0.0);
    one_step(&mut app, &ctx, "x", |app, ctx| click(app, ctx, x));
    assert!(on(&app, 0).is_empty() && on(&app, 1) == [2]);
    let all = v135_frame_texts(&mut app, &ctx, vec![]).into_iter().find(|(t, _)| t == "clear all").expect("clear all").1;
    one_step(&mut app, &ctx, "clear all", |app, ctx| click(app, ctx, all));
    assert!(app.drum.grid.iter().flatten().all(|v| *v == 0));

    let mut drum = serde_json::to_value(app.drum.to_save()).unwrap();
    drum["grid"][4][9] = 77.into();
    one_step(&mut app, &ctx, "settings.set", |app, ctx| {
        structured(app, "settings.set", serde_json::json!({"name": "drum", "value": drum}));
        frame_keys(app, ctx, vec![]);
    });
    assert_eq!(app.drum.grid[4][9], 77);
}

/// The bar and the kit may have grown or shrunk since the edit.
#[test]
fn v3750_undo_fits_the_pattern_to_todays_bar_and_kit() {
    let (mut app, ctx) = open("fit");
    let c = cell(&app, 0, 1).center();
    click(&mut app, &ctx, c);
    for (sub, steps) in [(3, 12), (8, 32)] {
        app.drum.sub = sub;
        app.drum.grid.push(vec![0; app.drum.steps]);
        let rows = app.drum.grid.len();
        frame_keys(&mut app, &ctx, vec![]);
        for lit in [false, true] {
            if lit { redo(&mut app, &ctx) } else { undo(&mut app, &ctx) }
            assert_eq!((app.drum.steps, app.drum.grid.len()), (steps, rows));
            assert!(app.drum.grid.iter().all(|row| row.len() == steps));
            assert_eq!(app.drum.grid[0][1] > 0, lit);
        }
    }
}

/// Steps scrolled under the pad names are not painted by crossing the names.
#[test]
fn v3750_stroke_skips_steps_hidden_under_the_names() {
    let (mut app, ctx, idx) = rig("v3750-hidden", Kind::Drums);
    app.dyn_wins[idx - 4].dock = [1, 0, 0];
    *win_rect_mut(&mut app, idx) = [0.0, 60.0, 260.0, 0.0];
    for _ in 0..6 {
        frame_keys(&mut app, &ctx, vec![]);
    }
    let names = cell(&app, 0, 0).left() - 6.0;
    let over = cell(&app, 0, 2).center();
    frame_keys(&mut app, &ctx, vec![moved(over)]);
    for _ in 0..3 {
        frame_keys(&mut app, &ctx, vec![Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point, delta: vec2(-20.0, 0.0), phase: egui::TouchPhase::Move, modifiers: Default::default(),
        }]);
    }
    for _ in 0..60 {
        frame_keys(&mut app, &ctx, vec![]);
    }
    let hidden: Vec<usize> = (0..16).filter(|s| cell(&app, 0, *s).right() < names).collect();
    assert!(!hidden.is_empty(), "the fixture scrolled: {:?}, names end at {names}", cell(&app, 0, 0));
    let from = (0..16).find(|s| cell(&app, 0, *s).left() > names + 20.0).unwrap();
    let start = cell(&app, 0, from).center();
    stroke(&mut app, &ctx, Primary, &[start, egui::pos2(4.0, start.y)]);
    assert!(app.drum.grid[0][from] > 0 && app.drum.grid[0][from - 1] > 0);
    for s in hidden {
        assert_eq!(app.drum.grid[0][s], 0, "hidden step {s} was painted");
    }
}
