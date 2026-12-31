// v2660 (card t_eec0ebf4): several sampler windows, each with its own editing
// state. The pins click the painted key maps.

use super::tests::{clear_canvas, frame_keys, headless_app, moved, test_time};
use super::*;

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

fn press(app: &mut App, ctx: &egui::Context, at: egui::Pos2) {
    frame_keys(app, ctx, vec![moved(at)]);
    frame_keys(app, ctx, vec![button(at, true)]);
}

/// Press and hold a key: it sounds once the pointer has moved a little. To the
/// left, where C and F have no black key.
fn hold(app: &mut App, ctx: &egui::Context, at: egui::Pos2) {
    press(app, ctx, at);
    frame_keys(app, ctx, vec![moved(at - egui::vec2(8.0, 0.0))]);
}

fn release(app: &mut App, ctx: &egui::Context, at: egui::Pos2) {
    frame_keys(app, ctx, vec![button(at, false)]);
}

fn click(app: &mut App, ctx: &egui::Context, at: egui::Pos2) {
    press(app, ctx, at);
    release(app, ctx, at);
}

fn tap(app: &mut App, ctx: &egui::Context, key: egui::Key) {
    for pressed in [true, false] {
        frame_keys(app, ctx, vec![egui::Event::Key {
            key, physical_key: None, pressed, repeat: false, modifiers: Default::default(),
        }]);
    }
}

fn sample(tag: &str, name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sp-uity-{tag}")).join("samples");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    let tone: Vec<f32> = (0..4_800).map(|i| (i as f32 * 0.1).sin() * 0.3).collect();
    crate::audio_io::export(&path, 48_000, &tone, crate::audio_io::ExportFormat::Wav).unwrap();
    path
}

/// Samplers on tracks 0..n, two layers each, their windows side by side.
fn rig(tag: &str, n: usize) -> (App, egui::Context) {
    let mut app = headless_app(tag);
    clear_canvas(&mut app);
    (app.show_rack, app.show_mixer, app.show_master) = (false, false, false);
    app.sample_rate = 48_000; // no audio thread: only the bookkeeping runs
    let ctx = egui::Context::default();
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    let files = [sample(tag, "low.wav"), sample(tag, "high.wav")];
    for t in 0..n {
        app.set_track_synth_stem(t, "sampler");
        assert!(app.track_synth_inst[t].is_some(), "{}", app.status);
        app.sampler_maps[t] = Some(crate::config::SamplerMapSave::default());
        app.sampler_map_files_dropped(t, &files);
        app.open_synth_window(t);
        frames(&mut app, &ctx, 3);
        place(&mut app, &ctx, t, [5.0 + t as f32 * 715.0, 40.0, 705.0, 800.0]);
    }
    assert!((0..n).all(|t| roots(&app, t) == [48, 55]), "two layers each");
    (app, ctx)
}

fn index(app: &App, t: usize) -> usize {
    win_slot(app, &DynKind::Synth(t).key()).unwrap_or_else(|| panic!("no window for track {t}"))
}

fn place(app: &mut App, ctx: &egui::Context, t: usize, r: [f32; 4]) {
    let i = index(app, t);
    // Twice: the first move is still limited by the old, wider size.
    for _ in 0..2 {
        *win_rect_mut(app, i) = r;
        app.request_float_rect(i, r);
        frames(app, ctx, 3);
    }
    assert!((rect(app, t).min - egui::pos2(r[0], r[1])).length() < 2.0, "{:?}", rect(app, t));
}

fn dock(app: &mut App, ctx: &egui::Context, t: usize) {
    let i = index(app, t);
    dock_last(app, i);
    frames(app, ctx, 4);
    assert!(is_docked(app, i));
}

fn rect(app: &App, t: usize) -> egui::Rect {
    let i = index(app, t);
    let [x, y, w, h] = if is_docked(app, i) { app.dock_rects[i] } else { win_rect(app, i) };
    egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h))
}

