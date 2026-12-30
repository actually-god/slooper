// v2630 (card t_5e560897): windows of built-in synths stay open side by side.
// The pins use the painted windows: drag their sliders, click their buttons.

use super::tests::{clear_canvas, frame_keys, headless_app, moved, test_time};
use super::*;
use crate::mcp::testkit::{is_error, structured};
use serde_json::json;

const SCREEN: egui::Vec2 = egui::vec2(1440.0, 853.0);

fn frames(app: &mut App, ctx: &egui::Context, n: usize) {
    for _ in 0..n {
        frame_keys(app, ctx, vec![]);
    }
}

fn button(at: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default(),
    }
}

fn click(app: &mut App, ctx: &egui::Context, at: egui::Pos2) {
    for ev in [moved(at), button(at, true), button(at, false)] {
        frame_keys(app, ctx, vec![ev]);
    }
    frames(app, ctx, 3);
}

fn drag(app: &mut App, ctx: &egui::Context, from: egui::Pos2, to: egui::Pos2) {
    for ev in [moved(from), button(from, true), moved(from.lerp(to, 0.5)), moved(to), button(to, false)] {
        frame_keys(app, ctx, vec![ev]);
    }
    frames(app, ctx, 3);
}

/// The given synths on tracks 0, 1, ... and no other window open.
fn rig(tag: &str, stems: &[&str]) -> (App, egui::Context) {
    let mut app = headless_app(tag);
    clear_canvas(&mut app);
    app.show_rack = false;
    app.show_mixer = false;
    app.show_master = false;
    for (t, stem) in stems.iter().enumerate() {
        app.set_track_synth_stem(t, stem);
        assert!(app.track_synth_inst[t].is_some(), "{stem} must bind: {}", app.status);
    }
    let ctx = egui::Context::default();
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    frames(&mut app, &ctx, 3);
    (app, ctx)
}

fn open_all(app: &mut App, ctx: &egui::Context, tracks: std::ops::Range<usize>) {
    for t in tracks {
        app.open_synth_window(t);
        frames(app, ctx, 4);
    }
}

fn opened(app: &App) -> Vec<usize> {
    let mut v = app.synth_tracks();
    v.sort_unstable();
    v
}

fn index(app: &App, t: usize) -> usize {
    win_slot(app, &DynKind::Synth(t).key()).unwrap_or_else(|| panic!("no window for track {t}"))
}

fn rect(app: &App, t: usize) -> egui::Rect {
    let i = index(app, t);
    let [x, y, w, h] = if is_docked(app, i) { app.dock_rects[i] } else { win_rect(app, i) };
    egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h))
}

fn place(app: &mut App, ctx: &egui::Context, t: usize, r: [f32; 4]) {
    let i = index(app, t);
    *win_rect_mut(app, i) = r;
    app.request_float_rect(i, r);
    frames(app, ctx, 3);
}

/// Up to three windows next to each other.
fn tile(app: &mut App, ctx: &egui::Context, tracks: &[usize]) {
    for (n, &t) in tracks.iter().enumerate() {
        place(app, ctx, t, [5.0 + n as f32 * 478.0, 60.0, 470.0, 780.0]);
    }
}

fn dock(app: &mut App, ctx: &egui::Context, t: usize) {
    let i = index(app, t);
    dock_last(app, i);
    frames(app, ctx, 4);
    assert!(is_docked(app, i));
}

fn front(app: &App, ctx: &egui::Context, t: usize, at: egui::Pos2) -> bool {
    ctx.layer_id_at(at) == app.win_float_layers[index(app, t)]
}

fn shapes(app: &mut App, ctx: &egui::Context) -> Vec<egui::epaint::ClippedShape> {
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
        time: Some(test_time()),
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    out.textures_delta.clear();
    out.shapes
}

/// Every place where exactly `text` is painted.
fn texts(app: &mut App, ctx: &egui::Context, text: &str) -> Vec<egui::Pos2> {
    shapes(app, ctx).iter().filter_map(|c| match &c.shape {
        egui::Shape::Text(s) if s.galley.text().trim() == text => {
            Some(s.galley.rect.translate(s.pos.to_vec2()).center())
        }
        _ => None,
    }).collect()
}

