// v1590 (card t_20901644): a save with a VST3 window open holds the patch
// the user hears, also when the plugin never reported the change.
#[cfg(unix)]
use super::*;

/// The bank in a saved chunk: first field of the component state, behind the
/// 28-byte VST3 host envelope.
#[cfg(unix)]
fn bank(b64: Option<&str>) -> i32 {
    let bytes = b64.and_then(crate::config::b64_decode).expect("a state is saved");
    i32::from_le_bytes(bytes[28..32].try_into().unwrap())
}

#[cfg(unix)]
fn chain_state(row: &crate::config::ChainSave) -> Option<&str> {
    match row {
        crate::config::ChainSave::Vst { state, .. } => state.as_deref(),
        _ => panic!("plugin row expected"),
    }
}

#[cfg(unix)]
fn tick(app: &mut App, seconds: f32, done: impl Fn(&App) -> bool) -> bool {
    let end = std::time::Instant::now() + std::time::Duration::from_secs_f32(seconds);
    while std::time::Instant::now() < end {
        app.reap_vst_editors();
        app.tick_plugin_persist();
        if done(app) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    false
}

/// The fixture's bank changes behind the host's back (no parameter edit, no
/// restartComponent), like a cable drawn in Cardinal.
#[cfg(unix)]
#[test]
#[ignore = "slow-tier: loads VST3 fixture and waits for X11 editor housekeeping"]
fn v1590_save_with_the_editor_open_keeps_a_silent_patch_change() {
    use crate::vsthost::{open_pid, VstKind, VstPatch};
    if !crate::vstedit::x11_available() {
        eprintln!("skip: v1590 fixture needs X11 (use xvfb-run locally)");
        return;
    }
    let mut app = super::tests::headless_app("v1590");
    let dir = std::env::temp_dir().join("sp-uity-v1590");
    app.project_dir = dir.join("projs").display().to_string();
    // A private copy has its own globals.
    let path = dir.join("silent-vst3.so");
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/v1590/silent-vst3.so");
    std::fs::copy(fixture, &path).expect("v1590 fixture");
    let lib = std::mem::ManuallyDrop::new(unsafe { libloading::Library::new(&path) }.unwrap());
    let set_bank = unsafe { lib.get::<unsafe extern "C" fn(i32)>(b"FixtureSilentBank") }.unwrap();
    let reads = unsafe { lib.get::<unsafe extern "C" fn() -> i32>(b"FixtureStateReads") }.unwrap();

    // The same plugin as the track's instrument and in its mixer chain.
    let spec = path.display().to_string();
    app.track_synth[0] = Some(vst_synth_encode(VstKind::V3, &spec, None));
    assert!(app.rebuild_track_synth_sync(0), "synth binds: {}", app.status);
    let synth = match app.track_synth_inst[0].as_deref() {
        Some(SynthHandle::Vst(e)) => e.clone(),
        _ => panic!("hosted synth"),
    };
    let fx = open_pid(&path, VstKind::V3, None, 48_000, None, None).expect("chain slot").entry;
    app.fx_rows[0] = vec![ChainRow::Vst {
        path: spec,
        kind: VstKind::V3,
        plugin_id: None,
        name: "silent".into(),
        params: Vec::new(),
        entry: Some(fx.clone()),
        open_rx: None,
        state: None,
        program: None,
        bypass: false,
        sc_srcs: 0,
    }];
    app.open_plugin_gui_now(GuiTarget::Synth(0), &synth);
    app.open_plugin_gui_now(GuiTarget::Chain(0, 0), &fx);
    let open = |app: &App| {
        app.vst_editors.get(&0).is_some_and(|w| w.painted() && !w.is_closed())
            && app.fx_vst_editors.get(&(0, 0)).is_some_and(|w| w.painted() && !w.is_closed())
    };
    assert!(tick(&mut app, 6.0, open), "both windows open: {}", app.status);

    // Nothing is serialized while the windows idle, changed or not (v221).
    let before = unsafe { reads() };
    unsafe { set_bank(7) };
    tick(&mut app, 4.0, |_| false);
    assert_eq!(unsafe { reads() }, before, "an idle window must not serialize its state");

    app.do_save("v1590");
    assert!(app.status.starts_with("saved project"), "{}", app.status);
    assert!(!app.status.contains("last known patch"), "{}", app.status);
    let file = crate::project::project_path(&app.projects_dir(), "v1590");
    let saved = crate::project::load(&file).expect("project reads back");
    assert_eq!(bank(saved.track_synth_states[0].as_deref()), 7, "instrument patch");
    assert_eq!(bank(chain_state(&saved.tracks[0].chain[0])), 7, "mixer-chain patch");
    assert_eq!(unsafe { reads() }, before + 2, "one read per open window");
    assert!(open(&app), "saving leaves the windows open");

    // The saved patch is what a reload plays.
    let chunk = saved.track_synth_states[0].as_deref().and_then(crate::config::b64_decode).unwrap();
    let patch = VstPatch { chunk, params: Vec::new(), program: None };
    let again = open_pid(&path, VstKind::V3, None, 48_000, None, Some(&patch)).unwrap().entry;
    let rt = again.as_any().downcast_ref::<crate::vsthost::RtStageEntry>().unwrap();
    assert_eq!(rt.save_state().unwrap()[28..32], 7i32.to_le_bytes(), "reloaded instance");

    // A track template is written from the same mirrors.
    unsafe { set_bank(9) };
    app.tpl_name = "v1590".into();
    app.track_template_save(0);
    let tpl = App::track_template_store()
        .load_json::<crate::config::TrackTemplateSave>("v1590")
        .expect("template reads back");
    assert_eq!(bank(tpl.synth_state.as_deref()), 9, "template instrument");
    assert_eq!(bank(chain_state(&tpl.chain[0])), 9, "template chain");

    // A plugin that refuses keeps its last known patch, and the save says so.
    unsafe { set_bank(-1) };
    let reply = crate::mcp::testkit::structured(&mut app, "project.save", serde_json::json!({}));
    let status = reply["status"].as_str().unwrap();
    assert!(status.starts_with("MCP: saved project"), "{status}");
    assert!(status.contains("last known patch"), "{status}");
    assert!(status.contains(app.vst_editors[&0].identity()), "{status}");
    assert!(status.contains(app.fx_vst_editors[&(0, 0)].identity()), "{status}");
    let saved = crate::project::load(&file).expect("project reads back");
    assert_eq!(bank(saved.track_synth_states[0].as_deref()), 9);
    assert_eq!(bank(chain_state(&saved.tracks[0].chain[0])), 9);

    unsafe { set_bank(9) };
    app.vst_editors.clear();
    app.fx_vst_editors.clear();
}

/// The wait is bounded for all windows together, and a dropped answer (the
/// plugin threw) counts as stale at once.
#[test]
fn v1590_snapshot_wait_is_bounded_and_names_the_silent_plugins() {
    use std::sync::mpsc::channel;
    use std::time::{Duration, Instant};
    let (ok, ok_rx) = channel();
    ok.send(true).unwrap();
    let (refused, refused_rx) = channel();
    refused.send(false).unwrap();
    let threw_rx = channel().1;
    let (_busy, busy_rx) = channel();
    let (_busy2, busy2_rx) = channel();
    let (late_ok, late_ok_rx) = channel();
    late_ok.send(true).unwrap();
    let asked = vec![
        ("ok".to_string(), ok_rx),
        ("refused".to_string(), refused_rx),
        ("threw".to_string(), threw_rx),
        ("busy".to_string(), busy_rx),
        ("busy2".to_string(), busy2_rx),
        // Answered while an earlier window used up the whole wait.
        ("late".to_string(), late_ok_rx),
    ];
    let t0 = Instant::now();
    let stale = crate::vstedit::settle_snapshots(asked, Duration::from_millis(300));
    let took = t0.elapsed();
    assert_eq!(stale, ["refused", "threw", "busy", "busy2"]);
    assert!(took >= Duration::from_millis(300), "waits for a busy plugin: {took:?}");
    assert!(took < Duration::from_millis(590), "one deadline for all windows: {took:?}");
}

/// Both OS twins harvest on request, and both save paths ask first. The
/// behavior pin above needs X11; this one runs everywhere.
#[test]
fn v1590_every_patch_save_asks_the_open_windows_first() {
    let read = |f: &str| {
        std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join(f))
            .unwrap()
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n")
    };
    for twin in ["vstedit/x11.rs", "vstedit/win32.rs"] {
        let src = read(twin);
        assert_eq!(src.matches(concat!("editor.is_none_or(|e| e.", "harvest())")).count(), 1, "{twin}");
    }
    let ui = read("ui.rs");
    for (from, write) in [
        (concat!("fn do_save", "_now("), concat!("self.build", "_project(")),
        (concat!("fn track_template", "_save("), concat!("TrackTemplate", "Save \x7b")),
    ] {
        let body = &ui[ui.find(from).unwrap()..];
        let ask = body.find(concat!("self.refresh_open", "_editor_patches()")).expect(from);
        assert!(ask < body.find(write).expect(write), "{from} must refresh before it writes");
    }
}
