//! v2450 (cards t_6e5891f6, t_dd51db8c): Ctrl+Z over the first section's tempo.
//! Every pin types into the painted boxes (or uses the real MIDI / MCP entry
//! point) and presses the real undo keys.

use super::tests::{
    frame_keys, headless_app, moved, v135_frame_texts, v197_mix, v377_combo, v377_rig,
};
use super::*;
use crate::mcp::testkit::structured;
use serde_json::json;

fn button(at: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    }
}

fn click(app: &mut App, ctx: &egui::Context, at: egui::Pos2) {
    frame_keys(app, ctx, vec![moved(at), button(at, true)]);
    frame_keys(app, ctx, vec![button(at, false)]);
    frame_keys(app, ctx, vec![]);
}

fn key(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
}

/// Click a field and replace its text key by key; the field keeps the focus.
fn type_over(app: &mut App, ctx: &egui::Context, at: egui::Pos2, text: &str) {
    click(app, ctx, at);
    frame_keys(app, ctx, vec![key(egui::Key::Home, Default::default())]);
    frame_keys(app, ctx, vec![key(egui::Key::End, egui::Modifiers::SHIFT)]);
    for c in text.chars() {
        frame_keys(app, ctx, vec![egui::Event::Text(c.to_string())]);
    }
}

fn enter(app: &mut App, ctx: &egui::Context) {
    frame_keys(app, ctx, vec![key(egui::Key::Enter, Default::default())]);
    frame_keys(app, ctx, vec![]);
}

fn undo(app: &mut App, ctx: &egui::Context) {
    v377_combo(app, ctx, egui::Key::Z, false);
}

fn redo(app: &mut App, ctx: &egui::Context) {
    v377_combo(app, ctx, egui::Key::Z, true);
}

fn seed(app: &mut App, ctx: &egui::Context) {
    app.sample_rate = 48_000;
    app.metro_bpm = "120".into();
    app.metro_num = "4".into();
    app.commit_grid_tempo();
    ctx.global_style_mut(|s| s.animation_time = 0.0);
    frame_keys(app, ctx, vec![]);
    frame_keys(app, ctx, vec![]);
}

fn rig(tag: &str) -> (App, egui::Context) {
    let (mut app, ctx) = (headless_app(tag), egui::Context::default());
    seed(&mut app, &ctx);
    assert!(app.undo_unavailable());
    (app, ctx)
}

fn type_bpm(app: &mut App, ctx: &egui::Context, text: &str) {
    let at = app.bpm_rect.expect("bpm box painted").center();
    type_over(app, ctx, at, text);
}

/// The beats box: the first number right of the bpm box in its row.
fn beats_box(app: &mut App, ctx: &egui::Context) -> egui::Pos2 {
    let bpm = app.bpm_rect.expect("bpm box painted");
    let want = app.metro_num.clone();
    v135_frame_texts(app, ctx, vec![])
        .into_iter()
        .filter(|(t, p)| *t == want && p.x > bpm.max.x && bpm.y_range().contains(p.y))
        .map(|(_, p)| p)
        .min_by(|a, b| a.x.total_cmp(&b.x))
        .expect("beats box painted")
}

/// Last painted text of exactly this wording (popovers paint last).
fn text_at(app: &mut App, ctx: &egui::Context, want: &str) -> egui::Pos2 {
    let all = v135_frame_texts(app, ctx, vec![]);
    all.into_iter().rev().find(|(t, _)| t == want).unwrap_or_else(|| panic!("{want:?} painted")).1
}

/// The open bar 1 marker's field that shows `want`.
fn marker_field(app: &mut App, ctx: &egui::Context, want: &str) -> egui::Pos2 {
    let top = text_at(app, ctx, "time section 1 \u{b7} bar 1").y;
    let bottom = text_at(app, ctx, "beat =").y;
    let mut all = v135_frame_texts(app, ctx, vec![]);
    all.retain(|(t, p)| t == want && p.y > top && p.y < bottom);
    all.last().unwrap_or_else(|| panic!("marker field {want:?}")).1
}

