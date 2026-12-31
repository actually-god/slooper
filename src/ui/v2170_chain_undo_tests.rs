// v2170 (card t_fc061bba): Ctrl+Z reverts adding, removing, moving and muting
// an effect slot, for scripts and hosted plugins, on tracks and the master.

use super::tests::{frame_keys, galley_at_last, galley_centers, headless_app, moved, v377_combo};
use super::*;
use crate::vsthost::{StageEntry, VstEntry, VstKind};
use egui::Key;

/// App with the history seeded, so chain edits are recorded.
fn rig(tag: &str) -> (App, egui::Context) {
    let mut app = headless_app(tag);
    let ctx = egui::Context::default();
    frame_keys(&mut app, &ctx, vec![]);
    (app, ctx)
}

pub(super) fn click(app: &mut App, ctx: &egui::Context, at: egui::Pos2) {
    let button = |pressed| egui::Event::PointerButton {
        pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default(),
    };
    frame_keys(app, ctx, vec![moved(at)]);
    frame_keys(app, ctx, vec![moved(at), button(true)]);
    frame_keys(app, ctx, vec![button(false)]);
    frame_keys(app, ctx, vec![]);
}

/// Every slot of a chain: name, muted, parameters.
pub(super) fn slots(app: &App, t: usize) -> Vec<(String, bool, Vec<f32>)> {
    let rows = if t == FX_MASTER { &app.master_fx_rows } else { &app.fx_rows[t] };
    rows.iter()
        .map(|r| {
            let (ChainRow::Script { bypass, params, .. } | ChainRow::Vst { bypass, params, .. }) = r;
            (chain_row_label(r), *bypass, params.clone())
        })
        .collect()
}

pub(super) fn names(app: &App, t: usize) -> Vec<String> {
    slots(app, t).into_iter().map(|s| s.0).collect()
}

/// Mute, move, remove and add with the mouse; each click is one step.
#[test]
fn v2170_every_chain_window_click_undoes_and_redoes() {
    let (mut app, ctx) = rig("v2170click");
    app.add_fx_script(0, "chorus");
    app.add_fx_script(0, "space_echo");
    app.open_chain_window(0);
    frame_keys(&mut app, &ctx, vec![]);
    frame_keys(&mut app, &ctx, vec![]);
    let name = |app: &App, stem: &str| app.fx_registry.desc(stem).unwrap().name.clone();
    let (chorus, echo) = (name(&app, "chorus"), name(&app, "space_echo"));
    let row = |app: &mut App, n: &str| galley_at_last(app, &ctx, n).expect("row").center();
    let mut seen = vec![slots(&app, 0)];
    let steps = app.hist.undo_len();

    // The mute button is right of the name, the arrows and the x at the edge.
    let at = row(&mut app, &chorus);
    let on = (0..400).map(|dx| at.x + dx as f32).find(|&x| {
        click(&mut app, &ctx, egui::pos2(x, at.y));
        app.fx_editors.clear();
        slots(&app, 0)[0].1
    });
    assert!(on.is_some(), "no mute button on the row: {}", app.status);
    seen.push(slots(&app, 0));

    let x = galley_centers(&mut app, &ctx, "\u{d7}", true).last().expect("x button").x;
    let y = row(&mut app, &chorus).y;
    click(&mut app, &ctx, egui::pos2(x - 26.0, y));
    assert_eq!(names(&app, 0), ["space_echo", "chorus"], "{}", app.status);
    seen.push(slots(&app, 0));

    let y = row(&mut app, &echo).y;
    click(&mut app, &ctx, egui::pos2(x, y));
    assert_eq!(names(&app, 0), ["chorus"], "{}", app.status);
    seen.push(slots(&app, 0));

    let pick = row(&mut app, "+ effect");
    click(&mut app, &ctx, pick);
    let stem = app.fx_registry.pickable_stems()[0].clone();
    let item = format!("{}  ({stem})", name(&app, &stem));
    let at = row(&mut app, &item);
    click(&mut app, &ctx, at);
    assert_eq!(names(&app, 0), ["chorus".to_string(), stem], "{}", app.status);
    seen.push(slots(&app, 0));

    assert_eq!(app.hist.undo_len(), steps + 4, "one step per click");
    for (want, verb) in seen.iter().rev().skip(1).zip(["add", "remove", "move", "mute"]) {
        v377_combo(&mut app, &ctx, Key::Z, false);
        assert_eq!(&slots(&app, 0), want, "{}", app.status);
        assert!(app.status.starts_with(&format!("undo (Ctrl+Z) \u{b7} {verb} \u{201c}")), "{}", app.status);
        assert_eq!(app.fx_live[0].iter().flatten().count(), want.len(), "every slot is live again");
    }
    for want in &seen[1..] {
        v377_combo(&mut app, &ctx, Key::Z, true);
        assert_eq!(&slots(&app, 0), want, "{}", app.status);
    }
}