fn map(app: &App, t: usize) -> &sampler_windows::SmapEdit {
    &app.synth_window(t).unwrap_or_else(|| panic!("no window for track {t}")).map
}

fn sels(app: &App) -> [Option<usize>; 2] {
    [app.smap_sel(0), app.smap_sel(1)]
}

fn roots(app: &App, t: usize) -> Vec<u8> {
    app.sampler_maps[t].as_ref().unwrap().slots.iter().map(|s| s.root).collect()
}

/// A point on `note` of the key strip of track `t`.
fn key(app: &App, t: usize, note: u8) -> egui::Pos2 {
    let (kx, ky, ..) = map(app, t).probe.expect("key map painted");
    let at = egui::pos2(smap_note_center(kx, note), ky + SMAP_KEY_H - 4.0);
    assert!(rect(app, t).contains(at), "key {note} of track {t} is out of view: {at:?}");
    at
}

/// A spot of lane `i` without a layer block.
fn lane(app: &App, ctx: &egui::Context, t: usize, i: usize) -> egui::Pos2 {
    let (_, _, lx, ly, _) = map(app, t).probe.expect("key map painted");
    let pitch = SMAP_LANE_H + ctx.global_style().spacing.item_spacing.y;
    let at = egui::pos2(smap_note_center(lx, 21), ly + SMAP_LANE_H * 0.5 + pitch * i as f32);
    assert!(rect(app, t).contains(at), "lane {i} of track {t} is out of view: {at:?}");
    at
}

/// (track, note) of every preview voice the engine holds.
fn voices(app: &App) -> Vec<(usize, u8)> {
    let pool = app.backend.engine.audition_snapshot();
    let mut v: Vec<_> = pool.iter().map(|r| (r.track, r.ev[0].3)).collect();
    v.sort_unstable();
    v
}

/// The engine's id of the voice on track `t`: a key struck again gets a new one.
fn voice_id(app: &App, t: usize) -> u64 {
    app.backend.engine.audition_snapshot().iter().find(|r| r.track == t).expect("a voice").vid
}

/// Where `text` is painted inside the window of track `t`.
fn text_in(app: &mut App, ctx: &egui::Context, t: usize, text: &str) -> egui::Pos2 {
    let window = rect(app, t);
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
        time: Some(test_time()),
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| app.ui_root(ui));
    out.textures_delta.clear();
    let found = out.shapes.iter().rev().find_map(|c| match &c.shape {
        egui::Shape::Text(s) if s.galley.text().trim() == text => {
            Some(s.galley.rect.translate(s.pos.to_vec2()).center()).filter(|p| window.contains(*p))
        }
        _ => None,
    });
    found.unwrap_or_else(|| panic!("track {t}: no {text:?} in {window:?}"))
}

fn click_text(app: &mut App, ctx: &egui::Context, t: usize, text: &str) {
    let at = text_in(app, ctx, t, text);
    click(app, ctx, at);
}

fn type_in(app: &mut App, ctx: &egui::Context, t: usize, hint: &str, text: &str) {
    click_text(app, ctx, t, hint);
    frame_keys(app, ctx, vec![egui::Event::Text(text.into())]);
    frames(app, ctx, 2);
}