fn saved(field: &str) -> u64 {
    let text = std::fs::read_to_string(Config::path()).unwrap();
    serde_json::from_str::<serde_json::Value>(&text).unwrap()[field].as_u64().unwrap()
}

/// `act` is one step; undo and redo carry the boxes, the grid and the config.
fn one_step(app: &mut App, ctx: &egui::Context, name: &str, act: impl FnOnce(&mut App, &egui::Context)) {
    let look = |app: &App| {
        (app.first_tempo(), app.bar_samples(), saved("metro_bpm"), saved("metro_num"))
    };
    let boxes_agree = |app: &App| {
        let [bpm, beats, _] = app.first_tempo();
        assert_eq!((&app.metro_bpm, &app.metro_num), (&bpm.to_string(), &beats.to_string()));
    };
    let (before, n) = (look(app), app.hist.undo_len());
    act(app, ctx);
    frame_keys(app, ctx, vec![]);
    let after = look(app);
    assert_ne!(before.0, after.0, "{name}: {}", app.status);
    assert_eq!(app.hist.undo_len(), n + 1, "{name} is one step");
    undo(app, ctx);
    assert_eq!(look(app), before, "undo {name}: {}", app.status);
    assert!(app.status.starts_with("undo"), "{name}: {}", app.status);
    boxes_agree(app);
    redo(app, ctx);
    boxes_agree(app);
    assert_eq!(look(app), after, "redo {name}: {}", app.status);
}

#[test]
fn v2450_a_box_edit_is_one_step() {
    let (mut app, ctx) = rig("v2450box");
    one_step(&mut app, &ctx, "bpm, Enter", |app, ctx| {
        type_bpm(app, ctx, "90");
        enter(app, ctx);
        assert_eq!(app.bpm(), 90);
    });
    one_step(&mut app, &ctx, "bpm, click elsewhere", |app, ctx| {
        type_bpm(app, ctx, "140");
        click(app, ctx, egui::pos2(720.0, 840.0));
    });
    one_step(&mut app, &ctx, "beats", |app, ctx| {
        let at = beats_box(app, ctx);
        type_over(app, ctx, at, "7");
        enter(app, ctx);
        assert_eq!((app.bpm(), app.beats()), (140, 7));
    });
    one_step(&mut app, &ctx, "clamped bpm", |app, ctx| {
        type_bpm(app, ctx, "9");
        enter(app, ctx);
        assert_eq!(app.bpm(), 20);
    });
    for want in [[140, 7, 4], [140, 4, 4], [90, 4, 4], [120, 4, 4]] {
        undo(&mut app, &ctx);
        assert_eq!(app.first_tempo(), want, "{}", app.status);
    }
    assert!(app.undo_unavailable());
}

#[test]
fn v2450_an_edit_that_changes_nothing_is_no_step() {
    let (mut app, ctx) = rig("v2450same");
    type_bpm(&mut app, &ctx, "90");
    enter(&mut app, &ctx);
    undo(&mut app, &ctx);
    assert!(!app.redo_unavailable());
    let at = app.bpm_rect.unwrap().center();
    click(&mut app, &ctx, at);
    click(&mut app, &ctx, egui::pos2(720.0, 840.0));
    type_bpm(&mut app, &ctx, "120");
    enter(&mut app, &ctx);
    assert_eq!((app.hist.undo_len(), app.hist.redo_len()), (0, 1), "redo survives");
    redo(&mut app, &ctx);
    assert_eq!(app.bpm(), 90);
}

/// A MIDI pad or an MCP client can undo while the box still has the focus.
#[test]
fn v2450_undo_while_typing_takes_the_typing_back() {
    let (mut app, ctx) = rig("v2450mid");
    type_bpm(&mut app, &ctx, "90");
    assert!(!app.undo_unavailable(), "the undo button is live");
    app.undo_project();
    assert_eq!(app.metro_bpm, "120", "{}", app.status);
    enter(&mut app, &ctx);
    assert_eq!((app.bpm(), app.hist.undo_len(), app.hist.redo_len()), (120, 0, 1));
    app.redo_project();
    assert_eq!(app.bpm(), 90);
    // another client sets the tempo between two keys: both changes are steps
    type_bpm(&mut app, &ctx, "15");
    structured(&mut app, "transport.set", json!({"bpm": 200}));
    enter(&mut app, &ctx);
    for want in [20, 90, 120] {
        undo(&mut app, &ctx);
        assert_eq!(app.bpm(), want, "{}", app.status);
    }
}