/// Where `text` is painted inside the window of track `t`.
fn text_in(app: &mut App, ctx: &egui::Context, t: usize, text: &str) -> Option<egui::Rect> {
    let window = rect(app, t);
    shapes(app, ctx).iter().rev().find_map(|c| match &c.shape {
        egui::Shape::Text(s) if s.galley.text().trim() == text => {
            Some(s.galley.rect.translate(s.pos.to_vec2())).filter(|r| window.contains(r.center()))
        }
        _ => None,
    })
}

/// The slider rail in front of the caption `label` inside the window of `t`.
fn rail(app: &mut App, ctx: &egui::Context, t: usize, label: &str) -> egui::Rect {
    let window = rect(app, t);
    let cap = text_in(app, ctx, t, label).unwrap_or_else(|| panic!("track {t}: no {label:?} in {window:?}"));
    let h = ctx.style_of(ctx.theme()).spacing.slider_rail_height;
    let all = shapes(app, ctx);
    let rails = all.iter().filter_map(|c| match &c.shape {
        egui::Shape::Rect(r)
            if (r.rect.height() - h).abs() < 0.1
                && (r.rect.center().y - cap.center().y).abs() < 4.0
                && window.contains_rect(r.rect)
                && r.rect.max.x < cap.min.x =>
        {
            Some(r.rect)
        }
        _ => None,
    });
    rails.max_by(|a, b| a.width().total_cmp(&b.width())).expect("slider rail")
}

/// (heard, saved) values of the synth on track `t`.
fn values(app: &App, t: usize) -> (Vec<f32>, Vec<f32>) {
    match app.track_synth_inst[t].as_deref() {
        Some(SynthHandle::Script(i)) => (i.values(), app.track_synth_params[t].clone()),
        _ => panic!("track {t}: no built-in synth"),
    }
}

/// Turn `label` down in the window of `t`; no other track may change.
fn turn_down(app: &mut App, ctx: &egui::Context, t: usize, label: &str, all: &[usize]) {
    let before: Vec<_> = all.iter().map(|&o| values(app, o)).collect();
    let r = rail(app, ctx, t, label);
    drag(app, ctx, r.center(), r.left_center() + egui::vec2(r.width() * 0.05, 0.0));
    for (&o, was) in all.iter().zip(before) {
        let now = values(app, o);
        if o == t {
            assert_ne!(now.0, was.0, "track {t}: the live synth follows");
            assert_eq!(now.0, now.1, "track {t}: the saved values follow");
        } else {
            assert_eq!(now, was, "track {o} changed while {t} was edited");
        }
    }
}

fn close_floating(app: &mut App, ctx: &egui::Context, t: usize) {
    let style = ctx.global_style();
    let frame = egui::Frame::window(&style).total_margin();
    let row = ctx.fonts_mut(|f| f.row_height(&egui::TextStyle::Heading.resolve(&style)));
    let r = rect(app, t);
    let x = r.max.x - frame.right - style.spacing.icon_width * 0.5;
    click(app, ctx, egui::pos2(x, r.min.y + (row + frame.sum().y) * 0.5));
}

/// The windows an MCP client sees as open, through the tools alone.
fn listed(app: &mut App) -> Vec<String> {
    let l = structured(app, "windows.list", json!({}));
    let mut v: Vec<String> = l["windows"].as_array().unwrap().iter()
        .filter(|w| w["open"] == true)
        .filter_map(|w| w["id"].as_str().filter(|id| id.starts_with("synth:")).map(str::to_string))
        .collect();
    v.sort();
    v
}

