// v1570 (card t_73e482d2): each plugin of a multi-plugin VST3 bundle is its own
// chain slot / instrument, through picking, saving, reloading and MCP.
use super::tests::headless_app;
use super::*;
use crate::mcp::testkit::structured;
use crate::vsthost::{VstEntry, VstKind};
use serde_json::json;

/// The suite's rows as a scan lists them (fixture order: Quiet, Loud, Synth).
fn suite() -> (String, Vec<VstEntry>) {
    let file = if cfg!(windows) { "v1570-suite.dll" } else { "v1570-suite.so" };
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("v1570")
        .join(file);
    let rows = vst3_host::discovery::get_audio_classes(&path)
        .expect("v1570 fixture (scripts/porting/v66_build_fixtures.sh)")
        .into_iter()
        .map(|c| VstEntry {
            path: path.clone(),
            kind: VstKind::V3,
            instrument: c.category.starts_with("Instrument"),
            name: c.name,
            vendor: c.vendor,
            plugin_id: Some(c.class_id),
            error: None,
        })
        .collect::<Vec<_>>();
    assert_eq!(rows.len(), 3);
    (path.to_string_lossy().into_owned(), rows)
}

fn scanned(tag: &str) -> (App, String, Vec<VstEntry>) {
    let mut app = headless_app(tag);
    let (path, rows) = suite();
    app.vst_scanned = true;
    app.vst_scan = rows.clone();
    (app, path, rows)
}

fn pump(app: &mut App) {
    for _ in 0..2400 {
        app.poll_vst_opens();
        let chain_busy = app.fx_rows.iter().flatten().any(|r| {
            matches!(r, ChainRow::Vst { open_rx: Some(_), .. })
        });
        if !chain_busy && app.vst_synth_open.iter().all(|s| s.is_none()) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    panic!("plugin loads never landed: {}", app.status);
}

fn chain_entry(app: &App, t: usize, r: usize) -> std::sync::Arc<dyn crate::vsthost::StageEntry> {
    app.target_entry(GuiTarget::Chain(t, r)).unwrap_or_else(|| panic!("slot {t}/{r}: {}", app.status))
}

#[test]
fn v1570_chain_slot_keeps_its_suite_plugin_through_save_and_reload() {
    let (mut app, path, rows) = scanned("v1570chain");
    app.add_fx_plugin(0, &rows[1]);
    pump(&mut app);
    let live = chain_entry(&app, 0, 0);
    assert_eq!((live.name(), live.plugin_id()), ("Suite Loud", rows[1].plugin_id.as_deref()));

    // Through the project file's own JSON, into a fresh slot.
    let saved = serde_json::to_string(&chain_row_to_save(&app.fx_rows[0][0])).unwrap();
    let back: ChainSave = serde_json::from_str(&saved).unwrap();
    app.fx_rows[1] = vec![chain_row_from_save(&back).unwrap()];
    app.rebuild_fx(1);
    pump(&mut app);
    assert_eq!(chain_entry(&app, 1, 0).name(), "Suite Loud");

    // A save from before suites were listed has no id: the first plugin.
    let mut old: serde_json::Value = serde_json::from_str(&saved).unwrap();
    let stripped = old.as_object_mut().unwrap();
    assert!(
        stripped.remove("plugin_id").is_some()
            || stripped.values_mut().any(|v| v.as_object_mut().is_some_and(|o| o.remove("plugin_id").is_some())),
        "the id is in the save: {saved}"
    );
    let back: ChainSave = serde_json::from_value(old).unwrap();
    app.fx_rows[2] = vec![chain_row_from_save(&back).unwrap()];
    app.rebuild_fx(2);
    pump(&mut app);
    let first = chain_entry(&app, 2, 0);
    assert_eq!(first.name(), "Suite Quiet");

    // Windows and crash-guard verdicts follow the plugin, not the file.
    let slot = GuiTarget::Chain(0, 0);
    assert!(app.hosts_plugin(slot, &path, rows[1].plugin_id.as_deref()));
    assert!(!app.hosts_plugin(slot, &path, rows[0].plugin_id.as_deref()));
    assert!(app.target_alive(slot, &*live) && !app.target_alive(slot, &*first));
    assert_ne!(App::entry_probe_key(&*live), App::entry_probe_key(&*first));
}

#[test]
fn v1570_suite_instrument_binds_by_class_and_old_bindings_still_name_it() {
    let (mut app, path, rows) = scanned("v1570synth");
    let id = rows[2].plugin_id.as_deref().unwrap();
    let stem = vst_synth_encode(VstKind::V3, &path, Some(id));
    assert_eq!(vst_synth_decode(&stem), Some((VstKind::V3, path.as_str(), Some(id))));
    // Only a class id is an id: `#` is legal in a VST3 path.
    assert_eq!(
        vst_synth_decode("vst3:/a/odd#name.vst3"),
        Some((VstKind::V3, "/a/odd#name.vst3", None))
    );

    let bound = structured(&mut app, "instrument.bind", json!({"track": 0, "instrument": stem}));
    assert_eq!(bound["status"], "loading", "{bound}");
    pump(&mut app);
    let live = app.target_entry(GuiTarget::Synth(0)).expect("bound");
    assert_eq!(live.name(), "Suite Synth");
    let again = structured(&mut app, "instrument.bind", json!({"track": 0, "instrument": stem}));
    assert_eq!(again["status"], "already_bound", "{again}");

    // A pre-v1570 binding names the file only and opens its first plugin;
    // the picker marks that plugin's row.
    app.track_synth[1] = Some(vst_synth_encode(VstKind::V3, &path, None));
    app.rebuild_track_synth(1);
    pump(&mut app);
    // The live name, not a spelled-out id: Windows orders class id bytes differently.
    assert_eq!(app.target_entry(GuiTarget::Synth(1)).expect("bound").name(), "Suite Quiet");
    assert_eq!(app.bound_synth_stem(1), vst_synth_encode(VstKind::V3, &path, rows[0].plugin_id.as_deref()));
}

#[test]
fn v1570_mcp_chain_pick_reaches_every_suite_plugin() {
    let (mut app, path, rows) = scanned("v1570mcp");
    let id = rows[1].plugin_id.clone().unwrap();
    for needle in [format!("{path}#{id}"), "Suite Loud".to_string(), path.clone()] {
        structured(&mut app, "chain.pick", json!({"track": 0, "plugin": needle}));
    }
    pump(&mut app);
    let list = structured(&mut app, "chain.list", json!({"track": 0}));
    let got: Vec<_> = list["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["name"].as_str().unwrap(), r["plugin_id"].as_str().unwrap(), r["status"].as_str().unwrap()))
        .collect();
    let quiet = rows[0].plugin_id.as_deref().unwrap();
    assert_eq!(
        got,
        [("Suite Loud", id.as_str(), "ready"), ("Suite Loud", id.as_str(), "ready"), ("Suite Quiet", quiet, "ready")],
        "by id, by name, and by bare path (the first effect)"
    );
    // The rows above echo the pick; the live instances are what plays.
    let live = [0, 1, 2].map(|r| chain_entry(&app, 0, r).name().to_string());
    assert_eq!(live, ["Suite Loud", "Suite Loud", "Suite Quiet"]);
}