#[test]
fn v2450_midi_and_automation_tempo_add_nothing() {
    let (mut app, ctx) = rig("v2450midi");
    app.value_binds.push(crate::config::ValueBind {
        target: crate::automation::TARGET_MASTER_TEMPO.into(),
        track: 0,
        bind: crate::midi::MidiBind { ty: 1, ch: 0, d1: 20 },
        kind: 0,
        lo: 0,
        hi: 127,
    });
    app.hist.reset(); // the binding is an undoable edit of its own
    frame_keys(&mut app, &ctx, vec![]);
    let knob = |app: &mut App, v: u8| {
        app.handle_evt(crate::audio::Evt::Midi(crate::audio::RawMidiMsg { bytes: vec![0xB0, 20, v] }));
    };
    for v in [30, 60, 90] {
        let was = app.bpm();
        knob(&mut app, v);
        frame_keys(&mut app, &ctx, vec![]);
        assert_ne!(app.bpm(), was, "the knob moves the tempo");
    }
    assert!(app.undo_unavailable(), "a knob is not an edit");

    // a tempo curve on the grid, played through real audio blocks
    let node = |t, v| crate::automation::Node { t, v, c: 0.0 };
    let curve = crate::automation::Automation {
        target: crate::automation::TARGET_MASTER_TEMPO.into(),
        len_samples: 48_000,
        nodes: vec![node(0, 60.0), node(48_000, 180.0)],
    };
    let id = app.assets.len() as u32;
    app.assets.push(Asset::automation_asset(id, "curve".into(), std::path::PathBuf::new(), Arc::new(curve), true));
    app.arr.insert(0, 0, Clip::new(id, 0));
    app.hist.reset(); // so is the clip
    frame_keys(&mut app, &ctx, vec![]);
    let mut block = crate::audio::test_synth_pump(&app.backend.engine, 512);
    let audio = app.assets.iter().map(|a| a.data.clone()).collect();
    let curves = app.assets.iter().map(|a| a.automation.clone()).collect();
    app.backend.engine.set_project(Arc::new(audio), Arc::new(app.arr.clone()), 96_000);
    app.backend.engine.set_auto_assets(Arc::new(curves));
    app.backend.engine.seek_to(0);
    app.backend.engine.set_transport(true);
    let mut seen = std::collections::BTreeSet::new();
    for _ in 0..80 {
        block(&mut Vec::new());
        frame_keys(&mut app, &ctx, vec![]);
        seen.insert(app.bpm());
    }
    assert!(seen.len() > 10, "the box follows the curve: {seen:?}");
    app.backend.engine.set_transport(false);
    frame_keys(&mut app, &ctx, vec![]);
    assert!(app.undo_unavailable(), "a curve is not an edit");

    // undoing something else leaves the knob's tempo alone
    structured(&mut app, "mixer.set", json!({"track": 0, "control": "vol", "value": 70}));
    knob(&mut app, 10);
    let live = app.bpm();
    undo(&mut app, &ctx);
    assert_eq!((app.bpm(), app.hist.undo_len()), (live, 0), "{}", app.status);

    // the knob takes over a half-typed box: its value is not the user's edit
    type_bpm(&mut app, &ctx, "90");
    knob(&mut app, 100);
    let live = app.bpm();
    assert_ne!(live, 90);
    enter(&mut app, &ctx);
    assert_eq!((app.bpm(), app.hist.undo_len()), (live, 0));
}