/// Long random runs: undo walks back through every state, redo forward again,
/// with the bindings and automation curves that name slots by number.
#[test]
fn v2170_random_chain_edits_walk_back_and_forth_exactly() {
    let mut seed = 0x2170_u32;
    let mut roll = move |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as usize % n
    };
    for t in [0, FX_MASTER] {
        let (mut app, ctx) = rig(&format!("v2170walk{t}"));
        let stems = ["chorus", "space_echo", "gater", "delay"];
        for s in &stems[..3] {
            app.add_fx_script(t, s);
        }
        if t == 0 {
            for (r, p) in [(0, 0), (1, 1), (2, 0)] {
                super::tests::v115_curve(&mut app, "v2170walk0", &format!("fx:{r}:{p}"), 0, 0);
                super::tests::v115_bind(&mut app, &format!("fx:{r}:{p}"), 0);
            }
        }
        frame_keys(&mut app, &ctx, vec![]);
        let state = |app: &App| {
            let curves: Vec<_> = app
                .assets
                .iter()
                .map(|a| a.automation.as_ref().map(|c| c.target.clone()))
                .collect();
            (slots(app, t), app.value_binds.clone(), curves)
        };
        let steps = app.hist.undo_len();
        let mut seen = vec![state(&app)];
        while seen.len() < 60 {
            let n = names(&app, t).len();
            match roll(4) {
                0 if n < 6 => app.add_fx_script(t, stems[roll(4)]),
                1 if n > 0 => app.remove_fx_row(t, roll(n)),
                2 if n > 1 => {
                    let k = roll(n);
                    app.move_fx_row(t, k, if k + 1 < n { 1 } else { -1 });
                }
                3 if n > 0 => app.toggle_fx_bypass(t, roll(n)),
                _ => continue,
            }
            frame_keys(&mut app, &ctx, vec![]);
            seen.push(state(&app));
            assert_eq!(app.hist.undo_len(), steps + seen.len() - 1, "one step: {}", app.status);
        }
        for _ in 0..2 {
            for want in seen.iter().rev().skip(1) {
                v377_combo(&mut app, &ctx, Key::Z, false);
                assert_eq!(&state(&app), want, "{}", app.status);
            }
            for want in &seen[1..] {
                v377_combo(&mut app, &ctx, Key::Z, true);
                assert_eq!(&state(&app), want, "{}", app.status);
            }
        }
        // The curve files follow: a project save re-reads them.
        for a in app.assets.iter().filter(|a| a.automation.is_some()) {
            let disk = std::fs::read_to_string(&a.path).unwrap();
            let disk = crate::automation::Automation::from_json(&disk).unwrap();
            assert_eq!(disk.target, a.automation.as_ref().unwrap().target);
        }
    }
}

#[test]
fn v2170_chain_and_clip_edits_undo_in_time_order() {
    let (mut app, ctx, _) = super::tests::v377_rig("v2170mix");
    app.add_fx_script(0, "chorus");
    frame_keys(&mut app, &ctx, vec![]);
    app.select_one((0, 0, 0));
    super::tests::v377_press(&mut app, &ctx, Key::Delete);
    app.remove_fx_row(0, 0);
    frame_keys(&mut app, &ctx, vec![]);
    let now = |app: &App| (app.arr.tracks[0].lanes[0].clips.len(), names(app, 0).len());
    assert_eq!(now(&app), (0, 0));
    for want in [(0, 1), (1, 1), (1, 0)] {
        v377_combo(&mut app, &ctx, Key::Z, false);
        assert_eq!(now(&app), want, "{}", app.status);
    }
}

/// Undoing a mute leaves knobs turned since on other slots where they are.
#[test]
fn v2170_undo_leaves_the_other_slots_knobs_alone() {
    let (mut app, ctx) = rig("v2170knob");
    app.add_fx_script(0, "chorus");
    app.add_fx_script(0, "space_echo");
    app.toggle_fx_bypass(0, 0);
    let to = app.fx_registry.desc("space_echo").unwrap().params[0].max;
    // What a MIDI knob or automation calls: no undo step of its own (v2180).
    assert!(app.apply_fx_script_native(0, 1, 0, to));
    v377_combo(&mut app, &ctx, Key::Z, false);
    assert!(!slots(&app, 0)[0].1, "unmuted: {}", app.status);
    assert_eq!(slots(&app, 0)[1].2[0], to);
}

