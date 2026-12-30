// v2440 (card t_49425e7e): loading a track template is one step. Undo brings the
// old instrument, chain, volume, pan, gain and color back, redo loads it again.

use super::mixer_undo::Ctl;
use super::tests::{frame_keys, galley_at_last, v115_bind, v115_curve};
use super::v2170_chain_undo_pins::{click, entry, land as land_chain, names, slots};
use super::v2430_instrument_undo_pins::{
    bind, built_in, chunk_synth, fixture, held, hosted, midi_clip, redo, rig, stem, undo,
};
use super::*;
use crate::history::Bus;
use crate::mcp::testkit::structured;
use crate::vsthost::{VstKind, VST_BLOCK};
use serde_json::json;
use std::time::{Duration, Instant};

/// Everything a template replaces on track 1, from the engine where it has it.
fn setup(app: &App) -> impl PartialEq + std::fmt::Debug {
    let e = &app.backend.engine;
    let live: Vec<Option<Vec<f32>>> = app.fx_live[0]
        .iter()
        .map(|f| f.as_ref().map(|f| (0..f.editor_desc().params.len()).map(|k| f.param(k)).collect()))
        .collect();
    (
        built_in(app),
        (slots(app, 0), live),
        (app.trk_vol[0], app.trk_pan[0], app.trk_gain[0], app.trk_color[0]),
        [e.loop_vol(0), e.loop_pan(0), e.loop_gain(0)].map(f32::to_bits),
    )
}

fn mix(app: &mut App, vol: u8, pan: u8, gain: u8, color: Option<u8>) {
    app.set_trk_vol(0, vol);
    app.set_trk_pan(0, pan);
    app.set_trk_gain(0, gain);
    app.set_trk_color(0, color);
}

fn save(app: &mut App, name: &str) {
    app.tpl_name = name.into();
    app.track_template_save(0);
    assert!(app.status.starts_with("track template saved"), "{}", app.status);
}

/// Take everything off track 1 and forget how it got there.
fn clear(app: &mut App, ctx: &egui::Context) {
    while !app.fx_rows[0].is_empty() {
        app.remove_fx_row(0, 0);
    }
    bind(app, "");
    app.hist.reset();
    frame_keys(app, ctx, vec![]);
}

/// A saved template "lead": fm, two effects, its own mixer values.
fn lead(app: &mut App, ctx: &egui::Context) {
    bind(app, "fm");
    assert!(app.mcp05_synth_set_param(0, 0, 0.4));
    app.add_fx_script(0, "chorus");
    app.add_fx_script(0, "delay");
    app.toggle_fx_bypass(0, 1);
    mix(app, 90, 40, 60, Some(2));
    save(app, "lead");
    clear(app, ctx);
}

/// Another setup, with one step for each of its knobs and slots.
fn other(app: &mut App, ctx: &egui::Context) {
    bind(app, "pad");
    assert!(app.mcp05_synth_set_param(0, 0, 0.2));
    app.add_fx_script(0, "space_echo");
    let to = app.fx_registry.desc("space_echo").unwrap().params[0].max;
    assert!(app.mcp05_fx_set_param(0, 0, 0, to));
    mix(app, 110, 80, 70, Some(4));
    frame_keys(app, ctx, vec![]);
}