#[test]
fn v2450_the_ruler_marker_set_value_and_mcp_undo() {
    let (mut app, ctx) = rig("v2450seams");
    let at = text_at(&mut app, &ctx, "120 4/4");
    click(&mut app, &ctx, at);
    one_step(&mut app, &ctx, "marker bpm", |app, ctx| {
        let at = text_at(app, ctx, "120");
        type_over(app, ctx, at, "90");
        enter(app, ctx);
    });
    one_step(&mut app, &ctx, "marker beats", |app, ctx| {
        let at = marker_field(app, ctx, "4");
        type_over(app, ctx, at, "7");
        enter(app, ctx);
        assert_eq!(app.first_tempo(), [90, 7, 4]);
    });
    one_step(&mut app, &ctx, "marker beat value", |app, ctx| {
        let at = text_at(app, ctx, "1/8");
        click(app, ctx, at);
    });
    // the open marker shows the undone tempo and does not bring the old one back
    for want in [[90, 7, 4], [90, 4, 4], [120, 4, 4]] {
        undo(&mut app, &ctx);
        assert_eq!(app.first_tempo(), want, "{}", app.status);
    }
    let at = marker_field(&mut app, &ctx, "120"); // still open
    click(&mut app, &ctx, at);
    assert!(ctx.text_edit_focused());
    enter(&mut app, &ctx);
    assert_eq!((app.first_tempo(), app.hist.undo_len()), ([120, 4, 4], 0), "{}", app.status);

    click(&mut app, &ctx, egui::pos2(720.0, 840.0)); // closes the marker

    one_step(&mut app, &ctx, "set value", |app, ctx| {
        let at = app.bpm_rect.unwrap().center();
        let right = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: Default::default(),
        };
        frame_keys(app, ctx, vec![moved(at), right(true)]);
        frame_keys(app, ctx, vec![right(false)]);
        let mut texts = v135_frame_texts(app, ctx, vec![]);
        texts.retain(|(t, _)| t.starts_with("Set value"));
        click(app, ctx, texts.last().expect("menu item").1);
        assert!(app.value_dialog.is_some());
        frame_keys(app, ctx, vec![key(egui::Key::A, egui::Modifiers::COMMAND)]);
        frame_keys(app, ctx, vec![egui::Event::Text("77".into())]);
        enter(app, ctx);
        assert_eq!(app.bpm(), 77, "{}", app.status);
    });
    // v2480: a bpm set by hand also replaces the one kept from before a tempo
    // curve moved the box, or an export would still use the old one.
    one_step(&mut app, &ctx, "transport.set", |app, _| {
        app.bpm_curve = Some(95);
        structured(app, "transport.set", json!({"bpm": 100, "beats": 3}));
        assert_eq!(app.bpm_curve, None);
    });
    for (name, value) in [("metro_bpm", 110), ("metro_num", 5)] {
        one_step(&mut app, &ctx, name, |app, _| {
            app.bpm_curve = Some(95);
            structured(app, "settings.set", json!({"name": name, "value": value}));
            assert_eq!(app.bpm_curve.is_none(), name == "metro_bpm");
        });
    }
    one_step(&mut app, &ctx, "tempo.sections.set", |app, _| {
        structured(app, "tempo.sections.set", json!({"index": 0, "bpm": 60, "beats": 6, "den": 8}));
    });
    let published = |app: &App| app.backend.engine.tempo_map().map(|m| m.meter_of(0));
    assert_eq!(published(&app), Some((6, 8, 1)));
    undo(&mut app, &ctx);
    assert_eq!(published(&app), None, "the engine is back on the plain grid");
}

