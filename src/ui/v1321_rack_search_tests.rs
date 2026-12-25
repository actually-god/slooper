use super::tests::{frame_keys, headless_app};
use super::*;

/// (text, rect) of every painted galley after one real-pipeline frame.
fn shot(app: &mut App, ctx: &egui::Context) -> Vec<(String, egui::Rect)> {
    run(app, ctx, egui::Modifiers::NONE, vec![])
}

/// Like `frame_keys`, with the held modifiers egui-winit would report.
fn run(
    app: &mut App,
    ctx: &egui::Context,
    modifiers: egui::Modifiers,
    events: Vec<egui::Event>,
) -> Vec<(String, egui::Rect)> {
    // egui reads `InputState::modifiers` from this event, as winit sends it.
    let mut events = events;
    events.insert(0, egui::Event::ModifiersChanged(modifiers));
    let raw = egui::RawInput {
        events,
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1440.0, 853.0),
        )),
        time: Some(super::tests::test_time()),
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| {
        app.handle_shortcuts(ui.ctx());
        app.ui_root(ui);
    });
    let v = out
        .shapes
        .iter()
        .filter_map(|cs| match &cs.shape {
            egui::epaint::Shape::Text(t) => Some((
                t.galley.text().to_string(),
                t.galley.rect.translate(t.pos.to_vec2()),
            )),
            _ => None,
        })
        .collect();
    let prims = ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
    drop(prims);
    out.textures_delta.clear();
    v
}

fn count(app: &mut App, ctx: &egui::Context, want: &str) -> usize {
    shot(app, ctx).iter().filter(|(t, _)| t == want).count()
}

fn key(app: &mut App, ctx: &egui::Context, key: egui::Key, modifiers: egui::Modifiers) {
    for pressed in [true, false] {
        run(
            app,
            ctx,
            modifiers,
            vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            }],
        );
    }
}