#[test]
fn v2440_loading_a_template_is_one_step_both_ways() {
    let (mut app, ctx) = rig("v2440click");
    lead(&mut app, &ctx);
    other(&mut app, &ctx);
    let (before, steps) = (setup(&app), app.hist.undo_len());
    assert_eq!(steps, 4, "instrument, knob, effect, knob");
    app.show_tpl = true;
    app.tpl_track = 0;
    frame_keys(&mut app, &ctx, vec![]);
    frame_keys(&mut app, &ctx, vec![]);
    for text in ["templates", "lead"] {
        let at = galley_at_last(&mut app, &ctx, text).unwrap_or_else(|| panic!("no {text:?}")).center();
        click(&mut app, &ctx, at);
    }
    frame_keys(&mut app, &ctx, vec![]);
    assert!(app.status.contains("loaded onto track 1: synth + 2 fx"), "{}", app.status);
    let after = setup(&app);
    assert_ne!(before, after);
    assert_eq!((names(&app, 0), app.track_synth[0].as_deref()), (vec!["chorus".into(), "delay".into()], Some("fm")));
    assert_eq!((app.trk_vol[0], app.trk_pan[0], app.trk_gain[0], app.trk_color[0]), (90, 40, 60, Some(2)));
    assert_eq!(app.hist.undo_len(), steps + 1, "one step");
    // The window stays open, as it does for the user.
    for _ in 0..2 {
        undo(&mut app, &ctx);
        assert_eq!(setup(&app), before, "{}", app.status);
        let line = "undo (Ctrl+Z) \u{b7} track 1 template \u{201c}lead\u{201d} \u{b7} ";
        assert!(app.status.starts_with(line), "{}", app.status);
        let saved = app.config_snapshot();
        assert_eq!((saved.track_synth[0].as_deref(), saved.trk_color[0]), (Some("pad"), Some(4)));
        redo(&mut app, &ctx);
        assert_eq!(setup(&app), after, "{}", app.status);
    }
    // The steps from before the load still work, and so do the newer ones.
    for _ in 0..steps + 1 {
        undo(&mut app, &ctx);
        assert!(app.status.starts_with("undo"), "{}", app.status);
    }
    assert_eq!((built_in(&app).0, names(&app, 0).len(), app.hist.undo_len()), (None, 0, 0));
    for _ in 0..steps {
        redo(&mut app, &ctx);
    }
    assert_eq!(setup(&app), before, "{}", app.status);
    redo(&mut app, &ctx);
    assert_eq!(setup(&app), after, "{}", app.status);
}

/// The window that stays open after a load lets undo through, but no other key,
/// and not while a second dialog is open or its name box has the keyboard.
#[test]
fn v2440_undo_works_while_the_template_window_is_open() {
    let (mut app, ctx) = rig("v2440open");
    lead(&mut app, &ctx);
    midi_clip(&mut app);
    app.track_template_apply(0, "lead");
    app.select_one((0, 0, 0));
    app.show_tpl = true;
    frame_keys(&mut app, &ctx, vec![]);
    super::tests::v377_press(&mut app, &ctx, egui::Key::Delete);
    assert_eq!(app.arr.tracks[0].lanes[0].clips.len(), 1, "Delete stays behind the window");
    app.show_export = true;
    undo(&mut app, &ctx);
    assert_eq!(names(&app, 0).len(), 2, "the export window is asking");
    app.show_export = false;
    app.midi_learning_slot = Some(0);
    undo(&mut app, &ctx);
    assert_eq!(names(&app, 0).len(), 2, "a MIDI cell is listening");
    app.midi_learning_slot = None;
    app.tpl_name = "lead".into();
    frame_keys(&mut app, &ctx, vec![]);
    let name = galley_at_last(&mut app, &ctx, "lead").expect("name box").center();
    click(&mut app, &ctx, name);
    assert!(ctx.text_edit_focused());
    undo(&mut app, &ctx);
    assert_eq!(names(&app, 0).len(), 2, "the name box has its own undo");
    ctx.memory_mut(|m| m.stop_text_input());
    undo(&mut app, &ctx);
    assert_eq!((names(&app, 0).len(), app.show_tpl), (0, true), "{}", app.status);
    redo(&mut app, &ctx);
    assert_eq!(names(&app, 0).len(), 2, "{}", app.status);
}

/// Edits in the same frame and a drag under way stay steps of their own.
#[test]
fn v2440_a_template_does_not_swallow_the_edit_before_it() {
    let (mut app, ctx) = rig("v2440frame");
    lead(&mut app, &ctx);
    midi_clip(&mut app);
    let vol = app.trk_vol[0];
    app.mix_edit(Bus::Track(0), Ctl::Vol, |app| app.set_trk_vol(0, 33));
    app.track_template_apply(0, "lead");
    app.mix_edit(Bus::Track(0), Ctl::Vol, |app| app.set_trk_vol(0, 34));
    frame_keys(&mut app, &ctx, vec![]);
    let now = |a: &App| (a.arr.tracks[0].lanes[0].clips.len(), a.trk_vol[0], names(a, 0).len());
    assert_eq!((now(&app), app.hist.undo_len()), ((1, 34, 2), 4));
    for want in [(1, 90, 2), (1, 33, 0), (0, 33, 0), (0, vol, 0)] {
        undo(&mut app, &ctx);
        assert_eq!(now(&app), want, "{}", app.status);
    }
}