/// Tempo, clips and later sections share one order.
#[test]
fn v2450_tempo_steps_keep_their_place_among_other_edits() {
    let (mut app, ctx, _) = v377_rig("v2450order");
    seed(&mut app, &ctx);
    let look = |app: &App| {
        let later = app.tempo.sections().get(1).map(|s| (s.start_bar, s.bpm, s.num));
        (app.first_tempo(), later, app.arr.tracks[0].lanes[0].clips[0].pos)
    };
    let mut seen = vec![look(&app)];
    type_bpm(&mut app, &ctx, "90");
    enter(&mut app, &ctx);
    seen.push(look(&app));
    app.arr.tracks[0].lanes[0].clips[0].pos += 24_000;
    frame_keys(&mut app, &ctx, vec![]);
    seen.push(look(&app));
    let at = beats_box(&mut app, &ctx);
    type_over(&mut app, &ctx, at, "3");
    enter(&mut app, &ctx);
    seen.push(look(&app));
    app.backend.engine.seek_to(app.bar_samples() * 2);
    app.add_tempo_section();
    frame_keys(&mut app, &ctx, vec![]);
    seen.push(look(&app));
    // the playhead is in section 2, so the same box edits that one
    type_bpm(&mut app, &ctx, "150");
    enter(&mut app, &ctx);
    seen.push(look(&app));
    assert_eq!(seen[5], ([90, 3, 4], Some((2, 150, 3)), seen[2].2));

    assert_eq!(app.hist.undo_len(), 5);
    for want in seen.iter().rev().skip(1) {
        undo(&mut app, &ctx);
        assert_eq!(look(&app), *want, "{}", app.status);
    }
    for want in &seen[1..] {
        redo(&mut app, &ctx);
        assert_eq!(look(&app), *want, "{}", app.status);
    }
}

/// Pressing another control ends the box edit. The tempo is the first step and
/// the whole click or drag the second.
#[test]
fn v2450_leaving_a_box_for_another_control_makes_two_steps() {
    let (mut app, ctx) = v197_mix("v2450leave");
    seed(&mut app, &ctx);
    let fader = |app: &mut App, ctx: &egui::Context, down: f32, up: f32| {
        let at = app.mix_geom.fader[0].center();
        let (from, to) = (at + egui::vec2(0.0, down), at + egui::vec2(0.0, up));
        frame_keys(app, ctx, vec![moved(from), button(from, true)]);
        frame_keys(app, ctx, vec![moved(from + (to - from) * 0.5)]);
        frame_keys(app, ctx, vec![moved(to), button(to, false)]);
        frame_keys(app, ctx, vec![]);
        frame_keys(app, ctx, vec![]);
    };
    fader(&mut app, &ctx, 0.0, 0.0);
    let vol = app.trk_vol[0];
    for section in [0, 1] {
        if section == 1 {
            app.backend.engine.seek_to(app.bar_samples() * 2);
            app.add_tempo_section(); // now the box edits this one
        }
        let bpm = |app: &App| app.tempo_now().sections()[section].bpm;
        // a still click, a click with a shaky hand, a drag
        for (down, up) in [(20.0, 20.0), (20.0, 24.0), (0.0, -40.0)] {
            let at = format!("section {section}, {down} to {up}");
            app.hist.reset();
            frame_keys(&mut app, &ctx, vec![]);
            type_bpm(&mut app, &ctx, "90");
            fader(&mut app, &ctx, down, up);
            assert_ne!(app.trk_vol[0], vol);
            assert_eq!((bpm(&app), app.hist.undo_len()), (90, 2), "{at}: {}", app.status);
            undo(&mut app, &ctx);
            assert_eq!((bpm(&app), app.trk_vol[0]), (90, vol), "{at}: {}", app.status);
            undo(&mut app, &ctx);
            assert_eq!((bpm(&app), app.trk_vol[0], app.hist.undo_len()), (120, vol, 0), "{at}");
        }
    }
}