fn click_text(app: &mut App, ctx: &egui::Context, want: &str) {
    let all = shot(app, ctx);
    let p = all
        .iter()
        .find(|(t, _)| t == want)
        .unwrap_or_else(|| panic!("'{want}' not painted: {all:?}"))
        .1
        .center();
    let button = |pressed| egui::Event::PointerButton {
        pos: p,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    frame_keys(app, ctx, vec![egui::Event::PointerMoved(p), button(true)]);
    frame_keys(app, ctx, vec![button(false)]);
    frame_keys(app, ctx, vec![]);
}

fn type_text(app: &mut App, ctx: &egui::Context, s: &str) {
    frame_keys(app, ctx, vec![egui::Event::Text(s.into())]);
    frame_keys(app, ctx, vec![]);
}

fn wav(dir: &std::path::Path, rel: &str) {
    let p = dir.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    crate::audio_io::export(&p, 48000, &[0.1; 480], crate::audio_io::ExportFormat::Wav).unwrap();
}

/// A rack with a root file, two sub-folders (one collapsed) and one project
/// asset that lives in no rack folder.
fn rig(tag: &str) -> (App, egui::Context) {
    let mut app = headless_app(tag);
    let samples = std::env::temp_dir().join(format!("sp-uity-{tag}/samples"));
    wav(&samples, "kit-a/thud.wav");
    wav(&samples, "Brass/horn.wav");
    wav(&samples, "rootling.wav");
    app.rack_rescan(0);
    let outside = std::env::temp_dir().join(format!("sp-uity-{tag}/elsewhere"));
    wav(&outside, "vocalise.wav");
    app.ensure_asset(&outside.join("vocalise.wav"))
        .expect("project asset loads");
    let collapsed = format!("{}\u{1}Brass", app.rack[0].path);
    app.rack_collapsed.insert(collapsed);
    let ctx = egui::Context::default();
    frame_keys(&mut app, &ctx, vec![]);
    frame_keys(&mut app, &ctx, vec![]);
    (app, ctx)
}

#[test]
fn v1321_ctrl_f_opens_focuses_and_filters() {
    let (mut app, ctx) = rig("v1321key");
    let saved = app.rack_collapsed.clone();
    app.show_rack = false;
    app.short_keys[MidiAction::idx(MidiAction::ToggleLoop)] = Some(egui::Key::F);
    let looping = app.loop_tl;

    key(&mut app, &ctx, egui::Key::F, egui::Modifiers::COMMAND);
    assert!(app.show_rack, "Ctrl+F shows a hidden rack");
    assert_eq!(app.loop_tl, looping, "a plain-F binding must not fire too");
    frame_keys(&mut app, &ctx, vec![]);
    assert!(ctx.text_edit_focused(), "the box takes the keyboard");

    // Sub-folder match, case-insensitive, inside a collapsed group.
    type_text(&mut app, &ctx, "bRaSs");
    assert_eq!(app.rack_search.as_ref().unwrap().query, "bRaSs");
    assert_eq!(count(&mut app, &ctx, "horn"), 1, "collapsed match shows");
    assert_eq!(count(&mut app, &ctx, "thud"), 0);
    assert_eq!(count(&mut app, &ctx, "rootling"), 0);
    assert_eq!(count(&mut app, &ctx, "vocalise"), 0);
    assert!(app.status.contains("1 match"), "{}", app.status);

    key(&mut app, &ctx, egui::Key::Escape, egui::Modifiers::NONE);
    assert!(app.rack_search.is_none(), "Esc closes");
    assert_eq!(app.status, "rack search closed");
    assert_eq!(app.rack_collapsed, saved, "saved collapse setup unchanged");
    assert_eq!(count(&mut app, &ctx, "horn"), 0, "collapsed again");
    assert_eq!(count(&mut app, &ctx, "thud"), 1, "unfiltered again");
    assert_eq!(count(&mut app, &ctx, "vocalise"), 1);
}

#[test]
fn v1321_rack_button_opens_and_filters_project_assets() {
    let (mut app, ctx) = rig("v1321btn");
    click_text(&mut app, &ctx, "search");
    assert!(app.rack_search.is_some(), "the rack button opens the box");
    assert!(ctx.text_edit_focused());

    type_text(&mut app, &ctx, "VOCAL");
    assert_eq!(count(&mut app, &ctx, "vocalise"), 1, "project asset matches");
    assert_eq!(count(&mut app, &ctx, "thud"), 0);
    assert_eq!(count(&mut app, &ctx, "rootling"), 0);

    click_text(&mut app, &ctx, "\u{d7}");
    assert!(app.rack_search.is_none(), "the close button clears it");
    assert_eq!(count(&mut app, &ctx, "thud"), 1);

    // Reopening starts empty, and a miss says so.
    click_text(&mut app, &ctx, "search");
    assert_eq!(app.rack_search.as_ref().unwrap().query, "");
    type_text(&mut app, &ctx, "zzz");
    assert!(app.status.contains("no match"), "{}", app.status);
    assert!(app.rack_collapsed.iter().any(|k| k.ends_with("Brass")));
}

/// A search box that is not on screen leaves Escape to the next owner.
#[test]
fn v1321_hidden_search_does_not_take_escape() {
    let (mut app, ctx) = rig("v1321esc");
    key(&mut app, &ctx, egui::Key::F, egui::Modifiers::COMMAND);
    app.show_rack = false;
    frame_keys(&mut app, &ctx, vec![]);
    frame_keys(&mut app, &ctx, vec![]);
    key(&mut app, &ctx, egui::Key::Escape, egui::Modifiers::NONE);
    assert!(app.rack_search.is_some(), "an unpainted box keeps its query");
}

/// A floating rack takes the box and the keyboard the same way as a docked one.
#[test]
fn v1321_ctrl_f_focuses_a_floating_rack() {
    let (mut app, ctx) = rig("v1321float");
    let docked = is_docked(&app, 0);
    if docked {
        float_out(&mut app, 0);
    } else {
        dock_at(&mut app, 0, 0, egui::pos2(20.0, 400.0));
    }
    for _ in 0..4 {
        frame_keys(&mut app, &ctx, vec![]);
    }
    assert_ne!(is_docked(&app, 0), docked, "rig: the other placement");
    key(&mut app, &ctx, egui::Key::F, egui::Modifiers::COMMAND);
    frame_keys(&mut app, &ctx, vec![]);
    type_text(&mut app, &ctx, "thud");
    assert_eq!(app.rack_search.as_ref().unwrap().query, "thud");
    assert_eq!(count(&mut app, &ctx, "horn"), 0);
}
