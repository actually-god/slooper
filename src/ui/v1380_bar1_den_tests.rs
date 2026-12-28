//! v1380 (card t_d1f92351): section 1 takes any beat value and keeps it, with
//! one section as with several.

use super::tests::{click_pt, frame_keys, headless_app, v135_frame_texts};
use super::*;

const Q: u64 = 24_000; // a quarter at 120 bpm, 48 kHz

fn rig(tag: &str) -> (App, egui::Context) {
    let mut app = headless_app(tag);
    app.sample_rate = 48_000;
    app.metro_bpm = "120".into();
    app.metro_num = "4".into();
    let ctx = egui::Context::default();
    frame_keys(&mut app, &ctx, vec![]);
    frame_keys(&mut app, &ctx, vec![]);
    (app, ctx)
}

/// Last painted galley with exactly this text (popovers paint last).
fn last(app: &mut App, ctx: &egui::Context, want: &str) -> Option<egui::Pos2> {
    let texts = v135_frame_texts(app, ctx, vec![]);
    texts.into_iter().rev().find(|(t, _)| t == want).map(|(_, p)| p)
}

fn click_text(app: &mut App, ctx: &egui::Context, want: &str) {
    let at = last(app, ctx, want).unwrap_or_else(|| panic!("{want:?} painted"));
    click_pt(app, ctx, at);
    frame_keys(app, ctx, vec![]);
}

fn den(app: &App) -> u32 {
    app.tempo.sections()[0].den
}

#[test]
fn v1380_bar_one_beat_value_picker_changes_grid_and_metronome_map() {
    let (mut app, ctx) = rig("v1380-pick");
    assert_eq!(app.bar_samples(), 4 * Q);
    click_text(&mut app, &ctx, "120 4/4");
    assert!(last(&mut app, &ctx, "remove section").is_none(), "section 1 stays");
    for d in ["1/2", "1/4", "1/8", "1/16"] {
        assert!(last(&mut app, &ctx, d).is_some(), "{d} offered");
    }
    click_text(&mut app, &ctx, "1/8");

    assert_eq!((den(&app), app.tempo.len()), (8, 1), "{}", app.status);
    assert!(app.status.contains("120 bpm \u{b7} 4/8"), "{}", app.status);
    assert_eq!(app.bar_samples(), 2 * Q, "four eighths");
    let c = app.tempo_compiled().expect("the grid follows the section");
    assert_eq!((c.len(), c.meter_of(0).1), (1, 8));
    assert_eq!(c.bar_edge(0, 1), 2 * Q);
    let published = app.backend.engine.tempo_map().expect("the metronome gets the beat value");
    assert_eq!(published.meter_of(0).1, 8);
    assert!(last(&mut app, &ctx, "120 4/8").is_some(), "the tag shows it");
}

#[test]
fn v1380_each_beat_value_sets_the_bar_and_four_returns_to_the_plain_grid() {
    let (mut app, _ctx) = rig("v1380-each");
    for (d, bar) in [(2, 8 * Q), (8, 2 * Q), (16, Q), (4, 4 * Q)] {
        app.set_tempo_section(0, 120, 4, d);
        assert_eq!(app.bar_samples(), bar, "1/{d}");
        assert_eq!(app.tempo_compiled().is_some(), d != 4, "1/{d}");
        assert_eq!(app.backend.engine.tempo_map().is_some(), d != 4, "1/{d}");
    }
}

#[test]
fn v1380_boxes_edits_keep_the_beat_value() {
    let (mut app, _ctx) = rig("v1380-boxes");
    app.set_tempo_section(0, 120, 4, 8);
    app.metro_bpm = "60".into();
    app.metro_num = "6".into();
    app.commit_grid_tempo();
    assert_eq!(den(&app), 8);
    assert_eq!(app.bar_samples(), 6 * Q, "six eighths at 60 bpm");
    let published = app.backend.engine.tempo_map().expect("published");
    assert_eq!(published.meter_of(0), (6, 8, 1));
}

#[test]
fn v1380_save_load_round_trips_and_four_stays_byte_identical() {
    let (mut app, _ctx) = rig("v1380-save");
    let before = serde_json::to_string(&app.build_project("v1380".into())).unwrap();

    app.set_tempo_section(0, 120, 4, 8);
    let pr = app.build_project("v1380".into());
    assert_eq!(pr.version, 4, "an older build must not drop the beat value");
    assert_eq!(pr.tempo.as_ref().expect("tempo written").sections.len(), 1);
    let file = serde_json::to_string(&pr).unwrap();
    let back: crate::project::Project = serde_json::from_str(&file).unwrap();

    let (mut other, ctx2) = rig("v1380-load");
    let dir = std::env::temp_dir().join("v1380-load-project");
    let _ = std::fs::create_dir_all(&dir);
    other.apply_load(&dir, &back, &LoadSel::all());
    assert_eq!((den(&other), other.tempo.len()), (8, 1));
    assert_eq!(other.bar_samples(), 2 * Q);
    assert!(other.backend.engine.tempo_map().is_some(), "load republishes");
    assert!(last(&mut other, &ctx2, "120 4/8").is_some());

    app.set_tempo_section(0, 120, 4, 4);
    let pr = app.build_project("v1380".into());
    assert!(pr.tempo.is_none() && pr.version == 3);
    let after = serde_json::to_string(&pr).unwrap();
    assert_eq!(after, before, "same bytes as never touched");
}

#[test]
fn v1380_undo_and_redo_carry_the_beat_value() {
    let (mut app, ctx) = rig("v1380-undo");
    click_text(&mut app, &ctx, "120 4/4");
    click_text(&mut app, &ctx, "1/8");
    frame_keys(&mut app, &ctx, vec![]);
    assert_eq!(den(&app), 8, "{}", app.status);
    app.undo_project();
    assert_eq!(den(&app), 4, "{}", app.status);
    assert!(app.tempo_compiled().is_none() && app.backend.engine.tempo_map().is_none());
    app.redo_project();
    assert_eq!(den(&app), 8, "{}", app.status);
    assert!(app.backend.engine.tempo_map().is_some());
}

#[test]
fn v1380_later_sections_inherit_it_and_removing_them_keeps_it() {
    let (mut app, _ctx) = rig("v1380-later");
    app.set_tempo_section(0, 120, 4, 8);
    app.backend.engine.seek_to(2 * Q); // bar 2 of 4/8
    app.add_tempo_section();
    assert_eq!(app.tempo.len(), 2, "{}", app.status);
    let s = app.tempo.sections()[1];
    assert_eq!((s.start_bar, s.den), (1, 8));
    app.remove_tempo_section(1);
    assert_eq!((den(&app), app.tempo.len()), (8, 1));
    assert!(app.build_project("v1380".into()).tempo.is_some());
}