#[test]
fn v2630_mcp_opens_and_closes_each_synth_window() {
    let (mut app, ctx) = rig("v2630mcp", &["piano", "piano", "fm"]);
    for t in 0..3 {
        let ack = structured(&mut app, "windows.open", json!({"id": format!("synth:{t}")}));
        assert_eq!(ack["window"]["open"], true, "{ack}");
        frames(&mut app, &ctx, 3);
    }
    assert_eq!(listed(&mut app), ["synth:0", "synth:1", "synth:2"]);
    structured(&mut app, "windows.open", json!({"id": "synth:0"}));
    frames(&mut app, &ctx, 3);
    assert_eq!(listed(&mut app), ["synth:0", "synth:1", "synth:2"], "no copy");
    let ack = structured(&mut app, "windows.close", json!({"id": "synth:1"}));
    assert_eq!(ack["window"]["open"], false, "{ack}");
    frames(&mut app, &ctx, 3);
    assert_eq!(listed(&mut app), ["synth:0", "synth:2"]);
    assert_eq!(is_error(&mut app, "windows.close", json!({"id": "synth:1"}))["error"], "not_found");
}

#[test]
fn v2630_the_mixer_button_opens_a_window_per_track() {
    let (mut app, ctx) = rig("v2630mixer", &["piano", "piano"]);
    app.show_mixer = true;
    app.side_wins.dock[3] = [0, 1, 0];
    app.side_wins.mixer = [240.0, 90.0, 620.0, 690.0];
    app.mixer_view.float = MixerView::Strip;
    frames(&mut app, &ctx, 4);
    let gui = texts(&mut app, &ctx, "GUI");
    assert!(gui.len() >= 2, "a button for both tracks: {gui:?}");
    click(&mut app, &ctx, gui[0]);
    // Out of the way of the second button.
    place(&mut app, &ctx, 0, [880.0, 60.0, 500.0, 600.0]);
    click(&mut app, &ctx, gui[1]);
    assert_eq!(opened(&app), [0, 1]);
}

#[test]
fn v2630_each_window_edits_its_own_track() {
    let (mut app, ctx) = rig("v2630own", &["piano", "piano", "fm"]);
    let all = [0, 1, 2];
    open_all(&mut app, &ctx, 0..3);
    ctx.options_mut(|o| o.warn_on_id_clash = true);
    tile(&mut app, &ctx, &all);
    turn_down(&mut app, &ctx, 0, "tone", &all);
    turn_down(&mut app, &ctx, 1, "level", &all);
    turn_down(&mut app, &ctx, 2, "gain", &all);
    // Docked on the right, where the third window was.
    place(&mut app, &ctx, 2, [480.0, 60.0, 470.0, 780.0]);
    dock(&mut app, &ctx, 1);
    turn_down(&mut app, &ctx, 1, "tone", &all);
    let all_texts = super::tests::painted_texts(&mut app, &ctx);
    assert!(!all_texts.iter().any(|t| t.contains("use of")), "widget ids clash: {all_texts:?}");
    assert_eq!(opened(&app), all, "editing closes nothing");
}

/// Docked windows share one layer, so two of a kind must not share widget ids.
#[test]
fn v2630_docked_twins_have_their_own_widgets() {
    for stem in ["tri_osc", "granular", "sampler", "fm", "additive"] {
        let (mut app, ctx) = rig(&format!("v2630twin-{stem}"), &[stem, stem]);
        ctx.options_mut(|o| o.warn_on_id_clash = true);
        open_all(&mut app, &ctx, 0..2);
        dock(&mut app, &ctx, 0);
        dock(&mut app, &ctx, 1);
        let texts = super::tests::painted_texts(&mut app, &ctx);
        assert!(texts.iter().filter(|t| *t == "Output waveform / spectrum").count() == 2, "{stem}: {texts:?}");
        assert!(!texts.iter().any(|t| t.contains("use of")), "{stem}: widget ids clash: {texts:?}");
    }
}

#[test]
fn v2630_closing_one_window_leaves_the_others() {
    let (mut app, ctx) = rig("v2630close", &["piano", "piano", "fm", "sampler"]);
    open_all(&mut app, &ctx, 0..4);
    tile(&mut app, &ctx, &[0, 1, 2]);
    app.open_synth_window(1);
    frames(&mut app, &ctx, 3);
    close_floating(&mut app, &ctx, 1);
    assert_eq!(opened(&app), [0, 2, 3], "the floating window's x");

    dock(&mut app, &ctx, 2);
    dock(&mut app, &ctx, 3);
    let head = rect(&app, 2);
    let x = texts(&mut app, &ctx, "x").into_iter()
        .find(|p| p.x > head.max.x - 90.0 && p.x < head.max.x && p.y >= head.min.y && p.y < head.min.y + 40.0)
        .expect("the dock header's x");
    click(&mut app, &ctx, x);
    assert_eq!(opened(&app), [0, 3], "the dock header's x");
    assert!(is_docked(&app, index(&app, 3)));
}

