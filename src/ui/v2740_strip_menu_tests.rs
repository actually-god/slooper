// v2740 (card t_4b242b68): a right-click anywhere on the clip row opens one
// checklist for every control in it. Only the name and "Edit sample" are fixed.

/// Every checklist row for an audio clip, and the text that control paints.
const V2740_AUDIO: [(&str, &str); 24] = [
    ("Play clip from playhead", "Play from playhead"),
    ("Gain", "gain"),
    ("Clip fade in", "clip fade in"),
    ("Clip fade out", "clip fade out"),
    ("Reset clip", "reset"),
    ("Sample fade in", "fade in"),
    ("Sample fade out", "fade out"),
    ("Reverse", "reverse"),
    ("Pitch", "pitch"),
    ("Pitch bend", "Pitch bend"),
    ("Stretch", "stretch"),
    ("Keep pitch", "keep pitch"),
    ("ADSR", "ADSR"),
    ("Curve", "curve: linear (auto)"),
    ("Auto", "env auto"),
    ("Apply to all", "apply to all"),
    ("Audition", "play"),
    ("Ping-pong", "ping-pong"),
    ("Save as new asset", "save as new asset"),
    ("Loop", "loop"),
    ("Seam curve", "seam curve \u{b7}"),
    ("Attack skip", "attack skip"),
    ("Tail cut", "tail cut"),
    ("Reset sample", "Reset sample"),
];

fn v2740_audio_app(tag: &str) -> (App, egui::Context, u32, String) {
    let (mut app, ctx, asset, key) = v1105_selected_sample(tag);
    app.sample_rate = 48_000;
    app.backend.engine.set_sample_rate(48_000);
    app.assets[asset as usize].data = vec![0.5; 480_000].into();
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    (app, ctx, asset, key)
}

fn v2740_midi_app(tag: &str) -> (App, egui::Context) {
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    clear_canvas(&mut app);
    frame(&mut app, &ctx, vec![]);
    app.sample_rate = 48_000;
    let id = app.assets.len() as u32;
    let pat = std::sync::Arc::new(crate::midipat::Pattern::new(120));
    app.assets.push(crate::assets::Asset::midi(id, "riff".into(), std::path::PathBuf::new(), pat, false));
    app.arr.insert(0, 0, Clip::new(id, 0));
    app.select_one((0, 0, 0));
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    (app, ctx)
}

const V2740_SIZE: egui::Vec2 = egui::vec2(1440.0, 853.0);

/// Text painted in full inside the clip row at `size`; the name comes first.
fn v2740_row(app: &mut App, ctx: &egui::Context, size: egui::Vec2) -> Vec<(String, egui::Rect)> {
    let name = format!("{} \u{b7} ", app.assets[app.arr.tracks[0].lanes[0].clips[0].asset as usize].name);
    let text = v1140_fade_galleys_at(app, ctx, size, vec![]);
    let ruler = app.ruler_rect.expect("ruler painted");
    let top = text.iter().find(|(s, r)| s.starts_with(&name) && r.max.y <= ruler.min.y).expect("the row's name").1;
    let mut row: Vec<_> = text.into_iter()
        .filter(|(_, r)| r.min.y >= top.min.y - 3.0 && r.max.y <= ruler.min.y && ruler.x_range().contains(r.min.x))
        .collect();
    row.sort_by_key(|(s, _)| !s.starts_with(&name));
    row
}

fn v2740_has(app: &mut App, ctx: &egui::Context, label: &str) -> bool {
    v2740_row(app, ctx, V2740_SIZE).iter().any(|(s, _)| s == label)
}

fn v2740_menu_open(ctx: &egui::Context) -> bool {
    egui::Popup::is_id_open(ctx, egui::Id::new("sample_header_tool_picker"))
}

pub(in crate::ui) fn v2740_escape(app: &mut App, ctx: &egui::Context) {
    let none = egui::Modifiers::NONE;
    frame(app, ctx, vec![key_ev(egui::Key::Escape, none), key_up(egui::Key::Escape, none)]);
    frame(app, ctx, vec![]);
    assert!(!v2740_menu_open(ctx), "Escape closes the menu");
}

/// Right-click the clip's name and tick one row of the menu.
fn v2740_tick(app: &mut App, ctx: &egui::Context, item: &str) {
    let name = v2740_row(app, ctx, V2740_SIZE)[0].1.center();
    rmb(app, ctx, name);
    frame(app, ctx, vec![]);
    assert!(v2740_menu_open(ctx), "right-click on the name");
    let row = v1140_text(app, ctx, item).center();
    click_pt(app, ctx, row);
    frame(app, ctx, vec![]);
    v2740_escape(app, ctx);
}

