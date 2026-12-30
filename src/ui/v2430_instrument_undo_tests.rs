// v2430 (card t_91169aef): Ctrl+Z reverts choosing, swapping and removing a
// track's instrument, built-in or hosted, with its settings.

use super::tests::{frame_keys, galley_at_last, headless_app, moved, v377_combo};
use super::*;
use crate::history::Place;
use crate::mcp::testkit::structured;
use crate::vsthost::{StageEntry, VstEntry, VstKind, VST_BLOCK};
use egui::Key;
use serde_json::json;
use std::time::{Duration, Instant};

type Plugin = Arc<dyn StageEntry>;

/// App with the history seeded, so instrument changes are recorded.
fn rig(tag: &str) -> (App, egui::Context) {
    let mut app = headless_app(tag);
    app.show_rack = false;
    app.vst_scanned = true; // nothing but what a test lists
    let ctx = egui::Context::default();
    frame_keys(&mut app, &ctx, vec![]);
    (app, ctx)
}

fn undo(app: &mut App, ctx: &egui::Context) {
    v377_combo(app, ctx, Key::Z, false);
}

fn redo(app: &mut App, ctx: &egui::Context) {
    v377_combo(app, ctx, Key::Z, true);
}

fn fixture(dir: &str, unix: &str, windows: &str, kind: VstKind) -> VstEntry {
    let file = if cfg!(windows) { windows } else { unix };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests").join("fixtures").join(dir).join(file);
    assert!(path.is_file(), "{}", path.display());
    VstEntry {
        path, kind, name: "Fixture".into(), vendor: String::new(),
        instrument: true, plugin_id: None, error: None,
    }
}

fn chunk_synth() -> VstEntry {
    fixture("v1890", "v1890-chunk.so", "v1890-chunk.dll", VstKind::V2)
}

fn stem(e: &VstEntry) -> String {
    vst_synth_encode(e.kind, &e.path.to_string_lossy(), e.plugin_id.as_deref())
}

/// Bind to track 1 without opening the plugin's window.
fn bind(app: &mut App, stem: &str) {
    app.set_track_synth_stem_opt(0, stem, false);
}