#[test]
fn v2660_selecting_a_slot_leaves_the_other_samplers_alone() {
    let (mut app, ctx) = rig("v2660sel", 2);
    let (a1, b0) = (lane(&app, &ctx, 0, 1), lane(&app, &ctx, 1, 0));
    click(&mut app, &ctx, a1);
    assert_eq!(sels(&app), [Some(1), None]);
    click(&mut app, &ctx, b0);
    assert_eq!(sels(&app), [Some(1), Some(0)]);
    // A key click moves the selected layer of its own map only.
    let at = key(&app, 1, 14);
    click(&mut app, &ctx, at);
    assert_eq!((roots(&app, 0), roots(&app, 1)), (vec![48, 55], vec![14, 55]));
    let at = key(&app, 0, 16);
    click(&mut app, &ctx, at);
    assert_eq!((roots(&app, 0), roots(&app, 1)), (vec![48, 16], vec![14, 55]));

    // Escape and Delete act on the map under the pointer.
    frame_keys(&mut app, &ctx, vec![moved(b0)]);
    tap(&mut app, &ctx, egui::Key::Escape);
    assert_eq!(sels(&app), [Some(1), None], "{}", app.status);
    tap(&mut app, &ctx, egui::Key::Delete);
    assert_eq!((roots(&app, 0).len(), roots(&app, 1).len()), (2, 2), "nothing is selected here");
    click(&mut app, &ctx, b0);
    tap(&mut app, &ctx, egui::Key::Delete);
    assert_eq!((roots(&app, 0), roots(&app, 1)), (vec![48, 16], vec![55]), "{}", app.status);
    assert_eq!(sels(&app), [Some(1), None]);

    // So do "+ add sample" and a preset.
    click_text(&mut app, &ctx, 1, "+ add sample");
    assert_eq!(sels(&app), [Some(1), Some(1)], "{}", app.status);
    app.sampler_preset_save(1, "two");
    app.sampler_preset_load(1, "two");
    assert_eq!(sels(&app), [Some(1), None], "{}", app.status);

    // The window shows another synth, then a sampler again: a new map.
    app.set_track_synth_stem(0, "piano");
    frames(&mut app, &ctx, 2);
    app.set_track_synth_stem(0, "sampler");
    frames(&mut app, &ctx, 2);
    assert_eq!(sels(&app), [None, None]);
}

#[test]
fn v2660_name_boxes_belong_to_one_sampler() {
    let (mut app, ctx) = rig("v2660names", 2);
    let names = |app: &App| [0, 1].map(|t| (map(app, t).preset_name.clone(), map(app, t).xf_name.clone()));
    let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
    type_in(&mut app, &ctx, 0, "preset name", "strings");
    type_in(&mut app, &ctx, 1, "new curve name", "bend");
    assert_eq!(names(&app), [pair("strings", ""), pair("", "bend")]);
    type_in(&mut app, &ctx, 1, "preset name", "brass");
    type_in(&mut app, &ctx, 0, "new curve name", "soft");
    assert_eq!(names(&app), [pair("strings", "soft"), pair("brass", "bend")]);

    for (t, name) in [(0, "strings"), (1, "brass")] {
        click_text(&mut app, &ctx, t, "save");
        assert_eq!(app.status, format!("sampler preset saved: {name}"));
    }
    click_text(&mut app, &ctx, 0, "save curve");
    let curves = [0, 1].map(|t| app.sampler_maps[t].as_ref().unwrap().xf_curves.len());
    assert_eq!(curves, [1, 0], "{}", app.status);
    assert_eq!(names(&app), [pair("strings", ""), pair("brass", "bend")]);
    // A save by an MCP client types nothing into the box.
    app.mcp05_sampler_preset_save(0, "outside");
    assert_eq!(names(&app)[0].0, "strings");
}

/// A file from the file manager, as the window system delivers it.
#[derive(Debug)]
struct Dropped(PathBuf);

impl egui::DroppedFile for Dropped {
    fn path(&self) -> &std::path::Path {
        &self.0
    }
    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}

