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
    click_at(app, ctx, p);
}

fn click_at(app: &mut App, ctx: &egui::Context, p: egui::Pos2) {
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

/// Centre of the magnifier: the glyph circle right of the group toggle.
fn magnifier(app: &mut App, ctx: &egui::Context) -> egui::Pos2 {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1440.0, 853.0),
        )),
        time: Some(super::tests::test_time()),
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    let shapes = std::mem::take(&mut out.shapes);
    out.textures_delta.clear();
    let group = shapes
        .iter()
        .find_map(|cs| match &cs.shape {
            egui::epaint::Shape::Text(t) if t.galley.text().starts_with("group: ") => {
                Some(t.galley.rect.translate(t.pos.to_vec2()))
            }
            _ => None,
        })
        .expect("rack toolbar painted");
    let found: Vec<egui::Pos2> = shapes
        .iter()
        .filter_map(|cs| match &cs.shape {
            egui::epaint::Shape::Circle(c)
                if (c.center.y - group.center().y).abs() < 8.0
                    && c.center.x > group.max.x
                    && c.center.x < group.max.x + 40.0 =>
            {
                Some(c.center)
            }
            _ => None,
        })
        .collect();
    assert_eq!(found.len(), 1, "one magnifier on the toolbar row: {found:?}");
    found[0]
}