/// What a new start of the app shows.
fn v2740_restart() -> std::collections::BTreeSet<String> {
    let mut fresh = App::new(Backend::start());
    fresh.drain_events();
    fresh.sample_header_tools.clone()
}

#[test]
fn v2740_right_click_anywhere_on_the_row_opens_the_menu() {
    let (mut app, ctx, _, key) = v2740_audio_app("v2740-anywhere");
    app.arr.tracks[0].lanes[0].clips[0].gain = 0.7;
    for id in ["clip-fade-in", "reverse", "stretch"] {
        app.sample_header_tools.insert(id.into());
    }
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    let row = v2740_row(&mut app, &ctx, V2740_SIZE);
    let ruler = app.ruler_rect.unwrap();
    let mut spots: Vec<(String, egui::Pos2)> = row.iter().map(|(s, r)| (s.clone(), r.center())).collect();
    let gain = row.iter().find(|(s, _)| s == "gain").unwrap().1;
    spots.push(("gain rail".into(), gain.left_center() - egui::vec2(100.0, 0.0)));
    let last = row.iter().map(|(_, r)| *r).max_by(|a, b| a.max.y.total_cmp(&b.max.y)).unwrap();
    let end = row.iter().filter(|(_, r)| r.y_range().intersects(last.y_range())).map(|(_, r)| r.max.x).fold(0.0, f32::max);
    assert!(ruler.max.x - end > 40.0, "room after the last control: {end} in {ruler:?}");
    spots.push(("empty end".into(), egui::pos2(ruler.max.x - 8.0, last.center().y)));

    let clip = app.arr.tracks[0].lanes[0].clips[0];
    for (what, at) in spots {
        rmb(&mut app, &ctx, at);
        frame(&mut app, &ctx, vec![]);
        assert!(v2740_menu_open(&ctx), "{what:?} at {at:?}");
        for item in ["Gain", "Clip fade in", "Sample fade in", "Reverse"] {
            v1140_text(&mut app, &ctx, item);
        }
        let now = app.arr.tracks[0].lanes[0].clips[0];
        assert_eq!((now.gain, now.fade_in, now.fade_out), (clip.gain, clip.fade_in, clip.fade_out), "{what}");
        assert!(!app.sample_edits.contains_key(&key), "{what}: a right-click edits nothing");
        assert!(app.sample_edit_win.is_none(), "{what}");
        v2740_escape(&mut app, &ctx);
    }
    // Below the row is the ruler, not the row.
    rmb(&mut app, &ctx, egui::pos2(ruler.max.x - 8.0, ruler.center().y));
    frame(&mut app, &ctx, vec![]);
    assert!(!v2740_menu_open(&ctx));
}

#[test]
fn v2740_left_click_still_works_the_controls() {
    let (mut app, ctx, _, key) = v2740_audio_app("v2740-left");
    app.sample_header_tools.extend(["clip-fade-in", "clip-fade-out", "reverse"].map(str::to_owned));
    frame(&mut app, &ctx, vec![]);
    let at = |app: &mut App, label: &str| {
        v2740_row(app, &ctx, V2740_SIZE).into_iter().find(|(s, _)| s == label).unwrap_or_else(|| panic!("no {label}")).1
    };
    for (label, field) in [("gain", 0), ("clip fade in", 1), ("clip fade out", 2)] {
        let rail = at(&mut app, label).left_center() - egui::vec2(100.0, 0.0);
        // Leftwards: 20 px to the right would land back on 0 dB.
        v63_drag(&mut app, &ctx, rail, rail - egui::vec2(20.0, 0.0));
        let clip = app.arr.tracks[0].lanes[0].clips[0];
        assert!([clip.gain != 1.0, clip.fade_in > 0, clip.fade_out > 0][field], "{label} edits the clip");
        assert!(app.status.contains(label), "{}", app.status);
    }
    assert!(!app.sample_edits.contains_key(&key), "the clip's own controls leave the sample alone");
    let p = at(&mut app, "reverse").center();
    click_pt(&mut app, &ctx, p);
    assert!(app.sample_edits[&key].reverse);
    let p = at(&mut app, "reset").center();
    click_pt(&mut app, &ctx, p);
    let clip = app.arr.tracks[0].lanes[0].clips[0];
    assert_eq!((clip.gain, clip.fade_in, clip.fade_out), (1.0, 0, 0));
    assert!(!v2740_menu_open(&ctx));
}