#[test]
fn v2660_a_dropped_file_joins_the_sampler_under_the_pointer() {
    let tag = "v2660drop";
    let (mut app, ctx) = rig(tag, 2);
    let drop_on = |app: &mut App, name: &str, at: egui::Pos2| {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 853.0))),
            events: vec![moved(at)],
            dropped_files: vec![Arc::new(Dropped(sample(tag, name)))],
            time: Some(test_time()),
            ..Default::default()
        };
        ctx.run_ui(raw, |ui| app.ui_root(ui)).textures_delta.clear();
        frames(app, &ctx, 2);
        [roots(app, 0).len(), roots(app, 1).len()]
    };
    let (left, right) = (rect(&app, 0).center(), rect(&app, 1).center());
    // Track 1 was opened last; the pointer decides all the same.
    assert_eq!(drop_on(&mut app, "a.wav", left), [3, 2], "{}", app.status);
    assert_eq!(drop_on(&mut app, "b.wav", right), [3, 3], "{}", app.status);
    dock(&mut app, &ctx, 0);
    place(&mut app, &ctx, 1, [5.0, 40.0, 500.0, 700.0]);
    let docked = rect(&app, 0);
    let free = egui::pos2(docked.max.x - 40.0, docked.center().y);
    assert!(!rect(&app, 1).contains(free), "a spot of the dock panel in the open");
    assert_eq!(drop_on(&mut app, "c.wav", free), [4, 3], "{}", app.status);
}

#[test]
fn v2660_a_key_in_one_sampler_does_not_cut_another() {
    let (mut app, ctx) = rig("v2660keys", 2);
    let (a, b) = (key(&app, 0, 12), key(&app, 1, 12));
    click(&mut app, &ctx, a);
    assert_eq!(voices(&app), [(0, 12)], "{}", app.status);
    // The same key of the other map while the first one rings.
    hold(&mut app, &ctx, b);
    assert_eq!(voices(&app), [(0, 12), (1, 12)], "{}", app.status);
    // Held on: the first ends in its own time, the held one does not.
    let held = voice_id(&app, 1);
    frames(&mut app, &ctx, 40);
    assert_eq!(voices(&app), [(1, 12)], "the held key outlives the other's tail");
    assert_eq!(voice_id(&app, 1), held, "it is not struck again");
    // Dragged to the next key.
    let next = key(&app, 1, 14);
    frame_keys(&mut app, &ctx, vec![moved(next)]);
    assert_eq!(voices(&app), [(1, 14)], "one note per sampler");
    release(&mut app, &ctx, next);
    frames(&mut app, &ctx, 4);
    assert_eq!(voices(&app), [(1, 14)], "it rings on for a moment");
    // A click in the first map neither extends nor cuts that.
    click(&mut app, &ctx, a);
    assert_eq!(voices(&app), [(0, 12), (1, 14)]);
    frames(&mut app, &ctx, 40);
    assert!(voices(&app).is_empty() && !app.backend.engine.audition_active());
}

#[test]
fn v2660_dragging_a_layer_keeps_the_other_samplers_note() {
    let (mut app, ctx) = rig("v2660drag", 2);
    for map in &mut app.sampler_maps[..2] {
        map.as_mut().unwrap().slots[0].root = 12;
    }
    frames(&mut app, &ctx, 2);
    let a = key(&app, 0, 16);
    click(&mut app, &ctx, a);
    let y = lane(&app, &ctx, 1, 0).y;
    let (from, to) = (egui::pos2(key(&app, 1, 12).x, y), egui::pos2(key(&app, 1, 17).x, y));
    press(&mut app, &ctx, from);
    for _ in 0..2 {
        frame_keys(&mut app, &ctx, vec![moved(to)]);
    }
    assert_eq!(voices(&app), [(0, 16), (1, 17)], "{}", app.status);
    frames(&mut app, &ctx, 40);
    assert_eq!(voices(&app), [(1, 17)]);
    release(&mut app, &ctx, to);
    assert_eq!((roots(&app, 0), roots(&app, 1)), (vec![12, 55], vec![17, 55]));
    frames(&mut app, &ctx, 40);
    assert!(voices(&app).is_empty());
}