/// `chain.pick` with a position appends and moves: one undo step.
#[test]
fn v2170_mcp_pick_into_a_position_is_one_step() {
    use crate::mcp::testkit::structured;
    use serde_json::json;
    for (t, track) in [(0, json!(0)), (FX_MASTER, json!("master"))] {
        let (mut app, ctx) = rig("v2170mcp");
        app.add_fx_script(t, "chorus");
        app.add_fx_script(t, "space_echo");
        frame_keys(&mut app, &ctx, vec![]);
        let steps = app.hist.undo_len();
        structured(&mut app, "chain.pick", json!({"track": track, "plugin": "gater", "slot": 0}));
        assert_eq!(names(&app, t), ["gater", "chorus", "space_echo"]);
        frame_keys(&mut app, &ctx, vec![]);
        assert_eq!(app.hist.undo_len(), steps + 1);
        v377_combo(&mut app, &ctx, Key::Z, false);
        assert_eq!(names(&app, t), ["chorus", "space_echo"], "{}", app.status);
        v377_combo(&mut app, &ctx, Key::Z, true);
        assert_eq!(names(&app, t), ["gater", "chorus", "space_echo"], "{}", app.status);
    }
}

/// A script that left the folder drops its slot without a history entry, so
/// older steps of that chain, which name slots by number, go too.
#[test]
fn v2170_a_vanished_script_forgets_that_chains_steps_only() {
    let (mut app, ctx) = rig("v2170prune");
    app.add_fx_script(1, "chorus");
    app.add_fx_script(0, "chorus");
    app.fx_rows[0].insert(0, ChainRow::Script {
        stem: "not_there".into(), params: Vec::new(), bypass: false,
        sc_srcs: 0, sc_duck_amount: 0.0, sc_last_amount: 0.0,
    });
    frame_keys(&mut app, &ctx, vec![]);
    assert_eq!(app.hist.undo_len(), 2);
    app.prune_dead_script_rows();
    assert_eq!((names(&app, 0).len(), app.hist.undo_len()), (1, 1));
    v377_combo(&mut app, &ctx, Key::Z, false);
    assert_eq!((names(&app, 0).len(), names(&app, 1).len()), (1, 0), "{}", app.status);
}

// ---- hosted plugins ----

fn plugin(dir: &str, unix: &str, windows: &str, kind: VstKind) -> VstEntry {
    let file = if cfg!(windows) { windows } else { unix };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests").join("fixtures").join(dir).join(file);
    assert!(path.is_file(), "{}", path.display());
    VstEntry {
        path, kind, name: "Fixture".into(), vendor: String::new(),
        instrument: false, plugin_id: None, error: None,
    }
}

pub(super) fn entry(app: &App, r: usize) -> Option<Arc<dyn StageEntry>> {
    app.target_entry(GuiTarget::Chain(0, r))
}