#[test]
fn v2740_every_control_hides_and_shows_and_the_choice_is_saved() {
    let (mut app, ctx, _, _) = v2740_audio_app("v2740-every");
    app.arr.tracks[0].lanes[0].clips[0].gain = 0.5; // reset has something to do
    let on_at_start = ["Play clip from playhead", "Gain", "Reset clip", "Sample fade in", "Sample fade out"];
    for (item, label) in V2740_AUDIO {
        let start = on_at_start.contains(&item);
        assert_eq!(v2740_has(&mut app, &ctx, label), start, "{item} at first");
        for want in [!start, start] {
            v2740_tick(&mut app, &ctx, item);
            assert_eq!(v2740_has(&mut app, &ctx, label), want, "{item}");
            assert!(app.status.ends_with(&format!("{item} {}", if want { "shown" } else { "hidden" })), "{}", app.status);
            assert_eq!(v2740_restart(), app.sample_header_tools, "{item} after a restart");
        }
        assert!(app.sample_header_tools.is_empty(), "{item}: the defaults are not stored");
        assert!(v2740_has(&mut app, &ctx, "Edit sample"));
    }
}

#[test]
fn v2740_the_menu_brings_back_an_all_hidden_row() {
    let (mut app, ctx, _, _) = v2740_audio_app("v2740-empty");
    for item in ["Play clip from playhead", "Gain", "Reset clip", "Sample fade in", "Sample fade out"] {
        v2740_tick(&mut app, &ctx, item);
    }
    let left: Vec<String> = v2740_row(&mut app, &ctx, V2740_SIZE).into_iter().map(|(s, _)| s).collect();
    assert_eq!(left.len(), 3, "name, Edit sample and the sample caption: {left:?}");
    v2740_tick(&mut app, &ctx, "Gain");
    assert!(v2740_has(&mut app, &ctx, "gain"));
}

#[test]
fn v3480_clip_tool_disabled_without_one_audio_clip() {
    let (mut app, ctx) = v2740_midi_app("v3480-disabled");
    ctx.enable_accesskit();
    let play = "Play from playhead";
    let buttons = v1139_playback_widgets(&mut app, &ctx, play, egui::accesskit::Role::Button);
    assert_eq!(buttons.len(), 1, "MIDI strip shows the unavailable action");
    let (p, disabled, _) = buttons[0];
    assert!(disabled);
    let reason = "select one audio clip first";
    assert!(hover_until_tip(&mut app, &ctx, p, &[reason]).iter().any(|s| s == reason));
    click_pt(&mut app, &ctx, p);
    assert!(app.preview_playing.is_none());
    let id = app.assets.len() as u32;
    let curve = crate::automation::Automation::flat(crate::automation::TARGET_TRACK_VOL, 0.5, 48_000);
    app.assets.push(crate::assets::Asset::automation_asset(
        id, "vol".into(), std::path::PathBuf::new(), std::sync::Arc::new(curve), true,
    ));
    app.arr.insert(1, 0, Clip::new(id, 0));
    app.select_one((1, 0, 0));
    let buttons = v1139_playback_widgets(&mut app, &ctx, play, egui::accesskit::Role::Button);
    assert_eq!(buttons.len(), 1, "automation strip");
    assert!(buttons[0].1, "automation has no audio");
    for selection in [vec![], vec![(0, 0, 0), (1, 0, 0)]] {
        app.sel_clips = selection;
        assert!(label_center(&mut app, &ctx, play).is_none());
    }
}

/// MIDI: the clip's own fades start visible, and there are no sample tools.
#[test]
fn v2740_midi_clips_have_their_own_choices() {
    let (mut app, ctx) = v2740_midi_app("v2740-midi");
    for label in ["gain", "fade in", "fade out"] {
        assert!(v2740_has(&mut app, &ctx, label), "{label}");
    }
    let name = v2740_row(&mut app, &ctx, V2740_SIZE)[0].1.center();
    rmb(&mut app, &ctx, name);
    frame(&mut app, &ctx, vec![]);
    v1140_text(&mut app, &ctx, "Clip fade in");
    assert!(galley_centers(&mut app, &ctx, "Reverse", true).is_empty(), "no sample tools");
    v2740_escape(&mut app, &ctx);
    for (item, label) in [("Gain", "gain"), ("Clip fade in", "fade in"), ("Clip fade out", "fade out")] {
        v2740_tick(&mut app, &ctx, item);
        assert!(!v2740_has(&mut app, &ctx, label), "{item} hides");
    }
    assert_eq!(v2740_restart(), app.sample_header_tools);
    assert!(sample_header_tools::is_enabled(&app, "fade-in"), "the sample's fades keep their own choice");
    v2740_tick(&mut app, &ctx, "Clip fade in");
    assert!(v2740_has(&mut app, &ctx, "fade in"));
    assert!(!sample_header_tools::is_enabled(&app, "clip-fade-in"), "audio clips keep theirs");
}