/// Long random runs over every kind of change to a track, with the bindings
/// and curves that name slots by number.
#[test]
fn v2440_random_edits_around_templates_step_back_and_forth_exactly() {
    let (mut app, ctx) = rig("v2440walk");
    lead(&mut app, &ctx);
    other(&mut app, &ctx);
    save(&mut app, "other");
    app.fx_rows[0].clear();
    app.rebuild_fx(0);
    save(&mut app, "dry");
    app.track_template_apply(0, "lead");
    for (r, p) in [(0, 0), (1, 1)] {
        v115_curve(&mut app, "v2440walk", &format!("fx:{r}:{p}"), 0, 0);
        v115_bind(&mut app, &format!("fx:{r}:{p}"), 0);
    }
    app.hist.reset();
    frame_keys(&mut app, &ctx, vec![]);
    let mut seed = 0x2440_u32;
    let mut roll = move |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as usize % n
    };
    let state = |app: &App| {
        // A curve that points past the end of the chain drives nothing.
        let drives = |c: &str| (0..app.fx_rows[0].len()).any(|k| c.starts_with(&format!("fx:{k}:")));
        let curves: Vec<_> = app
            .assets
            .iter()
            .map(|a| a.automation.as_ref().map(|c| c.target.clone()).filter(|c| drives(c)))
            .collect();
        (setup(app), app.value_binds.clone(), curves)
    };
    let mut seen = vec![state(&app)];
    let mut loads = 0;
    while seen.len() < 60 {
        let n = app.fx_rows[0].len();
        match roll(8) {
            0 | 1 => {
                app.track_template_apply(0, ["lead", "other", "dry"][roll(3)]);
                loads += 1;
            }
            2 if n < 5 => app.add_fx_script(0, ["chorus", "gater", "delay"][roll(3)]),
            3 if n > 0 => app.remove_fx_row(0, roll(n)),
            4 if n > 1 => app.move_fx_row(0, 0, 1),
            5 if n > 0 => {
                let r = roll(n);
                let ChainRow::Script { stem, .. } = &app.fx_rows[0][r] else { unreachable!() };
                let to = app.fx_registry.desc(stem).unwrap().params[0].denorm(roll(100) as f32 / 100.0);
                app.mcp05_fx_set_param(0, r, 0, to);
            }
            6 => {
                let next = ["", "fm", "pad"][roll(3)];
                if app.bound_synth_stem(0) != next {
                    bind(&mut app, next);
                }
            }
            7 => {
                let v = roll(128) as u8;
                app.mix_edit(Bus::Track(0), Ctl::Pan, |app| app.set_trk_pan(0, v));
            }
            _ => continue,
        }
        frame_keys(&mut app, &ctx, vec![]);
        if app.hist.undo_len() == seen.len() {
            seen.push(state(&app));
        }
        assert_eq!(app.hist.undo_len(), seen.len() - 1, "one step: {}", app.status);
    }
    assert!(loads > 10);
    for _ in 0..2 {
        for (n, want) in seen.iter().enumerate().rev().skip(1) {
            undo(&mut app, &ctx);
            assert_eq!(&state(&app), want, "undo to {n}: {}", app.status);
        }
        for (n, want) in seen.iter().enumerate().skip(1) {
            redo(&mut app, &ctx);
            assert_eq!(&state(&app), want, "redo to {n}: {}", app.status);
        }
    }
}

fn formats() -> [crate::vsthost::VstEntry; 4] {
    [
        fixture("v1890", "v1890-program.so", "v1890-program.dll", VstKind::V2),
        chunk_synth(),
        fixture("v1890", "v1890-patch.clap", "v1890-patch-win.clap", VstKind::Clap),
        fixture("v66", "v66-vst3.so", "v66-vst3.dll", VstKind::V3),
    ]
}