fn land(app: &mut App) {
    let end = Instant::now() + Duration::from_secs(60);
    while app.vst_synth_open[0].is_some() {
        assert!(Instant::now() < end, "load never landed: {}", app.status);
        app.poll_vst_opens();
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn hosted(app: &App) -> Plugin {
    app.target_entry(GuiTarget::Synth(0)).unwrap_or_else(|| panic!("no plugin on track 1: {}", app.status))
}

/// Parameters, state and program.
type Held = (Vec<f32>, Option<(Vec<u8>, Option<i32>)>);

/// Everything the plugin would hand to a copy of itself.
fn held(e: &Plugin) -> Held {
    let (values, patch) = e.live_patch();
    (values, patch.map(|p| (p.chunk, p.program)))
}

/// What a note sounds like. The first block takes over the knobs.
fn note(app: &App) -> Vec<f32> {
    let e = hosted(app);
    let mut out = vec![0.0; 4 * VST_BLOCK];
    e.process_with_midi(&[0.0; 4 * VST_BLOCK], &mut out, &[(0, [0x90, 69, 100])]);
    e.process_with_midi(&[0.0; VST_BLOCK], &mut [0.0; VST_BLOCK], &[(0, [0x80, 69, 0])]);
    out.split_off(VST_BLOCK)
}

/// Binding, saved settings and live settings of a built-in instrument.
fn built_in(app: &App) -> (Option<String>, Vec<f32>, Vec<f32>) {
    let live = match app.track_synth_inst[0].as_deref() {
        Some(SynthHandle::Script(i)) => i.values(),
        Some(_) => panic!("a plugin is live"),
        None => Vec::new(),
    };
    (app.track_synth[0].clone(), app.track_synth_params[0].clone(), live)
}

/// Track 1 plays one note; returns the app's own piano to it.
fn midi_clip(app: &mut App) {
    let mut p = Pattern::new(120);
    p.notes.push(crate::midipat::Note { ch: 0, note: 60, vel: 100, press: 0, start: 0, len: 960, bend: None });
    let id = app.mcp05_test_add_pattern_asset("n", "n.mid".into());
    app.assets[id].pattern = Some(Arc::new(p));
    app.arr.insert(0, 0, Clip::new(id as u32, 0));
    app.push_project();
}

fn pick(app: &mut App, ctx: &egui::Context, row: &str) {
    let at = galley_at_last(app, ctx, row).unwrap_or_else(|| panic!("no row {row:?}")).center();
    let button = |pressed| egui::Event::PointerButton {
        pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default(),
    };
    for ev in [vec![moved(at)], vec![moved(at), button(true)], vec![button(false)], vec![]] {
        frame_keys(app, ctx, ev);
    }
}

/// Choose, swap and remove with the mouse; each click is one step.
#[test]
fn v2430_every_picker_click_undoes_and_redoes() {
    let (mut app, ctx) = rig("v2430click");
    app.synth_pick = Some(0);
    frame_keys(&mut app, &ctx, vec![]);
    frame_keys(&mut app, &ctx, vec![]);
    let mut seen = vec![built_in(&app)];
    for (row, stem) in [("[rust]  fm", Some("fm")), ("[rust]  pad", Some("pad")), ("[rust]  piano", None)] {
        pick(&mut app, &ctx, row);
        assert_eq!(app.track_synth[0].as_deref(), stem, "{}", app.status);
        seen.push(built_in(&app));
    }
    assert_eq!(app.hist.undo_len(), 3, "one step per click");
    for _ in 0..2 {
        for (want, was) in seen.iter().rev().skip(1).zip(["pad to piano", "fm to pad", "piano to fm"]) {
            undo(&mut app, &ctx);
            assert_eq!(&built_in(&app), want, "{}", app.status);
            let line = format!("undo (Ctrl+Z) \u{b7} track 1 instrument {was}");
            assert!(app.status.starts_with(&line), "{}", app.status);
            assert_eq!(app.config_snapshot().track_synth[0], want.0, "the saved config follows");
        }
        for want in &seen[1..] {
            redo(&mut app, &ctx);
            assert_eq!(&built_in(&app), want, "{}", app.status);
        }
    }
}

/// Knob steps of both instruments keep working on their side of the swap.
#[test]
fn v2430_knob_steps_and_swaps_undo_in_time_order() {
    let (mut app, ctx) = rig("v2430order");
    let mut seen = vec![built_in(&app)];
    for (stem, knob) in [("fm", 0.1), ("pad", 0.2), ("", 0.0)] {
        bind(&mut app, stem);
        frame_keys(&mut app, &ctx, vec![]);
        seen.push(built_in(&app));
        if !stem.is_empty() {
            assert!(app.mcp05_synth_set_param(0, 0, knob));
            frame_keys(&mut app, &ctx, vec![]);
            seen.push(built_in(&app));
        }
    }
    assert_eq!(app.hist.undo_len(), 5);
    for want in seen.iter().rev().skip(1) {
        undo(&mut app, &ctx);
        assert_eq!(&built_in(&app), want, "{}", app.status);
    }
    for want in &seen[1..] {
        redo(&mut app, &ctx);
        assert_eq!(&built_in(&app), want, "{}", app.status);
    }
}

/// A piano nobody chose has settings too.
#[test]
fn v2430_the_default_piano_returns_with_its_settings() {
    let (mut app, ctx) = rig("v2430piano");
    midi_clip(&mut app);
    assert!(app.mcp05_synth_set_param(0, 0, 0.3), "the track has its own piano");
    let want = built_in(&app);
    assert_eq!((want.0.as_deref(), want.1[0], want.2[0]), (None, 0.3, 0.3));
    bind(&mut app, "fm");
    undo(&mut app, &ctx);
    assert_eq!(built_in(&app), want, "{}", app.status);
}

/// The sound comes back with the instrument, not only its numbers.
#[test]
fn v2430_the_engine_plays_the_instrument_that_undo_restored() {
    let (mut app, ctx) = rig("v2430sound");
    app.backend.engine.set_sample_rate(48_000);
    midi_clip(&mut app);
    // What the audio thread would have received (none runs here).
    let render = |app: &App| {
        let e = &app.backend.engine;
        let audio = app.assets.iter().map(|a| a.data.clone()).collect::<Vec<_>>();
        e.set_project(Arc::new(audio), Arc::new(app.arr.clone()), 48_000);
        e.set_midi_assets(Arc::new(app.assets.iter().map(|a| a.pattern.clone()).collect()));
        e.set_track_synth(0, app.track_synth_inst[0].clone());
        e.render_project().expect("render")
    };
    // Energy of the difference, relative to `a`.
    let differs = |a: &[f32], b: &[f32]| {
        let gap: f64 = a.iter().zip(b).map(|(a, b)| f64::from(a - b).powi(2)).sum();
        gap / a.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>().max(1e-9)
    };
    bind(&mut app, "fm");
    assert!(app.mcp05_synth_set_param(0, 0, 0.4));
    let fm = render(&app);
    bind(&mut app, "pad");
    let pad = render(&app);
    assert!(differs(&fm, &pad) > 0.1);
    undo(&mut app, &ctx);
    assert!(differs(&fm, &render(&app)) < 1e-4, "{}", app.status);
    redo(&mut app, &ctx);
    assert!(differs(&pad, &render(&app)) < 1e-4, "{}", app.status);
}

#[test]
fn v2430_a_hosted_instrument_returns_with_its_settings() {
    let formats = [
        fixture("v1890", "v1890-program.so", "v1890-program.dll", VstKind::V2),
        chunk_synth(),
        fixture("v1890", "v1890-patch.clap", "v1890-patch-win.clap", VstKind::Clap),
        fixture("v66", "v66-vst3.so", "v66-vst3.dll", VstKind::V3),
    ];
    for (n, file) in formats.into_iter().enumerate() {
        let what = file.path.display().to_string();
        let (mut app, ctx) = rig(&format!("v2430host{n}"));
        bind(&mut app, &stem(&file));
        land(&mut app);
        // A preset picked in the plugin's own window: the host is not told.
        let live = hosted(&app);
        match n {
            0 => {
                live.vst2_handle().unwrap().dispatch(2, 0, 2, std::ptr::null_mut(), 0.0);
            }
            1 => {
                let rt = live.as_any().downcast_ref::<crate::vsthost::RtStageEntry>().unwrap();
                assert_eq!(rt.v2_probe(9002), 1);
            }
            2 => live.load_preset_location(crate::vsthost::PRESET_KIND_PLUGIN, None, Some("2")).unwrap(),
            _ => {}
        }
        if n != 2 {
            live.set_param(0, 0.125);
        }
        // The audio thread delivers knob moves; none runs here.
        live.process(&[0.0; VST_BLOCK], &mut [0.0; VST_BLOCK]);
        let sound = (n == 1).then(|| note(&app));
        let want = held(&live);
        drop(live);

        // To a built-in instrument and back.
        bind(&mut app, "fm");
        undo(&mut app, &ctx);
        assert_eq!(app.track_synth[0].as_deref(), Some(&*stem(&file)), "{what}: {}", app.status);
        assert!(app.target_entry(GuiTarget::Synth(0)).is_none(), "{what}: loads in the background");
        land(&mut app);
        assert_eq!(held(&hosted(&app)), want, "{what}");
        assert_eq!(app.track_synth_params[0], want.0, "{what}: the saved settings agree");
        if let Some(sound) = sound {
            assert!(sound.iter().any(|v| v.abs() > 0.01));
            assert_eq!(note(&app), sound, "{what}");
        }

        // Redo and undo before the reload has landed: nothing is lost.
        redo(&mut app, &ctx);
        assert_eq!(built_in(&app).0.as_deref(), Some("fm"), "{what}: {}", app.status);
        undo(&mut app, &ctx);
        redo(&mut app, &ctx);
        undo(&mut app, &ctx);
        land(&mut app);
        assert_eq!(held(&hosted(&app)), want, "{what}: after quick steps");

        // Undoing the choice empties the track, redoing it keeps the settings.
        undo(&mut app, &ctx);
        assert_eq!(built_in(&app).0, None, "{what}: {}", app.status);
        redo(&mut app, &ctx);
        land(&mut app);
        assert_eq!(held(&hosted(&app)), want, "{what}: chosen again");
    }
}

/// One plugin for another: the program and state of one never reach the other.
#[test]
fn v2430_swapping_two_plugins_keeps_their_settings_apart() {
    let (mut app, ctx) = rig("v2430two");
    let (a, b) = (chunk_synth(), fixture("v1890", "v1890-program.so", "v1890-program.dll", VstKind::V2));
    bind(&mut app, &stem(&b));
    land(&mut app);
    let fresh = held(&hosted(&app));
    bind(&mut app, &stem(&a));
    land(&mut app);
    let e = hosted(&app);
    e.vst2_handle().unwrap().dispatch(2, 0, 1, std::ptr::null_mut(), 0.0);
    e.set_param(0, 0.75);
    e.process(&[0.0; VST_BLOCK], &mut [0.0; VST_BLOCK]);
    app.track_synth_program[0] = 1; // what the program picker leaves
    let tuned = held(&e);
    drop(e);
    bind(&mut app, &stem(&b));
    land(&mut app);
    assert_eq!(held(&hosted(&app)), fresh, "a new pick starts fresh");
    for _ in 0..2 {
        undo(&mut app, &ctx);
        land(&mut app);
        assert_eq!(held(&hosted(&app)), tuned, "{}", app.status);
        redo(&mut app, &ctx);
        land(&mut app);
        assert_eq!(held(&hosted(&app)), fresh, "{}", app.status);
    }
}

/// While the next plugin loads, or after it failed to, the old instance still
/// plays. Undo keeps that very instance: no reload, no gap.
#[test]
fn v2430_undo_during_a_load_keeps_the_playing_instance() {
    let (mut app, ctx) = rig("v2430keep");
    bind(&mut app, &stem(&chunk_synth()));
    land(&mut app);
    hosted(&app).set_param(0, 0.3);
    let playing = app.track_synth_inst[0].clone().unwrap();
    let mut gone = chunk_synth();
    gone.path = gone.path.with_file_name("not-there.so");
    for failed in [false, true] {
        bind(&mut app, &stem(&gone));
        if failed {
            land(&mut app);
        }
        assert!(app.target_entry(GuiTarget::Synth(0)).is_none(), "its knobs are not the new plugin's");
        app.toggle_synth_gui(0);
        let why = if failed { "not-there.so did not load" } else { "not-there.so is still loading" };
        assert!(app.status.ends_with(why), "the GUI button answers: {}", app.status);
        undo(&mut app, &ctx);
        assert!(app.vst_synth_open[0].is_none(), "nothing loads: {}", app.status);
        assert!(Arc::ptr_eq(app.track_synth_inst[0].as_ref().unwrap(), &playing));
        assert_eq!(app.track_synth_params[0][0], 0.3);
        assert_eq!(hosted(&app).params().get(0), 0.3);
    }
}

/// A knob step of a plugin that is still reloading waits for it.
#[test]
fn v2430_a_knob_step_waits_for_the_plugin_to_return() {
    let (mut app, ctx) = rig("v2430wait");
    bind(&mut app, &stem(&chunk_synth()));
    land(&mut app);
    let old = hosted(&app).params().get(0);
    assert!(app.mcp05_synth_set_param(0, 0, 0.8));
    hosted(&app).process(&[0.0; VST_BLOCK], &mut [0.0; VST_BLOCK]);
    bind(&mut app, "");
    undo(&mut app, &ctx);
    // Nothing polls the loader in a headless frame, so it is still loading.
    let steps = app.hist.undo_len();
    undo(&mut app, &ctx);
    assert!(app.status.contains("still loading"), "{}", app.status);
    assert_eq!(app.hist.undo_len(), steps, "the step is kept");
    land(&mut app);
    assert_eq!(hosted(&app).params().get(0), 0.8);
    undo(&mut app, &ctx);
    assert_eq!(hosted(&app).params().get(0), old, "{}", app.status);
}

/// A preset step of a swapped-out plugin works on the instance that returned.
#[test]
fn v2430_a_preset_step_survives_the_swap() {
    let (mut app, ctx) = rig("v2430preset");
    bind(&mut app, &stem(&chunk_synth()));
    land(&mut app);
    let e = hosted(&app);
    let old = held(&e);
    app.pick_preset(GuiTarget::Synth(0), &e, crate::vsthost::presets::Pick::Program(1), "program".into());
    // Test barrier only: production frames never wait for the plugin thread.
    let settle = |app: &mut App| {
        crate::vsthost::on_gui_thread(|| ()).unwrap();
        frame_keys(app, &ctx, vec![]);
    };
    settle(&mut app);
    let new = held(&e);
    assert_ne!(old, new);
    drop(e);
    bind(&mut app, "fm");
    undo(&mut app, &ctx);
    land(&mut app);
    assert_eq!(held(&hosted(&app)), new);
    undo(&mut app, &ctx);
    settle(&mut app);
    assert_eq!(held(&hosted(&app)), old, "{}", app.status);
}

/// Swapping a slow plugin never stops the UI.
#[test]
fn v2430_the_ui_never_waits_for_a_slow_plugin() {
    let (mut app, _ctx) = rig("v2430slow");
    let mut e = fixture("v270", "v270-slow.clap", "v270-slow-win.clap", VstKind::Clap);
    e.plugin_id = Some("com.slooper.fixture-slow-v270".into());
    std::env::set_var("SLOOPER_V270_DELAY_MS", "1500");
    let t0 = Instant::now();
    bind(&mut app, &stem(&e));
    for redo in [false, true, false, true] {
        app.history_step(redo);
    }
    let took = t0.elapsed();
    assert_eq!(app.track_synth[0].as_deref(), Some(&*stem(&e)));
    land(&mut app);
    std::env::remove_var("SLOOPER_V270_DELAY_MS");
    assert_eq!(hosted(&app).plugin_id(), e.plugin_id.as_deref());
    assert!(took.as_millis() < 1400, "five steps took {took:?}, one load takes 1.5 s");
}

/// Long random runs over tracks 1 and 2, with knob turns and clip edits
/// between the swaps.
#[test]
fn v2430_random_swaps_step_back_and_forth_exactly() {
    let (mut app, ctx) = rig("v2430random");
    let kick = app.rack[0].files[0].path.clone();
    let kick = app.ensure_asset(std::path::Path::new(&kick)).unwrap() as u32;
    let mut seed = 0x2430_u32;
    let mut roll = move |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as usize % n
    };
    let state = |app: &App| {
        let live = |t: usize| (app.track_synth[t].clone(), app.script_param(Place::Synth(t), 0));
        (live(0), live(1), app.arr.tracks[0].lanes[0].clips.len())
    };
    let mut seen = vec![state(&app)];
    while seen.len() < 50 {
        let t = roll(2);
        match roll(4) {
            0 => {
                app.arr.insert(0, 0, Clip::new(kick, seen.len() as u64 * 200_000));
            }
            1 if app.track_synth[t].is_some() => {
                assert!(app.mcp05_synth_set_param(t, 0, roll(100) as f32 / 100.0));
            }
            2 | 3 => {
                let stem = ["", "fm", "pad", "additive"][roll(4)];
                if app.bound_synth_stem(t) != stem {
                    app.set_track_synth_stem(t, stem);
                }
            }
            _ => {}
        }
        frame_keys(&mut app, &ctx, vec![]);
        if seen.last() != Some(&state(&app)) {
            seen.push(state(&app));
        }
        assert_eq!(app.hist.undo_len(), seen.len() - 1, "one step: {}", app.status);
    }
    for _ in 0..2 {
        for want in seen.iter().rev().skip(1) {
            undo(&mut app, &ctx);
            assert_eq!(&state(&app), want, "{}", app.status);
        }
        for want in &seen[1..] {
            redo(&mut app, &ctx);
            assert_eq!(&state(&app), want, "{}", app.status);
        }
    }
}

#[test]
fn v2430_mcp_bind_and_unbind_are_one_step_each() {
    let (mut app, ctx) = rig("v2430mcp");
    structured(&mut app, "instrument.bind", json!({"track": 0, "instrument": "fm"}));
    structured(&mut app, "instrument.bind", json!({"track": 0, "instrument": "fm"}));
    structured(&mut app, "instrument.unbind", json!({"track": 0}));
    assert_eq!(app.hist.undo_len(), 2, "binding what is bound is no step");
    undo(&mut app, &ctx);
    assert_eq!(app.track_synth[0].as_deref(), Some("fm"));
    undo(&mut app, &ctx);
    assert_eq!(app.track_synth[0], None);
}

/// Clip edits, knob turns and swaps can share one frame (MCP runs up to 16
/// calls in it). Each stays a step of its own, in order.
#[test]
fn v2430_a_swap_does_not_swallow_the_edit_before_it() {
    let (mut app, ctx) = rig("v2430frame");
    let now = |app: &App| (app.arr.tracks[0].lanes[0].clips.len(), app.track_synth[0].clone());
    midi_clip(&mut app);
    bind(&mut app, "fm");
    let place = Place::Synth(0);
    let old = app.script_param(place, 0).unwrap();
    assert!(app.apply_synth_script_native(0, 0, 0.1));
    app.record_param(place, 0, old, 0.1); // a drag under way
    bind(&mut app, "pad");
    frame_keys(&mut app, &ctx, vec![]);
    assert_eq!(app.hist.undo_len(), 4, "clip, fm, knob, pad");
    undo(&mut app, &ctx);
    assert_eq!((now(&app), app.script_param(place, 0)), ((1, Some("fm".into())), Some(0.1)));
    undo(&mut app, &ctx);
    assert_eq!((now(&app), app.script_param(place, 0)), ((1, Some("fm".into())), Some(old)));
    undo(&mut app, &ctx);
    assert_eq!(now(&app), (1, None), "{}", app.status);
    undo(&mut app, &ctx);
    assert_eq!(now(&app), (0, None), "{}", app.status);
}

/// A script deleted from the folder cannot come back; nothing else changes.
#[test]
fn v2430_undo_to_a_deleted_script_says_so_and_keeps_the_track_playing() {
    let (mut app, ctx) = rig("v2430gone");
    app.set_track_synth_stem(1, "pad");
    bind(&mut app, "fm");
    assert!(app.mcp05_synth_set_param(0, 0, 0.1));
    app.track_synth[0] = Some("not_there".into()); // as after a folder rescan
    bind(&mut app, "additive");
    let now = built_in(&app);
    undo(&mut app, &ctx);
    assert!(app.status.starts_with("cannot undo") && app.status.contains("not_there"), "{}", app.status);
    assert_eq!(built_in(&app), now);
    assert_eq!(app.hist.undo_len(), 1, "only track 2's step is left");
    undo(&mut app, &ctx);
    assert_eq!((built_in(&app), app.track_synth[1].as_deref()), (now, None));
}

/// A template changes the instrument without a step, so older ones go.
#[test]
fn v2430_a_track_template_forgets_the_instrument_steps() {
    let (mut app, ctx) = rig("v2430tpl");
    app.set_track_synth_stem(1, "pad");
    bind(&mut app, "fm");
    app.tpl_name = "v2430".into();
    app.track_template_save(0);
    bind(&mut app, "additive");
    app.track_template_apply(0, "v2430");
    frame_keys(&mut app, &ctx, vec![]);
    assert_eq!(app.hist.undo_len(), 1, "track 2 keeps its step");
    undo(&mut app, &ctx);
    assert_eq!((app.track_synth[0].as_deref(), app.track_synth[1].as_deref()), (Some("fm"), None));
}

/// The plugin's window closes with it. What only the window knew comes back.
#[cfg(unix)]
#[test]
#[ignore = "slow-tier: loads VST3 fixture and waits for X11 editor windows"]
fn v2430_the_window_closes_with_its_instrument() {
    if !crate::vstedit::x11_available() {
        eprintln!("skip: needs X11 (use xvfb-run locally)");
        return;
    }
    let (mut app, ctx) = rig("v2430win");
    let mut e = fixture("v1590", "silent-vst3.so", "silent-vst3.so", VstKind::V3);
    let path = std::env::temp_dir().join("sp-uity-v2430win").join("silent-vst3.so");
    std::fs::copy(&e.path, &path).unwrap(); // a private copy has its own globals
    e.path = path.clone();
    let lib = std::mem::ManuallyDrop::new(unsafe { libloading::Library::new(&path) }.unwrap());
    let set_bank = unsafe { lib.get::<unsafe extern "C" fn(i32)>(b"FixtureSilentBank") }.unwrap();
    bind(&mut app, &stem(&e));
    land(&mut app);
    let live = hosted(&app);
    app.open_plugin_gui_now(GuiTarget::Synth(0), &live);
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
    wait(&mut app, "open", &|a| a.vst_editors.get(&0).is_some_and(|w| w.painted() && !w.is_closed()));
    let xid = app.vst_editors[&0].xid();
    unsafe { set_bank(7) };
    bind(&mut app, "fm");
    assert!(app.vst_editors.is_empty());
    undo(&mut app, &ctx);
    wait(&mut app, "back", &|a| a.target_entry(GuiTarget::Synth(0)).is_some());
    wait(&mut app, "window gone", &|_| crate::vstedit::container_is_viewable(xid) != Some(true));
    let state = app.track_synth_state[0].as_deref().expect("a state is saved");
    assert_eq!(state[28..32], 7i32.to_le_bytes(), "the window's last harvest is saved");
    let back = hosted(&app);
    let rt = back.as_any().downcast_ref::<crate::vsthost::RtStageEntry>().unwrap();
    assert_eq!(rt.save_state().unwrap()[28..32], 7i32.to_le_bytes(), "and in the plugin");
}