#[test]
fn v2630_a_window_closes_only_with_its_own_synth() {
    let (mut app, ctx) = rig("v2630gone", &["piano", "piano", "fm", "piano", "piano"]);
    open_all(&mut app, &ctx, 0..5);
    app.set_track_synth_stem(1, ""); // removed
    frames(&mut app, &ctx, 2);
    assert_eq!(opened(&app), [0, 2, 3, 4]);
    // Swapped for a hosted plugin, while its window is a folded dock panel.
    dock(&mut app, &ctx, 2);
    let i = index(&app, 2);
    app.dock_collapsed[i] = true;
    frames(&mut app, &ctx, 2);
    app.set_track_synth_stem(2, "vst3:/nonexistent/Synth.vst3");
    frames(&mut app, &ctx, 2);
    assert_eq!(opened(&app), [0, 3, 4]);
    // Another built-in synth: the window goes on with that one.
    app.set_track_synth_stem(3, "fm");
    frames(&mut app, &ctx, 2);
    assert_eq!(opened(&app), [0, 3, 4]);
    let title = synth_title(&app.arr, 3, "fm");
    assert!(text_in(&mut app, &ctx, 3, &title).is_some(), "its title names the new synth");
    // Fewer tracks.
    app.n_tracks = 4;
    frames(&mut app, &ctx, 2);
    assert_eq!(opened(&app), [0, 3]);
    // A loaded project brings its own synths, here the same ones.
    app.project_dir = std::env::temp_dir().join("sp-uity-v2630gone").join("projects").to_string_lossy().into_owned();
    app.do_save("v2630");
    assert!(app.pending_confirm.is_none(), "the save must not stop to ask");
    app.test_load_all(&crate::project::project_path(&app.projects_dir(), "v2630"));
    frames(&mut app, &ctx, 2);
    assert_eq!(app.track_synth[0].as_deref(), Some("piano"), "{}", app.status);
    assert!(app.synth_wins.is_empty());
}

#[test]
fn v2630_a_window_layout_brings_all_of_them_back() {
    let (mut app, ctx) = rig("v2630layout", &["piano", "piano", "fm", "fm"]);
    open_all(&mut app, &ctx, 0..3);
    tile(&mut app, &ctx, &[0, 1]);
    // One place for two windows is the user's choice; a layout keeps it.
    let same = [300.0, 80.0, 470.0, 600.0];
    place(&mut app, &ctx, 0, same);
    place(&mut app, &ctx, 1, same);
    dock(&mut app, &ctx, 2);
    capture_win_layout(&mut app, "mine".into());
    let was: Vec<_> = (0..3).map(|t| rect(&app, t)).collect();

    for t in 0..3 {
        app.close_synth_window(t);
    }
    open_all(&mut app, &ctx, 3..4);
    for round in ["reopened", "already open"] {
        apply_win_layout(&mut app, "mine");
        frames(&mut app, &ctx, 4);
        assert_eq!(opened(&app)[..3], [0, 1, 2], "{round}");
        for (t, was) in was.iter().enumerate() {
            assert!((rect(&app, t).min - was.min).length() < 2.0, "{round}: {t} {was:?} {:?}", rect(&app, t));
        }
        assert!(is_docked(&app, index(&app, 2)), "{round}");
    }
    // A layout without one of them closes that one only.
    app.close_synth_window(1);
    capture_win_layout(&mut app, "two".into());
    app.open_synth_window(1);
    frames(&mut app, &ctx, 3);
    apply_win_layout(&mut app, "two");
    frames(&mut app, &ctx, 3);
    assert!(!opened(&app).contains(&1) && opened(&app).contains(&0) && opened(&app).contains(&2));
}