fn click_search(app: &mut App, ctx: &egui::Context) {
    let p = magnifier(app, ctx);
    click_at(app, ctx, p);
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
fn v1370_ctrl_f_opens_focuses_and_filters() {
    let (mut app, ctx) = rig("v1370key");
    let saved = app.rack_collapsed.clone();
    app.show_rack = false;
    app.short_keys[MidiAction::idx(MidiAction::ToggleLoop)] = Some(KeyBind::bare(egui::Key::F));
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
fn v1370_rack_button_opens_and_filters_project_assets() {
    let (mut app, ctx) = rig("v1370btn");
    click_search(&mut app, &ctx);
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
    click_search(&mut app, &ctx);
    assert_eq!(app.rack_search.as_ref().unwrap().query, "");
    type_text(&mut app, &ctx, "zzz");
    assert!(app.status.contains("no match"), "{}", app.status);
    assert!(app.rack_collapsed.iter().any(|k| k.ends_with("Brass")));
}

/// A search box that is not on screen leaves Escape to the next owner.
#[test]
fn v1370_hidden_search_does_not_take_escape() {
    let (mut app, ctx) = rig("v1370esc");
    key(&mut app, &ctx, egui::Key::F, egui::Modifiers::COMMAND);
    app.show_rack = false;
    frame_keys(&mut app, &ctx, vec![]);
    frame_keys(&mut app, &ctx, vec![]);
    key(&mut app, &ctx, egui::Key::Escape, egui::Modifiers::NONE);
    assert!(app.rack_search.is_some(), "an unpainted box keeps its query");
}

/// A floating rack takes the box and the keyboard the same way as a docked one.
#[test]
fn v1370_ctrl_f_focuses_a_floating_rack() {
    let (mut app, ctx) = rig("v1370float");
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

/// Start with pre-v2910 untyped keys. The same physical directory and
/// child appear twice, in audio then MIDI order. Ignore the count text.
#[test]
fn v2910_rack_expansion_follows_type_across_search_and_restart() {
    fn toggle(app: &mut App, ctx: &egui::Context, prefix: &str, index: usize) {
        let rows = shot(app, ctx);
        let p = rows.iter().filter(|(s, _)| s.contains(prefix))
            .nth(index).unwrap_or_else(|| panic!("missing {prefix} #{index}")).1.center();
        click_at(app, ctx, p);
    }

    let mut app = headless_app("v2910");
    let root = app.rack[0].path.clone();
    let kit = std::path::Path::new(&root).join("808").join("dry");
    wav(&kit, "lowbeat.wav");
    crate::midipat::Pattern::new(120).save_mid(&kit.join("lowseq.mid")).unwrap();
    app.rack_rescan(0);
    for tail in ["#808", "808/dry"] {
        app.rack_collapsed.insert(format!("{root}\u{1}{tail}"));
    }
    let ctx = egui::Context::default();
    shot(&mut app, &ctx);
    toggle(&mut app, &ctx, "+ 808 (", 1);
    let rows = shot(&mut app, &ctx);
    assert_eq!(rows.iter().filter(|(s, _)| s.contains("+ 808 (")).count(), 1,
        "opening MIDI/808 must leave Audio/808 closed");
    toggle(&mut app, &ctx, "+ 808/dry (", 0);
    assert_eq!(count(&mut app, &ctx, "lowseq"), 1);
    assert_eq!(count(&mut app, &ctx, "lowbeat"), 0);
    drop(app);

    let mut app = App::new(Backend::start());
    app.rack_rescan(0);
    let ctx = egui::Context::default();
    shot(&mut app, &ctx);
    assert_eq!(count(&mut app, &ctx, "lowseq"), 1, "MIDI restored");
    assert_eq!(count(&mut app, &ctx, "lowbeat"), 0);
    let saved = app.rack_collapsed.clone();
    click_search(&mut app, &ctx);
    type_text(&mut app, &ctx, "low");
    assert_eq!(count(&mut app, &ctx, "lowbeat"), 1);
    toggle(&mut app, &ctx, "- 808 (", 0);
    assert_eq!(app.rack_collapsed, saved);
    for action in ["collapse all", "expand all"] {
        click_text(&mut app, &ctx, action);
        assert_eq!(app.rack_collapsed, saved, "{action} during search");
    }
    key(&mut app, &ctx, egui::Key::Escape, egui::Modifiers::NONE);
    assert!(app.rack_search.is_none());
    assert_eq!(app.rack_collapsed, saved);
    toggle(&mut app, &ctx, "+ 808 (", 0);
    assert_eq!(count(&mut app, &ctx, "lowbeat"), 0, "audio child still folded");
    assert_eq!(count(&mut app, &ctx, "lowseq"), 1);
    toggle(&mut app, &ctx, "+ 808/dry (", 0);
    assert_eq!(count(&mut app, &ctx, "lowbeat"), 1);
    click_text(&mut app, &ctx, "group: type");
    toggle(&mut app, &ctx, "+ 808 (", 0);
    toggle(&mut app, &ctx, "+ 808/dry (", 0);
    assert_eq!(count(&mut app, &ctx, "lowbeat"), 1);
    assert_eq!(count(&mut app, &ctx, "lowseq"), 1);
    click_text(&mut app, &ctx, "collapse all");
    click_text(&mut app, &ctx, "group: folder");
    assert_eq!(count(&mut app, &ctx, "lowseq"), 0);
    click_text(&mut app, &ctx, "expand all");
    assert_eq!(count(&mut app, &ctx, "lowseq"), 1);
    assert_eq!(count(&mut app, &ctx, "lowbeat"), 1);
}

/// A folder holding several kinds counts only the section's kind, at every
/// depth, and the rows under it match. Folder view counts all of them.
#[test]
fn v3360_rack_type_sections_count_their_own_files() {
    /// Every painted folder header and file row of the rig, top to bottom.
    fn rows(app: &mut App, ctx: &egui::Context) -> Vec<String> {
        let mut v = shot(app, ctx);
        v.retain(|(s, _)| {
            s.contains("808") || ["lowkick", "lowsnare", "lowfill", "topwav", "topmid"].contains(&s.as_str())
        });
        v.sort_by(|a, b| a.1.min.y.total_cmp(&b.1.min.y));
        // The " *" recordings marker is not under test.
        v.into_iter().map(|(s, _)| s.trim_end_matches(" *").to_string()).collect()
    }
    let builds = || RACK_TREE_BUILDS.load(std::sync::atomic::Ordering::Relaxed);

    let mut app = headless_app("v3360");
    let root = std::path::PathBuf::from(&app.rack[0].path);
    let dry = root.join("808").join("dry");
    wav(&dry, "lowkick.wav");
    wav(&dry.join("deep"), "lowsnare.wav");
    wav(&root, "topwav.wav");
    for mid in [dry.join("lowfill.mid"), root.join("topmid.mid")] {
        crate::midipat::Pattern::new(120).save_mid(&mid).unwrap();
    }
    app.rack_rescan(0);
    let ctx = egui::Context::default();
    shot(&mut app, &ctx);
    let (built, scanned) = (builds(), app.rack_files_gen);

    let by_type = [
        "topwav",
        "- 808 (2)",
        "\u{b7} - 808/dry (2)",
        "lowkick",
        "\u{b7} - 808/dry/deep (1)",
        "lowsnare",
        "topmid",
        "- 808 (1)",
        "\u{b7} - 808/dry (1)",
        "lowfill",
    ];
    assert_eq!(rows(&mut app, &ctx), by_type, "audio section, then MIDI");

    click_text(&mut app, &ctx, "group: type");
    let all = rows(&mut app, &ctx);
    let heads: Vec<&str> = all.iter().map(String::as_str).filter(|s| s.contains("808")).collect();
    assert_eq!(
        heads,
        ["- 808 (3)", "\u{b7} - 808/dry (3)", "\u{b7} - 808/dry/deep (1)"],
        "folder view counts every kind"
    );
    assert_eq!(all.len() - heads.len(), 5, "every file has one row: {all:?}");

    click_text(&mut app, &ctx, "group: folder");
    for _ in 0..30 {
        shot(&mut app, &ctx);
    }
    assert_eq!(rows(&mut app, &ctx), by_type);
    assert_eq!(builds(), built, "painting or regrouping must not recount");
    assert_eq!(app.rack_files_gen, scanned, "painting must not rescan the folder");

    // Folded headers keep the section's count, and a changed folder recounts.
    click_text(&mut app, &ctx, "collapse all");
    assert_eq!(rows(&mut app, &ctx), ["topwav", "+ 808 (2)", "topmid", "+ 808 (1)"]);
    std::fs::remove_file(dry.join("deep").join("lowsnare.wav")).unwrap();
    app.rack_rescan(0);
    assert_eq!(rows(&mut app, &ctx), ["topwav", "+ 808 (1)", "topmid", "+ 808 (1)"]);
}

/// Both toggle labels leave room for the magnifier on the one toolbar row.
#[test]
fn v1370_magnifier_shares_the_toolbar_row_in_both_group_modes() {
    let (mut app, ctx) = rig("v1370row");
    for by_dir in [false, true] {
        app.rack_group_by_dir = by_dir;
        shot(&mut app, &ctx);
        magnifier(&mut app, &ctx);
    }
}
