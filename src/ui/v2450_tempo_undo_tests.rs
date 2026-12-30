//! v2450 (card t_6e5891f6): Ctrl+Z over the bpm and beat boxes in the top bar.
//! Every pin types into the painted boxes and presses the real undo keys.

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

/// Bpm and beats of the first section.
fn tempo(app: &App) -> [u32; 2] {
    [app.bpm(), app.beats()]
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

fn saved(field: &str) -> u64 {
    let text = std::fs::read_to_string(Config::path()).unwrap();
    serde_json::from_str::<serde_json::Value>(&text).unwrap()[field].as_u64().unwrap()
}

/// `act` is one step; undo and redo carry the boxes, the grid and the config.
fn one_step(app: &mut App, ctx: &egui::Context, name: &str, act: impl FnOnce(&mut App, &egui::Context)) {
    let look = |app: &App| {
        (tempo(app), app.bar_samples(), saved("metro_bpm"), saved("metro_num"))
    };
    let boxes_agree = |app: &App| {
        let [bpm, beats] = tempo(app);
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
    for want in [[140, 7], [140, 4], [90, 4], [120, 4]] {
        undo(&mut app, &ctx);
        assert_eq!(tempo(&app), want, "{}", app.status);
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

/// The marker keeps a copy of the numbers and commits it when it loses focus.
#[test]
fn v2450_an_open_bar_one_marker_does_not_bring_the_undone_tempo_back() {
    let (mut app, ctx) = rig("v2450marker");
    type_bpm(&mut app, &ctx, "90");
    enter(&mut app, &ctx);
    let at = text_at(&mut app, &ctx, "90 4/4");
    click(&mut app, &ctx, at);
    undo(&mut app, &ctx);
    text_at(&mut app, &ctx, "time section 1 \u{b7} bar 1"); // still open
    let below = app.ruler_rect.unwrap().max.y;
    let texts = v135_frame_texts(&mut app, &ctx, vec![]);
    let field = texts.into_iter().rev().find(|(t, p)| t == "120" && p.y > below);
    click(&mut app, &ctx, field.expect("the marker's bpm field").1);
    assert!(ctx.text_edit_focused());
    enter(&mut app, &ctx);
    assert_eq!((tempo(&app), app.hist.undo_len()), ([120, 4], 0), "{}", app.status);
}

/// Tempo, clips and later sections share one order.
#[test]
fn v2450_tempo_steps_keep_their_place_among_other_edits() {
    let (mut app, ctx, _) = v377_rig("v2450order");
    seed(&mut app, &ctx);
    let look = |app: &App| {
        let later = app.tempo.sections().get(1).map(|s| (s.start_bar, s.bpm, s.num));
        (tempo(app), later, app.arr.tracks[0].lanes[0].clips[0].pos)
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
    assert_eq!(seen[5], ([90, 3], Some((2, 150, 3)), seen[2].2));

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