fn type_in(app: &mut App, ctx: &egui::Context, t: usize, hint: &str, text: &str) {
    let at = text_in(app, ctx, t, hint).unwrap_or_else(|| panic!("track {t}: no box {hint:?}"));
    click(app, ctx, at.center());
    frame_keys(app, ctx, vec![egui::Event::Text(text.into())]);
    frames(app, ctx, 2);
}

#[test]
fn v2630_preset_names_and_lists_belong_to_one_window() {
    let (mut app, ctx) = rig("v2630presets", &["piano", "piano", "fm"]);
    open_all(&mut app, &ctx, 0..3);
    tile(&mut app, &ctx, &[0, 1, 2]);
    type_in(&mut app, &ctx, 0, "preset name", "warm");
    type_in(&mut app, &ctx, 2, "preset name", "bell");
    type_in(&mut app, &ctx, 1, "kit name", "rock");
    let names = |app: &App, t: usize| {
        let w = app.synth_window(t).unwrap();
        (w.preset_name.clone(), w.kit_name.clone())
    };
    let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
    assert_eq!(names(&app, 0), pair("warm", ""));
    assert_eq!(names(&app, 1), pair("", "rock"));
    assert_eq!(names(&app, 2), pair("bell", ""));

    // Save in two windows: each saves its own synth under its own name.
    turn_down(&mut app, &ctx, 0, "tone", &[0, 1, 2]);
    for t in [0, 2] {
        let save = text_in(&mut app, &ctx, t, "save").expect("save button");
        click(&mut app, &ctx, save.center());
        assert!(app.status.contains("synth preset saved"), "{}", app.status);
    }
    let list = |app: &App, t: usize| app.synth_window(t).unwrap().presets.clone();
    assert_eq!(list(&app, 0), ["warm"]);
    assert_eq!(list(&app, 1), ["warm"], "the other piano window lists it too");
    assert_eq!(list(&app, 2), ["bell"]);

    // A name another program puts there shows up after a save, not by
    // reading the folder with every frame.
    let dir = App::synth_preset_dir("piano");
    std::fs::copy(dir.join("warm.json"), dir.join("later.json")).unwrap();
    frames(&mut app, &ctx, 5);
    assert_eq!(list(&app, 0), ["warm"], "the folder was read again");
    app.mcp05_synth_preset_save(2, "from outside");
    assert_eq!(names(&app, 2).0, "bell", "an MCP save leaves the box alone");

    // Load it in the second window: only that track changes.
    let saved = values(&app, 0).0;
    let (first, third) = (values(&app, 0), values(&app, 2));
    app.synth_preset_apply(1, "warm");
    assert_eq!(values(&app, 1).0, saved);
    assert_eq!((values(&app, 0), values(&app, 2)), (first, third));
    app.synth_preset_delete(1, "warm");
    assert_eq!((list(&app, 0), list(&app, 1)), (vec!["later".to_string()], vec!["later".to_string()]));
}

#[test]
fn v2630_a_new_window_does_not_cover_another() {
    let stems = ["piano", "fm", "piano", "sampler", "additive", "piano", "fm", "piano"];
    for saved in [None, Some([420.0, 140.0, 500.0, 500.0])] {
        let (mut app, ctx) = rig("v2630place", &stems);
        if let Some(r) = saved {
            app.dyn_seed = (0..stems.len()).map(|t| (DynKind::Synth(t), [0, 1, 0], r, false)).collect();
        }
        open_all(&mut app, &ctx, 0..stems.len());
        frames(&mut app, &ctx, 3);
        let rects: Vec<egui::Rect> = (0..stems.len()).map(|t| rect(&app, t)).collect();
        for (i, a) in rects.iter().enumerate() {
            for (j, b) in rects[..i].iter().enumerate() {
                let d = a.min - b.min;
                assert!(d.x.abs() > 12.0 || d.y.abs() > 12.0, "{saved:?}: {i} covers {j}: {a:?} {b:?}");
            }
        }
        // Reopened alone, a window returns to where it was.
        let was = rect(&app, 7);
        app.close_synth_window(7);
        frames(&mut app, &ctx, 2);
        open_all(&mut app, &ctx, 7..8);
        assert!((rect(&app, 7).min - was.min).length() < 2.0, "{was:?} {:?}", rect(&app, 7));
    }
}