fn add_plugin(app: &mut App, e: &crate::vsthost::VstEntry) {
    app.add_fx_plugin(0, &crate::vsthost::VstEntry { instrument: false, ..e.clone() });
    app.vst_pending_gui.clear();
}

/// Wait for the instrument and every slot.
fn land(app: &mut App) {
    land_chain(app);
    let end = Instant::now() + Duration::from_secs(60);
    while app.vst_synth_open[0].is_some() {
        assert!(Instant::now() < end, "load never landed: {}", app.status);
        app.poll_vst_opens();
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Turn a knob and pick a preset as the plugin's own window would.
fn tune(e: &Arc<dyn crate::vsthost::StageEntry>, format: usize, v: f32) {
    match format {
        0 => {
            e.vst2_handle().unwrap().dispatch(2, 0, 2, std::ptr::null_mut(), 0.0);
        }
        1 => {
            let rt = e.as_any().downcast_ref::<crate::vsthost::RtStageEntry>().unwrap();
            assert_eq!(rt.v2_probe(9002), 1);
        }
        2 => e.load_preset_location(crate::vsthost::PRESET_KIND_PLUGIN, None, Some("2")).unwrap(),
        _ => {}
    }
    if format != 2 {
        e.set_param(0, v);
    }
    // The audio thread delivers knob moves; none runs here.
    e.process(&[0.0; VST_BLOCK], &mut [0.0; VST_BLOCK]);
}

/// The instrument and two copies of the plugin in the chain, each with its own
/// settings, against a template with another plugin.
#[test]
fn v2440_hosted_plugins_return_with_their_settings() {
    for (n, file) in formats().into_iter().enumerate() {
        let what = file.path.display().to_string();
        let (mut app, ctx) = rig(&format!("v2440host{n}"));
        let theirs = formats().into_iter().nth((n + 1) % 4).unwrap();
        bind(&mut app, &stem(&theirs));
        add_plugin(&mut app, &theirs);
        land(&mut app);
        tune(&hosted(&app), 3, 0.4);
        tune(&entry(&app, 0).unwrap(), 3, 0.6);
        save(&mut app, "tpl");
        clear(&mut app, &ctx);
        let all = |app: &App| {
            let fx: Vec<_> = (0..app.fx_rows[0].len()).map(|r| entry(app, r).map(|e| held(&e))).collect();
            (held(&hosted(app)), fx, names(app, 0))
        };
        app.track_template_apply(0, "tpl");
        land(&mut app);
        let direct = all(&app);
        clear(&mut app, &ctx);

        bind(&mut app, &stem(&file));
        add_plugin(&mut app, &file);
        app.add_fx_script(0, "chorus");
        add_plugin(&mut app, &file);
        land(&mut app);
        tune(&hosted(&app), n, 0.125);
        tune(&entry(&app, 0).unwrap(), 3, 0.25);
        tune(&entry(&app, 2).unwrap(), n, 0.75);
        frame_keys(&mut app, &ctx, vec![]);
        let (want, steps) = (all(&app), app.hist.undo_len());

        app.track_template_apply(0, "tpl");
        frame_keys(&mut app, &ctx, vec![]);
        assert_eq!(app.hist.undo_len(), steps + 1, "{what}");
        // Undo at once: neither the template's plugins nor the settings are in.
        undo(&mut app, &ctx);
        assert!(app.status.starts_with("undo"), "{what}: {}", app.status);
        assert_eq!(names(&app, 0), want.2, "{what}");
        assert!(entry(&app, 0).is_none(), "{what}: loads in the background");
        land(&mut app);
        assert_eq!(all(&app), want, "{what}");
        assert_eq!(slots(&app, 0)[2].2, want.1[2].as_ref().unwrap().0, "{what}: the saved row agrees");

        redo(&mut app, &ctx);
        land(&mut app);
        assert_eq!(app.track_synth[0], Some(stem(&theirs)), "{what}");
        assert_eq!(all(&app), direct, "{what}: undone before it had loaded, still the template");
        tune(&hosted(&app), (n + 1) % 4, 0.5);
        let loaded = all(&app);

        // Quick steps while everything still loads lose nothing.
        for back in [true, false, true, false, true] {
            if back { undo(&mut app, &ctx) } else { redo(&mut app, &ctx) }
        }
        land(&mut app);
        assert_eq!(all(&app), want, "{what}: after quick steps");
        redo(&mut app, &ctx);
        land(&mut app);
        assert_eq!(all(&app), loaded, "{what}: redo");
        undo(&mut app, &ctx);
        land(&mut app);

        // An older step.
        undo(&mut app, &ctx);
        assert_eq!(names(&app, 0).len(), 2, "{what}: the last add undone: {}", app.status);
        redo(&mut app, &ctx);
        land(&mut app);
        assert_eq!(all(&app), want, "{what}: and redone");
    }
}

/// A knob step from before the load finds the plugin that came back.
#[test]
fn v2440_a_knob_step_works_on_the_plugin_that_returned() {
    let (mut app, ctx) = rig("v2440knob");
    lead(&mut app, &ctx);
    bind(&mut app, &stem(&chunk_synth()));
    add_plugin(&mut app, &chunk_synth());
    land(&mut app);
    let block = |e: Arc<dyn crate::vsthost::StageEntry>| e.process(&[0.0; VST_BLOCK], &mut [0.0; VST_BLOCK]);
    let old = (hosted(&app).params().get(0), entry(&app, 0).unwrap().params().get(0));
    assert!(app.mcp05_synth_set_param(0, 0, 0.8));
    assert!(app.mcp05_fx_set_param(0, 0, 0, 0.7));
    frame_keys(&mut app, &ctx, vec![]);
    block(hosted(&app));
    block(entry(&app, 0).unwrap());
    app.track_template_apply(0, "lead");
    undo(&mut app, &ctx);
    let steps = app.hist.undo_len();
    undo(&mut app, &ctx);
    assert!(app.status.contains("still loading"), "{}", app.status);
    assert_eq!(app.hist.undo_len(), steps, "the step is kept");
    land(&mut app);
    let now = |a: &App| (hosted(a).params().get(0), entry(a, 0).unwrap().params().get(0));
    assert_eq!(now(&app), (0.8, 0.7));
    while app.hist.undo_len() > steps - 2 {
        undo(&mut app, &ctx);
        assert!(app.status.starts_with("undo"), "{}", app.status);
    }
    assert_eq!(now(&app), old, "{}", app.status);
}

/// A template that names a plugin that is not there fails to load; the old
/// setup still returns, and redo tries the same settings again.
#[test]
fn v2440_undo_after_a_failed_load() {
    let (mut app, ctx) = rig("v2440fail");
    bind(&mut app, &stem(&chunk_synth()));
    add_plugin(&mut app, &chunk_synth());
    land(&mut app);
    hosted(&app).set_param(0, 0.3);
    save(&mut app, "tpl");
    let file = App::track_template_dir().join("tpl.json");
    let text = std::fs::read_to_string(&file).unwrap().replace("v1890-chunk", "not-there");
    std::fs::write(&file, text).unwrap();
    let (playing, want) = (app.track_synth_inst[0].clone().unwrap(), held(&entry(&app, 0).unwrap()));
    for _ in 0..2 {
        app.track_template_apply(0, "tpl");
        land(&mut app);
        assert!(app.target_entry(GuiTarget::Synth(0)).is_none() && entry(&app, 0).is_none());
        undo(&mut app, &ctx);
        assert!(Arc::ptr_eq(app.track_synth_inst[0].as_ref().unwrap(), &playing), "it never stopped");
        land(&mut app);
        assert_eq!(held(&entry(&app, 0).unwrap()), want, "{}", app.status);
    }
    redo(&mut app, &ctx);
    land(&mut app);
    assert!(app.track_synth[0].as_deref().unwrap().contains("not-there"), "{}", app.status);
}

/// The old plugin's file is away for a while: undo cannot load it, but its
/// settings are kept for the next try.
#[test]
fn v2440_a_failed_reload_keeps_the_settings() {
    let (mut app, ctx) = rig("v2440away");
    lead(&mut app, &ctx);
    let mut e = chunk_synth();
    let ext = e.path.extension().unwrap().to_owned();
    let path = std::env::temp_dir().join("sp-uity-v2440away").join("own").with_extension(ext);
    std::fs::copy(&e.path, &path).unwrap();
    e.path = path.clone();
    add_plugin(&mut app, &e);
    land(&mut app);
    tune(&entry(&app, 0).unwrap(), 1, 0.25);
    let want = held(&entry(&app, 0).unwrap());
    app.track_template_apply(0, "lead");
    let away = path.with_file_name("away");
    std::fs::rename(&path, &away).unwrap();
    undo(&mut app, &ctx);
    land(&mut app);
    assert!(entry(&app, 0).is_none(), "{}", app.status);
    redo(&mut app, &ctx);
    std::fs::rename(&away, &path).unwrap();
    undo(&mut app, &ctx);
    land(&mut app);
    assert_eq!(held(&entry(&app, 0).expect("back")), want, "{}", app.status);
}

/// Neither the load nor its undo and redo wait for a slow plugin.
#[test]
fn v2440_the_ui_never_waits_for_a_slow_plugin() {
    let (mut app, ctx) = rig("v2440slow");
    lead(&mut app, &ctx);
    let mut e = fixture("v270", "v270-slow.clap", "v270-slow-win.clap", VstKind::Clap);
    e.plugin_id = Some("com.slooper.fixture-slow-v270".into());
    std::env::set_var("SLOOPER_V270_DELAY_MS", "1500");
    bind(&mut app, &stem(&e));
    add_plugin(&mut app, &e);
    let t0 = Instant::now();
    app.track_template_apply(0, "lead");
    for redo in [false, true, false] {
        app.history_step(redo);
    }
    let took = t0.elapsed();
    assert_eq!(app.track_synth[0].as_deref(), Some(&*stem(&e)), "{}", app.status);
    land(&mut app);
    std::env::remove_var("SLOOPER_V270_DELAY_MS");
    assert!(app.target_entry(GuiTarget::Synth(0)).is_some() && entry(&app, 0).is_some(), "{}", app.status);
    assert!(took.as_millis() < 1400, "four steps took {took:?}, one load takes 1.5 s");
}

/// A piano nobody chose keeps its knobs in a template, and redo agrees.
#[test]
fn v2440_the_default_piano_loads_with_its_settings() {
    let (mut app, ctx) = rig("v2440piano");
    midi_clip(&mut app);
    assert!(app.mcp05_synth_set_param(0, 0, 0.3), "the track has its own piano");
    save(&mut app, "keys");
    bind(&mut app, "fm");
    app.track_template_apply(0, "keys");
    let loaded = built_in(&app);
    assert_eq!((loaded.0.as_deref(), loaded.1[0], loaded.2[0]), (None, 0.3, 0.3));
    undo(&mut app, &ctx);
    assert_eq!(app.track_synth[0].as_deref(), Some("fm"));
    redo(&mut app, &ctx);
    assert_eq!(built_in(&app), loaded, "{}", app.status);
}

/// The old instrument was deleted from the folder: everything else returns
/// and the status line says what did not.
#[test]
fn v2440_undo_says_which_part_cannot_come_back() {
    let (mut app, ctx) = rig("v2440gone");
    lead(&mut app, &ctx);
    other(&mut app, &ctx);
    let was = slots(&app, 0);
    app.track_synth[0] = Some("not_there".into()); // as after a folder rescan
    app.track_template_apply(0, "lead");
    undo(&mut app, &ctx);
    assert!(app.status.starts_with("undo") && app.status.contains("not_there"), "{}", app.status);
    assert_eq!((slots(&app, 0), app.trk_vol[0], app.trk_color[0]), (was, 110, Some(4)));
    assert_eq!(app.track_synth[0].as_deref(), Some("fm"), "the loaded one stays");
    redo(&mut app, &ctx);
    assert_eq!((names(&app, 0).len(), app.trk_vol[0]), (2, 90), "{}", app.status);
}

/// The chain window's knobs and a running window check do not end up on a slot
/// of the new chain that has the same number.
#[test]
fn v2440_views_of_the_old_chain_close() {
    let (mut app, ctx) = rig("v2440views");
    lead(&mut app, &ctx);
    add_plugin(&mut app, &chunk_synth());
    land(&mut app);
    let e = entry(&app, 0).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    app.editor_probes.push((GuiTarget::Chain(0, 0), chunk_synth().path, rx, e));
    app.params_win = Some(GuiTarget::Chain(0, 0));
    app.vst_pending_gui.push((0, 0));
    app.vst_pending_gui.push((1, 0));
    app.track_template_apply(0, "lead");
    assert!(app.params_win.is_none());
    assert_eq!(app.vst_pending_gui, [(1, 0)]);
    app.vst_pending_gui.clear();
    undo(&mut app, &ctx);
    tx.send(crate::vsthost::EditorProbe::Safe).unwrap();
    app.poll_editor_probes();
    assert!(app.fx_vst_editors.is_empty(), "{}", app.status);
    land(&mut app);
}

/// A color picked in the strip's menu or by MCP is a step too.
#[test]
fn v2440_a_track_color_undoes() {
    let (mut app, ctx) = rig("v2440color");
    structured(&mut app, "mixer.set", json!({"control": "color", "track": 0, "value": 3}));
    structured(&mut app, "mixer.set", json!({"control": "color", "track": 0, "value": 3}));
    frame_keys(&mut app, &ctx, vec![]);
    assert_eq!((app.trk_color[0], app.hist.undo_len()), (Some(3), 1));
    undo(&mut app, &ctx);
    assert_eq!(app.trk_color[0], None);
    assert!(app.status.contains("track 1 color"), "{}", app.status);
    redo(&mut app, &ctx);
    assert_eq!(app.trk_color[0], Some(3));
}

/// Both plugin windows close with their plugin; what only the chain slot's
/// window knew comes back.
#[cfg(unix)]
#[test]
#[ignore = "slow-tier: loads VST3 fixture and waits for X11 editor windows"]
fn v2440_plugin_windows_close_with_the_old_setup() {
    if !crate::vstedit::x11_available() {
        eprintln!("skip: needs X11 (use xvfb-run locally)");
        return;
    }
    let (mut app, ctx) = rig("v2440win");
    lead(&mut app, &ctx);
    let mut e = fixture("v1590", "silent-vst3.so", "silent-vst3.so", VstKind::V3);
    let path = std::env::temp_dir().join("sp-uity-v2440win").join("silent-vst3.so");
    std::fs::copy(&e.path, &path).unwrap(); // a private copy has its own globals
    e.path = path.clone();
    let lib = std::mem::ManuallyDrop::new(unsafe { libloading::Library::new(&path) }.unwrap());
    let set_bank = unsafe { lib.get::<unsafe extern "C" fn(i32)>(b"FixtureSilentBank") }.unwrap();
    add_plugin(&mut app, &e);
    land(&mut app);
    let live = entry(&app, 0).unwrap();
    app.open_plugin_gui_now(GuiTarget::Chain(0, 0), &live);
    drop(live);
    let wait = |app: &mut App, what: &str, done: &dyn Fn(&App) -> bool| {
        let end = Instant::now() + Duration::from_secs(8);
        while !done(app) {
            assert!(Instant::now() < end, "{what}: {}", app.status);
            app.reap_vst_editors();
            app.poll_vst_opens();
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    wait(&mut app, "open", &|a| a.fx_vst_editors.get(&(0, 0)).is_some_and(|w| w.painted() && !w.is_closed()));
    let xid = app.fx_vst_editors[&(0, 0)].xid();
    unsafe { set_bank(7) };
    app.track_template_apply(0, "lead");
    assert!(app.fx_vst_editors.is_empty());
    undo(&mut app, &ctx);
    wait(&mut app, "back", &|a| entry(a, 0).is_some());
    wait(&mut app, "window gone", &|_| crate::vstedit::container_is_viewable(xid) != Some(true));
    let back = entry(&app, 0).unwrap();
    let rt = back.as_any().downcast_ref::<crate::vsthost::RtStageEntry>().unwrap();
    assert_eq!(rt.save_state().unwrap()[28..32], 7i32.to_le_bytes());
}