/// Leaving a marker field commits it, before whatever was pressed.
#[test]
fn v2450_leaving_a_marker_field_keeps_the_steps_apart() {
    let (mut app, ctx) = v197_mix("v2450mleave");
    seed(&mut app, &ctx);
    let at = text_at(&mut app, &ctx, "120 4/4");
    click(&mut app, &ctx, at);
    let at = marker_field(&mut app, &ctx, "120");
    type_over(&mut app, &ctx, at, "90");
    let at = text_at(&mut app, &ctx, "1/8");
    click(&mut app, &ctx, at);
    for want in [[90, 4, 8], [90, 4, 4], [120, 4, 4]] {
        assert_eq!(app.first_tempo(), want, "{}", app.status);
        undo(&mut app, &ctx);
    }
    assert!(app.undo_unavailable());

    let vol = app.trk_vol[0];
    let at = marker_field(&mut app, &ctx, "120");
    type_over(&mut app, &ctx, at, "90");
    let from = app.mix_geom.fader[0].center();
    let to = from - egui::vec2(0.0, 40.0);
    frame_keys(&mut app, &ctx, vec![moved(from), button(from, true)]);
    frame_keys(&mut app, &ctx, vec![moved(from + (to - from) * 0.5)]);
    frame_keys(&mut app, &ctx, vec![moved(to), button(to, false)]);
    frame_keys(&mut app, &ctx, vec![]);
    frame_keys(&mut app, &ctx, vec![]);
    assert_ne!(app.trk_vol[0], vol);
    assert_eq!((app.bpm(), app.hist.undo_len()), (90, 2), "{}", app.status);
    undo(&mut app, &ctx);
    assert_eq!((app.bpm(), app.trk_vol[0]), (90, vol), "{}", app.status);
}

/// An open marker shows the live tempo. Leaving its untouched field does not
/// bring an older one back, and what was typed wins over what moved meanwhile.
#[test]
fn v2450_an_open_marker_follows_the_live_tempo() {
    let (mut app, ctx) = rig("v2450live");
    let knob = |app: &mut App, v: f32| {
        app.apply_target_value(0, crate::automation::TARGET_MASTER_TEMPO, v);
    };
    let at = text_at(&mut app, &ctx, "120 4/4");
    click(&mut app, &ctx, at);
    knob(&mut app, 80.0);
    let at = marker_field(&mut app, &ctx, "80");
    click(&mut app, &ctx, at);
    assert!(ctx.text_edit_focused());
    knob(&mut app, 85.0);
    enter(&mut app, &ctx);
    assert_eq!((app.bpm(), app.hist.undo_len()), (85, 0), "{}", app.status);

    // beats typed, and the knob moves the bpm before Enter
    let at = marker_field(&mut app, &ctx, "4");
    type_over(&mut app, &ctx, at, "7");
    knob(&mut app, 95.0);
    enter(&mut app, &ctx);
    assert_eq!((app.first_tempo(), app.hist.undo_len()), ([95, 7, 4], 1), "{}", app.status);
    undo(&mut app, &ctx);
    assert_eq!(app.first_tempo(), [95, 4, 4], "{}", app.status);
}

/// A marker field commits its unchanged text while another control is held.
#[test]
fn v2450_an_unchanged_marker_field_does_not_split_a_drag() {
    let (mut app, ctx) = rig("v2450split");
    let vol = app.trk_vol[0];
    app.mix_edit(Bus::Track(0), Ctl::Vol, |app| app.set_trk_vol(0, 40));
    app.set_tempo_section(0, 120, 4, 4);
    app.mix_edit(Bus::Track(0), Ctl::Vol, |app| app.set_trk_vol(0, 50));
    frame_keys(&mut app, &ctx, vec![]);
    assert_eq!(app.hist.undo_len(), 1);
    undo(&mut app, &ctx);
    assert_eq!(app.trk_vol[0], vol);
}

#[test]
fn v2450_a_loaded_project_starts_without_tempo_steps() {
    let (mut app, ctx) = rig("v2450load");
    app.metro_bpm = "90".into();
    let pr = app.build_project("v2450".into());
    app.metro_bpm = "120".into();
    // half-typed, and the loaded project happens to have that very tempo
    type_bpm(&mut app, &ctx, "90");
    let dir = std::env::temp_dir().join("v2450-load-project");
    let _ = std::fs::create_dir_all(&dir);
    app.apply_load(&dir, &pr, &LoadSel::all());
    enter(&mut app, &ctx);
    assert_eq!(app.bpm(), 90, "{}", app.status);
    assert!(app.undo_unavailable() && app.redo_unavailable());
}