pub(super) fn land(app: &mut App) {
    let loading = |r: &ChainRow| matches!(r, ChainRow::Vst { open_rx: Some(_), .. });
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while app.fx_rows[0].iter().any(loading) {
        assert!(std::time::Instant::now() < end, "load never landed: {}", app.status);
        app.poll_vst_opens();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// Parameters, state and program.
type Held = (Vec<f32>, Option<(Vec<u8>, Option<i32>)>);

/// Everything the plugin would hand to a copy of itself.
fn held(e: &Arc<dyn StageEntry>) -> Held {
    let (values, patch) = e.live_patch();
    (values, patch.map(|p| (p.chunk, p.program)))
}

#[test]
fn v2170_a_removed_plugin_returns_with_its_settings() {
    let formats = [
        plugin("v1890", "v1890-program.so", "v1890-program.dll", VstKind::V2),
        plugin("v1890", "v1890-chunk.so", "v1890-chunk.dll", VstKind::V2),
        plugin("v1890", "v1890-patch.clap", "v1890-patch-win.clap", VstKind::Clap),
        plugin("v66", "v66-vst3.so", "v66-vst3.dll", VstKind::V3),
    ];
    for (n, file) in formats.into_iter().enumerate() {
        let what = file.path.display().to_string();
        let (mut app, ctx) = rig(&format!("v2170host{n}"));
        app.add_fx_script(0, "chorus");
        app.add_fx_plugin(0, &file);
        app.vst_pending_gui.clear();
        land(&mut app);
        app.add_fx_script(0, "space_echo");
        frame_keys(&mut app, &ctx, vec![]);

        // A preset picked in the plugin's own window: the host is not told.
        let live = entry(&app, 1).unwrap_or_else(|| panic!("{what}: {}", app.status));
        match n {
            0 => {
                live.vst2_handle().unwrap().dispatch(2, 0, 2, std::ptr::null_mut(), 0.0);
            }
            1 => {
                let rt = live.as_any().downcast_ref::<crate::vsthost::RtStageEntry>().unwrap();
                assert_eq!(rt.v2_probe(9002), 1);
            }
            2 => live
                .load_preset_location(crate::vsthost::PRESET_KIND_PLUGIN, None, Some("2"))
                .unwrap(),
            _ => {}
        }
        if n != 2 {
            live.set_param(0, 0.125);
        }
        // The audio thread delivers knob moves; none runs here.
        live.process(&[0.0; crate::vsthost::VST_BLOCK], &mut [0.0; crate::vsthost::VST_BLOCK]);
        let want = held(&live);
        drop(live);

        app.remove_fx_row(0, 1);
        assert_eq!(names(&app, 0), ["chorus", "space_echo"]);
        // Undo at once: the state is still being read, and nobody waits for it.
        v377_combo(&mut app, &ctx, Key::Z, false);
        assert_eq!(names(&app, 0), ["chorus", "Fixture", "space_echo"], "{what}: {}", app.status);
        assert!(entry(&app, 1).is_none(), "{what}: loads in the background");
        land(&mut app);
        let back = entry(&app, 1).unwrap_or_else(|| panic!("{what}: {}", app.status));
        assert_eq!(held(&back), want, "{what}");
        assert_eq!(slots(&app, 0)[1].2, want.0, "{what}: the row that gets saved agrees");
        drop(back);

        // Redo and undo before the reload has landed: nothing is lost.
        for redo in [true, false, true] {
            v377_combo(&mut app, &ctx, Key::Z, redo);
        }
        assert_eq!(names(&app, 0), ["chorus", "space_echo"], "{what}: {}", app.status);
        v377_combo(&mut app, &ctx, Key::Z, false);
        land(&mut app);
        assert_eq!(held(&entry(&app, 1).expect("back")), want, "{what}: after redo and undo");

        // Undoing the add takes the plugin out, redoing it keeps the settings.
        for _ in 0..2 {
            v377_combo(&mut app, &ctx, Key::Z, false);
        }
        assert_eq!(names(&app, 0), ["chorus"], "{what}: {}", app.status);
        v377_combo(&mut app, &ctx, Key::Z, true);
        land(&mut app);
        assert_eq!(held(&entry(&app, 1).expect("re-added")), want, "{what}: re-added");
    }
}

/// Removing and restoring a slow plugin never stops the UI.
#[test]
fn v2170_the_ui_never_waits_for_a_slow_plugin() {
    let (mut app, _ctx) = rig("v2170slow");
    let mut e = plugin("v270", "v270-slow.clap", "v270-slow-win.clap", VstKind::Clap);
    e.plugin_id = Some("com.slooper.fixture-slow-v270".into());
    std::env::set_var("SLOOPER_V270_DELAY_MS", "1500");
    app.add_fx_plugin(0, &e);
    app.vst_pending_gui.clear();
    let t0 = std::time::Instant::now();
    app.remove_fx_row(0, 0);
    app.undo_project();
    app.redo_project();
    app.undo_project();
    let took = t0.elapsed();
    assert!(entry(&app, 0).is_none() && names(&app, 0).len() == 1, "{}", app.status);
    land(&mut app);
    std::env::remove_var("SLOOPER_V270_DELAY_MS");
    assert!(entry(&app, 0).is_some(), "{}", app.status);
    assert!(took.as_millis() < 1400, "four chain edits took {took:?}, one load takes 1.5 s");
}

/// A window check still running when its slot goes opens nothing, neither on
/// the other copy of the plugin nor on the restored slot.
#[test]
fn v2170_a_late_window_check_does_not_open_on_another_slot() {
    let (mut app, _ctx) = rig("v2170probe");
    let e = plugin("v1890", "v1890-chunk.so", "v1890-chunk.dll", VstKind::V2);
    for _ in 0..2 {
        app.add_fx_plugin(0, &e);
    }
    app.vst_pending_gui.clear();
    land(&mut app);
    let (first, second) = (entry(&app, 0).unwrap(), entry(&app, 1).unwrap());
    let (tx0, rx0) = std::sync::mpsc::channel();
    let (_tx1, rx1) = std::sync::mpsc::channel();
    app.editor_probes.push((GuiTarget::Chain(0, 0), e.path.clone(), rx0, first));
    app.editor_probes.push((GuiTarget::Chain(0, 1), e.path.clone(), rx1, second));
    app.remove_fx_row(0, 0);
    assert_eq!(app.editor_probes[1].0, GuiTarget::Chain(0, 0), "the other copy's check follows it");
    app.undo_project();
    assert_eq!(app.editor_probes[1].0, GuiTarget::Chain(0, 1));
    tx0.send(crate::vsthost::EditorProbe::Safe).unwrap();
    app.poll_editor_probes();
    assert!(app.fx_vst_editors.is_empty(), "{}", app.status);
    assert!(app.status.contains("window checked OK"), "{}", app.status);
    land(&mut app);
}

/// Two copies of one plugin, both windows open. Removing the first closes ITS
/// window, the other one stays with its own slot, and what only the window's
/// last harvest knew comes back with undo.
#[cfg(unix)]
#[test]
#[ignore = "slow-tier: loads VST3 fixture and waits for X11 editor windows"]
fn v2170_windows_follow_their_slot_and_close_with_it() {
    if !crate::vstedit::x11_available() {
        eprintln!("skip: needs X11 (use xvfb-run locally)");
        return;
    }
    let (mut app, ctx) = rig("v2170win");
    let path = std::env::temp_dir().join("sp-uity-v2170win").join("silent-vst3.so");
    let mut e = plugin("v1590", "silent-vst3.so", "silent-vst3.so", VstKind::V3);
    std::fs::copy(&e.path, &path).unwrap(); // a private copy has its own globals
    e.path = path.clone();
    let lib = std::mem::ManuallyDrop::new(unsafe { libloading::Library::new(&path) }.unwrap());
    let set_bank = unsafe { lib.get::<unsafe extern "C" fn(i32)>(b"FixtureSilentBank") }.unwrap();
    for _ in 0..2 {
        app.add_fx_plugin(0, &e);
    }
    app.vst_pending_gui.clear();
    land(&mut app);
    for r in 0..2 {
        let live = entry(&app, r).unwrap();
        app.open_plugin_gui_now(GuiTarget::Chain(0, r), &live);
    }
    let wait = |app: &mut App, what: &str, done: &dyn Fn(&App) -> bool| {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(8);
        while !done(app) {
            assert!(std::time::Instant::now() < end, "{what}: {}", app.status);
            app.reap_vst_editors();
            app.retitle_plugin_windows();
            app.poll_vst_opens();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    };
    let up = |app: &App, r| {
        app.fx_vst_editors.get(&(0, r)).is_some_and(|w| w.painted() && !w.is_closed())
    };
    wait(&mut app, "both open", &|a| up(a, 0) && up(a, 1));
    let xid = |app: &App, r| app.fx_vst_editors[&(0, r)].xid();
    let (gone, stays) = (xid(&app, 0), xid(&app, 1));
    unsafe { set_bank(7) };

    app.move_fx_row(0, 0, 1);
    assert_eq!((xid(&app, 0), xid(&app, 1)), (stays, gone), "windows move with their slots");
    v377_combo(&mut app, &ctx, Key::Z, false);
    assert_eq!((xid(&app, 0), xid(&app, 1)), (gone, stays), "and back: {}", app.status);

    app.remove_fx_row(0, 0);
    assert_eq!((app.fx_vst_editors.len(), xid(&app, 0)), (1, stays));
    v377_combo(&mut app, &ctx, Key::Z, false);
    wait(&mut app, "slot back", &|a| entry(a, 0).is_some());
    wait(&mut app, "old window gone", &|_| {
        crate::vstedit::container_is_viewable(gone) != Some(true)
    });
    assert_eq!((app.fx_vst_editors.len(), xid(&app, 1)), (1, stays), "the other window is untouched");
    assert!(up(&app, 1));
    wait(&mut app, "title", &|a| a.fx_vst_editors[&(0, 1)].identity().ends_with("fx 2"));
    let ChainRow::Vst { state: Some(state), .. } = &app.fx_rows[0][0] else { panic!("no state") };
    assert_eq!(state[28..32], 7i32.to_le_bytes(), "the window's last harvest is in the row");
    let back = entry(&app, 0).unwrap();
    let rt = back.as_any().downcast_ref::<crate::vsthost::RtStageEntry>().unwrap();
    assert_eq!(rt.save_state().unwrap()[28..32], 7i32.to_le_bytes(), "and in the plugin");
    // The restored plugin can open its window again.
    app.open_plugin_gui_now(GuiTarget::Chain(0, 0), &back);
    wait(&mut app, "reopened", &|a| up(a, 0) && up(a, 1));
    app.fx_vst_editors.clear();
}