/// Values a 0.5 dB or 5 ms step would round, and a fade past the slider's end.
#[test]
fn v2740_showing_and_hiding_never_changes_a_value_or_the_sound() {
    let (mut app, ctx, _, key) = v2740_audio_app("v2740-values");
    app.backend.engine.set_loop_vol(0, 1.0);
    app.backend.engine.set_loop_gain(0, 1.0);
    app.backend.engine.set_loop_pan(0, 0.5);
    app.se_commit(&key, SampleEdit { fade_in_ms: 12.3, ..Default::default() }, false);
    let clip = &mut app.arr.tracks[0].lanes[0].clips[0];
    (clip.gain, clip.fade_in, clip.fade_out) = (0.777, 1_001, 300_001);
    let values = |app: &App| {
        let c = app.arr.tracks[0].lanes[0].clips[0];
        (c.gain, c.fade_in, c.fade_out, app.sample_edits[&key].clone())
    };
    let before = values(&app);
    let sound = v2290_heard(&mut app);
    assert!(sound.iter().any(|s| s.abs() > 0.01), "the clip is audible");
    for item in ["Gain", "Clip fade in", "Clip fade out", "Sample fade in", "Reset clip", "Reverse", "Pitch"] {
        for _ in 0..2 {
            v2740_tick(&mut app, &ctx, item);
            assert_eq!(values(&app), before, "{item}: {}", app.status);
        }
    }
    v2740_tick(&mut app, &ctx, "Clip fade out");
    assert!(v2740_has(&mut app, &ctx, "clip fade out"));
    assert_eq!(values(&app), before, "shown past the slider's end");
    assert!(v2290_heard(&mut app) == sound, "the sound is the same");
}

/// What the versions before this one saved.
#[test]
fn v2740_tools_already_turned_on_stay_on() {
    let _ = v1105_selected_sample("v2740-old");
    for (saved, shown, hidden) in [
        (vec!["pitch", "reverse"], vec!["reverse", "pitch", "fade-in", "fade-out", "gain"], vec!["loop", "clip-fade-in"]),
        (vec!["hide:fade-in", "loop"], vec!["loop", "fade-out", "gain"], vec!["fade-in", "reverse"]),
    ] {
        let json = serde_json::json!({ "sample_header_tools": saved }).to_string();
        std::fs::write(crate::config::Config::path(), json).unwrap();
        let mut app = App::new(Backend::start());
        app.drain_events();
        for (ids, on) in [(shown, true), (hidden, false)] {
            for id in ids {
                assert_eq!(sample_header_tools::is_enabled(&app, id), on, "{id} with {saved:?}");
            }
        }
        app.save_config();
        assert_eq!(crate::config::Config::load().sample_header_tools, saved);
    }
}

#[test]
fn v2740_every_control_follows_edit_sample_and_wraps_in_full() {
    let (mut app, ctx, _, _) = v2740_audio_app("v2740-wrap");
    app.arr.tracks[0].lanes[0].clips[0].gain = 0.5;
    for i in 0..win_count(&app) {
        set_visible(&mut app, i, i == 3); // the docked mixer narrows the row
    }
    // v3020: at its own default width, not the one it shared with MASTER OUT.
    app.dock_thick = Default::default();
    app.side_wins.mixer[2] = def_w(3);
    for (item, label) in V2740_AUDIO {
        if !v2740_has(&mut app, &ctx, label) {
            v2740_tick(&mut app, &ctx, item);
        }
    }
    let after = |a: egui::Rect, b: egui::Rect| {
        if a.y_range().intersects(b.y_range()) { b.min.x >= a.max.x } else { b.min.y >= a.max.y }
    };
    for size in [egui::vec2(2200.0, 1200.0), egui::vec2(1440.0, 1200.0), egui::vec2(780.0, 1200.0)] {
        for _ in 0..3 {
            v2740_row(&mut app, &ctx, size);
        }
        let row = v2740_row(&mut app, &ctx, size);
        let edit = row.iter().find(|(s, _)| s == "Edit sample").expect("Edit sample").1;
        assert!(after(row[0].1, edit), "{size:?}: Edit sample follows the name");
        for (item, label) in V2740_AUDIO {
            let hits: Vec<_> = row.iter().filter(|(s, _)| s == label).map(|(_, r)| *r).collect();
            assert_eq!(hits.len(), 1, "{size:?}: {item:?} is painted once, in full");
            assert!(after(edit, hits[0]), "{size:?}: {label:?} {:?} follows {edit:?}", hits[0]);
        }
        for (i, (a, ra)) in row.iter().enumerate() {
            for (b, rb) in &row[i + 1..] {
                assert!(!ra.shrink(0.5).intersects(rb.shrink(0.5)), "{size:?}: {a:?} {ra:?} overlaps {b:?} {rb:?}");
            }
        }
    }
}