#[test]
fn v2660_closing_a_sampler_ends_its_own_note_only() {
    let (mut app, ctx) = rig("v2660close", 2);
    let (a, b) = (key(&app, 0, 12), key(&app, 1, 17));
    let hold_b = |app: &mut App| {
        click(app, &ctx, a);
        hold(app, &ctx, b);
        assert_eq!(voices(app), [(0, 12), (1, 17)], "{}", app.status);
    };
    hold_b(&mut app);
    app.close_synth_window(0);
    frames(&mut app, &ctx, 1);
    assert_eq!(voices(&app), [(1, 17)], "the first window took its note along");
    frames(&mut app, &ctx, 40);
    assert_eq!(voices(&app), [(1, 17)], "the other key is still down");
    app.close_synth_window(1);
    frames(&mut app, &ctx, 1);
    assert!(voices(&app).is_empty(), "closed with its key down");
    release(&mut app, &ctx, b);

    // The same when the instrument goes instead of the window.
    for t in 0..2 {
        app.open_synth_window(t);
        frames(&mut app, &ctx, 3);
        place(&mut app, &ctx, t, [5.0 + t as f32 * 715.0, 40.0, 705.0, 800.0]);
    }
    hold_b(&mut app);
    app.set_track_synth_stem(1, "piano");
    frames(&mut app, &ctx, 1);
    assert_eq!(voices(&app), [(0, 12)]);
    release(&mut app, &ctx, b);
}

/// A folded dock panel paints no key map; its note must end all the same.
#[test]
fn v2660_a_folded_sampler_still_ends_its_note() {
    let (mut app, ctx) = rig("v2660fold", 2);
    dock(&mut app, &ctx, 0);
    app.smap_audition(0, 12);
    let i = index(&app, 0);
    app.dock_collapsed[i] = true;
    frames(&mut app, &ctx, 4);
    assert_eq!(voices(&app), [(0, 12)], "the tail");
    frames(&mut app, &ctx, 40);
    assert!(voices(&app).is_empty());
}

/// The piano roll and Stop take over from the key maps, as before.
#[test]
fn v2660_other_previews_replace_the_key_maps_notes() {
    let (mut app, _ctx) = rig("v2660other", 2);
    for stop in [false, true] {
        app.smap_audition(0, 12);
        app.smap_audition(1, 14);
        assert_eq!(voices(&app), [(0, 12), (1, 14)]);
        if !stop {
            app.roll_key_hold_on(60, vec![0]);
            assert_eq!(voices(&app), [(0, 60)]);
        }
        app.stop_previews();
        assert!(voices(&app).is_empty());
        assert_eq!((app.smap_note(0), app.smap_note(1)), (None, None));
    }
    // And the other way round.
    app.roll_key_hold_on(60, vec![1]);
    app.smap_audition(0, 12);
    assert_eq!((voices(&app), app.roll_hold), (vec![(0, 12)], None));
}

/// With several tracks selected a key sounds on all of them, so two maps play
/// on the same tracks. Neither may end the other's notes there.
#[test]
fn v2660_two_samplers_ring_side_by_side_on_shared_tracks() {
    for close_first in [true, false] {
        let (mut app, ctx) = rig("v2660shared", 2);
        app.select_track_plain(0);
        app.select_track_click(1, true, false);
        let (a, b) = (key(&app, 0, 12), key(&app, 1, 17));
        click(&mut app, &ctx, a);
        assert_eq!(voices(&app), [(0, 12), (1, 12)], "{}", app.status);
        hold(&mut app, &ctx, b);
        assert_eq!(voices(&app), [(0, 12), (0, 17), (1, 12), (1, 17)], "{}", app.status);
        // Another key of the same map replaces that map's notes only.
        let next = key(&app, 1, 14);
        frame_keys(&mut app, &ctx, vec![moved(next)]);
        assert_eq!(voices(&app), [(0, 12), (0, 14), (1, 12), (1, 14)]);
        app.close_synth_window(if close_first { 0 } else { 1 });
        frames(&mut app, &ctx, 1);
        let left = if close_first { 14 } else { 12 };
        assert_eq!(voices(&app), [(0, left), (1, left)], "close_first {close_first}");
        release(&mut app, &ctx, next);
        frames(&mut app, &ctx, 40);
        assert!(voices(&app).is_empty());
    }
}