#[test]
fn v2630_asking_for_an_open_window_raises_it() {
    let (mut app, ctx) = rig("v2630raise", &["piano", "piano"]);
    open_all(&mut app, &ctx, 0..2);
    place(&mut app, &ctx, 0, [500.0, 100.0, 480.0, 500.0]);
    place(&mut app, &ctx, 1, [540.0, 140.0, 480.0, 500.0]);
    let shared = egui::pos2(700.0, 400.0);
    assert!(front(&app, &ctx, 1, shared), "the last opened window is in front");
    type_in(&mut app, &ctx, 1, "preset name", "mine");
    app.open_synth_window(0);
    frames(&mut app, &ctx, 3);
    assert!(front(&app, &ctx, 0, shared));
    app.open_synth_window(1);
    frames(&mut app, &ctx, 3);
    assert!(front(&app, &ctx, 1, shared));
    assert_eq!(app.synth_window(1).unwrap().preset_name, "mine", "it is the same window");
    // Behind another tab of one dock slot.
    dock(&mut app, &ctx, 0);
    let (a, b) = (index(&app, 0), index(&app, 1));
    dock_tab_into(&mut app, b, a);
    frames(&mut app, &ctx, 3);
    assert!(get_tab_act(&app, b) && !get_tab_act(&app, a));
    app.open_synth_window(0);
    frames(&mut app, &ctx, 3);
    assert!(get_tab_act(&app, a) && !get_tab_act(&app, b), "its tab is the active one");
}

/// A file from the file manager goes to the window it is dropped on.
#[test]
fn v2630_a_dropped_file_lands_in_the_window_under_the_pointer() {
    let (mut app, ctx) = rig("v2630drop", &["granular", "granular", "piano"]);
    let dir = std::env::temp_dir().join("sp-uity-v2630drop").join("outside");
    std::fs::create_dir_all(&dir).unwrap();
    let drop_at = |app: &mut App, name: &str, at: egui::Pos2| {
        let path = dir.join(name);
        let tone: Vec<f32> = (0..4_800).map(|i| (i as f32 * 0.1).sin() * 0.3).collect();
        crate::audio_io::export(&path, 48_000, &tone, crate::audio_io::ExportFormat::Wav).unwrap();
        frame_keys(app, &ctx, vec![moved(at)]);
        app.os_drops.push(path);
        frames(app, &ctx, 2);
        let stem = name.trim_end_matches(".wav");
        app.assets.iter().position(|a| a.name == stem).expect("the file joined the rack") as f32
    };
    open_all(&mut app, &ctx, 0..3);
    tile(&mut app, &ctx, &[0, 1, 2]);
    place(&mut app, &ctx, 2, [480.0, 60.0, 470.0, 780.0]);
    dock(&mut app, &ctx, 1);
    for (t, name) in [(0, "one.wav"), (1, "two.wav"), (0, "three.wav")] {
        let other = values(&app, 1 - t).0[0];
        let at = rect(&app, t).center();
        let k = drop_at(&mut app, name, at);
        assert_eq!(values(&app, t).0[0], k, "{name} on track {t}");
        assert_eq!(values(&app, 1 - t).0[0], other, "{name}: the other window is untouched");
    }
    // A pad of the piano's drum kit.
    place(&mut app, &ctx, 2, [480.0, 40.0, 500.0, 800.0]);
    app.open_synth_window(2);
    frames(&mut app, &ctx, 3);
    let pad = app.kit_drop_rects.iter().find(|(t, p, _)| (*t, *p) == (2, 0)).expect("pad row").2;
    let before = (values(&app, 0).0[0], values(&app, 1).0[0]);
    drop_at(&mut app, "pad.wav", pad.center());
    assert!(app.kit(2)[0].asset_path.ends_with("pad.wav"), "{}", app.kit(2)[0].asset_path);
    assert_eq!((values(&app, 0).0[0], values(&app, 1).0[0]), before);
}
