//! v1350 (card t_2b339fde): section 1 has a permanent ruler marker at bar 1
//! beat 1 with the later sections' editor, minus remove.

use super::tests::{click_pt, frame_keys, headless_app, v135_frame_texts};
use super::*;

const BAR: u64 = 96_000; // 120 bpm 4/4 at 48 kHz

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

fn texts(app: &mut App, ctx: &egui::Context) -> Vec<(String, egui::Pos2)> {
    v135_frame_texts(app, ctx, vec![])
}

/// Last painted galley with exactly this text (popovers paint last).
fn last(app: &mut App, ctx: &egui::Context, want: &str) -> Option<egui::Pos2> {
    texts(app, ctx).into_iter().rev().find(|(t, _)| t == want).map(|(_, p)| p)
}

/// The marker tag on the ruler, if painted.
fn tag(app: &mut App, ctx: &egui::Context, want: &str) -> Option<egui::Pos2> {
    let found = texts(app, ctx);
    let ruler = app.ruler_rect.expect("ruler painted");
    found.into_iter().find(|(t, p)| t == want && ruler.contains(*p)).map(|(_, p)| p)
}

fn open_bar_one(app: &mut App, ctx: &egui::Context, want: &str) {
    let at = tag(app, ctx, want).expect("bar 1 marker painted");
    click_pt(app, ctx, at);
    frame_keys(app, ctx, vec![]);
}

/// Replace the popover field that shows `old` and press Enter.
fn retype(app: &mut App, ctx: &egui::Context, old: &str, new: &str) {
    let at = last(app, ctx, old).expect("popover field painted");
    click_pt(app, ctx, at);
    let key = |key, modifiers| egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    };
    frame_keys(app, ctx, vec![key(egui::Key::Home, Default::default())]);
    frame_keys(app, ctx, vec![key(egui::Key::End, egui::Modifiers::SHIFT)]);
    for c in new.chars() {
        frame_keys(app, ctx, vec![egui::Event::Text(c.to_string())]);
    }
    frame_keys(app, ctx, vec![key(egui::Key::Enter, Default::default())]);
}

#[test]
fn v1350_new_and_loaded_single_tempo_projects_show_the_bar_one_marker() {
    let (mut app, ctx) = rig("v1350-new");
    assert!(app.tempo.len() == 1 && app.tempo_compiled().is_none(), "one section");
    let at = tag(&mut app, &ctx, "120 4/4").expect("new project: marker at bar 1");
    let ruler = app.ruler_rect.unwrap();
    assert!(at.x - ruler.min.x < 60.0, "tag sits at bar 1: {at:?} vs {ruler:?}");

    app.metro_bpm = "90".into();
    app.metro_num = "3".into();
    let saved = app.build_project("v1350".into());
    assert!(saved.tempo.is_none(), "a single tempo keeps the old file shape");
    let (mut other, ctx2) = rig("v1350-load");
    let dir = std::env::temp_dir().join("v1350-load-project");
    let _ = std::fs::create_dir_all(&dir);
    other.apply_load(&dir, &saved, &LoadSel::all());
    assert!(tag(&mut other, &ctx2, "90 3/4").is_some(), "loaded project: marker");
}

#[test]
fn v1350_bar_one_popover_edits_boxes_and_has_no_remove() {
    let (mut app, ctx) = rig("v1350-edit");
    open_bar_one(&mut app, &ctx, "120 4/4");
    assert!(last(&mut app, &ctx, "time section 1 \u{b7} bar 1").is_some(), "editor open");
    assert!(last(&mut app, &ctx, "remove section").is_none(), "section 1 stays");
    assert!(last(&mut app, &ctx, "1/8").is_none(), "no beat-unit row yet");

    retype(&mut app, &ctx, "120", "90");
    assert_eq!(app.metro_bpm, "90", "bpm box follows: {}", app.status);
    assert!(app.status.contains("time section 1 (bar 1): 90 bpm"), "{}", app.status);
    retype(&mut app, &ctx, "4", "3");
    assert_eq!(app.metro_num, "3", "beat box follows: {}", app.status);
    assert_eq!((app.bpm(), app.beats(), app.tempo.len()), (90, 3, 1));
    assert!(tag(&mut app, &ctx, "90 3/4").is_some(), "tag shows the new values");
}

#[test]
fn v1350_bar_one_edit_moves_later_sections_and_keeps_them() {
    let (mut app, ctx) = rig("v1350-multi");
    app.backend.engine.seek_to(BAR);
    app.add_tempo_section();
    app.set_tempo_section(1, 77, 7, 8);
    app.backend.engine.seek_to(0);
    frame_keys(&mut app, &ctx, vec![]);
    open_bar_one(&mut app, &ctx, "120 4/4");
    assert!(last(&mut app, &ctx, "remove section").is_none(), "still no remove");
    retype(&mut app, &ctx, "120", "60");
    assert_eq!(app.metro_bpm, "60", "{}", app.status);
    let s = app.tempo.sections()[1];
    assert_eq!((s.start_bar, s.bpm, s.num, s.den), (1, 77, 7, 8));
    let c = app.tempo_compiled().expect("still two sections");
    assert_eq!(c.section_bounds(1).0, 2 * BAR, "bar 2 follows section 1's tempo");
}

#[test]
fn v1350_press_on_the_bar_one_line_stays_with_the_ruler() {
    let (mut app, ctx) = rig("v1350-line");
    let ruler = app.ruler_rect.expect("ruler painted");
    click_pt(&mut app, &ctx, egui::pos2(ruler.min.x + 4.0, ruler.center().y));
    frame_keys(&mut app, &ctx, vec![]);
    assert!(
        last(&mut app, &ctx, "time section 1 \u{b7} bar 1").is_none(),
        "the start of the ruler still seeks"
    );
}
